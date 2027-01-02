//! Signing in a television without typing on it: it shows a short code, and someone who is signed in confirms it.

use super::users::{Attempts, Door, body, reply};
use crate::app::Shared;
use crate::auth::{OWNER, same};
use crate::http::{Fail, R, Req};
use crate::model::Id;
use crate::util;
use http::StatusCode;
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv6Addr};
use std::time::{Duration, Instant};

const LIFE: Duration = Duration::from_secs(600);
/// No vowels, so that no word comes out, and nothing that looks like another one: 0 O Q, 1 I L, 2 Z, 5 S, 8 B, U V.
const LETTERS: &[u8] = b"CDFGHJKMNPRTVWXY34679";
const LENGTH: usize = 5;
const SECRET_LENGTH: usize = 32;
const EACH_ADDRESS: usize = 4;
const IN_ALL: usize = 64;
const LONGEST_NAME: usize = 40;
const LONGEST_CLIENT: usize = 128;

struct Waiting {
    code: String,
    secret_hash: String,
    name: String,
    client: String,
    address: IpAddr,
    since: Instant,
    account: Option<Id>,
    token: Option<String>,
}

#[derive(Default)]
pub struct Pairs {
    list: Vec<Waiting>,
    guesses: Attempts,
}

enum Collected {
    NotYet,
    Gone,
    SignedIn(String),
}

fn new_code() -> String {
    use rand::Rng;
    let mut rng = rand::rng();
    (0..LENGTH).map(|_| LETTERS[rng.random_range(0..LETTERS.len())] as char).collect()
}

/// One IPv6 household holds a whole /64, so it counts as one address.
fn household(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v) => IpAddr::V6(Ipv6Addr::from_bits(v.to_bits() & (u128::MAX << 64))),
        v4 => v4,
    }
}

impl Pairs {
    fn sweep(&mut self, now: Instant) {
        self.list.retain(|w| now.duration_since(w.since) < LIFE);
    }

    fn start(&mut self, address: IpAddr, client: String, name: String, now: Instant) -> Option<(String, String)> {
        self.sweep(now);
        self.list.retain(|w| client.is_empty() || w.address != address || w.client != client);
        let near = |w: &Waiting| household(w.address) == household(address);
        if self.list.iter().filter(|w| near(w)).count() >= EACH_ADDRESS
            && let Some(oldest) = self.list.iter().position(near)
        {
            self.list.remove(oldest);
        }
        if self.list.len() >= IN_ALL {
            return None;
        }
        let code = std::iter::repeat_with(new_code).find(|code| self.list.iter().all(|w| w.code != *code))?;
        let secret = util::random_token(SECRET_LENGTH);
        self.list.push(Waiting { code: code.clone(), secret_hash: util::sha1_hex(&secret), name, client, address, since: now, account: None, token: None });
        Some((code, secret))
    }

    fn find(&mut self, typed: &str, by: Door, now: Instant) -> Result<&mut Waiting, Fail> {
        if !self.guesses.allow(by, now) {
            return Err(Fail(StatusCode::TOO_MANY_REQUESTS));
        }
        self.sweep(now);
        let typed: String = typed.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect();
        let found = self.list.iter().enumerate().fold(None, |found, (at, w)| if same(&w.code, &typed) && w.account.is_none() { Some(at) } else { found });
        let at = found.ok_or(Fail::MISSING)?;
        self.guesses.give_back(&by);
        Ok(&mut self.list[at])
    }

    fn collect(&mut self, secret: &str, now: Instant, sign_in: impl FnOnce(Id, &str, &str) -> Option<String>) -> Collected {
        self.sweep(now);
        let hash = util::sha1_hex(secret);
        let found = self.list.iter().enumerate().fold(None, |found, (at, w)| if same(&w.secret_hash, &hash) { Some(at) } else { found });
        let Some(w) = found.map(|at| &mut self.list[at]) else { return Collected::Gone };
        match (w.account, &w.token) {
            (None, _) => Collected::NotYet,
            (Some(_), Some(_)) => Collected::Gone,
            (Some(account), None) => {
                w.token = sign_in(account, &w.client, &w.name);
                w.token.clone().map_or(Collected::Gone, Collected::SignedIn)
            }
        }
    }

