//! A session is owned by a single consumer. Dropping it cancels even a pending handshake.
mod clipboard;
mod connect;
mod driver;
#[cfg(test)]
mod tests;

pub use clipboard::{ClipboardAction, ClipboardError, ClipboardResult};

use std::time::Duration;
use tokio::{
    runtime::Handle,
    sync::{mpsc, watch},
    time::timeout,
};
use zeroize::Zeroizing;

pub struct Connection {
    // The listener changes only the TCP dial address. Authentication always
    // names the original Windows server, including after reactivation.
    listener: Option<std::net::SocketAddr>,
    host: String,
    port: u16,
    username: String,
    password: Zeroizing<String>,
}

impl Connection {
    pub fn new(
        host: &str,
        port: u16,
        username: &str,
        password: Zeroizing<String>,
    ) -> Result<Self, Failure> {
        let endpoint = crate::RdpEndpoint::new(host, port).map_err(|_| Failure::InvalidTarget)?;
        let host = endpoint.host();
        let username = username.trim();
        if host.contains(['/', '\\', '@'])
            || host.contains(char::is_whitespace)
            || username.is_empty()
            || crate::file::validate_value(username).is_err()
            || username.split('\\').any(str::is_empty)
            || username.matches('\\').count() > 1
            || password.is_empty()
            || password.contains('\0')
        {
            return Err(Failure::InvalidTarget);
        }
        Ok(Self {
            listener: None,
            host: host.into(),
            port,
            username: username.into(),
            password,
        })
    }

    pub fn via_loopback(mut self, address: std::net::SocketAddr) -> Result<Self, Failure> {
        if !address.ip().is_loopback() || address.port() == 0 {
            return Err(Failure::Tunnel);
        }
        self.listener = Some(address);
        Ok(self)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Transport,
    Negotiating,
    Verifying,
    Authenticating,
    Activating,
    Connected,
}

/// Errors that are safe to display. Never forward a server message, token or raw SSPI error.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Failure {
    InvalidTarget,
    Credentials,
    Changed,
    Tunnel,
    At(Stage),
    Timeout(Stage),
    Redirect,
    UnsupportedDisplay,
    UnsupportedInput,
    InputOverflow,
    Stream,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Active(Stage),
    Failed(Failure),
    Disconnected,
}

#[derive(Clone, Copy)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy)]
pub enum Input {
    Move(u16, u16),
    Button(Button, bool, u16, u16),
    Wheel(i16, bool, u16, u16),
    /// IBM set 1. Extended codes start with 0xe0.
    Key(u16, bool),
    Unicode(char),
    CtrlAltDel,
    Release,
}

pub struct Frame {
    width: u16,
    height: u16,
    bgra: Vec<u8>,
    copy_time: Duration,
}
impl Frame {
    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }
    pub fn copy_time(&self) -> Duration {
        self.copy_time
    }
    pub fn into_bgra(self) -> Vec<u8> {
        self.bgra
    }
}

pub struct Session {
    input: mpsc::Sender<Input>,
    clipboard: mpsc::Sender<clipboard::Request>,
    grant: Option<std::sync::Arc<ClipboardAction>>,
    resolution: watch::Sender<Option<(u16, u16)>>,
    visible: watch::Sender<bool>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

pub struct Updates {
    state: watch::Receiver<Status>,
    frames: mpsc::Receiver<Frame>,
}
pub enum Update {
    State(Status),
    Image(Frame),
}
impl Updates {
    /// Status stays independent of frame pressure, including during cancellation.
    pub async fn next(&mut self) -> Option<Update> {
        tokio::select! {
            biased;
            state = self.state.changed() => state.ok().map(|_| Update::State(*self.state.borrow_and_update())),
            frame = self.frames.recv() => frame.map(Update::Image),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

impl Session {
    pub fn start(runtime: &Handle, connection: Connection) -> (Self, Updates) {
        let (input, inputs) = mpsc::channel(256);
        let (clipboard, transfers) = mpsc::channel(1);
        let (resolution, sizes) = watch::channel(None);
        let (visible, visibility) = watch::channel(true);
        let (state, states) = watch::channel(Status::Active(Stage::Transport));
        let (frames, images) = mpsc::channel(1);
        let (stop, mut cancel) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let run = async {
                let (stream, result) = connect::open(connection, &state).await?;
                state.send_replace(Status::Active(Stage::Connected));
                driver::drive(stream, result, inputs, &frames, visibility, sizes, transfers).await
            };
            let status = tokio::select! {
                biased;
                _ = &mut cancel => Status::Disconnected,
                result = Box::pin(run) => result.err().map(Status::Failed).unwrap_or(Status::Disconnected),
            };
            state.send_replace(status);
        });
        (
            Self {
                input,
                clipboard,
                grant: None,
                resolution,
                visible,
                stop: Some(stop),
            },
            Updates {
                state: states,
                frames: images,
            },
        )
    }

    pub fn set_visible(&self, visible: bool) {
        self.visible
            .send_if_modified(|old| std::mem::replace(old, visible) != visible);
    }

    /// Request a single monitor in device pixels. `None` stops following the
    /// viewport. The actual frame dimensions always come from the server.
    pub fn set_resolution(&self, size: Option<(u16, u16)>) {
        let size = size.and_then(driver::display_size);
        self.resolution
            .send_if_modified(|old| std::mem::replace(old, size) != size);
    }

    pub fn send(&self, event: Input) -> Result<(), Failure> {
        // Reserve capacity for button and key transitions during a pointer flood.
        if matches!(event, Input::Move(..)) && self.input.capacity() <= 16 {
            return Ok(());
        }
        self.input
            .try_send(event)
            .map_err(|_| Failure::InputOverflow)
    }
}

async fn phase<T, E>(
    state: &watch::Sender<Status>,
    stage: Stage,
    operation: impl Future<Output = Result<T, E>>,
) -> Result<T, Failure> {
    state.send_replace(Status::Active(stage));
    timeout(Duration::from_secs(20), operation)
        .await
        .map_err(|_| Failure::Timeout(stage))?
        .map_err(|_| Failure::At(stage))
}
