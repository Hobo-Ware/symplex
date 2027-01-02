//! Reads the name a viewer asks for and passes their bytes to the home server that holds it. Nothing here
//! can read what a viewer sends: the relay has no key for any server's name.

use crate::protocol::{self, Answer, Challenge, Hello};
use crate::tunnel::{self, Heard, Tunnel, Watched};
use bytes::Bytes;
use h2::client::SendRequest;
use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ED25519, UnparsedPublicKey};
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore};
use tokio::time::{Instant, sleep, timeout};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::server::Acceptor;

const TLS_HANDSHAKE: u8 = 0x16;
/// A browser's greeting with post-quantum keys is about 2 KB. This leaves plenty of room.
const LARGEST_GREETING: usize = 16 * 1024;
/// The TLS alert a viewer gets for a name that is not here: fatal, unrecognized_name.
const UNKNOWN_NAME: [u8; 7] = [0x15, 3, 3, 0, 2, 2, 112];
/// How long the home server has to take a new viewer or to finish its own sign-up.
const ANSWER_WITHIN: Duration = Duration::from_secs(10);
/// How long a viewer keeps their place after the home server has closed its end.
const LINGER: Duration = Duration::from_secs(10);
const COPY_BUFFER: usize = 16 * 1024;
/// Refused sign-ups one address may make before it has to wait out the window.
const REFUSALS: u32 = 10;
const REFUSAL_WINDOW: Duration = Duration::from_secs(300);
const MOST_REMEMBERED: usize = 4096;

/// Who may put a server behind this relay.
#[derive(Default)]
pub struct Access {
    pub open: bool,
    pub invite: Option<String>,
    /// Public keys in hex.
    pub keys: Vec<String>,
}

impl Access {
    fn admits(&self, key: &str, invite: &str) -> bool {
        let invited = self.invite.as_deref().is_some_and(|word| {
            let (a, b) = (digest(&SHA256, word.as_bytes()), digest(&SHA256, invite.as_bytes()));
            a.as_ref().iter().zip(b.as_ref()).fold(0, |differ, (x, y)| differ | (x ^ y)) == 0
        });
        self.open || invited || self.keys.iter().any(|listed| listed.eq_ignore_ascii_case(key))
    }
}

#[derive(Clone)]
pub struct Limits {
    pub connections: usize,
    pub per_address: u32,
    pub per_server: u32,
    pub servers: usize,
    pub greeting: Duration,
    pub idle: Duration,
    /// Bytes a second for each server, both ways together.
    pub speed: Option<u64>,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            connections: 4096,
            per_address: 64,
            per_server: tunnel::MOST_STREAMS,
            servers: 1000,
            greeting: Duration::from_secs(10),
            idle: Duration::from_secs(600),
            speed: None,
        }
    }
}

pub type TlsSource = Box<dyn Fn() -> Option<Arc<ServerConfig>> + Send + Sync>;

pub struct Relay {
    domain: String,
    tls: TlsSource,
    access: Access,
    limits: Limits,
    connections: Arc<Semaphore>,
    /// Fewer than the connections, so that home servers can still come in.
    viewers: Semaphore,
    addresses: Mutex<HashMap<IpAddr, u32>>,
    refused: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    servers: Mutex<HashMap<String, Arc<Home>>>,
    joined: AtomicU64,
}

/// A home server that is connected now.
struct Home {
    number: u64,
    requests: SendRequest<Bytes>,
    streams: Arc<Semaphore>,
    speed: Option<Bucket>,
    replaced: Notify,
}

struct Bucket {
    per_second: f64,
    state: Mutex<(f64, Instant)>,
}

impl Bucket {
    fn new(per_second: u64) -> Bucket {
        Bucket { per_second: per_second.max(1) as f64, state: Mutex::new((0.0, Instant::now())) }
    }

    fn owed(&self, bytes: usize) -> Duration {
        let mut state = lock(&self.state);
        let now = Instant::now();
        let earned = now.duration_since(state.1).as_secs_f64() * self.per_second;
        *state = ((state.0 + earned).min(self.per_second / 8.0) - bytes as f64, now);
        Duration::from_secs_f64((-state.0).max(0.0) / self.per_second)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One IPv6 household holds a whole /64, so it counts as one address.
fn household(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v) => IpAddr::V6(Ipv6Addr::from_bits(v.to_bits() & (u128::MAX << 64))),
        v4 => v4,
    }
}