    fn undo(&mut self, code: &str, account: Id, now: Instant) -> Result<Option<String>, Fail> {
        self.sweep(now);
        let at = self.list.iter().position(|w| w.account == Some(account) && w.code == code).ok_or(Fail::MISSING)?;
        Ok(self.list.remove(at).token)
    }

    pub fn forget(&mut self, account: Id) {
        self.list.retain(|w| w.account != Some(account));
    }
}

fn field<'a>(v: &'a Value, name: &str) -> Result<&'a str, Fail> {
    v[name].as_str().ok_or(Fail::BAD)
}

fn described(w: &Waiting) -> R {
    reply(StatusCode::OK, json!({"name": w.name, "address": w.address.to_string()}))
}

/// A code is read off a television in the same room. One asked for from outside is how a stranger would
/// talk someone into letting them in, so those are refused and the app asks for a password instead.
fn from_home_only(req: &Req) -> Result<(), Fail> {
    if req.peer.outside { Err(Fail::FORBIDDEN) } else { Ok(()) }
}

pub fn start(app: &Shared, req: &Req) -> R {
    from_home_only(req)?;
    let name: String = field(&body(req)?, "name")?.chars().filter(|c| !c.is_control()).take(LONGEST_NAME).collect();
    let name = Some(name.trim()).filter(|n| !n.is_empty()).unwrap_or("Television").to_owned();
    let client = req.client().chars().take(LONGEST_CLIENT).collect();
    let (code, secret) = app.edit.pairs.lock().start(req.peer.ip(), client, name, Instant::now()).ok_or(Fail(StatusCode::TOO_MANY_REQUESTS))?;
    reply(StatusCode::CREATED, json!({"code": code, "secret": secret, "expiresIn": LIFE.as_secs()}))
}

pub fn token(app: &Shared, req: &Req) -> R {
    from_home_only(req)?;
    let v = body(req)?;
    let collected = app.edit.pairs.lock().collect(field(&v, "secret")?, Instant::now(), |account, client, name| {
        let still_there = account == OWNER || app.tokens.read().users.contains_key(&account);
        still_there.then(|| app.issue_token(account, client, name))
    });
    match collected {
        Collected::NotYet => reply(StatusCode::ACCEPTED, json!({})),
        Collected::SignedIn(token) => reply(StatusCode::OK, json!({"token": token})),
        Collected::Gone => reply(StatusCode::GONE, json!({})),
    }
}

pub fn look(app: &Shared, req: &Req) -> R {
    if req.user.id == 0 {
        return Err(Fail::DENIED);
    }
    let v = body(req)?;
    described(app.edit.pairs.lock().find(field(&v, "code")?, Door::of(req.peer), Instant::now())?)
}

/// A form on another website can be sent without `Origin` by an old browser, but never with a header of its own.
fn asked_by_a_person(req: &Req) -> Result<(), Fail> {
    if req.user.id == 0 || !req.headers.contains_key("x-plex-client-identifier") { Err(Fail::DENIED) } else { Ok(()) }
}

pub fn confirm(app: &Shared, req: &Req) -> R {
    asked_by_a_person(req)?;
    let v = body(req)?;
    let mut pairs = app.edit.pairs.lock();
    let w = pairs.find(field(&v, "code")?, Door::of(req.peer), Instant::now())?;
    w.account = Some(req.user.id);
    described(w)
}

