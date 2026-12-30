use crate::{
    Failure,
    tls::{self, TlsConfig},
};
use std::{
    io,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU16, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf},
    sync::watch,
    time::timeout,
};
use vnc::{PixelFormat, VncClient, VncConnector, VncEncoding, VncError, X11Event};
use zeroize::Zeroizing;

const VNC_AUTH: u8 = 2;
const VENCRYPT: u8 = 19;
const APPLE_ARD: u8 = 30;
const VENCRYPT_X509_VNC: u32 = 261;
const HANDSHAKE_IO_TIMEOUT: Duration = Duration::from_secs(20);

const ENCODINGS: [VncEncoding; 8] = [
    VncEncoding::CopyRect,
    VncEncoding::Tight,
    VncEncoding::Zrle,
    VncEncoding::Raw,
    VncEncoding::CursorPseudo,
    VncEncoding::DesktopSizePseudo,
    VncEncoding::ExtendedDesktopSizePseudo,
    VncEncoding::LastRectPseudo,
];

/// Credentials for an RFB session.
pub enum Auth {
    /// Standard RFB VncAuth (1–8 UTF-8 bytes); also used inside VeNCrypt X509Vnc.
    VncPassword(Zeroizing<String>),
    /// Apple Remote Desktop (RFB security type 30) username and password (1–63 UTF-8 bytes each).
    AppleArd {
        username: Zeroizing<String>,
        password: Zeroizing<String>,
    },
}

impl Auth {
    pub(crate) fn validate(&self) -> Result<(), Failure> {
        match self {
            Self::VncPassword(password) => {
                if !(1..=8).contains(&password.len()) {
                    return Err(Failure::InvalidPassword);
                }
            }
            Self::AppleArd { username, password } => {
                if !(1..=63).contains(&username.len()) || !(1..=63).contains(&password.len()) {
                    return Err(Failure::InvalidCredentials);
                }
            }
        }
        Ok(())
    }
}

/// vnc-rs input() acknowledges enqueue, while close() can preempt its writer.
/// Count accepted wire bytes so teardown can wait for releases without storing
/// any input data or holding the receive lock. No server reply is required.
pub(crate) struct Client {
    pub inner: VncClient,
    written: watch::Receiver<u64>,
    queued: u64,
}

impl Client {
    pub async fn send(&mut self, event: X11Event) -> Result<(), Failure> {
        let bytes = match event {
            X11Event::KeyEvent(_) => 8,
            X11Event::PointerEvent(_) => 6,
            X11Event::Refresh | X11Event::FullRefresh => 10,
            X11Event::CopyText(ref text) => 8 + text.len() as u64,
            _ => return Err(Failure::InputStalled),
        };
        self.inner
            .input(event)
            .await
            .map_err(|_| Failure::Disconnected)?;
        self.queued += bytes;
        Ok(())
    }

    pub async fn drain(&mut self) {
        let _ = self
            .written
            .wait_for(|written| *written >= self.queued)
            .await;
    }

    pub fn account_resize(&mut self, screens: usize) {
        // SetDesktopSize header (8) + 16 bytes per screen + 10-byte trailing 1x1 update request.
        self.queued += 8 + 16 * screens as u64 + 10;
    }
}

fn map_handshake_error(error: VncError) -> Failure {
    log::debug!("VNC handshake failed: {}", classify_vnc_error(&error));
    match error {
        VncError::WrongPassword | VncError::ArdAuthFailed(_) | VncError::General(_) => {
            Failure::Authentication
        }
        VncError::InvalidImageData | VncError::WrongPixelFormat => Failure::Display,
        _ => Failure::Handshake,
    }
}

fn classify_vnc_error(error: &VncError) -> &'static str {
    match error {
        VncError::WrongPassword => "wrong_password",
        VncError::ArdAuthFailed(_) => "ard_auth_failed",
        VncError::General(_) => "server_auth_error",
        VncError::InvalidImageData => "invalid_image_data",
        VncError::WrongPixelFormat => "wrong_pixel_format",
        VncError::IoError(_) => "io_error",
        VncError::ConnectError => "connect_error",
        _ => "protocol_error",
    }
}

