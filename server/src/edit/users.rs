//! Local accounts, which stand in for plex.tv sign-in. Answers are plain JSON objects.

use crate::app::{App, Shared};
use crate::auth::{LocalUser, OWNER, check_password, hash_password};
use crate::http::{Fail, R, Req, bytes_reply};
use crate::model::*;
use crate::store::next;
use crate::util;
use http::StatusCode;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// Sign-in attempts one address may make before it has to wait out the window.
const ATTEMPTS: u32 = 10;
const WINDOW: Duration = Duration::from_secs(300);
const SHORTEST_PASSWORD: usize = 8;
const LONGEST_PASSWORD: usize = 1024;
const MOST_DEVICES: usize = 5000;

#[derive(Default)]
pub struct Attempts(HashMap<IpAddr, (u32, Instant)>);

impl Attempts {
    pub(super) fn allow(&mut self, peer: IpAddr, now: Instant) -> bool {
        self.0.retain(|_, (_, since)| now.duration_since(*since) < WINDOW);
        let slot = self.0.entry(peer).or_insert((0, now));
        slot.0 += 1;
        slot.0 <= ATTEMPTS
    }

    pub(super) fn give_back(&mut self, peer: IpAddr) {
        if let Some((tries, _)) = self.0.get_mut(&peer) {
            *tries = tries.saturating_sub(1);
        }
    }

    fn forget(&mut self, peer: IpAddr) {
        self.0.remove(&peer);
    }
}

pub(super) fn reply(status: StatusCode, body: Value) -> R {
    Ok(bytes_reply(status, "application/json", serde_json::to_vec(&body).map_err(|_| Fail::BROKEN)?))
}

pub(super) fn body(req: &Req) -> Result<Value, Fail> {
    serde_json::from_slice::<Value>(&req.body).ok().filter(Value::is_object).ok_or(Fail::BAD)
}

fn name_of(v: &Value) -> Result<String, Fail> {
    let name = v["name"].as_str().map(str::trim).filter(|n| !n.is_empty() && n.len() <= 100).ok_or(Fail::BAD)?;
    Ok(name.to_owned())
}

fn password_of(v: &Value) -> Result<Option<String>, Fail> {
    match &v["password"] {
        Value::Null => Ok(None),
        Value::String(p) if p.chars().count() >= SHORTEST_PASSWORD && p.len() <= LONGEST_PASSWORD => Ok(Some(p.clone())),
        _ => Err(Fail::BAD),
    }
}

async fn hashed(password: String) -> Result<String, Fail> {
    tokio::task::spawn_blocking(move || hash_password(&password)).await.ok().flatten().ok_or(Fail::BROKEN)
}

fn account_name(lib: &Library, id: Id) -> String {
    lib.accounts.iter().find(|a| a.id == id).map(|a| a.name.to_string()).unwrap_or_default()
}

fn rename(app: &App, lib: &mut Library, id: Id, name: &str) {
    match lib.accounts.iter_mut().find(|a| a.id == id) {
        Some(a) => a.name = name.into(),
        None => lib.accounts.push(Account { id, name: name.into(), auto_audio: true, ..Default::default() }),
    }
    let (name, now) = (name.to_owned(), util::now());
    app.store.db.run(move |t| {
        t.execute(
            "INSERT INTO accounts (id,name,created_at,updated_at) VALUES (?1,?2,?3,?3) ON CONFLICT(id) DO UPDATE SET name=excluded.name,updated_at=excluded.updated_at",
            rusqlite::params![id, name, now],
        )
        .map(|_| ())
    });
}

fn needed(app: &App) -> bool {
    !app.tokens.read().is_claimed()
}

/// Prints the code that lets someone create the owner of a server that already had one in Plex.
pub fn announce_setup(app: &App) {
    if needed(app) {
        tracing::info!("No owner yet. Setup code: {}", app.edit.setup_code);
    }
}

pub fn setup_state(app: &Shared, req: &Req) -> R {
    reply(StatusCode::OK, json!({"needed": needed(app), "code": !req.user.admin}))
}

pub async fn setup(app: &Shared, req: &Req) -> R {
    if !needed(app) {
        return Err(Fail::FORBIDDEN);
    }
    let v = body(req)?;
    if !req.user.admin {
        if !app.edit.attempts.lock().allow(req.peer, Instant::now()) {
            return Err(Fail(StatusCode::TOO_MANY_REQUESTS));
        }
        if v["code"].as_str().map(str::trim) != Some(app.edit.setup_code.as_str()) {
            return Err(Fail::FORBIDDEN);
        }
    }
    let name = name_of(&v)?;
    let password = password_of(&v)?.ok_or(Fail::BAD)?;
    let hash = hashed(password).await?;
    {
        let mut lib = app.store.lib.write();
        if !needed(app) {
            return Err(Fail::FORBIDDEN);
        }
        rename(app, &mut lib, OWNER, &name);
        app.revoke_tokens(OWNER);
        app.save_user(LocalUser { id: OWNER, password_hash: Some(hash), admin: true, sections: None });
    }
    let token = app.issue_token(OWNER, &req.client(), &name);
    reply(StatusCode::OK, json!({"token": token}))
}

