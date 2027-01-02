//! What the relay lets through and what it turns away, with a real relay and real TLS on this machine.

use bytes::Bytes;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use symplex_relay::protocol::{self, Answer, Challenge, Hello};
use symplex_relay::serve::{Access, Limits, Relay, serve};
use symplex_relay::tunnel::{self, Tunnel, VIEWER_HEADER};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};
use tokio_rustls::rustls::crypto::ring as provider;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName};
use tokio_rustls::rustls::{ClientConfig, RootCertStore, ServerConfig};
use tokio_rustls::{TlsAcceptor, TlsConnector, client};

const DOMAIN: &str = "relay.test";
const INVITE: &str = "a word between friends";

struct Certificate {
    chain: CertificateDer<'static>,
    key: Vec<u8>,
}

fn certificate(name: &str) -> Certificate {
    let made = rcgen::generate_simple_self_signed(vec![name.to_owned()]).unwrap();
    Certificate { chain: made.cert.der().clone(), key: made.signing_key.serialize_der() }
}

#[expect(deprecated, reason = "the newer provider needs a C toolchain with CMake in every build")]
fn server_config(certificate: &Certificate) -> Arc<ServerConfig> {
    let builder = ServerConfig::builder_with_provider(Arc::new(provider::default_provider())).with_safe_default_protocol_versions().unwrap();
    let key = PrivatePkcs8KeyDer::from(certificate.key.clone());
    Arc::new(builder.with_no_client_auth().with_single_cert(vec![certificate.chain.clone()], key.into()).unwrap())
}

#[expect(deprecated, reason = "the newer provider needs a C toolchain with CMake in every build")]
fn client_config(trusted: &CertificateDer<'static>, alpn: &[&[u8]]) -> TlsConnector {
    let mut roots = RootCertStore::empty();
    roots.add(trusted.clone()).unwrap();
    let builder = ClientConfig::builder_with_provider(Arc::new(provider::default_provider())).with_safe_default_protocol_versions().unwrap();
    let mut config = builder.with_root_certificates(roots).with_no_client_auth();
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    TlsConnector::from(Arc::new(config))
}

struct World {
    address: SocketAddr,
    relay: Arc<Relay>,
    trusted: CertificateDer<'static>,
}

async fn relay_with(limits: Limits, access: Access) -> World {
    let own = certificate(DOMAIN);
    let config = server_config(&own);
    let relay = Relay::new(DOMAIN, Box::new(move || Some(config.clone())), access, limits);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(serve(listener, relay.clone()));
    World { address, relay, trusted: own.chain }
}

async fn relay() -> World {
    relay_with(Limits::default(), Access { invite: Some(INVITE.to_owned()), ..Default::default() }).await
}

fn new_key() -> Ed25519KeyPair {
    let made = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(made.as_ref()).unwrap()
}

async fn call(world: &World) -> client::TlsStream<TcpStream> {
    let stream = TcpStream::connect(world.address).await.unwrap();
    client_config(&world.trusted, &[protocol::ALPN]).connect(ServerName::try_from(DOMAIN).unwrap(), stream).await.unwrap()
}

/// A home server that answers every viewer with its own certificate, says who it saw and echoes the rest.
async fn home(world: &World, key: &Ed25519KeyPair) -> (String, CertificateDer<'static>, tokio::task::JoinHandle<()>) {
    let name = protocol::name_of(key.public_key().as_ref());
    let own = certificate(&format!("{name}.{DOMAIN}"));
    let acceptor = TlsAcceptor::from(server_config(&own));
    let mut tls = call(world).await;
    protocol::sign_up(&mut tls, key, INVITE, DOMAIN).await.unwrap().unwrap();
    let task = tokio::spawn(async move {
        let mut connection = tunnel::accepting().handshake::<_, Bytes>(tls).await.unwrap();
        while let Some(Ok((request, mut respond))) = connection.accept().await {
            let viewer = request.headers()[VIEWER_HEADER].to_str().unwrap().to_owned();
            let send = respond.send_response(http::Response::new(()), false).unwrap();
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(mut secure) = acceptor.accept(Tunnel::new(send, request.into_body())).await else { return };
                secure.write_all(format!("{viewer}\n").as_bytes()).await.unwrap();
                let (mut read, mut write) = tokio::io::split(secure);
                let _ = tokio::io::copy(&mut read, &mut write).await;
                let _ = write.shutdown().await;
            });
        }
    });
    while !world.relay.names().contains(&name) {
        sleep(Duration::from_millis(10)).await;
    }
    (name, own.chain, task)
}

