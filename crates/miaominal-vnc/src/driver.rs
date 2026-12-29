use crate::{Failure, Frame, Input, connect, input};
use std::{future::Future, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    runtime::Handle,
    sync::{mpsc, oneshot},
    time::{MissedTickBehavior, interval, timeout},
};
use vnc::{VncClient, VncEvent, X11Event};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Handshaking,
    Connected,
    Closed,
    Failed(Failure),
}

pub enum Update {
    State(Status),
    Image(Frame),
}

pub struct Updates {
    status: mpsc::UnboundedReceiver<Status>,
    frames: mpsc::Receiver<Frame>,
}

impl Updates {
    pub async fn next(&mut self) -> Option<Update> {
        tokio::select! {
            biased;
            status = self.status.recv() => status.map(Update::State),
            Some(image) = self.frames.recv() => Some(Update::Image(image)),
        }
    }
}

/// Dropping the handle cancels the connection, including a pending handshake.
pub struct Session {
    input: mpsc::Sender<Input>,
    stop: Option<oneshot::Sender<Failure>>,
}

impl Session {
    /// The caller must obtain confirmation for unencrypted direct connections.
    pub fn direct(
        runtime: &Handle,
        host: &str,
        port: u16,
        password: Zeroizing<String>,
    ) -> Result<(Self, Updates), Failure> {
        let host = host.trim().to_owned();
        if host.is_empty() || port == 0 {
            return Err(Failure::InvalidTarget);
        }
        Self::start(
            runtime,
            async move {
                let stream = timeout(
                    Duration::from_secs(15),
                    TcpStream::connect((host.as_str(), port)),
                )
                .await
                .map_err(|_| Failure::ConnectTimeout)?
                .map_err(|_| Failure::Connect)?;
                stream.set_nodelay(true).map_err(|_| Failure::Connect)?;
                Ok(stream)
            },
            password,
        )
    }

    pub fn over_stream<S>(
        runtime: &Handle,
        stream: S,
        password: Zeroizing<String>,
    ) -> Result<(Self, Updates), Failure>
    where
        S: AsyncRead + AsyncWrite + Send + Sync + Unpin + 'static,
    {
        Self::start(runtime, async move { Ok(stream) }, password)
    }

    fn start<S>(
        runtime: &Handle,
        transport: impl Future<Output = Result<S, Failure>> + Send + 'static,
        password: Zeroizing<String>,
    ) -> Result<(Self, Updates), Failure>
    where
        S: AsyncRead + AsyncWrite + Send + Sync + Unpin + 'static,
    {
        if !(1..=8).contains(&password.len()) {
            return Err(Failure::InvalidPassword);
        }
        let (input, events) = mpsc::channel(256);
        let (stop, cancel) = oneshot::channel();
        // At most four transitions per session. Frames have their own bounded slot.
        let (states, status) = mpsc::unbounded_channel();
        let (images, frames) = mpsc::channel(1);
        runtime.spawn(async move {
            let run = async {
                let _ = states.send(Status::Connecting);
                let stream = transport.await?;
                let _ = states.send(Status::Handshaking);
                let client = timeout(
                    Duration::from_secs(20),
                    connect::handshake(stream, password),
                )
                .await
                .map_err(|_| Failure::HandshakeTimeout)??;
                let _ = states.send(Status::Connected);
                drive(client, events, images).await
            };
            let result = tokio::select! {
                biased;
                stop = cancel => stop.map_or(Status::Closed, Status::Failed),
                result = run => result.map_or_else(Status::Failed, |_| Status::Closed),
            };
            let _ = states.send(result);
        });
        Ok((
            Self {
                input,
                stop: Some(stop),
            },
            Updates { status, frames },
        ))
    }

    pub fn send(&mut self, input: Input) -> Result<(), Failure> {
        self.input.try_send(input).map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => {
                if let Some(stop) = self.stop.take() {
                    let _ = stop.send(Failure::InputStalled);
                }
                Failure::InputStalled
            }
            mpsc::error::TrySendError::Closed(_) => Failure::Disconnected,
        })
    }
}

async fn drive(
    client: VncClient,
    mut input: mpsc::Receiver<Input>,
    images: mpsc::Sender<Frame>,
) -> Result<(), Failure> {
    let mut frame = Frame::default();
    let mut dirty = false;
    let mut held = input::Held::default();
    let mut tick = interval(Duration::from_millis(33));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        // recv_event holds vnc-rs's client lock. select! drops the losing
        // future before input() runs, even if the remote screen is idle.
        tokio::select! {
            event = client.recv_event() => match event.map_err(|_| Failure::Disconnected)? {
                VncEvent::SetResolution(screen) => frame.resize(screen)?,
                VncEvent::RawImage(rect, bytes) => {
                    frame.raw(rect, &bytes)?;
                    dirty = true;
                }
                VncEvent::Bell | VncEvent::Text(_) => {}
                VncEvent::Error(_) => return Err(Failure::Disconnected),
                _ => return Err(Failure::Display),
            },
            command = input.recv() => {
                timeout(Duration::from_secs(2), held.send(&client, command.ok_or(Failure::Disconnected)?))
                    .await.map_err(|_| Failure::InputStalled)??;
            }
            _ = tick.tick(), if dirty => {
                if let Ok(slot) = images.try_reserve() {
                    slot.send(frame.clone());
                    dirty = false;
                    input::send(&client, X11Event::Refresh).await?;
                }
            }
            _ = images.closed() => return Err(Failure::Disconnected),
        }
    }
}
