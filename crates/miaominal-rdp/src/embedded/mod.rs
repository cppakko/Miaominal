//! A session is owned by a single consumer. Dropping it cancels even a pending handshake.
mod certificate;
mod clipboard;
mod connect;
mod driver;
mod media;
mod quality;
pub use quality::ConnectionQuality;
#[cfg(test)]
mod tests;

pub use certificate::{CertificateIssue, CertificatePrompt};
pub use clipboard::{ClipboardAction, ClipboardError, ClipboardResult, DownloadTarget, Upload};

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
    desktop_size: (u16, u16),
    scale_factor: u32,
    preferences: miaominal_core::rdp::RdpPreferences,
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
            desktop_size: (1920, 1080),
            scale_factor: 0,
            preferences: Default::default(),
        })
    }

    pub fn with_preferences(mut self, preferences: miaominal_core::rdp::RdpPreferences) -> Self {
        self.preferences = preferences;
        if let Some(size) = preferences.fixed_size() {
            self.desktop_size = size;
            self.scale_factor = 0;
        }
        self
    }

    pub fn via_loopback(mut self, address: std::net::SocketAddr) -> Result<Self, Failure> {
        if !address.ip().is_loopback() || address.port() == 0 {
            return Err(Failure::Tunnel);
        }
        self.listener = Some(address);
        Ok(self)
    }

    /// Set the initial requested desktop dimensions in pixels (normalized to valid
    /// RDP bounds). Falls back to 1920 × 1080 when out of range.
    pub fn with_desktop_size(mut self, size: (u16, u16)) -> Self {
        if self.preferences.fixed_size().is_none()
            && let Some(normalized) = driver::display_size(size)
        {
            self.desktop_size = normalized;
        }
        self
    }

    /// Set the initial requested desktop scale factor percentage (100–500) for
    /// HiDPI displays. Ignored when a fixed resolution preference is active.
    pub fn with_desktop_scale_factor(mut self, scale_percent: u32) -> Self {
        if self.preferences.fixed_size().is_none()
            && let Some(scale) = driver::display_scale_factor(scale_percent)
        {
            self.scale_factor = scale;
        }
        self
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
    /// Codes reported by the remote CredSSP server and the local security
    /// package have separate namespaces. Never expose their raw messages.
    NlaStatus(u32),
    NlaPackage(u32),
    NlaDenied,
    NlaDisconnected,
    CertificateChanged,
    Changed,
    Tunnel,
    At(Stage),
    Timeout(Stage),
    Redirect,
    DevicePermission,
    CameraUnavailable,
    UnsupportedDisplay,
    UnsupportedInput,
    InputOverflow,
    RemoteDisconnect,
    SessionReplaced,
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
    SyncLocks {
        caps_lock: bool,
        num_lock: bool,
    },
    CtrlAltDel,
    Release,
}

/// Fixed tile edge length (in pixels) used for partial dirty-region uploads.
pub const TILE_SIZE: u16 = 256;

/// One updated BGRA tile slice of the remote desktop surface.
pub struct TilePatch {
    col: u16,
    row: u16,
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    bgra: Vec<u8>,
}

impl TilePatch {
    pub fn col(&self) -> u16 {
        self.col
    }
    pub fn row(&self) -> u16 {
        self.row
    }
    pub fn origin(&self) -> (u16, u16) {
        (self.x, self.y)
    }
    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }
    pub fn into_bgra(self) -> Vec<u8> {
        self.bgra
    }
}

/// An incremental (or full-reset) batch of dirty BGRA tiles for the current desktop surface.
pub struct Frame {
    width: u16,
    height: u16,
    tile_size: u16,
    full_reset: bool,
    tiles: Vec<TilePatch>,
    copy_time: Duration,
}
impl Frame {
    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }
    pub fn tile_size(&self) -> u16 {
        self.tile_size
    }
    pub fn is_full_reset(&self) -> bool {
        self.full_reset
    }
    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }
    pub fn copy_time(&self) -> Duration {
        self.copy_time
    }
    pub fn into_tiles(self) -> Vec<TilePatch> {
        self.tiles
    }
}

/// Decoded remote pointer bitmap in non-premultiplied BGRA pixel order.
pub struct PointerBitmap {
    width: u16,
    height: u16,
    hotspot_x: u16,
    hotspot_y: u16,
    bgra: Vec<u8>,
}
impl PointerBitmap {
    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }
    pub fn hotspot(&self) -> (u16, u16) {
        (self.hotspot_x, self.hotspot_y)
    }
    pub fn bgra(&self) -> &[u8] {
        &self.bgra
    }
    pub fn into_bgra(self) -> Vec<u8> {
        self.bgra
    }
}

/// Server-driven remote pointer updates (sent with software pointer rendering disabled).
pub enum PointerUpdate {
    Default,
    Hidden,
    Position { x: u16, y: u16 },
    Bitmap(PointerBitmap),
}

/// Latest-wins pointer delivery: bursts of animated or rapidly changing remote
/// cursors coalesce so the UI never drops the newest cursor shape or falls behind.
struct PendingPointer {
    appearance: Option<PointerUpdate>,
    position: Option<(u16, u16)>,
    closed: bool,
}

struct PointerSlot {
    pending: std::sync::Mutex<PendingPointer>,
    notify: tokio::sync::Notify,
}

pub(super) struct PointerSender(std::sync::Arc<PointerSlot>);

impl PointerSender {
    pub(super) fn send(&self, update: PointerUpdate) {
        let mut guard = self
            .0
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match update {
            PointerUpdate::Position { x, y } => guard.position = Some((x, y)),
            appearance => guard.appearance = Some(appearance),
        }
        drop(guard);
        self.0.notify.notify_one();
    }
}