async fn view(world: &World, name: &str, trusted: &CertificateDer<'static>) -> std::io::Result<client::TlsStream<TcpStream>> {
    let stream = TcpStream::connect(world.address).await?;
    client_config(trusted, &[]).connect(ServerName::try_from(format!("{name}.{DOMAIN}")).unwrap(), stream).await
}

/// Sends a block through a viewer's connection and checks that every byte comes back.
async fn echoes(mut secure: client::TlsStream<TcpStream>, size: usize) {
    let mut seen_as = Vec::new();
    loop {
        let byte = secure.read_u8().await.unwrap();
        if byte == b'\n' {
            break;
        }
        seen_as.push(byte);
    }
    assert!(String::from_utf8(seen_as).unwrap().starts_with("127.0.0.1:"));
    let sent: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
    let (mut read, mut write) = tokio::io::split(secure);
    let mut back = vec![0; size];
    let sending = async {
        write.write_all(&sent).await?;
        write.flush().await
    };
    let (wrote, got) = tokio::join!(sending, read.read_exact(&mut back));
    wrote.unwrap();
    got.unwrap();
    assert!(back == sent, "the bytes came back changed");
}

#[tokio::test]
async fn a_viewer_reaches_the_home_server_and_every_byte_arrives() {
    let world = relay().await;
    let (name, trusted, _task) = home(&world, &new_key()).await;
    echoes(view(&world, &name, &trusted).await.unwrap(), 8 * 1024 * 1024).await;
}

#[tokio::test]
async fn many_viewers_share_the_connection_and_a_stalled_one_holds_nobody_up() {
    let world = relay().await;
    let (name, trusted, _task) = home(&world, &new_key()).await;
    let mut stalled = Vec::new();
    for _ in 0..40 {
        let mut secure = view(&world, &name, &trusted).await.unwrap();
        let _ = timeout(Duration::from_millis(100), secure.write_all(&vec![7; 4 * 1024 * 1024])).await;
        stalled.push(secure);
    }
    timeout(Duration::from_secs(20), echoes(view(&world, &name, &trusted).await.unwrap(), 4 * 1024 * 1024)).await.unwrap();
}

/// What the relay answers to a hello made by hand.
async fn answer_to(world: &World, make: impl FnOnce([u8; 32], Vec<u8>) -> Hello) -> Option<String> {
    let mut tls = call(world).await;
    let challenge: Challenge = protocol::receive(&mut tls).await.unwrap();
    let hello = make(protocol::binding(tls.get_ref().1).unwrap(), protocol::unhex(&challenge.nonce).unwrap());
    protocol::send(&mut tls, &hello).await.unwrap();
    protocol::receive::<_, Answer>(&mut tls).await.unwrap().refused
}

fn signed(key: &Ed25519KeyPair, name: &str, invite: &str, binding: [u8; 32], nonce: &[u8]) -> Hello {
    let signature = key.sign(&protocol::signed_message(&binding, nonce, DOMAIN, name));
    Hello { key: protocol::hex(key.public_key().as_ref()), name: name.to_owned(), invite: invite.to_owned(), signature: protocol::hex(signature.as_ref()) }
}