pub fn undo(app: &Shared, req: &Req) -> R {
    asked_by_a_person(req)?;
    let v = body(req)?;
    let token = app.edit.pairs.lock().undo(field(&v, "code")?, req.user.id, Instant::now())?;
    if let Some(token) = token {
        app.revoke_token(&token);
    }
    reply(StatusCode::OK, json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::LocalUser;
    use crate::listen::Peer;
    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use std::sync::Arc;
    use tower::ServiceExt;

    const TV: &str = "192.168.1.30";
    const PHONE: &str = "192.168.1.40";

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn door(text: &str) -> Door {
        Door::of(Peer::direct(std::net::SocketAddr::new(ip(text), 50000)))
    }

    fn ask(pairs: &mut Pairs, address: &str, client: &str, now: Instant) -> (String, String) {
        pairs.start(ip(address), client.into(), "Samsung TV".into(), now).unwrap()
    }

    fn collect(pairs: &mut Pairs, secret: &str, now: Instant) -> Collected {
        pairs.collect(secret, now, |account, _, _| Some(format!("token for {account}")))
    }

    fn confirm_as(pairs: &mut Pairs, code: &str, account: Id, now: Instant) -> Result<(), StatusCode> {
        pairs.find(code, door(PHONE), now).map(|w| w.account = Some(account)).map_err(|f| f.0)
    }

    #[test]
    fn codes_are_easy_to_read_and_secrets_hard_to_guess() {
        let mut pairs = Pairs::default();
        let now = Instant::now();
        for n in 0..EACH_ADDRESS {
            let (code, secret) = ask(&mut pairs, TV, &n.to_string(), now);
            assert!(code.len() == LENGTH && code.bytes().all(|b| LETTERS.contains(&b)));
            assert!(!code.contains(['0', 'O', 'Q', '1', 'I', 'L', '2', 'Z', '5', 'S', '8', 'B']));
            assert!(secret.len() as f64 * 56f64.log2() >= 128.0);
        }
    }

    #[test]
    fn a_code_and_its_token_work_once() {
        let mut pairs = Pairs::default();
        let now = Instant::now();
        let (code, secret) = ask(&mut pairs, TV, "a", now);
        assert!(matches!(collect(&mut pairs, &secret, now), Collected::NotYet));
        assert_eq!(confirm_as(&mut pairs, &format!(" {} ", code.to_lowercase()), 2, now), Ok(()));
        assert_eq!(confirm_as(&mut pairs, &code, 3, now), Err(StatusCode::NOT_FOUND));
        assert!(matches!(collect(&mut pairs, &secret, now), Collected::SignedIn(t) if t == "token for 2"));
        assert!(matches!(collect(&mut pairs, &secret, now), Collected::Gone));
        assert!(matches!(collect(&mut pairs, "another", now), Collected::Gone));
    }

    #[test]
    fn a_code_runs_out() {
        let mut pairs = Pairs::default();
        let now = Instant::now();
        let (code, secret) = ask(&mut pairs, TV, "a", now);
        assert_eq!(confirm_as(&mut pairs, &code, 1, now + LIFE), Err(StatusCode::NOT_FOUND));
        assert!(matches!(collect(&mut pairs, &secret, now + LIFE), Collected::Gone));
        assert!(pairs.list.is_empty());
    }

    #[test]
    fn codes_are_few_for_each_address_and_in_all() {
        let mut pairs = Pairs::default();
        let now = Instant::now();
        let (_, first) = ask(&mut pairs, TV, "a", now);
        let (_, again) = ask(&mut pairs, TV, "a", now);
        assert_eq!(pairs.list.len(), 1);
        assert!(matches!(collect(&mut pairs, &first, now), Collected::Gone));
        for n in 0..EACH_ADDRESS {
            ask(&mut pairs, TV, &n.to_string(), now);
        }
        assert_eq!(pairs.list.len(), EACH_ADDRESS);
        assert!(matches!(collect(&mut pairs, &again, now), Collected::Gone));
        for n in EACH_ADDRESS..IN_ALL {
            ask(&mut pairs, &format!("10.0.0.{n}"), "a", now);
        }
        assert!(pairs.start(ip("10.9.9.9"), "a".into(), "TV".into(), now).is_none());
        assert_eq!(pairs.list.len(), IN_ALL);
        assert!(pairs.start(ip("10.9.9.9"), "a".into(), "TV".into(), now + LIFE).is_some());
    }

    #[test]
    fn an_ipv6_household_counts_as_one_address() {
        let mut pairs = Pairs::default();
        let now = Instant::now();
        for n in 0..EACH_ADDRESS * 3 {
            ask(&mut pairs, &format!("2001:db8:0:1::{n}"), "a", now);
        }
        assert_eq!(pairs.list.len(), EACH_ADDRESS);
        for n in 0..10 {
            assert!(pairs.find("AAAAA", door(&format!("2001:db8:0:2::{n}")), now).is_err());
        }
        let (code, _) = ask(&mut pairs, TV, "b", now);
        assert_eq!(pairs.find(&code, door("2001:db8:0:2::ff"), now).map(|_| ()).map_err(|f| f.0), Err(StatusCode::TOO_MANY_REQUESTS));
    }

    #[test]
    fn wrong_guesses_wait_like_wrong_passwords() {
        let mut pairs = Pairs::default();
        let now = Instant::now();
        let (code, _) = ask(&mut pairs, TV, "a", now);
        for _ in 0..30 {
            assert!(pairs.find(&code, door(PHONE), now).is_ok());
        }
        let wrong: Vec<_> = (0..10).map(|_| confirm_as(&mut pairs, "AAAAA", 1, now)).collect();
        assert!(wrong.iter().all(|r| *r == Err(StatusCode::NOT_FOUND)));
        assert_eq!(confirm_as(&mut pairs, &code, 1, now), Err(StatusCode::TOO_MANY_REQUESTS));
        assert!(pairs.find(&code, door("192.168.1.41"), now).is_ok());
        assert_eq!(confirm_as(&mut pairs, &code, 1, now + Duration::from_secs(300)), Ok(()));
    }

    #[derive(Clone, Default)]
    struct Written(Arc<parking_lot::Mutex<Vec<u8>>>);

    impl std::io::Write for Written {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.lock().extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Written {
        type Writer = Written;

        fn make_writer(&'a self) -> Written {
            self.clone()
        }
    }

    struct Server {
        app: Shared,
        data: tempfile::TempDir,
    }

    impl Server {
        fn new() -> Server {
            let data = tempfile::tempdir().unwrap();
            Server { app: crate::app::App::open(data.path(), None, &[]).unwrap(), data }
        }

        async fn send(&self, from: &str, path: &str, headers: &[(&str, &str)], body: Value) -> (StatusCode, Value) {
            let mut request = http::Request::post(path).header("host", "192.168.1.4:32400").extension(ConnectInfo(Peer::direct(std::net::SocketAddr::new(ip(from), 50000))));
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            let response = crate::api::service(self.app.clone()).oneshot(request.body(Body::from(body.to_string())).unwrap()).await.unwrap();
            let status = response.status();
            let data = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
            (status, serde_json::from_slice(&data).unwrap_or(Value::Null))
        }

        async fn television(&self) -> (String, String) {
            let (status, said) = self.send(TV, "/symplex/pair", &[("origin", "null"), ("x-plex-client-identifier", "tv")], json!({"name": "LG TV"})).await;
            assert_eq!((status, said["expiresIn"].as_u64()), (StatusCode::CREATED, Some(600)));
            (said["code"].as_str().unwrap().into(), said["secret"].as_str().unwrap().into())
        }

        async fn collect(&self, secret: &str) -> (StatusCode, Value) {
            self.send(TV, "/symplex/pair/token", &[("origin", "null")], json!({"secret": secret})).await
        }

        async fn written(&self, table: &str) -> i64 {
            self.app.store.db.flush().await;
            let database = rusqlite::Connection::open(self.data.path().join("symplex.db")).unwrap();
            database.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
        }
    }

    const PAGE: &[(&str, &str)] = &[("origin", "http://192.168.1.4:32400"), ("user-agent", "Mozilla/5.0"), ("x-plex-client-identifier", "phone")];

    #[tokio::test]
    async fn a_page_at_home_connects_a_television_before_there_is_an_owner() {
        let logs = Written::default();
        tracing::subscriber::set_global_default(tracing_subscriber::fmt().with_max_level(tracing::Level::TRACE).with_writer(logs.clone()).finish()).unwrap();
        let server = Server::new();
        let (code, secret) = server.television().await;
        assert_eq!(server.collect(&secret).await.0, StatusCode::ACCEPTED);
        let asked = json!({"code": code});
        let (status, said) = server.send(PHONE, "/symplex/pair/look", PAGE, asked.clone()).await;
        assert_eq!((status, said["name"].as_str(), said["address"].as_str()), (StatusCode::OK, Some("LG TV"), Some(TV)));
        assert_eq!(server.written("local_tokens").await, 0);
        assert_eq!(server.send(PHONE, "/symplex/pair/confirm", PAGE, asked.clone()).await.0, StatusCode::OK);
        assert_eq!(server.written("local_tokens").await, 0);
        let (status, said) = server.collect(&secret).await;
        let token = said["token"].as_str().unwrap().to_owned();
        assert_eq!((status, server.written("local_tokens").await), (StatusCode::OK, 1));
        assert_eq!(server.collect(&secret).await.0, StatusCode::GONE);
        let me = server.app.identify(Some(&token), None).unwrap();
        assert_eq!((me.id, me.admin, server.app.is_claimed(), server.written("local_users").await), (OWNER, true, false, 0));
        let text = String::from_utf8(logs.0.lock().clone()).unwrap();
        assert!(text.contains("/symplex/pair/token"));
        assert!(!text.contains(&secret) && !text.contains(&token));
    }

    #[tokio::test]
    async fn a_viewer_from_outside_is_a_stranger_whatever_address_they_have() {
        let server = Server::new();
        server.app.prefs.set(&[("allowedNetworks".into(), "0.0.0.0/0,::/0".into())]).unwrap();
        let ask = async |from: &str, outside: bool, method: &str, path: &str, headers: &[(&str, &str)]| {
            let address = std::net::SocketAddr::new(ip(from), 50000);
            let peer = if outside { Peer::relayed(address) } else { Peer::direct(address) };
            let mut request = http::Request::builder().method(method).uri(path).header("host", "192.168.1.4:32400").extension(ConnectInfo(peer));
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            let body = Body::from(json!({"name": "Eve", "password": "eveeveeve", "secret": "x"}).to_string());
            crate::api::service(server.app.clone()).oneshot(request.body(body).unwrap()).await.unwrap().status()
        };
        for from in ["127.0.0.1", "192.168.1.5", "10.0.0.7", "203.0.113.9", "0.0.0.0", "::1"] {
            assert_eq!(ask(from, false, "GET", "/:/prefs", &[]).await, StatusCode::OK, "{from} at home");
            assert_eq!(ask(from, true, "GET", "/:/prefs", &[]).await, StatusCode::UNAUTHORIZED, "{from} outside");
            let forged: &[(&str, &str)] = &[("x-forwarded-for", "127.0.0.1"), ("x-real-ip", "192.168.1.2"), ("forwarded", "for=127.0.0.1")];
            assert_eq!(ask(from, true, "GET", "/symplex/users", forged).await, StatusCode::UNAUTHORIZED, "{from} outside");
        }
        for path in ["/symplex/setup", "/symplex/pair", "/symplex/pair/token"] {
            assert_eq!(ask("127.0.0.1", true, "POST", path, &[]).await, StatusCode::FORBIDDEN, "{path}");
        }
        assert!(!server.app.is_claimed());
        let home = Peer::direct("192.168.1.5:50000".parse().unwrap());
        assert!(server.app.identify(None, Some(home)).is_ok_and(|u| u.admin));
        assert!(server.app.identify(None, Some(Peer::relayed(home.address))).is_err());
    }

    #[tokio::test]
    async fn another_website_cannot_confirm() {
        let server = Server::new();
        let (code, secret) = server.television().await;
        let browser = ("user-agent", "Mozilla/5.0");
        let others: [&[(&str, &str)]; 4] = [
            &[("origin", "https://evil.example"), browser],
            &[("origin", "null"), browser],
            &[("sec-fetch-site", "cross-site"), ("sec-fetch-mode", "no-cors"), browser],
            &[browser],
        ];
        for headers in others {
            let steps = if headers.len() > 1 { &["look", "confirm", "undo"][..] } else { &["confirm", "undo"] };
            for step in steps {
                assert_eq!(server.send(PHONE, &format!("/symplex/pair/{step}"), headers, json!({"code": code})).await.0, StatusCode::UNAUTHORIZED, "{step} {headers:?}");
            }
        }
        assert_eq!(server.send("203.0.113.9", "/symplex/pair/confirm", PAGE, json!({"code": code})).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(server.collect(&secret).await.0, StatusCode::ACCEPTED);
    }

    #[tokio::test]
    async fn the_television_signs_in_as_whoever_confirmed() {
        let server = Server::new();
        let person = |id, admin| LocalUser { id, password_hash: Some("unused".into()), admin, sections: Some(vec![7]) };
        server.app.save_user(person(OWNER, true));
        server.app.save_user(person(2, false));
        let (code, secret) = server.television().await;
        assert_eq!(server.send(PHONE, "/symplex/pair/confirm", PAGE, json!({"code": code})).await.0, StatusCode::UNAUTHORIZED);
        let token = server.app.issue_token(2, "phone", "second");
        let signed_in = [PAGE, &[("x-plex-token", token.as_str())]].concat();
        assert_eq!(server.send(PHONE, "/symplex/pair/confirm", &signed_in, json!({"code": code})).await.0, StatusCode::OK);
        let (_, said) = server.collect(&secret).await;
        let user = server.app.identify(said["token"].as_str(), None).unwrap();
        assert_eq!((user.id, user.admin, user.sections), (2, false, Some(vec![7])));

        let (code, secret) = server.television().await;
        assert_eq!(server.send(PHONE, "/symplex/pair/confirm", &signed_in, json!({"code": code})).await.0, StatusCode::OK);
        server.app.revoke_tokens(2);
        assert_eq!(server.collect(&secret).await.0, StatusCode::GONE);
    }

    #[tokio::test]
    async fn whoever_confirmed_can_take_it_back() {
        let server = Server::new();
        server.app.save_user(LocalUser { id: 2, password_hash: Some("unused".into()), admin: false, sections: None });
        server.app.save_user(LocalUser { id: OWNER, password_hash: Some("unused".into()), admin: true, sections: None });
        let (mine, other) = (server.app.issue_token(2, "phone", "second"), server.app.issue_token(OWNER, "desk", "owner"));
        let mine = [PAGE, &[("x-plex-token", mine.as_str())]].concat();
        let other = [PAGE, &[("x-plex-token", other.as_str())]].concat();

        let (code, secret) = server.television().await;
        server.send(PHONE, "/symplex/pair/confirm", &mine, json!({"code": code})).await;
        assert_eq!(server.send(PHONE, "/symplex/pair/undo", &other, json!({"code": code})).await.0, StatusCode::NOT_FOUND);
        assert_eq!(server.send(PHONE, "/symplex/pair/undo", &mine, json!({"code": code})).await.0, StatusCode::OK);
        assert_eq!(server.collect(&secret).await.0, StatusCode::GONE);

        let (code, secret) = server.television().await;
        server.send(PHONE, "/symplex/pair/confirm", &mine, json!({"code": code})).await;
        let token = server.collect(&secret).await.1["token"].as_str().unwrap().to_owned();
        assert_eq!(server.collect(&secret).await.0, StatusCode::GONE);
        assert!(server.app.identify(Some(&token), None).is_ok());
        assert_eq!(server.send(PHONE, "/symplex/pair/undo", &mine, json!({"code": code})).await.0, StatusCode::OK);
        assert!(server.app.identify(Some(&token), None).is_err());
    }

    #[tokio::test]
    async fn making_the_owner_ends_what_was_signed_in_without_one() {
        let server = Server::new();
        let (code, secret) = server.television().await;
        server.send(PHONE, "/symplex/pair/confirm", PAGE, json!({"code": code})).await;
        let token = server.collect(&secret).await.1["token"].as_str().unwrap().to_owned();
        let (status, said) = server.send(PHONE, "/symplex/setup", PAGE, json!({"name": "Ada", "password": "long enough"})).await;
        assert_eq!(status, StatusCode::OK);
        assert!(server.app.identify(Some(&token), None).is_err());
        assert!(server.app.identify(said["token"].as_str(), None).is_ok());
    }

    #[tokio::test]
    async fn a_paired_television_is_still_signed_in_after_a_restart_and_a_delegation_token_gains_nothing() {
        let server = Server::new();
        let (code, secret) = server.television().await;
        server.send(PHONE, "/symplex/pair/confirm", PAGE, json!({"code": code})).await;
        let paired = server.collect(&secret).await.1["token"].as_str().unwrap().to_owned();
        let delegation = server.app.issue_token(OWNER, "player", crate::auth::DELEGATION);
        assert!(server.app.identify(Some(&delegation), None).is_err());
        server.app.store.db.flush().await;
        let again = crate::app::App::open(server.data.path(), None, &[]).unwrap();
        assert!(again.identify(Some(&paired), None).is_ok_and(|u| u.admin));
        assert!(again.identify(Some(&delegation), None).is_err());
    }
}
