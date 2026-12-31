use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};

const LONGEST_METHOD: usize = 8;

pub struct Plain(pub TcpListener);

#[derive(Clone, Copy)]
pub struct Peer(pub SocketAddr);

impl Connected<IncomingStream<'_, Plain>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Plain>) -> Self {
        Peer(*stream.remote_addr())
    }
}

impl Listener for Plain {
    type Io = Tolerant;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Tolerant, SocketAddr) {
        let (stream, peer) = Listener::accept(&mut self.0).await;
        let _ = stream.set_nodelay(true);
        (Tolerant { stream, line: Line::Method(0), ready: Vec::new(), sent: 0 }, peer)
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.0.local_addr()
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
    stream: TcpStream,
    line: Line,
    ready: Vec<u8>,
    sent: usize,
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
        if me.sent == me.ready.len() {
            if me.line == Line::Rest {
                return Pin::new(&mut me.stream).poll_read(cx, buf);
            }
            let mut raw = [0u8; 8192];
            let mut part = ReadBuf::new(&mut raw);
            std::task::ready!(Pin::new(&mut me.stream).poll_read(cx, &mut part))?;
            me.ready.clear();
            me.sent = 0;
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
        Pin::new(&mut me.stream).poll_write(cx, buf)
    }

    fn poll_write_vectored(self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[io::IoSlice<'_>]) -> Poll<io::Result<usize>> {
        let me = self.get_mut();
        me.line = Line::Method(0);
        Pin::new(&mut me.stream).poll_write_vectored(cx, bufs)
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
    fn uploads_are_left_alone() {
        assert_eq!(run(&[b"\xff\xd8\xff<>"]), b"\xff\xd8\xff<>");
        assert_eq!(run(&[b"{\"a\": \"<>\"}"]), b"{\"a\": \"<>\"}");
    }
}