/// A place among the connections one address may hold, given back when it is dropped.
struct Seat {
    relay: Arc<Relay>,
    address: IpAddr,
}

impl Drop for Seat {
    fn drop(&mut self) {
        let mut addresses = lock(&self.relay.addresses);
        if let Some(count) = addresses.get_mut(&self.address) {
            *count -= 1;
            if *count == 0 {
                addresses.remove(&self.address);
            }
        }
    }
}

impl Relay {
    pub fn new(domain: &str, tls: TlsSource, access: Access, limits: Limits) -> Arc<Relay> {
        let mut limits = limits;
        limits.per_server = limits.per_server.clamp(1, tunnel::MOST_STREAMS);
        Arc::new(Relay {
            domain: domain.trim_end_matches('.').to_ascii_lowercase(),
            tls,
            access,
            connections: Arc::new(Semaphore::new(limits.connections)),
            viewers: Semaphore::new(limits.connections - (limits.connections / 4).min(limits.servers)),
            limits,
            addresses: Mutex::default(),
            refused: Mutex::default(),
            servers: Mutex::default(),
            joined: AtomicU64::new(0),
        })
    }

    fn seat(self: &Arc<Relay>, ip: IpAddr) -> Option<Seat> {
        let address = household(ip);
        let mut addresses = lock(&self.addresses);
        let count = addresses.entry(address).or_insert(0);
        if *count >= self.limits.per_address {
            return None;
        }
        *count += 1;
        Some(Seat { relay: self.clone(), address })
    }

    /// Counts a sign-up before it is checked, so that many at once cannot all get through.
    fn take_try(&self, ip: IpAddr) -> bool {
        let address = household(ip);
        let mut refused = lock(&self.refused);
        refused.retain(|_, (_, since)| since.elapsed() < REFUSAL_WINDOW);
        if refused.len() >= MOST_REMEMBERED
            && !refused.contains_key(&address)
            && let Some(least) = refused.iter().min_by_key(|(_, count)| **count).map(|(address, _)| *address)
        {
            refused.remove(&least);
        }
        let (count, _) = refused.entry(address).or_insert((0, Instant::now()));
        *count += 1;
        *count <= REFUSALS
    }

    /// Takes the count back for a sign-up that was not refused.
    fn give_back(&self, ip: IpAddr) {
        if let Some((count, _)) = lock(&self.refused).get_mut(&household(ip)) {
            *count = count.saturating_sub(1);
        }
    }

    /// The servers connected now, by name.
    pub fn names(&self) -> Vec<String> {
        lock(&self.servers).keys().cloned().collect()
    }
}