#[tokio::test]
async fn nobody_can_take_another_servers_name() {
    let world = relay().await;
    let (owner, thief) = (new_key(), new_key());
    let (name, trusted, _task) = home(&world, &owner).await;

    let refused = answer_to(&world, |binding, nonce| signed(&thief, &name, INVITE, binding, &nonce)).await;
    assert_eq!(refused.as_deref(), Some("the name does not belong to this key"));

    let refused = answer_to(&world, |binding, nonce| {
        let mut hello = signed(&thief, &name, INVITE, binding, &nonce);
        hello.key = protocol::hex(owner.public_key().as_ref());
        hello
    })
    .await;
    assert_eq!(refused.as_deref(), Some("the signature is wrong"));

    echoes(view(&world, &name, &trusted).await.unwrap(), 1024).await;
}

#[tokio::test]
async fn a_signature_cannot_be_used_twice() {
    let world = relay().await;
    let key = new_key();
    let name = protocol::name_of(key.public_key().as_ref());
    let mut seen = None;
    let first = answer_to(&world, |binding, nonce| {
        seen = Some((binding, nonce.clone()));
        signed(&key, &name, INVITE, binding, &nonce)
    })
    .await;
    assert_eq!(first, None);
    let (binding, nonce) = seen.unwrap();
    let replayed = answer_to(&world, |_, _| signed(&key, &name, INVITE, binding, &nonce)).await;
    assert_eq!(replayed.as_deref(), Some("the signature is wrong"));
    let old_binding = answer_to(&world, |_, fresh| signed(&key, &name, INVITE, binding, &fresh)).await;
    assert_eq!(old_binding.as_deref(), Some("the signature is wrong"), "a fresh challenge signed for another connection");
}

#[tokio::test]
async fn only_invited_or_listed_servers_get_in() {
    let listed = new_key();
    let keys = vec![protocol::hex(listed.public_key().as_ref())];
    let world = relay_with(Limits::default(), Access { open: false, invite: Some(INVITE.to_owned()), keys }).await;
    let stranger = new_key();
    for word in ["", "a word between friend", "A WORD BETWEEN FRIENDS"] {
        let mut tls = call(&world).await;
        let answer = protocol::sign_up(&mut tls, &stranger, word, DOMAIN).await.unwrap();
        assert_eq!(answer, Err("this relay does not know your invite word".to_owned()));
    }
    let mut tls = call(&world).await;
    assert_eq!(protocol::sign_up(&mut tls, &listed, "", DOMAIN).await.unwrap(), Ok(()));

    let closed = relay_with(Limits::default(), Access::default()).await;
    let mut tls = call(&closed).await;
    assert!(protocol::sign_up(&mut tls, &stranger, "", DOMAIN).await.unwrap().is_err());
    assert!(closed.relay.names().is_empty());
}

#[tokio::test]
async fn guessing_the_invite_word_is_stopped() {
    let world = relay().await;
    let key = new_key();
    let mut answered = 0;
    for guess in 0..30 {
        let stream = TcpStream::connect(world.address).await.unwrap();
        let Ok(mut tls) = client_config(&world.trusted, &[protocol::ALPN]).connect(ServerName::try_from(DOMAIN).unwrap(), stream).await else { break };
        if protocol::sign_up(&mut tls, &key, &format!("guess {guess}"), DOMAIN).await.is_err() {
            break;
        }
        answered += 1;
    }
    assert_eq!(answered, 10);
}

/// What comes back before the relay closes a connection that it was sent these bytes on.
async fn turned_away(world: &World, bytes: &[u8]) -> Vec<u8> {
    let mut stream = TcpStream::connect(world.address).await.unwrap();
    let _ = stream.write_all(bytes).await;
    let mut back = Vec::new();
    let _ = timeout(Duration::from_secs(5), stream.read_to_end(&mut back)).await.expect("the relay closes it");
    back
}

/// The first bytes a TLS client sends for this name.
fn greeting_for(world: &World, name: &str, send_name: bool) -> Vec<u8> {
    use tokio_rustls::rustls::ClientConnection;
    let mut config = client_config(&world.trusted, &[]).config().as_ref().clone();
    config.enable_sni = send_name;
    let mut connection = ClientConnection::new(Arc::new(config), ServerName::try_from(name.to_owned()).unwrap()).unwrap();
    let mut out = Vec::new();
    connection.write_tls(&mut out).unwrap();
    out
}

