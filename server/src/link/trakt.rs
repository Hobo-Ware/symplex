use super::ids::{Ids, Reference, merge, reference};
use super::{Playing, Signal};
use crate::app::{App, Shared};
use crate::http::{Fail, R, Req, bytes_reply};
use crate::model::*;
use crate::util;
use http::{Method, StatusCode};
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::sync::broadcast::error::RecvError;

const API: &str = "https://api.trakt.tv";
const SYNC_EVERY: Duration = Duration::from_secs(15 * 60);
const BETWEEN_WRITES: Duration = Duration::from_millis(1100);
const BATCH: usize = 200;
const LONGEST_QUEUE: usize = 20_000;
const REFRESH_BEFORE: i64 = 3600;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Account {
    access: String,
    refresh: String,
    expires_at: i64,
    name: String,
    #[serde(default)]
    synced_at: i64,
    #[serde(default)]
    seen: BTreeMap<String, String>,
    #[serde(default)]
    waiting: Vec<Job>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Job {
    path: String,
    body: Value,
}

#[derive(Clone)]
struct Pending {
    user_code: String,
    url: String,
    expires_at: i64,
}

#[derive(Default)]
pub struct State {
    accounts: Mutex<BTreeMap<Id, Account>>,
    pending: Mutex<FxHashMap<Id, Pending>>,
    problems: Mutex<FxHashMap<Id, String>>,
    wake: Notify,
}

#[derive(Debug, PartialEq)]
enum Trouble {
    SignedOut,
    Refused(u16),
    Later(Duration),
}

fn key(account: Id) -> String {
    format!("trakt:{account}")
}

fn store(app: &App, id: Id, account: Option<&Account>) {
    let value = account.and_then(|a| serde_json::to_string(a).ok());
    app.store.db.run(move |t| match value {
        Some(v) => t.execute("INSERT OR REPLACE INTO symplex_meta VALUES (?1,?2)", rusqlite::params![key(id), v]).map(|_| ()),
        None => t.execute("DELETE FROM symplex_meta WHERE key=?1", [key(id)]).map(|_| ()),
    });
}

pub fn load(conn: &rusqlite::Connection) -> rusqlite::Result<State> {
    let mut q = conn.prepare("SELECT key,value FROM symplex_meta WHERE key LIKE 'trakt:%'")?;
    let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let accounts = rows.flatten().filter_map(|(k, v)| Some((k.strip_prefix("trakt:")?.parse().ok()?, serde_json::from_str(&v).ok()?))).collect();
    Ok(State { accounts: Mutex::new(accounts), ..Default::default() })
}

fn change<T>(app: &App, id: Id, f: impl FnOnce(&mut Account) -> T) -> Option<T> {
    let mut accounts = app.link.trakt.accounts.lock();
    let account = accounts.get_mut(&id)?;
    let out = f(account);
    store(app, id, Some(account));
    Some(out)
}

pub fn base() -> String {
    std::env::var("SYMPLEX_TRAKT_URL").unwrap_or_else(|_| API.into())
}

fn credentials(app: &App) -> Option<(String, Option<String>)> {
    let secret = app.prefs.get("SymPlexTraktClientSecret");
    client_id(app).map(|id| (id, Some(secret.trim().to_owned()).filter(|s| !s.is_empty())))
}

/// The owner's own client ID, or the one this copy of SymPlex was built with.
pub fn client_id(app: &App) -> Option<String> {
    let own = app.prefs.get("SymPlexTraktClientId");
    [own.trim(), option_env!("SYMPLEX_TRAKT_CLIENT_ID").unwrap_or("").trim()].into_iter().find(|id| !id.is_empty()).map(str::to_owned)
}

fn with_secret(mut body: Value, secret: Option<String>) -> Value {
    if let Some(secret) = secret {
        body["client_secret"] = secret.into();
    }
    body
}

async fn send(app: &App, method: Method, path: &str, token: Option<&str>, body: Option<&Value>) -> Result<Value, Trouble> {
    let (client, _) = credentials(app).ok_or(Trouble::SignedOut)?;
    let mut request = app.http.request(method, format!("{}{path}", base())).header("trakt-api-version", "2").header("trakt-api-key", client);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    if let Some(body) = body {
        request = request.json(body);
    }
    let reply = request.send().await.map_err(|_| Trouble::Later(Duration::from_secs(60)))?;
    let status = reply.status().as_u16();
    let wait = reply.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(60);
    match status {
        200..=299 => Ok(reply.json().await.unwrap_or(Value::Null)),
        401 => Err(Trouble::SignedOut),
        429 | 500..=599 => Err(Trouble::Later(Duration::from_secs(wait))),
        _ => Err(Trouble::Refused(status)),
    }
}

async fn token(app: &App, id: Id) -> Result<String, Trouble> {
    let account = app.link.trakt.accounts.lock().get(&id).cloned().ok_or(Trouble::SignedOut)?;
    if account.expires_at - REFRESH_BEFORE > util::now() {
        return Ok(account.access);
    }
    let (client, secret) = credentials(app).ok_or(Trouble::SignedOut)?;
    let body = json!({
        "refresh_token": account.refresh,
        "client_id": client,
        "redirect_uri": "urn:ietf:wg:oauth:2.0:oob",
        "grant_type": "refresh_token",
    });
    let body = with_secret(body, secret);
    match send(app, Method::POST, "/oauth/token", None, Some(&body)).await {
        Ok(v) => {
            let access = v["access_token"].as_str().unwrap_or_default().to_owned();
            change(app, id, |a| take_tokens(a, &v));
            Ok(access)
        }
        Err(Trouble::Refused(_)) => Err(Trouble::SignedOut),
        Err(e) => Err(e),
    }
}

fn take_tokens(a: &mut Account, v: &Value) {
    a.access = v["access_token"].as_str().unwrap_or_default().to_owned();
    a.refresh = v["refresh_token"].as_str().unwrap_or_default().to_owned();
    a.expires_at = v["created_at"].as_i64().unwrap_or_else(util::now) + v["expires_in"].as_i64().unwrap_or(86400);
}

async fn call(app: &App, id: Id, method: Method, path: &str, body: Option<&Value>) -> Result<Value, Trouble> {
    let access = token(app, id).await?;
    send(app, method, path, Some(&access), body).await
}

fn note(app: &App, id: Id, trouble: Option<&Trouble>) {
    let mut problems = app.link.trakt.problems.lock();
    match trouble {
        Some(Trouble::SignedOut) => problems.insert(id, "Trakt no longer accepts this connection. Connect again.".into()),
        Some(Trouble::Later(_)) => problems.insert(id, "Trakt cannot be reached right now. SymPlex keeps trying.".into()),
        Some(Trouble::Refused(code)) => problems.insert(id, format!("Trakt refused a request (code {code}).")),
        None => problems.remove(&id),
    };
}

pub async fn run(app: Shared) {
    tokio::spawn(listen(app.clone()));
    tokio::spawn(drain(app.clone()));
    loop {
        let ids: Vec<Id> = app.link.trakt.accounts.lock().keys().copied().collect();
        for id in ids {
            let result = sync(&app, id).await;
            note(&app, id, result.as_ref().err());
        }
        tokio::time::sleep(SYNC_EVERY).await;
    }
}

fn queue(app: &App, id: Id, path: &str, body: Value) {
    let queued = change(app, id, |a| {
        a.waiting.push(Job { path: path.into(), body });
        let extra = a.waiting.len().saturating_sub(LONGEST_QUEUE);
        a.waiting.drain(..extra);
    });
    if queued.is_some() {
        app.link.trakt.wake.notify_one();
    }
}

/// Sends what is waiting, in order and slowly enough for Trakt's limit of one write per second.
async fn drain(app: Shared) {
    let mut resting: FxHashMap<Id, Instant> = FxHashMap::default();
    loop {
        resting.retain(|_, until| *until > Instant::now());
        let next = app.link.trakt.accounts.lock().iter().filter(|(id, _)| !resting.contains_key(id)).find_map(|(id, a)| a.waiting.first().map(|j| (*id, j.clone())));
        let Some((id, job)) = next else {
            let _ = tokio::time::timeout(SYNC_EVERY, app.link.trakt.wake.notified()).await;
            continue;
        };
        let result = call(&app, id, Method::POST, &job.path, Some(&job.body)).await;
        note(&app, id, result.as_ref().err());
        match result {
            Err(Trouble::Later(wait)) => tokio::time::sleep(wait).await,
            Err(Trouble::SignedOut) => {
                resting.insert(id, Instant::now() + SYNC_EVERY);
            }
            _ => {
                change(&app, id, |a| {
                    if a.waiting.first() == Some(&job) {
                        a.waiting.remove(0);
                    }
                });
                tokio::time::sleep(BETWEEN_WRITES).await;
            }
        }
    }
}

fn time(epoch: i64) -> String {
    jiff::Timestamp::from_second(epoch).unwrap_or_default().to_string()
}

fn epoch(text: &str) -> Option<i64> {
    text.parse::<jiff::Timestamp>().ok().map(|t| t.as_second())
}

async fn listen(app: Shared) {
    let mut signals = app.link.signals.subscribe();
    loop {
        match signals.recv().await {
            Ok(signal) => handle(&app, signal),
            Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return,
        }
    }
}

fn connected(app: &App, account: Id) -> bool {
    app.link.trakt.accounts.lock().contains_key(&account)
}

fn handle(app: &Shared, signal: Signal) {
    match signal {
        Signal::Playback { what, account, item, offset, .. } if connected(app, account) => {
            let (Some(r), duration) = ({
                let lib = app.store.lib.read();
                let i = lib.items.get(&item);
                (i.and_then(|i| reference(&lib, i)), i.and_then(|i| i.length.get()).unwrap_or(0))
            }) else {
                return;
            };
            let action = match what {
                Playing::Started | Playing::Resumed => "start",
                Playing::Paused => "pause",
                Playing::Stopped => "stop",
                Playing::Watched => return,
            };
            if r.is_playable() {
                tokio::spawn(scrobble(app.clone(), account, action, r, percent(offset, duration)));
            }
        }
        Signal::Marked { account, items, watched } if connected(app, account) => {
            let extra = if watched { json!({ "watched_at": time(util::now()) }) } else { json!({}) };
            let path = if watched { "/sync/history" } else { "/sync/history/remove" };
            let found = references(app, &items);
            for part in found.chunks(BATCH) {
                queue(app, account, path, merge(part.iter().map(|r| r.sync(&extra))));
            }
        }
        Signal::Rated { account, item, rating } if connected(app, account) => {
            let Some(r) = references(app, &[item]).pop() else { return };
            match rating.map(|r| r.round().clamp(1.0, 10.0) as i64) {
                Some(n) => queue(app, account, "/sync/ratings", r.sync(&json!({ "rating": n, "rated_at": time(util::now()) }))),
                None => queue(app, account, "/sync/ratings/remove", r.sync(&json!({}))),
            }
        }
        _ => {}
    }
}

fn references(app: &App, items: &[Id]) -> Vec<Reference> {
    let lib = app.store.lib.read();
    items.iter().filter_map(|id| reference(&lib, lib.items.get(id)?)).collect()
}

fn percent(offset: i64, duration: i64) -> f64 {
    if duration <= 0 {
        return 0.0;
    }
    ((offset as f64 / duration as f64 * 1000.0).round() / 10.0).clamp(0.0, 100.0)
}

/// Trakt counts a stop past 80% as watched. When that one message is lost, the view itself is queued.
async fn scrobble(app: Shared, account: Id, action: &'static str, r: Reference, progress: f64) {
    let mut body = r.scrobble();
    body["progress"] = json!(progress);
    let at = util::now();
    let result = call(&app, account, Method::POST, &format!("/scrobble/{action}"), Some(&body)).await;
    let lost = matches!(result, Err(Trouble::Later(_)));
    if lost && action == "stop" && progress >= 80.0 {
        queue(&app, account, "/sync/history", r.sync(&json!({ "watched_at": time(at) })));
    }
}

struct Index {
    movies: FxHashMap<String, Id>,
    shows: FxHashMap<String, Id>,
}

fn index(lib: &Library) -> Index {
    let mut out = Index { movies: Default::default(), shows: Default::default() };
    for i in lib.items.values() {
        let to = match i.kind {
            kind::MOVIE => &mut out.movies,
            kind::SHOW => &mut out.shows,
            _ => continue,
        };
        Ids::of(lib, i).keys().for_each(|k| {
            to.entry(k).or_insert(i.id);
        });
    }
    out
}

fn find(map: &FxHashMap<String, Id>, ids: &Value) -> Option<Id> {
    Ids::from_json(ids).keys().find_map(|k| map.get(&k).copied())
}

fn episode(lib: &Library, show: Id, season: i64, number: i64) -> Option<Id> {
    let is = |id: &&Id, n: i64| lib.items.get(id).and_then(|i| i.index.get()).map(i64::from) == Some(n);
    let season = lib.items.get(&show)?.children.iter().find(|s| is(s, season))?;
    lib.items.get(season)?.children.iter().find(|e| is(e, number)).copied()
}

fn watched_there(lib: &Library, movies: &Value, shows: &Value) -> FxHashMap<Id, i64> {
    let index = index(lib);
    let mut out: FxHashMap<Id, i64> = Default::default();
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    for m in list(movies) {
        if let (Some(id), Some(at)) = (find(&index.movies, &m["movie"]["ids"]), m["last_watched_at"].as_str().and_then(epoch)) {
            out.insert(id, at);
        }
    }
    for s in list(shows) {
        let Some(show) = find(&index.shows, &s["show"]["ids"]) else { continue };
        let reset = s["reset_at"].as_str().and_then(epoch).unwrap_or(0);
        for season in list(&s["seasons"]) {
            for e in list(&season["episodes"]) {
                let at = e["last_watched_at"].as_str().and_then(epoch);
                let place = season["number"].as_i64().zip(e["number"].as_i64());
                if let (Some(at), Some((s, n))) = (at.filter(|at| *at > reset), place)
                    && let Some(id) = episode(lib, show, s, n)
                {
                    out.insert(id, at);
                }
            }
        }
    }
    out
}

fn is_new(seen: &BTreeMap<String, String>, activity: &Value, group: &str, field: &str) -> Option<(String, String)> {
    let name = format!("{group}.{field}");
    let at = activity[group][field].as_str()?.to_owned();
    (seen.get(&name) != Some(&at)).then_some((name, at))
}

async fn sync(app: &Shared, id: Id) -> Result<(), Trouble> {
    let activity = call(app, id, Method::GET, "/sync/last_activities", None).await?;
    let (seen, first) = app.link.trakt.accounts.lock().get(&id).map(|a| (a.seen.clone(), a.synced_at == 0)).ok_or(Trouble::SignedOut)?;
    let mut fresh: Vec<(String, String)> = Vec::new();
    let watched: Vec<_> = [("movies", "watched_at"), ("episodes", "watched_at")].iter().filter_map(|(g, f)| is_new(&seen, &activity, g, f)).collect();
    if first || !watched.is_empty() {
        let movies = call(app, id, Method::GET, "/sync/watched/movies", None).await?;
        let shows = call(app, id, Method::GET, "/sync/watched/shows", None).await?;
        let missing = take_watched(app, id, &movies, &shows, first);
        for part in missing.chunks(BATCH) {
            queue(app, id, "/sync/history", merge(part.iter().map(|(r, at)| r.sync(&json!({ "watched_at": time(*at) })))));
        }
        fresh.extend(watched);
    }
    let rated: Vec<_> = ["movies", "shows", "episodes"].iter().filter_map(|g| is_new(&seen, &activity, g, "rated_at")).collect();
    if first || !rated.is_empty() {
        let mut lists = Vec::new();
        for group in ["movies", "shows", "episodes"] {
            lists.push(call(app, id, Method::GET, &format!("/sync/ratings/{group}"), None).await?);
        }
        take_ratings(app, id, &lists);
        fresh.extend(rated);
    }
    change(app, id, |a| {
        a.seen.extend(fresh);
        a.synced_at = util::now();
    });
    Ok(())
}

/// Marks what Trakt has as watched. Returns what only this library has, when `both_ways` is set.
fn take_watched(app: &App, account: Id, movies: &Value, shows: &Value, both_ways: bool) -> Vec<(Reference, i64)> {
    let there = watched_there(&app.store.lib.read(), movies, shows);
    let mut lib = app.store.lib.write();
    let new: Vec<(Id, i64)> = there.iter().filter(|(id, _)| lib.items.get(id).is_some_and(|i| !lib.is_watched(account, i))).map(|(id, at)| (*id, *at)).collect();
    for (id, at) in &new {
        app.store.set_watch(&mut lib, account, *id, |w| {
            w.count = w.count.max(1);
            w.last_viewed_at = Some(w.last_viewed_at.map_or(*at, |old| old.max(*at)));
            w.offset = 0;
        });
    }
    if !new.is_empty() {
        tracing::info!("marked {} titles as watched from Trakt", new.len());
    }
    if !both_ways {
        return Vec::new();
    }
    let lib = parking_lot::RwLockWriteGuard::downgrade(lib);
    lib.items
        .values()
        .filter(|i| matches!(i.kind, kind::MOVIE | kind::EPISODE) && !there.contains_key(&i.id) && lib.is_watched(account, i))
        .filter_map(|i| Some((reference(&lib, i)?, lib.watch(account, i)?.last_viewed_at?)))
        .collect()
}

fn take_ratings(app: &App, account: Id, lists: &[Value]) {
    let lib = app.store.lib.read();
    let index = index(&lib);
    let mut found: Vec<(Id, f64, i64)> = Vec::new();
    for r in lists.iter().filter_map(Value::as_array).flatten() {
        let item = match r["type"].as_str() {
            Some("movie") => find(&index.movies, &r["movie"]["ids"]),
            Some("show") => find(&index.shows, &r["show"]["ids"]),
            Some("episode") => find(&index.shows, &r["show"]["ids"]).and_then(|s| episode(&lib, s, r["episode"]["season"].as_i64()?, r["episode"]["number"].as_i64()?)),
            _ => None,
        };
        if let (Some(id), Some(rating)) = (item, r["rating"].as_f64()) {
            found.push((id, rating, r["rated_at"].as_str().and_then(epoch).unwrap_or(0)));
        }
    }
    drop(lib);
    let mut lib = app.store.lib.write();
    for (id, rating, at) in found {
        let newer = lib.items.get(&id).and_then(|i| lib.watch(account, i)).is_none_or(|w| w.rating.is_none() || w.last_rated_at.unwrap_or(0) < at);
        if newer {
            app.store.set_watch(&mut lib, account, id, |w| {
                w.rating = Some(rating);
                w.last_rated_at = Some(at);
            });
        }
    }
}

fn reply(v: Value) -> R {
    Ok(bytes_reply(StatusCode::OK, "application/json", v.to_string()))
}

pub async fn disconnect(app: Shared, id: Id) {
    let old = app.link.trakt.accounts.lock().remove(&id);
    app.link.trakt.problems.lock().remove(&id);
    store(&app, id, None);
    if let (Some(old), Some((client, secret))) = (old, credentials(&app)) {
        let body = with_secret(json!({ "token": old.access, "client_id": client }), secret);
        let _ = send(&app, Method::POST, "/oauth/revoke", None, Some(&body)).await;
    }
}

pub async fn route(app: &Shared, req: &Req, rest: &[&str]) -> R {
    let id = req.user.id;
    if id == 0 {
        return Err(Fail::DENIED);
    }
    match (&req.method, rest) {
        (&Method::GET, []) => reply(status(app, id)),
        (&Method::DELETE, []) => {
            disconnect(app.clone(), id).await;
            reply(status(app, id))
        }
        (&Method::POST, ["connect"]) => connect(app, id).await,
        (&Method::POST, ["sync"]) => {
            let result = sync(app, id).await;
            note(app, id, result.as_ref().err());
            reply(status(app, id))
        }
        _ => Err(Fail::MISSING),
    }
}

fn status(app: &App, id: Id) -> Value {
    let account = app.link.trakt.accounts.lock().get(&id).cloned();
    let pending = app.link.trakt.pending.lock().get(&id).filter(|p| p.expires_at > util::now()).cloned();
    json!({
        "configured": credentials(app).is_some(),
        "connected": account.is_some(),
        "name": account.as_ref().map(|a| a.name.clone()),
        "syncedAt": account.as_ref().map(|a| a.synced_at).filter(|at| *at > 0),
        "waiting": account.as_ref().map_or(0, |a| a.waiting.len()),
        "problem": app.link.trakt.problems.lock().get(&id),
        "code": pending.as_ref().map(|p| p.user_code.clone()),
        "url": pending.as_ref().map(|p| p.url.clone()),
    })
}

async fn connect(app: &Shared, id: Id) -> R {
    let (client, _) = credentials(app).ok_or(Fail::BAD)?;
    let codes = send(app, Method::POST, "/oauth/device/code", None, Some(&json!({ "client_id": client }))).await.map_err(|t| {
        note(app, id, Some(&t));
        Fail(StatusCode::BAD_GATEWAY)
    })?;
    let text = |k: &str| codes[k].as_str().unwrap_or_default().to_owned();
    let expires_at = util::now() + codes["expires_in"].as_i64().unwrap_or(600);
    note(app, id, None);
    app.link.trakt.pending.lock().insert(id, Pending { user_code: text("user_code"), url: text("verification_url"), expires_at });
    let interval = Duration::from_secs(codes["interval"].as_u64().unwrap_or(5).max(1));
    tokio::spawn(wait_for_yes(app.clone(), id, text("device_code"), text("user_code"), interval, expires_at));
    reply(status(app, id))
}

async fn wait_for_yes(app: Shared, id: Id, device_code: String, user_code: String, mut interval: Duration, expires_at: i64) {
    let is_current = || app.link.trakt.pending.lock().get(&id).is_some_and(|p| p.user_code == user_code);
    while util::now() < expires_at && is_current() {
        tokio::time::sleep(interval).await;
        let Some((client, secret)) = credentials(&app) else { break };
        let body = with_secret(json!({ "code": device_code, "client_id": client }), secret);
        match send(&app, Method::POST, "/oauth/device/token", None, Some(&body)).await {
            Ok(v) => {
                let mut account = Account::default();
                take_tokens(&mut account, &v);
                let me = send(&app, Method::GET, "/users/settings", Some(&account.access), None).await.unwrap_or_default();
                account.name = me["user"]["username"].as_str().unwrap_or("Trakt").to_owned();
                store(&app, id, Some(&account));
                app.link.trakt.accounts.lock().insert(id, account);
                app.link.trakt.pending.lock().remove(&id);
                let result = sync(&app, id).await;
                note(&app, id, result.as_ref().err());
                return;
            }
            Err(Trouble::Refused(400)) => {}
            Err(Trouble::Later(_)) => interval += Duration::from_secs(1),
            Err(_) => break,
        }
    }
    if is_current() {
        app.link.trakt.pending.lock().remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_a_percentage() {
        assert_eq!(percent(30_000, 120_000), 25.0);
        assert_eq!(percent(500_000, 120_000), 100.0);
        assert_eq!(percent(10, 0), 0.0);
    }

    #[test]
    fn times_survive_the_trip() {
        assert_eq!(epoch(&time(1_798_743_049)), Some(1_798_743_049));
        assert_eq!(epoch("2026-12-31T20:01:02.000Z"), Some(1_798_747_262));
    }

    #[test]
    fn only_changed_lists_are_fetched() {
        let activity = json!({ "movies": { "watched_at": "b", "rated_at": "a" } });
        let seen = BTreeMap::from([("movies.rated_at".to_owned(), "a".to_owned()), ("movies.watched_at".to_owned(), "a".to_owned())]);
        assert!(is_new(&seen, &activity, "movies", "rated_at").is_none());
        assert_eq!(is_new(&seen, &activity, "movies", "watched_at"), Some(("movies.watched_at".into(), "b".into())));
    }
}
