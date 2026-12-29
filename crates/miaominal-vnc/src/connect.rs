use crate::Failure;
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use vnc::{PixelFormat, VncClient, VncConnector, VncEncoding, VncError};
use zeroize::Zeroizing;

const VNC_AUTH: u8 = 2;

pub(crate) async fn handshake<S>(
    stream: S,
    mut password: Zeroizing<String>,
) -> Result<VncClient, Failure>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + Sync + 'static,
{
    let stream = PasswordStream::negotiate(stream).await?;
    VncConnector::new(stream)
        .set_auth_method(async move { Ok(std::mem::take(&mut *password)) })
        .allow_shared(true)
        .set_pixel_format(PixelFormat::bgra())
        .add_encoding(VncEncoding::Raw)
        .build()
        .map_err(|_| Failure::Handshake)?
        .try_start()
        .await
        .and_then(|state| state.finish())
        .map_err(|error| match error {
            VncError::WrongPassword | VncError::General(_) => Failure::Authentication,
            VncError::InvalidImageData | VncError::WrongPixelFormat => Failure::Display,
            _ => Failure::Handshake,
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
}

impl<S: AsyncRead + AsyncWrite + Unpin> PasswordStream<S> {
    async fn negotiate(mut stream: S) -> Result<Self, Failure> {
        let mut version = [0; 12];
        stream
            .read_exact(&mut version)
            .await
            .map_err(|_| Failure::Handshake)?;
        let banner: &'static [u8; 12] = match &version {
            b"RFB 003.003\n" => b"RFB 003.003\n",
            b"RFB 003.007\n" => b"RFB 003.007\n",
            b"RFB 003.008\n" => b"RFB 003.008\n",
            _ => return Err(Failure::Handshake),
        };
        stream
            .write_all(banner)
            .await
            .map_err(|_| Failure::Handshake)?;
        stream.flush().await.map_err(|_| Failure::Handshake)?;
        let mut preface = banner.to_vec();
        if banner == b"RFB 003.003\n" {
            let selected = stream.read_u32().await.map_err(|_| Failure::Handshake)?;
            if selected != u32::from(VNC_AUTH) {
                return Err(Failure::UnsupportedSecurity);
            }
            preface.extend(selected.to_be_bytes());
        } else {
            let count = stream.read_u8().await.map_err(|_| Failure::Handshake)?;
            let mut types = vec![0; usize::from(count)];
            stream
                .read_exact(&mut types)
                .await
                .map_err(|_| Failure::Handshake)?;
            if !types.contains(&VNC_AUTH) {
                return Err(Failure::UnsupportedSecurity);
            }
            preface.extend([1, VNC_AUTH]);
        }
        Ok(Self {
            stream,
            preface: io::Cursor::new(preface),
            echo: banner,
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
            return Pin::new(&mut self.stream).poll_write(cx, buf);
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