#[tokio::test]
async fn what_is_not_a_greeting_for_a_known_server_is_closed() {
    let world = relay().await;
    let (name, trusted, _task) = home(&world, &new_key()).await;
    let alert = [0x15, 3, 3, 0, 2, 2, 112];
    assert_eq!(turned_away(&world, b"GET /library/sections HTTP/1.1\r\nHost: a\r\n\r\n").await, Vec::<u8>::new());
    assert_eq!(turned_away(&world, &[0x16, 3, 1, 0xff, 0xff, 9, 9, 9, 9, 9, 9, 9, 9, 9]).await, Vec::<u8>::new());
    assert_eq!(turned_away(&world, &[0x16; 40_000]).await, Vec::<u8>::new());
    assert_eq!(turned_away(&world, &[0xde; 5000]).await, Vec::<u8>::new());
    assert_eq!(turned_away(&world, &greeting_for(&world, &format!("{name}.{DOMAIN}"), false)).await, alert);
    assert_eq!(turned_away(&world, &greeting_for(&world, &format!("nobody.{DOMAIN}"), true)).await, alert);
    assert_eq!(turned_away(&world, &greeting_for(&world, &format!("{name}.elsewhere.test"), true)).await, alert);
    assert_eq!(turned_away(&world, &greeting_for(&world, &format!("x.{name}.{DOMAIN}"), true)).await, alert);
    assert_eq!(turned_away(&world, &greeting_for(&world, &format!("{name}{DOMAIN}"), true)).await, alert);
    assert_eq!(turned_away(&world, &greeting_for(&world, DOMAIN, true)).await, alert, "a browser asking for the relay itself");
    echoes(view(&world, &name, &trusted).await.unwrap(), 1024).await;
}

#[tokio::test]
async fn a_greeting_cut_into_single_bytes_still_arrives() {
    let world = relay().await;
    let (name, trusted, _task) = home(&world, &new_key()).await;
    let front = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let front_address = front.local_addr().unwrap();
    let behind = world.address;
    tokio::spawn(async move {
        let (mut viewer, _) = front.accept().await.unwrap();
        let mut relay = TcpStream::connect(behind).await.unwrap();
        relay.set_nodelay(true).unwrap();
        let mut first = vec![0; 4096];
        let n = viewer.read(&mut first).await.unwrap();
        for byte in &first[..n] {
            relay.write_all(&[*byte]).await.unwrap();
            sleep(Duration::from_millis(1)).await;
        }
        let _ = tokio::io::copy_bidirectional(&mut viewer, &mut relay).await;
    });
    let stream = TcpStream::connect(front_address).await.unwrap();
    let secure = client_config(&trusted, &[]).connect(ServerName::try_from(format!("{name}.{DOMAIN}")).unwrap(), stream).await.unwrap();
    echoes(secure, 1024).await;
}

#[tokio::test]
async fn silent_connections_are_closed_and_one_address_cannot_hold_them_all() {
    let limits = Limits { per_address: 8, greeting: Duration::from_millis(500), ..Default::default() };
    let world = relay_with(limits, Access { invite: Some(INVITE.to_owned()), ..Default::default() }).await;
    let mut held = Vec::new();
    for _ in 0..8 {
        held.push(TcpStream::connect(world.address).await.unwrap());
    }
    sleep(Duration::from_millis(100)).await;
    let mut ninth = TcpStream::connect(world.address).await.unwrap();
    assert_eq!(timeout(Duration::from_millis(200), ninth.read(&mut [0; 8])).await.unwrap().unwrap_or(0), 0, "refused at once");
    sleep(Duration::from_millis(600)).await;
    for mut silent in held {
        assert_eq!(timeout(Duration::from_millis(200), silent.read(&mut [0; 8])).await.unwrap().unwrap_or(0), 0, "closed after the greeting time");
    }
    let (name, trusted, _task) = home(&world, &new_key()).await;
    echoes(view(&world, &name, &trusted).await.unwrap(), 1024).await;
}

