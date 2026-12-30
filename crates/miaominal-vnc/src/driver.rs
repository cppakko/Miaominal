use crate::{
    Auth, Cursor, Failure, Frame, Input, TlsConfig, connect, framebuffer::Framebuffer, input,
};
use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    runtime::Handle,
    sync::{Notify, mpsc, oneshot},
    time::{Instant as TokioInstant, sleep_until, timeout},
};
use vnc::{VncEvent, X11Event};
use zeroize::Zeroizing;

const INPUT_QUEUE_CAPACITY: usize = 256;
const MAX_EVENT_BATCH: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Handshaking,
    Connected,
    Closed,
    Failed(Failure),
}

pub enum Media {
    Image(Frame),
    Cursor(Cursor),
    Clipboard(Zeroizing<String>),
}

pub enum Update {
    State(Status),
    Image(Frame),
    Cursor(Cursor),
    Clipboard(Zeroizing<String>),
}

pub struct Updates {
    status: mpsc::UnboundedReceiver<Status>,
    frames: Frames,
}

/// A single-consumer, latest-frame, latest-cursor and latest-clipboard stream.
/// A slow renderer cannot block status or input, and dirty tiles are merged.
pub struct Frames {
    ready: mpsc::Receiver<()>,
    latest: Latest,
    cursor: LatestCursor,
    clipboard: LatestClipboard,
}

type Latest = Arc<Mutex<Option<Frame>>>;
type LatestCursor = Arc<Mutex<Option<Cursor>>>;
type LatestClipboard = Arc<Mutex<Option<Zeroizing<String>>>>;

struct Images {
    ready: mpsc::Sender<()>,
    latest: Latest,
    cursor: LatestCursor,
    clipboard: LatestClipboard,
}

impl Images {
    /// Returns `true` if a previously unread frame was discarded (`image` is `None`).
    fn publish(&self, image: Option<Frame>) -> bool {
        let mut guard = self.latest.lock().unwrap();
        let (old, notify, discarded) = match image {
            Some(mut frame) => {
                if let Some(older) = guard.take() {
                    frame.merge_older(older);
                }
                let old = guard.replace(frame);
                (old, true, false)
            }
            None => {
                let old = guard.take();
                let had = old.is_some();
                (old, false, had)
            }
        };
        drop(guard);
        drop(old);
        if notify {
            let _ = self.ready.try_send(());
        }
        discarded
    }

    fn publish_cursor(&self, cursor: Cursor) {
        let old = self.cursor.lock().unwrap().replace(cursor);
        drop(old);
        let _ = self.ready.try_send(());
    }

    fn publish_clipboard(&self, text: Zeroizing<String>) {
        let old = self.clipboard.lock().unwrap().replace(text);
        drop(old);
        let _ = self.ready.try_send(());
    }
}

impl Frames {
    pub async fn next_media(&mut self) -> Option<Media> {
        loop {
            if let Some(text) = self.clipboard.lock().unwrap().take() {
                return Some(Media::Clipboard(text));
            }
            if let Some(cursor) = self.cursor.lock().unwrap().take() {
                return Some(Media::Cursor(cursor));
            }
            if let Some(frame) = self.latest.lock().unwrap().take() {
                return Some(Media::Image(frame));
            }
            self.ready.recv().await?;
        }
    }

