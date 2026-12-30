//! Values crossing the desktop UI boundary. A closed tab only keeps DesktopSource.
use miaominal_core::profile::{DEFAULT_VNC_PORT, VncProfile};
use miaominal_ssh::{AuthenticationRequest, HostKeyDecision, HostKeyRequest};
use std::{
    net::IpAddr,
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, oneshot, watch};
use zeroize::Zeroizing;

pub use miaominal_core::profile::{VncAuthMode, VncConnectionMode};
pub use miaominal_vnc::{
    Auth, CertificateIssue, CertificatePrompt, Cursor, Failure, Frame, Frames, Input,
    MAX_CLIPBOARD_BYTES, Media, Session, SessionOptions, Status, TILE_SIZE, TilePatch, TlsConfig,
    Update, Updates,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopSource {
    pub profile_id: String,
    pub shortcut: Option<(String, u16)>,
}

impl DesktopSource {
    pub fn saved(profile_id: impl Into<String>) -> Self {
        Self {
            profile_id: profile_id.into(),
            shortcut: None,
        }
    }
    pub fn ssh(profile_id: impl Into<String>) -> Self {
        Self {
            profile_id: profile_id.into(),
            shortcut: Some(("127.0.0.1".to_owned(), DEFAULT_VNC_PORT)),
        }
    }
}

/// A non-secret snapshot of every endpoint. Names and favorites do not bind
/// credentials. The service resolves again before opening the transport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopTarget {
    pub source: DesktopSource,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub options: VncProfile,
    pub has_stored_password: bool,
    pub(crate) route: Vec<crate::vnc_service::Hop>,
}

impl DesktopTarget {
    pub fn endpoint(&self) -> String {
        if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
    pub fn loopback(&self) -> bool {
        self.host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    }
    pub fn needs_consent(&self) -> bool {
        !self.loopback() || !self.options.shared
    }
    /// A shortcut may change the VNC endpoint before its first attempt,
    /// but must not switch the SSH route while the address form is open.
    pub fn same_shortcut_route(&self, other: &Self) -> bool {
        self.source.shortcut.is_some()
            && other.source.shortcut.is_some()
            && self.source.profile_id == other.source.profile_id
            && self.options == other.options
            && self.route == other.route
    }
    pub fn same_destination(&self, other: &Self) -> bool {
        self.source == other.source
            && self.host == other.host
            && self.port == other.port
            && self.username == other.username
            && self.options == other.options
            && self.has_stored_password == other.has_stored_password
            && self.route == other.route
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionFailure {
    Protocol(Failure),
    Changed,
    MissingRoute,
    Ssh,
    ForwardDenied,
    Credentials,
    Locked,
    RouteTimeout,
    PromptTimeout,
    Cancelled,
}

impl From<Failure> for ConnectionFailure {
    fn from(error: Failure) -> Self {
        Self::Protocol(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Preparing,
    ConnectingSsh,
    AuthenticatingSsh,
    OpeningChannel,
    Connecting,
    Handshaking,
    Connected,
}

/// Each reply belongs to just this attempt. An expired prompt cannot be
/// answered for a different generation, even with a retained GPUI callback.
pub enum Prompt {
    Confirm(oneshot::Sender<bool>),
    Password(oneshot::Sender<Zeroizing<String>>),
    ArdCredentials {
        default_username: String,
        reply: oneshot::Sender<(Zeroizing<String>, Zeroizing<String>)>,
    },
    Certificate(CertificatePrompt),
    HostKey(HostKeyRequest, oneshot::Sender<HostKeyDecision>),
    KeyboardInteractive(AuthenticationRequest, oneshot::Sender<Vec<String>>),
}

pub enum Event {
    Stage(Stage),
    Prompt(Prompt),
    RequestExpired(u64),
    Image(Frame),
    Cursor(Cursor),
    Clipboard(Zeroizing<String>),
    Failed(ConnectionFailure),
    Closed,
}

pub(crate) enum Signal {
    Event(Event),
    Frames(Frames),
}

pub struct Events {
    pub(crate) messages: mpsc::Receiver<Signal>,
    pub(crate) frames: Option<Frames>,
    pub(crate) connected: bool,
}

impl Events {
    pub async fn next(&mut self) -> Option<Event> {
        loop {
            tokio::select! {
                biased;
                signal = self.messages.recv() => match signal? {
                    Signal::Event(event) => {
                        if matches!(event, Event::Stage(Stage::Connected)) {
                            self.connected = true;
                        }
                        return Some(event);
                    },
                    Signal::Frames(frames) => self.frames = Some(frames),
                },
                media = async { self.frames.as_mut()?.next_media().await },
                    if self.connected && self.frames.is_some() => {
                    if let Some(media) = media {
                        return Some(match media {
                            Media::Image(image) => Event::Image(image),
                            Media::Cursor(cursor) => Event::Cursor(cursor),
                            Media::Clipboard(text) => Event::Clipboard(text),
                        });
                    }
                    self.frames = None;
                }
            }
        }
    }
}

pub(crate) struct Control {
    pub session: Option<Session>,
    pub options: SessionOptions,
}

/// Owned by one tab. Dropping the handle also cancels outstanding SSH and
/// credential requests. Input goes straight to the bounded protocol queue.
pub struct Connection {
    pub(crate) control: Arc<Mutex<Control>>,
    pub(crate) stop: watch::Sender<Option<ConnectionFailure>>,
    pub(crate) id: u64,
}

impl Connection {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn send(&mut self, input: Input) -> Result<(), Failure> {
        let mut inner = self.control.lock().unwrap();
        if self.stop.borrow().is_some() {
            return Err(Failure::Disconnected);
        }
        inner
            .session
            .as_mut()
            .ok_or(Failure::Disconnected)?
            .send(input)
    }
    pub fn set_view_only(&mut self, value: bool) -> Result<(), Failure> {
        let mut inner = self.control.lock().unwrap();
        inner.options.view_only = value;
        if let Some(session) = &mut inner.session {
            session.set_view_only(value)?;
        }
        Ok(())
    }
    pub fn set_visible(&mut self, value: bool) -> Result<(), Failure> {
        let mut inner = self.control.lock().unwrap();
        inner.options.visible = value;
        if let Some(session) = &mut inner.session {
            session.set_visible(value)?;
        }
        Ok(())
    }
    pub fn set_resolution(&mut self, size: Option<(u16, u16)>) -> Result<(), Failure> {
        let mut inner = self.control.lock().unwrap();
        if let Some(session) = &mut inner.session {
            session.set_resolution(size)?;
        }
        Ok(())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.stop.send_if_modified(|stop| {
            if stop.is_some() {
                return false;
            }
            *stop = Some(ConnectionFailure::Cancelled);
            true
        });
    }
}