#[tokio::test]
async fn a_viewer_the_server_has_let_go_does_not_keep_their_place() {
    let limits = Limits { per_server: 1, ..Default::default() };
    let world = relay_with(limits, Access { invite: Some(INVITE.to_owned()), ..Default::default() }).await;
    let (name, trusted, _task) = home(&world, &new_key()).await;
    let mut parked = TcpStream::connect(world.address).await.unwrap();
    parked.write_all(&greeting_for(&world, &format!("{name}.{DOMAIN}"), true)).await.unwrap();
    parked.write_all(b"not what follows a greeting").await.unwrap();
    sleep(Duration::from_secs(12)).await;
    echoes(view(&world, &name, &trusted).await.unwrap(), 1024).await;
}

#[tokio::test]
async fn viewers_cannot_take_the_places_kept_for_servers() {
    let limits = Limits { connections: 8, ..Default::default() };
    let world = relay_with(limits, Access { invite: Some(INVITE.to_owned()), ..Default::default() }).await;
    let (name, trusted, _task) = home(&world, &new_key()).await;
    let mut watching = Vec::new();
    for _ in 0..6 {
        watching.push(view(&world, &name, &trusted).await.unwrap());
    }
    assert!(view(&world, &name, &trusted).await.is_err());
    let (other, _, _other_task) = home(&world, &new_key()).await;
    assert!(world.relay.names().contains(&other));
}

#[tokio::test]
async fn a_quiet_viewer_is_let_go() {
    let limits = Limits { idle: Duration::from_millis(500), ..Default::default() };
    let world = relay_with(limits, Access { invite: Some(INVITE.to_owned()), ..Default::default() }).await;
    let (name, trusted, _task) = home(&world, &new_key()).await;
    let mut secure = view(&world, &name, &trusted).await.unwrap();
    let mut rest = Vec::new();
    let _ = timeout(Duration::from_secs(5), secure.read_to_end(&mut rest)).await.expect("closed for being idle");
}

#[tokio::test]
async fn the_speed_of_a_server_can_be_limited() {
    let limits = Limits { speed: Some(1_000_000), ..Default::default() };
    let world = relay_with(limits, Access { invite: Some(INVITE.to_owned()), ..Default::default() }).await;
    let (name, trusted, _task) = home(&world, &new_key()).await;
    let started = std::time::Instant::now();
    echoes(view(&world, &name, &trusted).await.unwrap(), 1_500_000).await;
    let took = started.elapsed().as_secs_f64();
    assert!((2.4..6.0).contains(&took), "3 MB both ways at 1 MB a second took {took} s");
}

#[tokio::test]
async fn a_server_that_comes_back_takes_its_name_again() {
    let world = relay().await;
    let key = new_key();
    let (_, _, first) = home(&world, &key).await;
    let (name, trusted, _second) = home(&world, &key).await;
    timeout(Duration::from_secs(5), first).await.expect("the old connection is closed").unwrap();
    sleep(Duration::from_millis(100)).await;
    assert_eq!(world.relay.names(), vec![name.clone()]);
    echoes(view(&world, &name, &trusted).await.unwrap(), 1024).await;
}

#[tokio::test]
async fn viewers_who_leave_at_once_do_not_upset_the_shared_connection() {
    let world = relay().await;
    let (name, trusted, task) = home(&world, &new_key()).await;
    let hello = greeting_for(&world, &format!("{name}.{DOMAIN}"), true);
    for _ in 0..600 {
        let mut stream = TcpStream::connect(world.address).await.unwrap();
        stream.write_all(&hello).await.unwrap();
    }
    sleep(Duration::from_millis(500)).await;
    assert!(!task.is_finished());
    assert_eq!(world.relay.names(), vec![name.clone()]);
    echoes(view(&world, &name, &trusted).await.unwrap(), 1024).await;
}