    pub async fn next(&mut self) -> Option<Frame> {
        loop {
            if let Some(frame) = self.latest.lock().unwrap().take() {
                return Some(frame);
            }
            self.ready.recv().await?;
        }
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
            Some(media) = self.frames.next_media() => Some(match media {
                Media::Image(frame) => Update::Image(frame),
                Media::Cursor(cursor) => Update::Cursor(cursor),
                Media::Clipboard(text) => Update::Clipboard(text),
            }),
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
    Resize(Option<(u16, u16)>),
}

struct InputQueueState {
    items: VecDeque<Command>,
    closed: bool,
}

/// Bounded command queue that preserves strict FIFO ordering while coalescing
/// consecutive pure pointer-motion updates (identical button mask, no wheel bits)
/// in place so high-frequency mouse movement cannot exhaust the queue.
struct InputQueue {
    state: Mutex<InputQueueState>,
    notify: Notify,
}

impl InputQueue {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(InputQueueState {
                items: VecDeque::with_capacity(32),
                closed: false,
            }),
            notify: Notify::new(),
        })
    }

    fn try_push(&self, command: Command) -> Result<(), Failure> {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return Err(Failure::Disconnected);
        }
        if let Command::Resize(size) = command
            && let Some(Command::Resize(prev)) = state.items.back_mut()
        {
            *prev = size;
            return Ok(());
        }
        if let Command::Input(Input::Pointer { x, y, buttons }) = command
            && (buttons & 0b1111_1000) == 0
            && let Some(Command::Input(Input::Pointer {
                x: prev_x,
                y: prev_y,
                buttons: prev_buttons,
            })) = state.items.back_mut()
            && *prev_buttons == buttons
        {
            *prev_x = x;
            *prev_y = y;
            return Ok(());
        }
        if state.items.len() >= INPUT_QUEUE_CAPACITY {
            return Err(Failure::InputStalled);
        }
        state.items.push_back(command);
        drop(state);
        self.notify.notify_one();
        Ok(())
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        drop(state);
        self.notify.notify_waiters();
    }

    async fn recv(&self) -> Option<Command> {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut state = self.state.lock().unwrap();
                if let Some(command) = state.items.pop_front() {
                    return Some(command);
                }
                if state.closed {
                    return None;
                }
            }
            notified.await;
        }
    }
}

