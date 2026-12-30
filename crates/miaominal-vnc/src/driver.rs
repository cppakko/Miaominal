use crate::{Failure, Frame, Input, connect, input};
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    runtime::Handle,
    sync::{mpsc, oneshot},
    time::{MissedTickBehavior, interval, timeout},
};
use vnc::{VncEvent, X11Event};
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
    frames: Frames,
}

/// A single-consumer, latest-frame stream. A slow renderer cannot block status or input.
pub struct Frames {
    ready: mpsc::Receiver<()>,
    latest: Latest,
}

// The signal and the full snapshot are separate so a slow consumer takes
// the newest frame, without blocking on decode or an extra pixel copy.
type Latest = Arc<Mutex<Option<Frame>>>;

struct Images {
    ready: mpsc::Sender<()>,
    latest: Latest,
}

impl Images {
    fn publish(&self, image: Option<Frame>) {
        let notify = image.is_some();
        let old = std::mem::replace(&mut *self.latest.lock().unwrap(), image);
        drop(old);
        if notify {
            let _ = self.ready.try_send(());
        }
    }
}

impl Frames {
    pub async fn next(&mut self) -> Option<Frame> {
        while self.ready.recv().await.is_some() {
            if let Some(frame) = self.latest.lock().unwrap().take() {
                return Some(frame);
            }
        }
        None
    }
}

impl Updates {
    pub fn split(self) -> (mpsc::UnboundedReceiver<Status>, Frames) {
        (self.status, self.frames)
    }

    pub async fn next(&mut self) -> Option<Update> {
        tokio::select! {
            biased;
            status = self.status.recv() => status.map(Update::State),
            Some(frame) = self.frames.next() => Some(Update::Image(frame)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionOptions {
    pub shared: bool,
    pub view_only: bool,
    pub visible: bool,
}

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            shared: true,
            view_only: false,
            visible: true,
        }
    }
}

enum Command {
    Input(Input),
    ViewOnly(bool),
    Visible(bool),
}

/// Dropping the handle cancels the connection, including a pending handshake.
pub struct Session {
    input: mpsc::Sender<Command>,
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
        Self::direct_with_options(runtime, host, port, password, SessionOptions::default())
    }

