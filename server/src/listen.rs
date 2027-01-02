use crate::app::Shared;
use crate::tls::Certificate;
use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use symplex_relay::tunnel::Tunnel;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{Receiver, Sender, channel};
use tokio::time::{Sleep, sleep};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

const LONGEST_METHOD: usize = 8;

/// How long a new connection may take to say what it wants when both HTTP and HTTPS are possible.
const GREETING: Duration = Duration::from_secs(30);
/// How long a new connection may take to finish its first request head, so that stalled ones do not pile up.
const HEAD_LIMIT: Duration = Duration::from_secs(30);
const TLS_HANDSHAKE: u8 = 0x16;

/// One port that answers HTTP and, when the owner has set a certificate, HTTPS.
pub struct Doors {
    port: TcpListener,
    certificate: Arc<Certificate>,
    greeted: (Sender<(Tolerant, Peer)>, Receiver<(Tolerant, Peer)>),
}

impl Doors {
    pub fn new(port: TcpListener, app: Shared) -> Doors {
        Doors { port, certificate: Arc::new(Certificate::new(app)), greeted: channel(64) }
    }

    /// Where connections that did not come in through the port are handed over.
    pub fn entrance(&self) -> Sender<(Tolerant, Peer)> {
        self.greeted.0.clone()
    }
}

async fn greet(stream: TcpStream, tls: TlsAcceptor) -> Option<Tolerant> {
    let mut first = [0u8];
    if stream.peek(&mut first).await.ok()? == 0 {
        return None;
    }
    if first[0] != TLS_HANDSHAKE {
        return Some(Tolerant::new(Wire::Plain(stream)));
    }
    let secure = tls.accept(stream).await.ok()?;
    Some(Tolerant::new(Wire::Secure(Box::new(secure))))
}

enum Wire {
    Plain(TcpStream),
    Secure(Box<TlsStream<TcpStream>>),
    Relayed(Box<TlsStream<Tunnel>>),
}

macro_rules! on_wire {
    ($wire:expr, $stream:ident => $what:expr) => {
        match $wire {
            Wire::Plain($stream) => $what,
            Wire::Secure($stream) => $what,
            Wire::Relayed($stream) => $what,
        }
    };
}

/// Who is at the other end of a request. An `outside` one came through the relay: they are a stranger
/// whose address is only the relay's word, good for logs and for slowing guesses, never for trust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer {
    pub address: SocketAddr,
    pub outside: bool,
}

impl Peer {
    pub fn direct(address: SocketAddr) -> Peer {
        Peer { address, outside: false }
    }

    pub fn relayed(address: SocketAddr) -> Peer {
        Peer { address, outside: true }
    }

    pub fn ip(self) -> IpAddr {
        self.address.ip().to_canonical()
    }

    /// Whether they are on the home network, as far as this server can tell for itself.
    pub fn at_home(self) -> bool {
        !self.outside && crate::auth::is_private(self.ip())
    }
}

impl Connected<IncomingStream<'_, Doors>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Doors>) -> Self {
        *stream.remote_addr()
    }
}

impl Listener for Doors {
    type Io = Tolerant;
    type Addr = Peer;

    async fn accept(&mut self) -> (Tolerant, Peer) {
        loop {
            let (stream, peer) = tokio::select! {
                new = Listener::accept(&mut self.port) => new,
                Some(ready) = self.greeted.1.recv() => return ready,
            };
            let _ = stream.set_nodelay(true);
            let peer = Peer::direct(peer);
            let Some(tls) = self.certificate.current() else {
                return (Tolerant::new(Wire::Plain(stream)), peer);
            };
            let ready = self.greeted.0.clone();
            tokio::spawn(async move {
                if let Ok(Some(stream)) = tokio::time::timeout(GREETING, greet(stream, tls)).await {
                    let _ = ready.send((stream, peer)).await;
                }
            });
        }
    }

