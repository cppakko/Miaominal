use super::*;
use miaominal_ssh::{SessionEvent, SessionPhase, connect_interactive_route, session_channels};
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf},
    net::TcpStream,
};

trait Stream: AsyncRead + AsyncWrite + Send + Sync + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Sync + Unpin> Stream for T {}

/// TCP and russh channels have the same authorization boundary. Refuse writes
/// after cancellation even if the protocol task wins a race with the owner.
pub(super) struct Transport {
    stream: Option<Box<dyn Stream>>,
    finished: Option<oneshot::Sender<Box<dyn Stream>>>,
    connected: Arc<AtomicBool>,
    cancel: watch::Receiver<Option<Error>>,
}

/// Shutdown must cross the SSH hop before disconnecting the jump chain.
/// ChannelStream::poll_write only enqueues bytes in russh. Queue EOF after
/// them, then give the peer a bounded chance to answer with EOF.
pub(super) struct Drain(oneshot::Receiver<Box<dyn Stream>>);

impl Drain {
    pub(super) async fn finish(self) {
        let _ = timeout(Duration::from_millis(500), async {
            if let Ok(mut stream) = self.0.await {
                let _ = stream.shutdown().await;
                let mut buffer = [0; 8192];
                while let Ok(1..) = stream.read(&mut buffer).await {}
            }
        })
        .await;
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        if let (Some(done), Some(stream)) = (self.finished.take(), self.stream.take()) {
            let _ = done.send(stream);
        }
    }
}

impl AsyncRead for Transport {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(self.stream.as_mut().unwrap()).poll_read(cx, buf)
    }
}
impl AsyncWrite for Transport {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let cancelled = this.cancel.borrow();
        if cancelled.is_some() && !this.connected.load(Ordering::Acquire) {
            return Poll::Ready(Err(io::ErrorKind::ConnectionAborted.into()));
        }
        Pin::new(this.stream.as_mut().unwrap()).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.stream.as_mut().unwrap()).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.stream.as_mut().unwrap()).poll_shutdown(cx)
    }
}

impl Attempt {
    pub(super) async fn transport(
        &self,
        route: Option<&ConnectedSshRoute>,
    ) -> Result<(Transport, Option<Drain>), Error> {
        let target = &self.target;
        let stream: Box<dyn Stream> = match (target.options.connection_mode, route) {
            (VncConnectionMode::SshTunnel, Some(route)) => {
                self.event(Event::Stage(Stage::OpeningChannel)).await?;
                let channel = timeout(
                    NETWORK_TIMEOUT,
                    route.open_direct_tcpip(
                        target.host.clone(),
                        u32::from(target.port),
                        "127.0.0.1".into(),
                        0,
                    ),
                )
                .await
                .map_err(|_| {
                    log::debug!("VNC SSH direct-tcpip channel open timed out");
                    Error::RouteTimeout
                })?
                .map_err(|err| {
                    log::debug!("VNC SSH direct-tcpip channel open failed: {err:?}");
                    Error::ForwardDenied
                })?;
                Box::new(channel.into_stream())
            }
            (VncConnectionMode::Direct, None) => {
                self.event(Event::Stage(Stage::Connecting)).await?;
                let stream = timeout(
                    NETWORK_TIMEOUT,
                    TcpStream::connect((target.host.as_str(), target.port)),
                )
                .await
                .map_err(|_| {
                    log::debug!("VNC direct TCP connect timed out");
                    Failure::ConnectTimeout
                })?
                .map_err(|err| {
                    log::debug!("VNC direct TCP connect failed: {:?}", err.kind());
                    Failure::Connect
                })?;
                stream.set_nodelay(true).map_err(|err| {
                    log::debug!("VNC direct TCP set_nodelay failed: {:?}", err.kind());
                    Failure::Connect
                })?;
                Box::new(stream)
            }
            _ => return Err(Error::MissingRoute),
        };
        let (finished, drain) = if route.is_some() {
            let (sent, recv) = oneshot::channel();
            (Some(sent), Some(Drain(recv)))
        } else {
            (None, None)
        };
        Ok((
            Transport {
                stream: Some(stream),
                finished,
                cancel: self.cancel.clone(),
                connected: self.connected.clone(),
            },
            drain,
        ))
    }

