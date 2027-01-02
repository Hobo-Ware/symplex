//! One stream of the shared HTTP/2 connection, used as if it were a socket, and the watch for a dead link.

use bytes::Bytes;
use h2::{Ping, PingPong, RecvStream, SendStream};
use std::future::poll_fn;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll, ready};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Instant, sleep};

/// The request header that carries the viewer's address. It is the relay's word and nothing more.
pub const VIEWER_HEADER: &str = "symplex-viewer";
/// How much of one stream may be on its way. At 50 ms to the relay this carries 80 Mbit a second.
pub const STREAM_WINDOW: u32 = 512 * 1024;
pub const MOST_STREAMS: u32 = 128;
/// Room for every stream to be full at once, so that one slow viewer never holds up the others.
pub const CONNECTION_WINDOW: u32 = STREAM_WINDOW * MOST_STREAMS;
pub const SEND_BUFFER: usize = 256 * 1024;
const CHUNK: usize = 32 * 1024;

const TICK: Duration = Duration::from_secs(2);
const PING_AFTER: Duration = Duration::from_secs(8);
const DEAD_AFTER: Duration = Duration::from_secs(24);

/// The home server's side of the shared connection: the relay opens a stream for each viewer.
pub fn accepting() -> h2::server::Builder {
    let mut builder = h2::server::Builder::new();
    builder
        .initial_window_size(STREAM_WINDOW)
        .initial_connection_window_size(CONNECTION_WINDOW)
        .max_send_buffer_size(SEND_BUFFER)
        .max_header_list_size(4096)
        .max_concurrent_streams(MOST_STREAMS)
        .max_pending_accept_reset_streams(1024)
        .max_concurrent_reset_streams(64);
    builder
}

/// The relay's side of the shared connection.
pub fn opening() -> h2::client::Builder {
    let mut builder = h2::client::Builder::new();
    builder.initial_window_size(STREAM_WINDOW).initial_connection_window_size(CONNECTION_WINDOW).max_send_buffer_size(SEND_BUFFER).max_header_list_size(4096).enable_push(false);
    builder
}

pub struct Tunnel {
    send: SendStream<Bytes>,
    receive: RecvStream,
    pending: Bytes,
    ended: bool,
}

impl Tunnel {
    pub fn new(send: SendStream<Bytes>, receive: RecvStream) -> Tunnel {
        Tunnel { send, receive, pending: Bytes::new(), ended: false }
    }
}

impl AsyncRead for Tunnel {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let me = self.get_mut();
        while me.pending.is_empty() {
            match ready!(me.receive.poll_data(cx)) {
                Some(Ok(data)) => me.pending = data,
                Some(Err(e)) => return Poll::Ready(Err(io::Error::other(e))),
                None => return Poll::Ready(Ok(())),
            }
        }
        let n = buf.remaining().min(me.pending.len());
        buf.put_slice(&me.pending.split_to(n));
        let _ = me.receive.flow_control().release_capacity(n);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Tunnel {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let me = self.get_mut();
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        me.send.reserve_capacity(buf.len().min(CHUNK));
        while me.send.capacity() == 0 {
            match ready!(me.send.poll_capacity(cx)) {
                Some(Ok(_)) => {}
                Some(Err(e)) => return Poll::Ready(Err(io::Error::other(e))),
                None => return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
            }
        }
        let n = buf.len().min(CHUNK).min(me.send.capacity());
        me.send.send_data(Bytes::copy_from_slice(&buf[..n]), false).map_err(io::Error::other)?;
        Poll::Ready(Ok(n))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        let me = self.get_mut();
        if !me.ended {
            me.ended = true;
            me.send.send_data(Bytes::new(), true).map_err(io::Error::other)?;
        }
        Poll::Ready(Ok(()))
    }
}

/// When something last arrived.
pub struct Heard {
    since: Instant,
    last: AtomicU64,
}

impl Default for Heard {
    fn default() -> Heard {
        Heard { since: Instant::now(), last: AtomicU64::new(0) }
    }
}

impl Heard {
    pub fn now(&self) {
        self.last.store(self.since.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    pub fn quiet(&self) -> Duration {
        self.since.elapsed().saturating_sub(Duration::from_millis(self.last.load(Ordering::Relaxed)))
    }
}

/// A connection that notes when bytes arrive, so that a link busy with data is never taken for dead.
pub struct Watched<S> {
    stream: S,
    heard: Arc<Heard>,
}

impl<S> Watched<S> {
    pub fn new(stream: S) -> (Watched<S>, Arc<Heard>) {
        let heard = Arc::new(Heard::default());
        (Watched { stream, heard: heard.clone() }, heard)
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let me = self.get_mut();
        let before = buf.filled().len();
        ready!(Pin::new(&mut me.stream).poll_read(cx, buf))?;
        if buf.filled().len() > before {
            me.heard.now();
        }
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().stream).poll_write(cx, buf)
    }

    fn poll_write_vectored(self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[io::IoSlice<'_>]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_shutdown(cx)
    }
}

/// Returns once the other side has said nothing for too long, not even to a ping.
pub async fn until_silent(mut ping: PingPong, heard: Arc<Heard>) {
    let mut asked = false;
    loop {
        if asked {
            tokio::select! {
                pong = poll_fn(|cx| ping.poll_pong(cx)) => match pong {
                    Ok(_) => asked = false,
                    Err(_) => return,
                },
                () = sleep(TICK) => {}
            }
        } else {
            sleep(TICK).await;
            if heard.quiet() >= PING_AFTER {
                if ping.send_ping(Ping::opaque()).is_err() {
                    return;
                }
                asked = true;
            }
        }
        if heard.quiet() >= DEAD_AFTER {
            return;
        }
    }
}