async fn finish_vnc_connector<S>(
    adapter: StreamAdapter<S>,
    auth: Auth,
    shared: bool,
    base_queued: u64,
) -> Result<Client, Failure>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + Sync + 'static,
{
    let written = adapter.written.subscribe();
    let ard_key_len = adapter.ard_key_len.clone();
    let is_ard = matches!(auth, Auth::AppleArd { .. });
    let (vnc_password, ard_creds) = match auth {
        Auth::VncPassword(mut password) => (Some(std::mem::take(&mut *password)), None),
        Auth::AppleArd {
            mut username,
            mut password,
        } => (
            None,
            Some((
                std::mem::take(&mut *username),
                std::mem::take(&mut *password),
            )),
        ),
    };
    let mut connector = VncConnector::new(adapter)
        .set_auth_method(async move { vnc_password.ok_or(VncError::ConnectError) })
        .allow_shared(shared)
        .set_pixel_format(PixelFormat::bgra());
    if let Some((user, pass)) = ard_creds {
        connector = connector.set_ard_credentials(user, pass);
    }
    for encoding in ENCODINGS {
        connector = connector.add_encoding(encoding);
    }
    let inner = timeout(HANDSHAKE_IO_TIMEOUT, async {
        connector
            .build()
            .map_err(|_| Failure::Handshake)?
            .try_start()
            .await
            .and_then(|state| state.finish())
            .map_err(map_handshake_error)
    })
    .await
    .map_err(|_| Failure::HandshakeTimeout)??;
    let queued = if is_ard {
        base_queued + u64::from(ard_key_len.load(Ordering::Acquire))
    } else {
        base_queued
    };
    Ok(Client {
        inner,
        written,
        queued,
    })
}