pub async fn sign_in(app: &Shared, req: &Req) -> R {
    if !app.edit.attempts.lock().allow(req.peer, Instant::now()) {
        return Err(Fail(StatusCode::TOO_MANY_REQUESTS));
    }
    let v = body(req)?;
    let (name, password) = (v["name"].as_str().ok_or(Fail::BAD)?.trim().to_owned(), v["password"].as_str().ok_or(Fail::BAD)?.to_owned());
    if password.len() > LONGEST_PASSWORD {
        return Err(Fail::DENIED);
    }
    let found = {
        let lib = app.store.lib.read();
        let tokens = app.tokens.read();
        tokens.users.values().find(|u| account_name(&lib, u.id).eq_ignore_ascii_case(&name)).and_then(|u| u.password_hash.clone().map(|h| (u.id, h)))
    };
    // An unknown name is checked against a spare hash, so that it takes as long as a wrong password.
    let right = tokio::task::spawn_blocking(move || {
        static SPARE: LazyLock<String> = LazyLock::new(|| hash_password(&util::random_token(24)).unwrap_or_default());
        let spare = SPARE.as_str();
        match found {
            Some((id, hash)) => check_password(&password, &hash).then_some(id),
            None => {
                check_password(&password, spare);
                None
            }
        }
    })
    .await
    .map_err(|_| Fail::BROKEN)?;
    let id = right.ok_or(Fail::DENIED)?;
    app.edit.attempts.lock().forget(req.peer);
    let token = app.issue_token(id, &req.client(), &name);
    reply(StatusCode::OK, json!({"token": token}))
}

pub fn sign_out(app: &Shared, req: &Req) -> R {
    if let Some(token) = req.plex("Token") {
        app.revoke_token(&token);
    }
    crate::http::empty()
}

pub fn me(app: &Shared, req: &Req) -> R {
    if req.user.id == 0 {
        return Err(Fail::DENIED);
    }
    let name = account_name(&app.store.lib.read(), req.user.id);
    reply(StatusCode::OK, json!({"id": req.user.id, "name": name, "admin": req.user.admin}))
}

fn describe(lib: &Library, u: &LocalUser) -> Value {
    json!({"id": u.id, "name": account_name(lib, u.id), "admin": u.admin, "sections": u.sections})
}

pub fn list(app: &Shared, req: &Req) -> R {
    req.admin()?;
    let lib = app.store.lib.read();
    let tokens = app.tokens.read();
    let mut users: Vec<&LocalUser> = tokens.users.values().collect();
    users.sort_by_key(|u| u.id);
    reply(StatusCode::OK, json!({"users": users.iter().map(|u| describe(&lib, u)).collect::<Vec<_>>()}))
}

fn sections_of(v: &Value) -> Result<Option<Vec<Id>>, Fail> {
    match &v["sections"] {
        Value::Null => Ok(None),
        Value::Array(list) => list.iter().map(|x| x.as_u64().and_then(|n| Id::try_from(n).ok()).ok_or(Fail::BAD)).collect::<Result<_, _>>().map(Some),
        _ => Err(Fail::BAD),
    }
}

fn taken(app: &App, lib: &Library, name: &str, but: Option<Id>) -> bool {
    app.tokens.read().users.keys().any(|id| Some(*id) != but && account_name(lib, *id).eq_ignore_ascii_case(name))
}

/// Whether an administrator other than `id` can still sign in.
fn another_admin(users: &[LocalUser], id: Id) -> bool {
    users.iter().any(|u| u.id != id && u.admin && u.password_hash.is_some())
}

fn all_users(app: &App) -> Vec<LocalUser> {
    app.tokens.read().users.values().cloned().collect()
}

pub async fn create(app: &Shared, req: &Req) -> R {
    req.admin()?;
    if needed(app) {
        return Err(Fail(StatusCode::CONFLICT));
    }
    let v = body(req)?;
    let name = name_of(&v)?;
    let sections = sections_of(&v)?;
    let password_hash = match password_of(&v)? {
        Some(p) => Some(hashed(p).await?),
        None => None,
    };
    let mut lib = app.store.lib.write();
    if taken(app, &lib, &name, None) {
        return Err(Fail(StatusCode::CONFLICT));
    }
    let id = next(&app.store.ids.account);
    rename(app, &mut lib, id, &name);
    let user = LocalUser { id, password_hash, admin: v["admin"].as_bool().unwrap_or(false), sections };
    let out = describe(&lib, &user);
    app.save_user(user);
    reply(StatusCode::CREATED, out)
}