impl Drop for PointerSender {
    fn drop(&mut self) {
        let mut guard = self
            .0
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.closed = true;
        drop(guard);
        self.0.notify.notify_one();
    }
}

struct PointerReceiver(std::sync::Arc<PointerSlot>);

impl PointerReceiver {
    fn take_pending(&self) -> Result<Option<PointerUpdate>, ()> {
        let mut guard = self
            .0
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(update) = guard.appearance.take() {
            return Ok(Some(update));
        }
        if let Some((x, y)) = guard.position.take() {
            return Ok(Some(PointerUpdate::Position { x, y }));
        }
        if guard.closed { Err(()) } else { Ok(None) }
    }

    async fn recv(&mut self) -> Option<PointerUpdate> {
        loop {
            let notified = self.0.notify.notified();
            match self.take_pending() {
                Ok(Some(update)) => return Some(update),
                Ok(None) => notified.await,
                Err(()) => return None,
            }
        }
    }
}

fn pointer_channel() -> (PointerSender, PointerReceiver) {
    let slot = std::sync::Arc::new(PointerSlot {
        pending: std::sync::Mutex::new(PendingPointer {
            appearance: None,
            position: None,
            closed: false,
        }),
        notify: tokio::sync::Notify::new(),
    });
    (PointerSender(slot.clone()), PointerReceiver(slot))
}

pub(super) type ResolutionRequest = Option<(u16, u16, Option<u32>)>;

pub struct Session {
    quality: watch::Receiver<ConnectionQuality>,
    input: mpsc::Sender<Input>,
    clipboard: watch::Sender<Option<clipboard::Request>>,
    grant: Option<std::sync::Arc<ClipboardAction>>,
    resolution: watch::Sender<ResolutionRequest>,
    visible: watch::Sender<bool>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

pub struct Updates {
    state: watch::Receiver<Status>,
    frames: mpsc::Receiver<Frame>,
    pointers: PointerReceiver,
    certificates: mpsc::Receiver<CertificatePrompt>,
}
pub enum Update {
    State(Status),
    Certificate(CertificatePrompt),
    Pointer(PointerUpdate),
    Image(Frame),
}
impl Updates {
    /// Status and pointer updates stay independent of frame pressure, including during cancellation.
    pub async fn next(&mut self) -> Option<Update> {
        tokio::select! {
            biased;
            state = self.state.changed() => state.ok().map(|_| Update::State(*self.state.borrow_and_update())),
            Some(prompt) = self.certificates.recv() => Some(Update::Certificate(prompt)),
            Some(pointer) = self.pointers.recv() => Some(Update::Pointer(pointer)),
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
        let (samples, quality) = watch::channel(ConnectionQuality::default());
        let (input, inputs) = mpsc::channel(512);
        let (clipboard, transfers) = watch::channel(None);
        let (resolution, sizes) = watch::channel(None);
        let (visible, visibility) = watch::channel(true);
        let (state, states) = watch::channel(Status::Active(Stage::Transport));
        let (prompts, certificates) = mpsc::channel(1);
        let (frames, images) = mpsc::channel(1);
        let (pointer_tx, pointers) = pointer_channel();
        let (stop, mut cancel) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let run = async {
                let tunneled = connection.listener.is_some();
                media::authorize(connection.preferences).await?;
                let (media_tx, media_rx) = mpsc::channel(16);
                let (stream, result) = connect::open(connection, &state, prompts, media_tx).await?;
                state.send_replace(Status::Active(Stage::Connected));
                driver::drive(
                    stream,
                    result,
                    inputs,
                    &frames,
                    &pointer_tx,
                    visibility,
                    sizes,
                    transfers,
                    media_rx,
                    quality::Monitor::new(samples, tunneled),
                )
                .await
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
                quality,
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
                pointers,
                certificates,
            },
        )
    }

    /// Listen for measurements without competing with frame or input delivery.
    pub fn quality(&self) -> watch::Receiver<ConnectionQuality> {
        self.quality.clone()
    }

    pub fn set_visible(&self, visible: bool) {
        self.visible
            .send_if_modified(|old| std::mem::replace(old, visible) != visible);
    }

    /// Request a single monitor in device pixels. `None` stops following the
    /// viewport. The actual frame dimensions always come from the server.
    pub fn set_resolution(&self, size: Option<(u16, u16)>) {
        self.set_resolution_with_scale(size, None);
    }

    /// Request a single monitor in device pixels together with an optional HiDPI
    /// scale factor percentage (100–500).
    pub fn set_resolution_with_scale(&self, size: Option<(u16, u16)>, scale_percent: Option<u32>) {
        let scale = scale_percent.and_then(driver::display_scale_factor);
        let request = size
            .and_then(driver::display_size)
            .map(|(w, h)| (w, h, scale));
        self.resolution
            .send_if_modified(|old| std::mem::replace(old, request) != request);
    }

    pub fn send(&self, event: Input) -> Result<(), Failure> {
        // Reserve capacity for discrete key and button transitions during a
        // pointer or trackpad-wheel flood.
        if matches!(event, Input::Move(..) | Input::Wheel(..)) && self.input.capacity() <= 32 {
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
    phase_with_error(state, stage, operation, |_| Failure::At(stage)).await
}

async fn phase_with_error<T, E>(
    state: &watch::Sender<Status>,
    stage: Stage,
    operation: impl Future<Output = Result<T, E>>,
    classify: impl FnOnce(E) -> Failure,
) -> Result<T, Failure> {
    state.send_replace(Status::Active(stage));
    timeout(Duration::from_secs(20), operation)
        .await
        .map_err(|_| Failure::Timeout(stage))?
        .map_err(classify)
}