    pub(super) async fn ssh(&self) -> Result<ConnectedSshRoute, Error> {
        let (entry, profiles, proxies, secrets) = {
            let state = self.service.state.lock().unwrap();
            self.check()?;
            let id = self
                .target
                .options
                .ssh_profile_id
                .as_deref()
                .ok_or(Error::MissingRoute)?;
            let mut profiles = state
                .catalog
                .route(state.catalog.profile(id).ok_or(Error::MissingRoute)?)?;
            let entry = profiles.pop().ok_or(Error::MissingRoute)?;
            (
                entry,
                profiles,
                state.catalog.proxies.clone(),
                state.secrets.clone(),
            )
        };
        let mut channels = session_channels();
        let connection = &mut channels.connection;
        let route = connect_interactive_route(
            entry,
            profiles,
            proxies,
            secrets,
            self.service.known_hosts.clone(),
            &mut channels.commands,
            &channels.events,
        );
        tokio::pin!(route);
        // The network budget is reset on each real SSH phase. User interaction
        // has a separate deadline and never consumes the TCP/RFB timeouts.
        let mut deadline = tokio::time::Instant::now() + NETWORK_TIMEOUT;
        loop {
            let event = tokio::select! {
                result = &mut route => return result.map_err(|err| {
                    log::debug!("VNC SSH route connect failed: {err:?}");
                    Error::Ssh
                }),
                _ = tokio::time::sleep_until(deadline) => {
                    log::debug!("VNC SSH route negotiation timed out");
                    return Err(Error::RouteTimeout);
                }
                event = connection.events.recv() => event.ok_or(Error::Ssh)?,
            };
            match event {
                SessionEvent::HostKeyPrompt(request) => {
                    let id = request.request_id;
                    let decision = self.ask(|reply| Prompt::HostKey(request, reply)).await?;
                    self.check()?;
                    connection
                        .commands
                        .respond_host_key(id, decision)
                        .map_err(|_| Error::Ssh)?;
                    deadline = tokio::time::Instant::now() + NETWORK_TIMEOUT;
                }
                SessionEvent::KeyboardInteractivePrompt(request) => {
                    let id = request.request_id;
                    let count = request.challenge.prompts.len();
                    let answers = self
                        .ask(|reply| Prompt::KeyboardInteractive(request, reply))
                        .await?;
                    self.check()?;
                    if answers.len() != count {
                        return Err(Error::Ssh);
                    }
                    connection
                        .commands
                        .respond_keyboard_interactive(id, answers)
                        .map_err(|_| Error::Ssh)?;
                    deadline = tokio::time::Instant::now() + NETWORK_TIMEOUT;
                }
                SessionEvent::RequestExpired { request_id } => {
                    self.event(Event::RequestExpired(request_id)).await?
                }
                SessionEvent::Phase(change) => {
                    let stage = match change.phase {
                        SessionPhase::Connecting => Stage::ConnectingSsh,
                        SessionPhase::WaitingForAuthentication => Stage::AuthenticatingSsh,
                        _ => continue,
                    };
                    self.event(Event::Stage(stage)).await?;
                    deadline = tokio::time::Instant::now() + NETWORK_TIMEOUT;
                }
                SessionEvent::Closed => {
                    log::debug!("VNC SSH route closed during negotiation");
                    return Err(Error::Ssh);
                }
                SessionEvent::Error(_) => {
                    log::debug!("VNC SSH route reported an error during negotiation");
                    return Err(Error::Ssh);
                }
                _ => {}
            }
        }
    }
}