pub async fn update(app: &Shared, req: &Req, id: Id) -> R {
    req.admin()?;
    let v = body(req)?;
    let password_hash = match password_of(&v)? {
        Some(p) => Some(hashed(p).await?),
        None => None,
    };
    let mut lib = app.store.lib.write();
    let users = all_users(app);
    let mut user = users.iter().find(|u| u.id == id).cloned().ok_or(Fail::MISSING)?;
    if let Some(admin) = v["admin"].as_bool() {
        if user.admin && !admin && (id == OWNER || !another_admin(&users, id)) {
            return Err(Fail(StatusCode::CONFLICT));
        }
        user.admin = admin;
    }
    if v.get("sections").is_some() {
        user.sections = sections_of(&v)?;
    }
    if !v["name"].is_null() {
        let name = name_of(&v)?;
        if taken(app, &lib, &name, Some(id)) {
            return Err(Fail(StatusCode::CONFLICT));
        }
        rename(app, &mut lib, id, &name);
    }
    if let Some(hash) = password_hash {
        user.password_hash = Some(hash);
        app.revoke_tokens(id);
    }
    let out = describe(&lib, &user);
    app.save_user(user);
    reply(StatusCode::OK, out)
}

/// The owner account stays: without it the server would count as unclaimed again.
pub fn delete(app: &Shared, req: &Req, id: Id) -> R {
    req.admin()?;
    let mut lib = app.store.lib.write();
    let users = all_users(app);
    let user = users.iter().find(|u| u.id == id).ok_or(Fail::MISSING)?;
    if id == OWNER || (user.admin && !another_admin(&users, id)) {
        return Err(Fail(StatusCode::CONFLICT));
    }
    app.remove_user(id);
    tokio::spawn(crate::link::disconnect_trakt(app.clone(), id));
    lib.accounts.retain(|a| a.id != id);
    app.store.db.run(move |t| t.execute("DELETE FROM accounts WHERE id=?1", [id]).map(|_| ()));
    crate::http::empty()
}

/// Remembers a client the first time it shows up, without making its request wait.
pub fn note_client(app: &Shared, req: &Req) {
    let identifier = req.client();
    if req.user.id == 0 || identifier.is_empty() || identifier.len() > 128 {
        return;
    }
    let known = app.store.lib.try_read().is_none_or(|lib| lib.devices.len() >= MOST_DEVICES || lib.devices.iter().any(|d| *d.identifier == *identifier));
    if known {
        return;
    }
    let short = |name: &str| req.plex(name).unwrap_or_default().chars().take(100).collect::<String>();
    let (name, platform) = (short("Device-Name"), short("Platform"));
    let app = app.clone();
    tokio::task::spawn_blocking(move || {
        let mut lib = app.store.lib.write();
        if lib.devices.iter().any(|d| *d.identifier == *identifier) {
            return;
        }
        let device = Device {
            id: next(&app.store.ids.device),
            identifier: identifier.as_str().into(),
            name: name.as_str().into(),
            platform: platform.as_str().into(),
            created_at: util::now(),
        };
        let (id, at) = (device.id, device.created_at);
        lib.devices.push(device);
        app.store.db.run(move |t| {
            t.execute(
                "INSERT OR REPLACE INTO devices (id,identifier,name,created_at,updated_at,platform) VALUES (?1,?2,?3,?4,?4,?5)",
                rusqlite::params![id, identifier, name, at, platform],
            )
            .map(|_| ())
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_many_tries_wait_out_the_window() {
        let mut a = Attempts::default();
        let peer: IpAddr = "10.0.0.2".parse().unwrap();
        let start = Instant::now();
        assert!((0..ATTEMPTS).all(|_| a.allow(peer, start)));
        assert!(!a.allow(peer, start));
        assert!(a.allow("10.0.0.3".parse().unwrap(), start));
        assert!(a.allow(peer, start + WINDOW));
    }

    #[test]
    fn short_passwords_are_refused() {
        assert!(password_of(&json!({"password": "1234567"})).is_err());
        assert!(password_of(&json!({"password": "12345678"})).unwrap().is_some());
        assert!(password_of(&json!({})).unwrap().is_none());
    }

    #[test]
    fn the_last_admin_is_noticed() {
        let user = |id, admin| LocalUser { id, password_hash: Some("x".into()), admin, sections: None };
        assert!(!another_admin(&[user(1, true), user(2, false)], 1));
        assert!(another_admin(&[user(1, true), user(2, true)], 1));
    }
}