pub(crate) async fn handshake<S>(
    mut stream: S,
    auth: Auth,
    shared: bool,
    tls: Option<TlsConfig>,
) -> Result<Client, Failure>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + Sync + 'static,
{
    let (raw_version, banner, offer) = timeout(HANDSHAKE_IO_TIMEOUT, async {
        let mut version = [0; 12];
        stream.read_exact(&mut version).await.map_err(|err| {
            log::debug!("VNC version read failed: {:?}", err.kind());
            Failure::Handshake
        })?;
        let banner = negotiate_banner(&version).ok_or(Failure::Handshake)?;
        stream.write_all(banner).await.map_err(|err| {
            log::debug!("VNC version write failed: {:?}", err.kind());
            Failure::Handshake
        })?;
        stream.flush().await.map_err(|err| {
            log::debug!("VNC version flush failed: {:?}", err.kind());
            Failure::Handshake
        })?;
        let offer = if banner == b"RFB 003.003\n" {
            let selected = stream.read_u32().await.map_err(|err| {
                log::debug!("VNC 3.3 security read failed: {:?}", err.kind());
                Failure::Handshake
            })?;
            if selected == 0 {
                return Err(Failure::Rejected);
            }
            SecurityOffer::V33(selected)
        } else {
            let count = stream.read_u8().await.map_err(|err| {
                log::debug!("VNC security count read failed: {:?}", err.kind());
                Failure::Handshake
            })?;
            if count == 0 {
                return Err(Failure::Rejected);
            }
            let mut types = vec![0; usize::from(count)];
            stream.read_exact(&mut types).await.map_err(|err| {
                log::debug!("VNC security list read failed: {:?}", err.kind());
                Failure::Handshake
            })?;
            SecurityOffer::V37Plus(types)
        };
        Ok((version, banner, offer))
    })
    .await
    .map_err(|_| Failure::HandshakeTimeout)??;

    let post_auth_bytes = 1 + 20 + 4 + 4 * ENCODINGS.len() as u64 + 10;

    match (&auth, &offer) {
        (Auth::AppleArd { .. }, SecurityOffer::V37Plus(types)) => {
            if !types.contains(&APPLE_ARD) {
                return Err(Failure::UnsupportedSecurity);
            }
            let mut preface = raw_version.to_vec();
            preface.extend([1, APPLE_ARD]);
            let adapter = StreamAdapter::new(stream, preface, banner.to_vec(), true);
            // ARD writes: 1 (type 30) + 128 (encrypted creds) + key_len (DH pubkey) + post_auth.
            finish_vnc_connector(adapter, auth, shared, 1 + 128 + post_auth_bytes).await
        }
        (Auth::AppleArd { .. }, SecurityOffer::V33(_)) => Err(Failure::UnsupportedSecurity),
        (Auth::VncPassword(_), SecurityOffer::V37Plus(types))
            if tls.is_some() && types.contains(&VENCRYPT) =>
        {
            let tls = tls.expect("checked is_some");
            timeout(HANDSHAKE_IO_TIMEOUT, negotiate_vencrypt_x509(&mut stream))
                .await
                .map_err(|_| Failure::HandshakeTimeout)??;
            let tls_stream = tls::upgrade_vencrypt_x509(stream, &tls).await?;
            let mut preface = banner.to_vec();
            preface.extend([1, VNC_AUTH]);
            // VeNCrypt X509Vnc enters VncAuth directly after TLS without another
            // security-type selection byte; consume vnc-rs's duplicate banner + [2].
            let mut echo = banner.to_vec();
            echo.push(VNC_AUTH);
            let adapter = StreamAdapter::new(tls_stream, preface, echo, false);
            finish_vnc_connector(adapter, auth, shared, 16 + post_auth_bytes).await
        }
        (Auth::VncPassword(_), SecurityOffer::V33(selected)) => {
            if *selected != u32::from(VNC_AUTH) {
                return Err(Failure::UnsupportedSecurity);
            }
            let mut preface = banner.to_vec();
            preface.extend(selected.to_be_bytes());
            let adapter = StreamAdapter::new(stream, preface, banner.to_vec(), false);
            finish_vnc_connector(adapter, auth, shared, 16 + post_auth_bytes).await
        }
        (Auth::VncPassword(_), SecurityOffer::V37Plus(types)) => {
            if !types.contains(&VNC_AUTH) {
                return Err(Failure::UnsupportedSecurity);
            }
            let mut preface = banner.to_vec();
            preface.extend([1, VNC_AUTH]);
            let adapter = StreamAdapter::new(stream, preface, banner.to_vec(), false);
            finish_vnc_connector(adapter, auth, shared, 1 + 16 + post_auth_bytes).await
        }
    }
}

enum SecurityOffer {
    V33(u32),
    V37Plus(Vec<u8>),
}

async fn negotiate_vencrypt_x509<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
) -> Result<(), Failure> {
    stream
        .write_all(&[VENCRYPT])
        .await
        .map_err(|_| Failure::Handshake)?;
    stream.flush().await.map_err(|_| Failure::Handshake)?;
    let mut ver = [0u8; 2];
    stream
        .read_exact(&mut ver)
        .await
        .map_err(|_| Failure::Handshake)?;
    if (ver[0], ver[1]) < (0, 2) {
        return Err(Failure::UnsupportedSecurity);
    }
    stream
        .write_all(&[0, 2])
        .await
        .map_err(|_| Failure::Handshake)?;
    stream.flush().await.map_err(|_| Failure::Handshake)?;
    let status = stream.read_u8().await.map_err(|_| Failure::Handshake)?;
    if status != 0 {
        return Err(Failure::UnsupportedSecurity);
    }
    let count = stream.read_u8().await.map_err(|_| Failure::Handshake)?;
    if count == 0 {
        return Err(Failure::Rejected);
    }
    let mut subtypes = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        subtypes.push(stream.read_u32().await.map_err(|_| Failure::Handshake)?);
    }
    if !subtypes.contains(&VENCRYPT_X509_VNC) {
        return Err(Failure::UnsupportedSecurity);
    }
    stream
        .write_all(&VENCRYPT_X509_VNC.to_be_bytes())
        .await
        .map_err(|_| Failure::Handshake)?;
    stream.flush().await.map_err(|_| Failure::Handshake)?;
    let ack = stream.read_u8().await.map_err(|_| Failure::Handshake)?;
    if ack != 1 {
        return Err(Failure::Handshake);
    }
    Ok(())
}