    pub fn direct_with_options(
        runtime: &Handle,
        host: &str,
        port: u16,
        password: Zeroizing<String>,
        options: SessionOptions,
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
                .map_err(|err| {
                    log::debug!("VNC TCP connect failed: {:?}", err.kind());
                    Failure::Connect
                })?;
                stream.set_nodelay(true).map_err(|err| {
                    log::debug!("VNC set_nodelay failed: {:?}", err.kind());
                    Failure::Connect
                })?;
                Ok(stream)
            },
            password,
            options,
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
        Self::over_stream_with_options(runtime, stream, password, SessionOptions::default())
    }

    pub fn over_stream_with_options<S>(
        runtime: &Handle,
        stream: S,
        password: Zeroizing<String>,
        options: SessionOptions,
    ) -> Result<(Self, Updates), Failure>
    where
        S: AsyncRead + AsyncWrite + Send + Sync + Unpin + 'static,
    {
        Self::start(runtime, async move { Ok(stream) }, password, options)
    }

    fn start<S>(
        runtime: &Handle,
        transport: impl Future<Output = Result<S, Failure>> + Send + 'static,
        password: Zeroizing<String>,
        options: SessionOptions,
    ) -> Result<(Self, Updates), Failure>
    where
        S: AsyncRead + AsyncWrite + Send + Sync + Unpin + 'static,
    {
        if !(1..=8).contains(&password.len()) {
            return Err(Failure::InvalidPassword);
        }
        let (input, events) = mpsc::channel(256);
        let (stop, mut cancel) = oneshot::channel();
        // At most four transitions per session. Frames have their own bounded slot.
        let (states, status) = mpsc::unbounded_channel();
        let (notify, ready) = mpsc::channel(1);
        let latest = Latest::default();
        let images = Images {
            ready: notify,
            latest: latest.clone(),
        };
        runtime.spawn(async move {
            let connect = async {
                let _ = states.send(Status::Connecting);
                let stream = transport.await?;
                let _ = states.send(Status::Handshaking);
                timeout(
                    Duration::from_secs(20),
                    connect::handshake(stream, password, options.shared),
                )
                .await
                .map_err(|_| Failure::HandshakeTimeout)?
            };
            let mut client = tokio::select! {
                biased;
                stop = &mut cancel => {
                    let _ = states.send(stop.map_or(Status::Closed, Status::Failed));
                    return;
                }
                _ = images.ready.closed() => return,
                result = connect => match result {
                    Ok(client) => client,
                    Err(err) => {
                        let _ = states.send(Status::Failed(err));
                        return;
                    }
                }
            };
            let _ = states.send(Status::Connected);
            let mut held = input::Held::default();
            let result = tokio::select! {
                biased;
                stop = cancel => stop.map_or(Status::Closed, Status::Failed),
                result = drive(&mut client, &mut held, events, images, options) =>
                    result.map_or_else(Status::Failed, |_| Status::Closed),
            };
            // The receive future is gone. Give the network task a bounded
            // chance to flush any synthetic releases before closing, without
            // waiting when nothing was held or the transport is already broken.
            if held.has_held() {
                let _ = timeout(Duration::from_millis(100), async {
                    if held.send(&mut client, Input::Release).await.is_ok() {
                        client.drain().await;
                    }
                })
                .await;
            }
            let _ = client.inner.close().await;
            let _ = states.send(result);
        });
        Ok((
            Self {
                input,
                stop: Some(stop),
            },
            Updates {
                status,
                frames: Frames { ready, latest },
            },
        ))
    }

    pub fn send(&mut self, input: Input) -> Result<(), Failure> {
        self.enqueue(Command::Input(input))
    }

    pub fn set_view_only(&mut self, view_only: bool) -> Result<(), Failure> {
        self.enqueue(Command::ViewOnly(view_only))
    }

    pub fn set_visible(&mut self, visible: bool) -> Result<(), Failure> {
        self.enqueue(Command::Visible(visible))
    }

    fn enqueue(&mut self, command: Command) -> Result<(), Failure> {
        self.input.try_send(command).map_err(|err| match err {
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
    client: &mut connect::Client,
    held: &mut input::Held,
    mut input: mpsc::Receiver<Command>,
    images: Images,
    mut options: SessionOptions,
) -> Result<(), Failure> {
    let mut metrics = crate::metrics::Metrics::configured();
    let mut frame = Frame::default();
    let mut dirty = false;
    let mut refresh = None;
    let mut tick = interval(Duration::from_secs_f64(1. / 30.));
    tick.reset();
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        // recv_event holds the client's lock. Drop that future before any
        // input, refresh or close, including when the server sends nothing.
        tokio::select! {
            event = client.inner.recv_event() => {
                let event = event.map_err(|_| Failure::Disconnected)?;
                let started = metrics.as_ref().map(|_| Instant::now());
                let resize = match event {
                    VncEvent::RawImage(rect, bytes) => { frame.raw(rect, &bytes)?; None }
                    VncEvent::Copy(dst, src) => { frame.copy(dst, src)?; None }
                    VncEvent::JpegImage(rect, bytes) => { frame.jpeg(rect, &bytes)?; None }
                    VncEvent::SetResolution(screen) => Some(screen),
                    VncEvent::DesktopUpdate(update) => {
                        let Some(layout) = update.layout else { continue };
                        Some((layout.width, layout.height).into())
                    }
                    VncEvent::Bell | VncEvent::Text(_) => continue,
                    VncEvent::Error(reason) => {
                        let lower = reason.to_ascii_lowercase();
                        if lower.contains("io")
                            || lower.contains("eof")
                            || lower.contains("broken pipe")
                            || lower.contains("connection reset")
                            || lower.contains("closed")
                        {
                            return Err(Failure::Disconnected);
                        }
                        return Err(Failure::Display);
                    }
                    _ => return Err(Failure::Display),
                };
                if let Some(screen) = resize {
                    let initial = frame.width == 0;
                    let resized = frame.resize(screen)?;
                    if initial {
                        // ServerInit already triggered the first full request.
                        continue;
                    }
                    if resized {
                        dirty = false;
                        images.publish(None);
                        refresh = Some(X11Event::FullRefresh);
                    } else {
                        // TigerVNC can answer a full request with just the
                        // current layout. That consumes the request. Ask
                        // for the queued pixels incrementally, or another
                        // full request will elicit the same layout again.
                        refresh.get_or_insert(X11Event::Refresh);
                    }
                    continue;
                }
                if let (Some(metrics), Some(start)) = (&mut metrics, started) {
                    metrics.applied(start.elapsed());
                }
                dirty = true;
                refresh.get_or_insert(X11Event::Refresh);
            },
            command = input.recv() => {
                let action = match command {
                    Some(Command::Visible(visible)) => {
                        if options.visible == visible { continue; }
                        options.visible = visible;
                        if visible {
                            refresh = Some(X11Event::FullRefresh);
                            continue;
                        }
                        images.publish(None);
                        Input::Release
                    }
                    Some(Command::ViewOnly(value)) => {
                        options.view_only = value;
                        if !value { continue; }
                        Input::Release
                    }
                    Some(Command::Input(Input::Refresh)) => {
                        refresh = Some(X11Event::FullRefresh);
                        continue;
                    }
                    Some(Command::Input(Input::Release)) => Input::Release,
                    Some(Command::Input(_)) if !options.visible || options.view_only => continue,
                    Some(Command::Input(Input::Pointer { x, y, buttons })) => {
                        if frame.width == 0 { continue; }
                        Input::Pointer { x: x.min(frame.width - 1), y: y.min(frame.height - 1), buttons }
                    }
                    Some(Command::Input(action)) => action,
                    None => return Ok(()),
                };
                timeout(Duration::from_secs(2), held.send(client, action))
                    .await.map_err(|_| Failure::InputStalled)??;
            }
            _ = tick.tick(), if options.visible && (dirty || refresh.is_some()) => {
                // Merge only full display snapshots. Never skip an incremental
                // rectangle or stall the decoder behind a slow/hidden view.
                if dirty {
                    let start = metrics.as_ref().map(|_| Instant::now());
                    let snapshot = frame.clone();
                    if let (Some(metrics), Some(start)) = (&mut metrics, start) {
                        metrics.copied(start.elapsed());
                    }
                    images.publish(Some(snapshot));
                    dirty = false;
                }
                if let Some(request) = refresh.take() {
                    timeout(Duration::from_secs(2), client.send(request))
                        .await.map_err(|_| Failure::InputStalled)??;
                }
            }
            _ = images.ready.closed() => return Ok(()),
        }
    }
}
