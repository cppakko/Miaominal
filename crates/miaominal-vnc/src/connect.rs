use crate::Failure;
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::sync::watch;
use vnc::X11Event;
use vnc::{PixelFormat, VncClient, VncConnector, VncEncoding, VncError};
use zeroize::Zeroizing;

const VNC_AUTH: u8 = 2;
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

pub(crate) async fn handshake<S>(
    stream: S,
    mut password: Zeroizing<String>,
    shared: bool,
) -> Result<Client, Failure>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + Sync + 'static,
{
    let stream = PasswordStream::negotiate(stream).await?;
    let written = stream.written.subscribe();
    // The adapter consumes the version echo. Remaining writes are the security
    // selection (3.7+), response, ClientInit, pixel format, encodings and initial request.
    let queued = u64::from(stream.echo != b"RFB 003.003\n")
        + 16
        + 1
        + 20
        + 4
        + 4 * ENCODINGS.len() as u64
        + 10;
    let mut connector = VncConnector::new(stream)
        .set_auth_method(async move { Ok(std::mem::take(&mut *password)) })
        .allow_shared(shared)
        .set_pixel_format(PixelFormat::bgra());
    for encoding in ENCODINGS {
        connector = connector.add_encoding(encoding);
    }
    let inner = connector
        .build()
        .map_err(|_| Failure::Handshake)?
        .try_start()
        .await
        .and_then(|state| state.finish())
        .map_err(|error| {
            log::debug!("VNC handshake failed: {}", classify_vnc_error(&error));
            match error {
                VncError::WrongPassword | VncError::General(_) => Failure::Authentication,
                VncError::InvalidImageData | VncError::WrongPixelFormat => Failure::Display,
                _ => Failure::Handshake,
            }
        })?;
    Ok(Client {
        inner,
        written,
        queued,
    })
}

// vnc-rs 0.6.1 prefers None even with a password callback. Check the actual
// offer before handing over the stream. Replay only the agreed banner and
// VncAuth offer, consuming the duplicate client banner locally. All subsequent
// traffic (including the 3.7/3.8 selection) goes directly over TCP or SSH.
struct PasswordStream<S> {
    stream: S,
    preface: io::Cursor<Vec<u8>>,
    echo: &'static [u8],
    written: watch::Sender<u64>,
}

fn classify_vnc_error(error: &VncError) -> &'static str {
    match error {
        VncError::WrongPassword => "wrong_password",
        VncError::General(_) => "server_auth_error",
        VncError::InvalidImageData => "invalid_image_data",
        VncError::WrongPixelFormat => "wrong_pixel_format",
        VncError::IoError(_) => "io_error",
        VncError::ConnectError => "connect_error",
        _ => "protocol_error",
    }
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

impl<S: AsyncRead + AsyncWrite + Unpin> PasswordStream<S> {
    async fn negotiate(mut stream: S) -> Result<Self, Failure> {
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
        let mut preface = banner.to_vec();
        if banner == b"RFB 003.003\n" {
            let selected = stream.read_u32().await.map_err(|err| {
                log::debug!("VNC 3.3 security read failed: {:?}", err.kind());
                Failure::Handshake
            })?;
            if selected == 0 {
                return Err(Failure::Rejected);
            }
            if selected != u32::from(VNC_AUTH) {
                return Err(Failure::UnsupportedSecurity);
            }
            preface.extend(selected.to_be_bytes());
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
            if !types.contains(&VNC_AUTH) {
                return Err(Failure::UnsupportedSecurity);
            }
            preface.extend([1, VNC_AUTH]);
        }
        Ok(Self {
            stream,
            preface: io::Cursor::new(preface),
            echo: banner,
            written: watch::channel(0).0,
        })
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for PasswordStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.preface.position() < self.preface.get_ref().len() as u64 {
            Pin::new(&mut self.preface).poll_read(cx, buf)
        } else {
            Pin::new(&mut self.stream).poll_read(cx, buf)
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for PasswordStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.echo.is_empty() {
            let result = Pin::new(&mut self.stream).poll_write(cx, buf);
            if let Poll::Ready(Ok(count)) = result {
                self.written.send_modify(|n| *n += count as u64);
            }
            return result;
        }
        let n = buf.len().min(self.echo.len());
        if buf[..n] != self.echo[..n] {
            return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
        }
        self.echo = &self.echo[n..];
        Poll::Ready(Ok(n))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