/// RFC 6143 §7.1.1: parse `RFB MMM.mmm\n` and downgrade to the highest
/// version we support (3.3 for 3.3–3.6, 3.7 for 3.7, 3.8 for 3.8+ / 4.x / 5.x).
fn negotiate_banner(version: &[u8; 12]) -> Option<&'static [u8; 12]> {
    if !version.starts_with(b"RFB ") || version[7] != b'.' || version[11] != b'\n' {
        return None;
    }
    let parse3 = |digits: &[u8]| -> Option<u16> {
        if !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let s = std::str::from_utf8(digits).ok()?;
        s.parse::<u16>().ok()
    };
    let major = parse3(&version[4..7])?;
    let minor = parse3(&version[8..11])?;
    if major < 3 || (major == 3 && minor < 3) {
        return None;
    }
    if major == 3 && minor < 7 {
        Some(b"RFB 003.003\n")
    } else if major == 3 && minor == 7 {
        Some(b"RFB 003.007\n")
    } else {
        Some(b"RFB 003.008\n")
    }
}

// vnc-rs 0.6.1 prefers None even with a password callback. Check the actual
// offer before handing over the stream. Replay only the agreed banner and
// security offer, consuming the duplicate client echo locally. All subsequent
// traffic goes directly over TCP, TLS or SSH.
struct StreamAdapter<S> {
    stream: S,
    preface: io::Cursor<Vec<u8>>,
    echo: Vec<u8>,
    echo_pos: usize,
    written: watch::Sender<u64>,
    track_ard_header: bool,
    ard_header: [u8; 4],
    ard_header_len: usize,
    ard_key_len: Arc<AtomicU16>,
}

impl<S> StreamAdapter<S> {
    fn new(stream: S, preface: Vec<u8>, echo: Vec<u8>, track_ard_header: bool) -> Self {
        Self {
            stream,
            preface: io::Cursor::new(preface),
            echo,
            echo_pos: 0,
            written: watch::channel(0).0,
            track_ard_header,
            ard_header: [0; 4],
            ard_header_len: 0,
            ard_key_len: Arc::new(AtomicU16::new(0)),
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for StreamAdapter<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.preface.position() < self.preface.get_ref().len() as u64 {
            Pin::new(&mut self.preface).poll_read(cx, buf)
        } else {
            let before = buf.filled().len();
            let result = Pin::new(&mut self.stream).poll_read(cx, buf);
            if self.track_ard_header
                && self.ard_header_len < 4
                && matches!(result, Poll::Ready(Ok(())))
            {
                let filled = &buf.filled()[before..];
                let pos = self.ard_header_len;
                let need = (4 - pos).min(filled.len());
                self.ard_header[pos..pos + need].copy_from_slice(&filled[..need]);
                self.ard_header_len = pos + need;
                if self.ard_header_len == 4 {
                    let key_len = u16::from_be_bytes([self.ard_header[2], self.ard_header[3]]);
                    self.ard_key_len.store(key_len, Ordering::Release);
                    self.track_ard_header = false;
                }
            }
            result
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for StreamAdapter<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.echo_pos >= self.echo.len() {
            let result = Pin::new(&mut self.stream).poll_write(cx, buf);
            if let Poll::Ready(Ok(count)) = result {
                self.written.send_modify(|n| *n += count as u64);
            }
            return result;
        }
        let remaining = &self.echo[self.echo_pos..];
        let n = buf.len().min(remaining.len());
        if buf[..n] != remaining[..n] {
            return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
        }
        self.echo_pos += n;
        Poll::Ready(Ok(n))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