pub async fn serve(listener: TcpListener, relay: Arc<Relay>) {
    loop {
        let (stream, from) = match listener.accept().await {
            Ok(new) => new,
            Err(e) => {
                tracing::warn!("cannot take a connection: {e}");
                sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        let Ok(permit) = relay.connections.clone().try_acquire_owned() else { continue };
        let Some(seat) = relay.seat(from.ip()) else { continue };
        let relay = relay.clone();
        tokio::spawn(async move {
            handle(relay, stream, SocketAddr::new(from.ip().to_canonical(), from.port())).await;
            drop((permit, seat));
        });
    }
}

struct Greeting {
    bytes: Vec<u8>,
    name: Option<String>,
    is_home_server: bool,
}

/// Reads until the whole TLS greeting has arrived, however it was cut up, and keeps every byte of it.
async fn greeting(stream: &mut TcpStream) -> Option<Greeting> {
    let mut acceptor = Acceptor::default();
    let mut bytes = Vec::new();
    let mut part = [0u8; 2048];
    loop {
        let n = stream.read(&mut part).await.ok().filter(|n| *n > 0)?;
        if bytes.is_empty() && part[0] != TLS_HANDSHAKE {
            return None;
        }
        bytes.extend_from_slice(&part[..n]);
        if bytes.len() > LARGEST_GREETING {
            return None;
        }
        let mut rest = &part[..n];
        while !rest.is_empty() {
            acceptor.read_tls(&mut rest).ok().filter(|taken| *taken > 0)?;
        }
        if let Some(accepted) = acceptor.accept().ok()? {
            let hello = accepted.client_hello();
            let name = hello.server_name().map(str::to_ascii_lowercase);
            let is_home_server = hello.alpn().is_some_and(|mut offered| offered.any(|p| p == protocol::ALPN));
            return Some(Greeting { bytes, name, is_home_server });
        }
    }
}

async fn handle(relay: Arc<Relay>, mut stream: TcpStream, from: SocketAddr) {
    let _ = stream.set_nodelay(true);
    let Ok(Some(hello)) = timeout(relay.limits.greeting, greeting(&mut stream)).await else { return };
    let name = hello.name.as_deref();
    if name == Some(relay.domain.as_str()) && hello.is_home_server {
        let replay = Replayed { first: Bytes::from(hello.bytes), stream };
        if let Err(e) = home_server(&relay, replay, from).await {
            tracing::debug!("the connection from {} ended: {e}", from.ip());
        }
        return;
    }
    let label = name.and_then(|n| n.strip_suffix(relay.domain.as_str())?.strip_suffix('.'));
    let home = label.and_then(|label| lock(&relay.servers).get(label).cloned());
    match home {
        Some(home) => {
            let Ok(_place) = relay.viewers.try_acquire() else { return };
            if let Err(e) = viewer(&relay, &home, stream, &hello.bytes, from).await {
                tracing::debug!("the viewer at {} was dropped: {e}", from.ip());
            }
        }
        None => {
            let _ = timeout(ANSWER_WITHIN, stream.write_all(&UNKNOWN_NAME)).await;
        }
    }
}

async fn viewer(relay: &Relay, home: &Home, mut stream: TcpStream, greeting: &[u8], from: SocketAddr) -> io::Result<()> {
    let _stream_slot = home.streams.clone().try_acquire_owned().map_err(|_| io::Error::other("the server has all the viewers it may have"))?;
    let opened = async {
        let mut requests = home.requests.clone().ready().await?;
        let request = http::Request::post("https://relay/viewer").header(tunnel::VIEWER_HEADER, from.to_string()).body(()).expect("a fixed request");
        let (response, send) = requests.send_request(request, false)?;
        Ok::<_, h2::Error>(Tunnel::new(send, response.await?.into_body()))
    };
    let mut through = timeout(ANSWER_WITHIN, opened).await.map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?.map_err(io::Error::other)?;
    through.write_all(greeting).await?;

    let heard = Heard::default();
    let (from_viewer, to_viewer) = stream.split();
    let (from_home, to_home) = tokio::io::split(through);
    let up = carry(from_viewer, to_home, home.speed.as_ref(), &heard);
    let down = carry(from_home, to_viewer, home.speed.as_ref(), &heard);
    let both = async {
        tokio::pin!(up, down);
        tokio::select! {
            up = &mut up => down.await.and(up),
            down = &mut down => timeout(LINGER, up).await.unwrap_or(Ok(())).and(down),
        }
    };
    let idle = async {
        while heard.quiet() < relay.limits.idle {
            sleep((relay.limits.idle - heard.quiet()).max(Duration::from_millis(100))).await;
        }
    };
    tokio::select! {
        done = both => done,
        () = idle => Ok(()),
    }
}

/// Copies one way, holding no more than one small buffer, so a slow reader slows the sender instead of filling memory.
async fn carry<R, W>(mut from: R, mut to: W, speed: Option<&Bucket>, heard: &Heard) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buffer = vec![0; COPY_BUFFER];
    let copied = async {
        loop {
            let n = from.read(&mut buffer).await?;
            if n == 0 {
                return Ok(());
            }
            if let Some(speed) = speed {
                sleep(speed.owed(n)).await;
            }
            to.write_all(&buffer[..n]).await?;
            heard.now();
        }
    };
    let copied: io::Result<()> = copied.await;
    copied.and(to.shutdown().await)
}

async fn home_server(relay: &Arc<Relay>, stream: Replayed, from: SocketAddr) -> io::Result<()> {
    if !relay.take_try(from.ip()) {
        return Err(io::Error::other("too many refused sign-ups from this address"));
    }
    let config = (relay.tls)().ok_or_else(|| io::Error::other("the relay has no usable certificate"))?;
    let mut refused = false;
    let signed_up = async {
        let mut tls = TlsAcceptor::from(config).accept(stream).await?;
        let mut nonce = [0u8; 32];
        SystemRandom::new().fill(&mut nonce).map_err(|_| io::Error::other("no random numbers"))?;
        protocol::send(&mut tls, &Challenge { nonce: protocol::hex(&nonce) }).await?;
        let hello: Hello = protocol::receive(&mut tls).await?;
        let binding = protocol::binding(tls.get_ref().1)?;
        match check(relay, &hello, &binding, &nonce) {
            Ok(name) => {
                protocol::send(&mut tls, &Answer { refused: None }).await?;
                Ok::<_, io::Error>((tls, name))
            }
            Err(why) => {
                refused = true;
                tracing::info!("refused a server at {}: {why}", from.ip());
                protocol::send(&mut tls, &Answer { refused: Some(why.to_owned()) }).await?;
                let _ = tls.shutdown().await;
                Err(io::Error::other(why))
            }
        }
    };
    let outcome = timeout(ANSWER_WITHIN, signed_up).await;
    if !refused {
        relay.give_back(from.ip());
    }
    let (tls, name) = outcome.map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;

    let (watched, heard) = Watched::new(tls);
    let handshake = tunnel::opening().handshake::<_, Bytes>(watched);
    let (requests, mut connection) = timeout(ANSWER_WITHIN, handshake).await.map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?.map_err(io::Error::other)?;
    let ping = connection.ping_pong().ok_or_else(|| io::Error::other("no ping"))?;

    let home = Arc::new(Home {
        number: relay.joined.fetch_add(1, Ordering::Relaxed),
        requests,
        streams: Arc::new(Semaphore::new(relay.limits.per_server as usize)),
        speed: relay.limits.speed.map(Bucket::new),
        replaced: Notify::new(),
    });
    {
        let mut servers = lock(&relay.servers);
        if servers.len() >= relay.limits.servers && !servers.contains_key(&name) {
            return Err(io::Error::other("the relay has all the servers it may have"));
        }
        if let Some(old) = servers.insert(name.clone(), home.clone()) {
            old.replaced.notify_one();
        }
    }
    tracing::info!("{name}.{} is connected from {}", relay.domain, from.ip());
    let why = tokio::select! {
        ended = connection => ended.err().map_or_else(|| "it closed the connection".to_owned(), |e| e.to_string()),
        () = tunnel::until_silent(ping, heard) => "it stopped answering".to_owned(),
        () = home.replaced.notified() => "it connected again".to_owned(),
    };
    {
        let mut servers = lock(&relay.servers);
        if servers.get(&name).is_some_and(|now| now.number == home.number) {
            servers.remove(&name);
        }
    }
    tracing::info!("{name}.{} is gone: {why}", relay.domain);
    Ok(())
}

/// The name of a server that has shown it holds the key behind it and that may use this relay.
fn check(relay: &Relay, hello: &Hello, binding: &[u8; 32], nonce: &[u8]) -> Result<String, &'static str> {
    let key = protocol::unhex(&hello.key).filter(|k| k.len() == 32).ok_or("the key is not an Ed25519 key")?;
    let name = protocol::name_of(&key);
    if hello.name != name {
        return Err("the name does not belong to this key");
    }
    let signature = protocol::unhex(&hello.signature).ok_or("the signature is not readable")?;
    let message = protocol::signed_message(binding, nonce, &relay.domain, &name);
    UnparsedPublicKey::new(&ED25519, &key).verify(&message, &signature).map_err(|_| "the signature is wrong")?;
    if !relay.access.admits(&hello.key, &hello.invite) {
        return Err("this relay does not know your invite word");
    }
    let servers = lock(&relay.servers);
    if servers.len() >= relay.limits.servers && !servers.contains_key(&name) {
        return Err("this relay has all the servers it may have");
    }
    Ok(name)
}

/// A socket whose first bytes have been read already and are read once more.
struct Replayed {
    first: Bytes,
    stream: TcpStream,
}

impl AsyncRead for Replayed {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let me = self.get_mut();
        if me.first.is_empty() {
            return Pin::new(&mut me.stream).poll_read(cx, buf);
        }
        let n = buf.remaining().min(me.first.len());
        buf.put_slice(&me.first.split_to(n));
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Replayed {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().stream).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_shutdown(cx)
    }
}