/// Dropping the handle cancels the connection, including a pending handshake.
pub struct Session {
    input: Arc<InputQueue>,
    stop: Option<oneshot::Sender<Failure>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.input.close();
    }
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
        Self::direct_with_auth(
            runtime,
            host,
            port,
            Auth::VncPassword(password),
            options,
            None,
        )
    }

    pub fn direct_with_auth(
        runtime: &Handle,
        host: &str,
        port: u16,
        auth: Auth,
        options: SessionOptions,
        tls: Option<TlsConfig>,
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
            auth,
            options,
            tls,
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
        Self::over_stream_with_auth(runtime, stream, Auth::VncPassword(password), options, None)
    }

    pub fn over_stream_with_auth<S>(
        runtime: &Handle,
        stream: S,
        auth: Auth,
        options: SessionOptions,
        tls: Option<TlsConfig>,
    ) -> Result<(Self, Updates), Failure>
    where
        S: AsyncRead + AsyncWrite + Send + Sync + Unpin + 'static,
    {
        Self::start(runtime, async move { Ok(stream) }, auth, options, tls)
    }

    fn start<S>(
        runtime: &Handle,
        transport: impl Future<Output = Result<S, Failure>> + Send + 'static,
        auth: Auth,
        options: SessionOptions,
        tls: Option<TlsConfig>,
    ) -> Result<(Self, Updates), Failure>
    where
        S: AsyncRead + AsyncWrite + Send + Sync + Unpin + 'static,
    {
        auth.validate()?;
        let input = InputQueue::new();
        let events = input.clone();
        let (stop, mut cancel) = oneshot::channel();
        // At most four transitions per session. Frames have their own bounded slot.
        let (states, status) = mpsc::unbounded_channel();
        let (notify, ready) = mpsc::channel(1);
        let latest = Latest::default();
        let cursor = LatestCursor::default();
        let clipboard = LatestClipboard::default();
        let images = Images {
            ready: notify,
            latest: latest.clone(),
            cursor: cursor.clone(),
            clipboard: clipboard.clone(),
        };
        runtime.spawn(async move {
            let connect = async {
                let _ = states.send(Status::Connecting);
                let stream = transport.await?;
                let _ = states.send(Status::Handshaking);
                connect::handshake(stream, auth, options.shared, tls).await
            };
            let mut client = tokio::select! {
                biased;
                stop = &mut cancel => {
                    events.close();
                    let _ = states.send(stop.map_or(Status::Closed, Status::Failed));
                    return;
                }
                _ = images.ready.closed() => {
                    events.close();
                    return;
                }
                result = connect => match result {
                    Ok(client) => client,
                    Err(err) => {
                        events.close();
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
                result = drive(&mut client, &mut held, &events, images, options) =>
                    result.map_or_else(Status::Failed, |_| Status::Closed),
            };
            events.close();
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
                frames: Frames {
                    ready,
                    latest,
                    cursor,
                    clipboard,
                },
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

    /// Request dynamic desktop resize via RFB ExtendedDesktopSize (`SetDesktopSize`).
    /// Ignored silently when the server does not advertise ExtendedDesktopSize or in view-only mode.
    pub fn set_resolution(&mut self, size: Option<(u16, u16)>) -> Result<(), Failure> {
        self.enqueue(Command::Resize(size))
    }

    fn enqueue(&mut self, command: Command) -> Result<(), Failure> {
        self.input.try_push(command).map_err(|err| {
            if err == Failure::InputStalled
                && let Some(stop) = self.stop.take()
            {
                let _ = stop.send(Failure::InputStalled);
            }
            err
        })
    }
}

const FRAME_INTERVAL: Duration = Duration::from_millis(16);
const BATCH_WINDOW: Duration = Duration::from_millis(1);
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(250);
const MIN_RESIZE_WIDTH: u16 = 320;
const MIN_RESIZE_HEIGHT: u16 = 240;

fn normalize_resize((width, height): (u16, u16)) -> Option<(u16, u16)> {
    let w = width.clamp(MIN_RESIZE_WIDTH, crate::framebuffer::MAX_SIDE);
    let h = height.clamp(MIN_RESIZE_HEIGHT, crate::framebuffer::MAX_SIDE);
    if usize::from(w) * usize::from(h) > crate::framebuffer::MAX_PIXELS {
        // Scale down proportionally to fit within MAX_PIXELS while preserving aspect ratio.
        let scale = (crate::framebuffer::MAX_PIXELS as f64 / (f64::from(w) * f64::from(h))).sqrt();
        let sw = ((f64::from(w) * scale).floor() as u16).max(MIN_RESIZE_WIDTH);
        let sh = ((f64::from(h) * scale).floor() as u16).max(MIN_RESIZE_HEIGHT);
        if usize::from(sw) * usize::from(sh) > crate::framebuffer::MAX_PIXELS {
            return None;
        }
        return Some((sw, sh));
    }
    Some((w, h))
}

enum EventOutcome {
    None,
    Dirty,
    ImmediateRefresh,
    Resized,
}

fn apply_event(
    frame: &mut Framebuffer,
    event: VncEvent,
    metrics: &mut Option<crate::metrics::Metrics>,
    images: &Images,
    refresh: &mut Option<X11Event>,
) -> Result<EventOutcome, Failure> {
    let started = metrics.as_ref().map(|_| Instant::now());
    let resize = match event {
        VncEvent::RawImage(rect, bytes) => {
            frame.raw(rect, &bytes)?;
            None
        }
        VncEvent::Copy(dst, src) => {
            frame.copy(dst, src)?;
            None
        }
        VncEvent::JpegImage(rect, bytes) => {
            frame.jpeg(rect, &bytes)?;
            None
        }
        VncEvent::SetResolution(screen) => Some(screen),
        VncEvent::DesktopUpdate(update) => {
            let Some(layout) = update.layout else {
                return Ok(EventOutcome::None);
            };
            Some((layout.width, layout.height).into())
        }
        VncEvent::SetCursor(rect, bytes) => {
            if let Some(cursor) = Cursor::from_rfb(rect, bytes) {
                images.publish_cursor(cursor);
            }
            refresh.get_or_insert(X11Event::Refresh);
            return Ok(EventOutcome::ImmediateRefresh);
        }
        VncEvent::Text(text) => {
            if !text.is_empty() && text.len() <= crate::MAX_CLIPBOARD_BYTES {
                images.publish_clipboard(Zeroizing::new(text));
            }
            return Ok(EventOutcome::None);
        }
        VncEvent::Bell => return Ok(EventOutcome::None),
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
            return Ok(EventOutcome::None);
        }
        if resized {
            images.publish(None);
            *refresh = Some(X11Event::FullRefresh);
            return Ok(EventOutcome::Resized);
        }
        // TigerVNC can answer a full request with just the current layout.
        // That consumes the request. Ask for the queued pixels incrementally,
        // or another full request will elicit the same layout again.
        refresh.get_or_insert(X11Event::Refresh);
        return Ok(EventOutcome::ImmediateRefresh);
    }
    if let (Some(metrics), Some(start)) = (metrics.as_mut(), started) {
        metrics.applied(start.elapsed());
    }
    refresh.get_or_insert(X11Event::Refresh);
    Ok(EventOutcome::Dirty)
}

async fn send_refresh(
    client: &mut connect::Client,
    refresh: &mut Option<X11Event>,
) -> Result<(), Failure> {
    if let Some(request) = refresh.take() {
        timeout(Duration::from_secs(2), client.send(request))
            .await
            .map_err(|_| Failure::InputStalled)??;
    }
    Ok(())
}

fn schedule_publish(deadline: &mut Option<TokioInstant>, last_publish: Option<TokioInstant>) {
    if deadline.is_some() {
        return;
    }
    let now = TokioInstant::now();
    let target = match last_publish {
        Some(prev) => (prev + FRAME_INTERVAL).max(now + BATCH_WINDOW),
        None => now + BATCH_WINDOW,
    };
    *deadline = Some(target);
}

async fn drive(
    client: &mut connect::Client,
    held: &mut input::Held,
    input: &InputQueue,
    images: Images,
    mut options: SessionOptions,
) -> Result<(), Failure> {
    let mut metrics = crate::metrics::Metrics::configured();
    let mut frame = Framebuffer::default();
    let mut refresh = None;
    let mut last_publish: Option<TokioInstant> = None;
    let mut publish_deadline: Option<TokioInstant> = None;
    let mut pending_resize: Option<(u16, u16)> = None;
    let mut resize_deadline: Option<TokioInstant> = None;
    let mut resize_task: Option<tokio::task::JoinHandle<()>> = None;
    loop {
        let next_publish = publish_deadline.unwrap_or_else(TokioInstant::now);
        let next_resize = resize_deadline.unwrap_or_else(TokioInstant::now);
        if resize_task.as_ref().is_some_and(|task| task.is_finished()) {
            resize_task = None;
        }
        let can_dispatch_resize = options.visible
            && !options.view_only
            && resize_deadline.is_some()
            && resize_task.is_none();
        // recv_event holds the client's lock. Drop that future before any
        // input, refresh or close, including when the server sends nothing.
        // Bias toward draining ready server events and user input before
        // publishing so multi-rectangle FramebufferUpdates stay untorn.
        tokio::select! {
            biased;
            event = client.inner.recv_event() => {
                let mut immediate = false;
                let event = event.map_err(|_| Failure::Disconnected)?;
                let mut process = |outcome: EventOutcome| match outcome {
                    EventOutcome::None => {}
                    EventOutcome::Dirty => schedule_publish(&mut publish_deadline, last_publish),
                    EventOutcome::ImmediateRefresh => immediate = true,
                    EventOutcome::Resized => {
                        publish_deadline = None;
                        immediate = true;
                    }
                };
                process(apply_event(&mut frame, event, &mut metrics, &images, &mut refresh)?);
                for _ in 1..MAX_EVENT_BATCH {
                    match client.inner.poll_event().await.map_err(|_| Failure::Disconnected)? {
                        Some(next) => {
                            process(apply_event(&mut frame, next, &mut metrics, &images, &mut refresh)?);
                        }
                        None => break,
                    }
                }
                if immediate && options.visible && publish_deadline.is_none() {
                    send_refresh(client, &mut refresh).await?;
                }
            },
            command = input.recv() => {
                let action = match command {
                    Some(Command::Visible(visible)) => {
                        if options.visible == visible { continue; }
                        options.visible = visible;
                        if visible {
                            refresh = Some(X11Event::FullRefresh);
                            send_refresh(client, &mut refresh).await?;
                            if frame.has_dirty() {
                                schedule_publish(&mut publish_deadline, last_publish);
                            }
                            if pending_resize.is_some() {
                                resize_deadline = Some(TokioInstant::now() + RESIZE_DEBOUNCE);
                            }
                            continue;
                        }
                        publish_deadline = None;
                        resize_deadline = None;
                        if images.publish(None) {
                            frame.mark_all_dirty(false);
                        }
                        Input::Release
                    }
                    Some(Command::ViewOnly(value)) => {
                        options.view_only = value;
                        if !value {
                            if pending_resize.is_some() && options.visible {
                                resize_deadline = Some(TokioInstant::now() + RESIZE_DEBOUNCE);
                            }
                            continue;
                        }
                        resize_deadline = None;
                        Input::Release
                    }
                    Some(Command::Resize(size)) => {
                        pending_resize = size.and_then(normalize_resize);
                        resize_deadline = pending_resize.map(|_| TokioInstant::now() + RESIZE_DEBOUNCE);
                        continue;
                    }
                    Some(Command::Input(Input::Refresh)) => {
                        refresh = Some(X11Event::FullRefresh);
                        if options.visible {
                            send_refresh(client, &mut refresh).await?;
                        }
                        continue;
                    }
                    Some(Command::Input(Input::Release)) => Input::Release,
                    Some(Command::Input(_)) if !options.visible || options.view_only => continue,
                    Some(Command::Input(Input::Pointer { x, y, buttons })) => {
                        if frame.width == 0 { continue; }
                        Input::Pointer { x: x.min(frame.width - 1), y: y.min(frame.height - 1), buttons }
                    }
                    Some(Command::Input(action)) => action,
                    None => {
                        if let Some(task) = resize_task.take() {
                            task.abort();
                        }
                        return Ok(());
                    }
                };
                timeout(Duration::from_secs(2), held.send(client, action))
                    .await.map_err(|_| Failure::InputStalled)??;
            }
            _ = sleep_until(next_publish), if options.visible && publish_deadline.is_some() => {
                publish_deadline = None;
                if let Some(snapshot) = frame.take_frame() {
                    if let Some(metrics) = &mut metrics {
                        metrics.copied(snapshot.copy_time());
                    }
                    images.publish(Some(snapshot));
                    last_publish = Some(TokioInstant::now());
                }
                send_refresh(client, &mut refresh).await?;
            }
            _ = sleep_until(next_resize), if can_dispatch_resize => {
                resize_deadline = None;
                if let Some((w, h)) = pending_resize
                    && (w, h) != (frame.width, frame.height)
                    && let Some(layout) = client.inner.desktop_layout()
                {
                    client.account_resize(layout.screens.len());
                    let inner = client.inner.clone();
                    resize_task = Some(tokio::spawn(async move {
                        if let Err(err) = inner.resize_desktop(w, h).await {
                            log::debug!("VNC dynamic resize request rejected or timed out: {err:?}");
                        }
                    }));
                }
            }
            _ = images.ready.closed() => {
                if let Some(task) = resize_task.take() {
                    task.abort();
                }
                return Ok(());
            }
        }
    }
}