    fn local_addr(&self) -> io::Result<Peer> {
        self.port.local_addr().map(Peer::direct)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Line {
    Method(usize),
    Target,
    Rest,
}

/// Plex accepts addresses such as `/all?year>=2020` as they are, and writes them itself. The HTTP
/// library refuses them, so those characters are encoded before it reads the request.
pub struct Tolerant {
    stream: Wire,
    line: Line,
    ready: Vec<u8>,
    sent: usize,
    awaited: Option<Pin<Box<Sleep>>>,
    blank: Blank,
}

/// How much of the empty line that ends a request head has arrived.
#[derive(Clone, Copy, PartialEq)]
enum Blank {
    No,
    AtLineStart,
    Found,
}

fn blank_after(mut blank: Blank, input: &[u8]) -> Blank {
    for &b in input {
        blank = match (blank, b) {
            (Blank::Found, _) | (Blank::AtLineStart, b'\n') => Blank::Found,
            (_, b'\n') => Blank::AtLineStart,
            (Blank::AtLineStart, b'\r') => Blank::AtLineStart,
            _ => Blank::No,
        };
    }
    blank
}

impl Tolerant {
    /// A viewer's TLS connection that arrived through the relay.
    pub fn relayed(stream: TlsStream<Tunnel>) -> Tolerant {
        Tolerant::new(Wire::Relayed(Box::new(stream)))
    }

    fn new(stream: Wire) -> Tolerant {
        Tolerant { stream, line: Line::Method(0), ready: Vec::new(), sent: 0, awaited: Some(Box::pin(sleep(HEAD_LIMIT))), blank: Blank::No }
    }

    fn heard(&mut self, input: &[u8]) {
        if self.awaited.is_some() {
            self.blank = blank_after(self.blank, input);
            if self.blank == Blank::Found {
                self.awaited = None;
            }
        }
    }
}

fn must_encode(b: u8) -> bool {
    matches!(b, b'<' | b'>' | b'"' | b'\\' | b'^' | b'`' | b'{' | b'|' | b'}') || b >= 0x80
}

fn encode(line: &mut Line, input: &[u8], out: &mut Vec<u8>) {
    for (at, &b) in input.iter().enumerate() {
        match *line {
            Line::Method(n) if b.is_ascii_uppercase() && n < LONGEST_METHOD => *line = Line::Method(n + 1),
            Line::Method(n) => *line = if b == b' ' && n > 0 { Line::Target } else { Line::Rest },
            Line::Target if b == b' ' || b == b'\r' || b == b'\n' => *line = Line::Rest,
            Line::Target if must_encode(b) => {
                out.extend_from_slice(format!("%{b:02X}").as_bytes());
                continue;
            }
            Line::Target => {}
            Line::Rest => {
                out.extend_from_slice(&input[at..]);
                return;
            }
        }
        out.push(b);
    }
}

impl AsyncRead for Tolerant {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let me = self.get_mut();
        if me.awaited.as_mut().is_some_and(|s| s.as_mut().poll(cx).is_ready()) {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        if me.sent == me.ready.len() {
            if me.line == Line::Rest {
                let before = buf.filled().len();
                std::task::ready!(on_wire!(&mut me.stream, s => Pin::new(s).poll_read(cx, buf)))?;
                me.heard(&buf.filled()[before..]);
                return Poll::Ready(Ok(()));
            }
            let mut raw = [0u8; 8192];
            let mut part = ReadBuf::new(&mut raw);
            std::task::ready!(on_wire!(&mut me.stream, s => Pin::new(s).poll_read(cx, &mut part)))?;
            me.ready.clear();
            me.sent = 0;
            me.heard(part.filled());
            encode(&mut me.line, part.filled(), &mut me.ready);
        }
        let n = buf.remaining().min(me.ready.len() - me.sent);
        buf.put_slice(&me.ready[me.sent..me.sent + n]);
        me.sent += n;
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Tolerant {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let me = self.get_mut();
        me.line = Line::Method(0);
        me.awaited = None;
        on_wire!(&mut me.stream, s => Pin::new(s).poll_write(cx, buf))
    }

    fn poll_write_vectored(self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[io::IoSlice<'_>]) -> Poll<io::Result<usize>> {
        let me = self.get_mut();
        me.line = Line::Method(0);
        me.awaited = None;
        on_wire!(&mut me.stream, s => Pin::new(s).poll_write_vectored(cx, bufs))
    }

    fn is_write_vectored(&self) -> bool {
        on_wire!(&self.stream, s => s.is_write_vectored())
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        on_wire!(&mut self.get_mut().stream, s => Pin::new(s).poll_flush(cx))
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        on_wire!(&mut self.get_mut().stream, s => Pin::new(s).poll_shutdown(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(parts: &[&[u8]]) -> Vec<u8> {
        let (mut line, mut out) = (Line::Method(0), Vec::new());
        parts.iter().for_each(|p| encode(&mut line, p, &mut out));
        out
    }

    #[test]
    fn only_the_address_is_encoded() {
        let got = run(&[b"GET /all?year>=2020&a=\xc3\xa9 HTTP/1.1\r\nX-Note: a>b\r\n\r\n"]);
        assert_eq!(got, b"GET /all?year%3E=2020&a=%C3%A9 HTTP/1.1\r\nX-Note: a>b\r\n\r\n");
    }

    #[test]
    fn a_split_line_is_encoded_too() {
        assert_eq!(run(&[b"GE", b"T /a<", b"b HTTP/1.1\r\n>"]), b"GET /a%3Cb HTTP/1.1\r\n>");
    }

    #[test]
    fn the_end_of_a_request_head_is_seen_across_reads() {
        let after = |parts: &[&[u8]]| parts.iter().fold(Blank::No, |blank, p| blank_after(blank, p)) == Blank::Found;
        assert!(after(&[b"GET / HTTP/1.1\r\nHost: a\r\n", b"\r", b"\n"]));
        assert!(after(&[b"GET / HTTP/1.1\n\n"]));
        assert!(!after(&[b"GET / HTTP/1.1\r\nHost: a\r\nX-Sl"]));
    }

    #[test]
    fn uploads_are_left_alone() {
        assert_eq!(run(&[b"\xff\xd8\xff<>"]), b"\xff\xd8\xff<>");
        assert_eq!(run(&[b"{\"a\": \"<>\"}"]), b"{\"a\": \"<>\"}");
    }
}
