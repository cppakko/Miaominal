use anyhow::{Context, Result};
use russh_sftp::client::SftpSession;
use std::{
    io,
    pin::Pin,
    task::{Context as TaskContext, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::oneshot;

/// russh-sftp owns the stream after initialization. Forward EOF to the worker
/// even when it is idle and has no outstanding SFTP requests.
struct WatchedStream<S> {
    inner: S,
    end: Option<oneshot::Sender<io::Error>>,
}

pub(super) struct WatchedSession {
    pub session: SftpSession,
    pub end: oneshot::Receiver<io::Error>,
}

impl WatchedSession {
    pub(super) async fn open<S: AsyncRead + AsyncWrite + Send + Unpin + 'static>(
        inner: S,
    ) -> Result<Self> {
        let (tx, end) = oneshot::channel();
        let session = SftpSession::new(WatchedStream {
            inner,
            end: Some(tx),
        })
        .await
        .context("failed to initialize SFTP session")?;
        Ok(Self { session, end })
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for WatchedStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let remaining = buf.remaining();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        let error = match &result {
            Poll::Ready(Ok(())) if remaining > 0 && buf.remaining() == remaining => {
                io::Error::new(io::ErrorKind::UnexpectedEof, "Remote SFTP channel closed")
            }
            Poll::Ready(Err(error)) => io::Error::new(error.kind(), error.to_string()),
            _ => return result,
        };
        if let Some(end) = self.end.take() {
            let _ = end.send(error);
        }
        result
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for WatchedStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Err(error)) = &result
            && let Some(end) = self.end.take()
        {
            let _ = end.send(io::Error::new(error.kind(), error.to_string()));
        }
        result
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
