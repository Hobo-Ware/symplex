//! Who is playing what: timeline reports, watch progress and `/status/sessions`.

use super::engine::{self, Session};
use super::{notify, reply};
use crate::app::Shared;
use crate::auth::is_private;
use crate::el::{El, V};
use crate::http::{Fail, R, Req, empty};
use crate::link as signals;
use crate::model::*;
use crate::render::View;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Players report every ten seconds, paused or not, so one this quiet is gone.
const FORGOTTEN: Duration = Duration::from_secs(300);
/// Plex keeps no resume point for the first minute.
const RESUME_FROM: i64 = 60_000;
/// Percent of a video that counts as watched when the setting is unset.
const WATCHED_PERCENT: i64 = 90;
pub const TERMINATED: i64 = 2006;
const MOST_PLAYERS: usize = 256;

/// What earlier reports of one playback have shown.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Seen {
    below_end: bool,
    resumable: bool,
    counted: bool,
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Ignore,
    /// Carries the new resume point, or nothing to clear it.
    Progress(Option<i64>),
    Complete {
        first: bool,
    },
}

/// Plex's rules, as its answers show them. A playback first heard of past the end never counts.
fn judge(seen: &mut Seen, time: i64, duration: i64, watched_at: i64) -> Verdict {
    if seen.counted {
        return Verdict::Complete { first: false };
    }
    if duration <= 0 {
        return Verdict::Ignore;
    }
    if time >= watched_at {
        if !seen.below_end {
            return Verdict::Ignore;
        }
        seen.counted = true;
        return Verdict::Complete { first: true };
    }
    seen.below_end = true;
    if time < RESUME_FROM {
        return if seen.resumable { Verdict::Progress(None) } else { Verdict::Ignore };
    }
    seen.resumable = true;
    Verdict::Progress(Some(time))
}

/// Music counts from half way, video from the percentage in the settings.
fn watched_at(kind: u8, duration: i64, percent: i64) -> i64 {
    let percent = match kind {
        kind::TRACK => 50,
        _ if (1..=100).contains(&percent) => percent,
        _ => WATCHED_PERCENT,
    };
    duration.saturating_mul(percent) / 100
}

#[derive(Clone)]
pub struct Player {
    address: IpAddr,
    identifier: String,
    fields: Vec<(&'static str, String)>,
}

impl Player {
    pub fn of(req: &Req) -> Player {
        let header = |name: &str| req.plex(name).unwrap_or_default();
        let platform = header("Platform");
        let profile = match header("Client-Profile-Name") {
            name if !name.is_empty() => name,
            _ if matches!(platform.as_str(), "Chrome" | "Firefox" | "Safari" | "Microsoft Edge" | "Opera") => "Web".into(),
            _ => "Generic".into(),
        };
        let title = Some(header("Device-Name")).filter(|n| !n.is_empty()).unwrap_or_else(|| header("Device"));
        let fields = [
            ("device", header("Device")),
            ("model", header("Model")),
            ("platform", platform),
            ("platformVersion", header("Platform-Version")),
            ("product", header("Product")),
            ("profile", profile),
            ("title", title),
            ("version", header("Version")),
        ];
        Player { address: req.peer, identifier: req.client(), fields: fields.into_iter().filter(|(_, v)| !v.is_empty()).collect() }
    }

    fn local(&self) -> bool {
        is_private(self.address)
    }
}

#[derive(Clone)]
struct Playing {
    id: String,
    number: u32,
    account: Id,
    item: Id,
    state: &'static str,
    time: i64,
    queue_item: Option<i64>,
    /// The `key` the player named, echoed in notifications.
    key: String,
    player: Player,
    seen: Seen,
    ended: Option<String>,
    heard: Instant,
    told: Told,
}

/// What webhooks and Trakt last heard about a playback.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Told {
    #[default]
    Nothing,
    Playing,
    Paused,
}

fn news(told: &mut Told, state: &str) -> Option<signals::Playing> {
    let (next, news) = match (*told, state) {
        (Told::Nothing, "playing") => (Told::Playing, signals::Playing::Started),
        (Told::Paused, "playing") => (Told::Playing, signals::Playing::Resumed),
        (Told::Playing, "paused") => (Told::Paused, signals::Playing::Paused),
        (Told::Playing | Told::Paused, "stopped") => (Told::Nothing, signals::Playing::Stopped),
        _ => return None,
    };
    *told = next;
    Some(news)
}

fn signal(app: &Shared, p: &Playing, what: signals::Playing) {
    let title = p.player.fields.iter().find(|(name, _)| *name == "title").map(|(_, v)| v.clone()).unwrap_or_default();
    let player = signals::Player { id: p.player.identifier.clone(), title, address: p.player.address.to_string(), local: p.player.local() };
    app.signal(signals::Signal::Playback { what, account: p.account, item: p.item, offset: p.time, player });
}

/// Players that vanish never say so themselves.
pub async fn watch_for_silence(app: Shared) {
    loop {
        tokio::time::sleep(FORGOTTEN / 5).await;
        for mut gone in app.play.sessions.forget() {
            if let Some(what) = news(&mut gone.told, "stopped") {
                signal(&app, &gone, what);
            }
        }
    }
}

#[derive(Default)]
struct Inner {
    playing: Vec<Playing>,
    last: u32,
    /// Whose each recent session number was, so a notification about an ended one still finds its owner.
    owners: VecDeque<(u32, Id)>,
}

#[derive(Default)]
pub struct Sessions(Mutex<Inner>);

impl Sessions {
    /// Files a report under its playback and returns how that now stands.
    fn report(&self, id: &str, account: Id, item: Id, change: impl FnOnce(&mut Playing), player: Player) -> Playing {
        let Inner { playing: list, last, owners } = &mut *self.0.lock();
        let found = list.iter().position(|p| p.id == id && p.account == account && p.item == item);
        let index = found.unwrap_or_else(|| {
            list.retain(|p| !(p.id == id && p.account == account));
            if list.len() >= MOST_PLAYERS {
                list.remove(0);
            }
            *last += 1;
            owners.push_back((*last, account));
            if owners.len() > MOST_PLAYERS {
                owners.pop_front();
            }
            let seen = Seen::default();
            list.push(Playing {
                id: id.to_owned(),
                number: *last,
                account,
                item,
                state: "stopped",
                time: 0,
                queue_item: None,
                key: String::new(),
                player: player.clone(),
                seen,
                ended: None,
                heard: Instant::now(),
                told: Told::Nothing,
            });
            list.len() - 1
        });
        let playing = &mut list[index];
        playing.player = player;
        playing.heard = Instant::now();
        change(playing);
        let now = playing.clone();
        if now.state == "stopped" && now.ended.is_none() {
            list.remove(index);
        }
        now
    }

    pub fn owner(&self, number: u32) -> Option<Id> {
        self.0.lock().owners.iter().find(|(n, _)| *n == number).map(|(_, account)| *account)
    }

    fn current(&self) -> Vec<Playing> {
        self.0.lock().playing.iter().filter(|p| p.ended.is_none() && p.heard.elapsed() < FORGOTTEN).cloned().collect()
    }

    fn forget(&self) -> Vec<Playing> {
        self.0.lock().playing.extract_if(.., |p| p.heard.elapsed() >= FORGOTTEN).collect()
    }

    fn end(&self, id: &str, reason: &str) -> Option<Playing> {
        let list = &mut self.0.lock().playing;
        let playing = list.iter_mut().find(|p| p.id == id && p.ended.is_none())?;
        playing.ended = Some(reason.to_owned());
        Some(playing.clone())
    }
}

/// The conversion feeding a playback, if it is being converted.
fn conversion(app: &Shared, playing: &Playing) -> Option<Arc<Session>> {
    let engine = &app.play.engine;
    let own = |s: &Arc<Session>| s.spec.account == playing.account && s.spec.item == playing.item;
    let by_client = || engine.all().into_iter().find(|s| own(s) && s.spec.client == playing.player.identifier);
    engine.get(&playing.id).filter(own).or_else(by_client)
}

fn announce(app: &Shared, playing: &Playing, state: &str, conversion: Option<&Arc<Session>>) {
    let mut note = serde_json::json!({
        "sessionKey": playing.number.to_string(),
        "clientIdentifier": playing.player.identifier,
        "guid": "",
        "ratingKey": playing.item.to_string(),
        "url": "",
        "key": playing.key,
        "viewOffset": playing.time,
        "state": state,
    });
    if let Some(queue_item) = playing.queue_item {
        note["playQueueItemID"] = queue_item.into();
    }
    if let Some(session) = conversion {
        note["transcodeSession"] = session.spec.key.clone().into();
    }
    app.emit("playing", serde_json::json!({ "NotificationContainer": { "type": "playing", "size": 1, "PlaySessionStateNotification": [note] } }));
}

fn bandwidth(session: &Session) -> i64 {
    let c = &session.spec.conversion;
    c.video.as_ref().map_or(0, |v| v.kbps) + c.audio.as_ref().map_or(0, |a| a.kbps)
}

fn playable(kind: u8) -> bool {
    matches!(kind, kind::MOVIE | kind::EPISODE | kind::TRACK | kind::CLIP)
}

/// Writes down what a report means for the person's watch state and says which of Plex's words describes it.
fn record(app: &Shared, account: Id, item: Id, verdict: &Verdict, client: &str) -> &'static str {
    let (first, offset) = match verdict {
        Verdict::Ignore => return "ignore",
        Verdict::Complete { first: false } => return "complete",
        Verdict::Complete { first: true } => (true, None),
        Verdict::Progress(offset) => (false, *offset),
    };
    let now = crate::util::now();
    let mut lib = app.store.lib.write();
    let track = lib.items.get(&item).is_some_and(|i| i.kind == kind::TRACK);
    app.store.set_watch(&mut lib, account, item, |w| {
        w.last_viewed_at = Some(now);
        w.offset = if track { 0 } else { offset.unwrap_or(0) };
        if first {
            w.count += 1;
            w.extra.remove("pv:dismissedAt");
        }
    });
    if first {
        let device = lib.devices.iter().find(|d| *d.identifier == *client).map(|d| d.id);
        app.store.add_view(&mut lib, account, item, device, now);
        "complete"
    } else {
        "progress"
    }
}

pub fn timeline(app: &Shared, req: &Req) -> R {
    let state = match req.get("state") {
        Some("playing") => "playing",
        Some("paused") => "paused",
        Some("buffering") => "buffering",
        Some("stopped") => "stopped",
        _ => return Err(Fail::BAD),
    };
    let time = req.get("time").map(|t| t.parse::<i64>().map(|t| t.max(0))).transpose().map_err(|_| Fail::BAD)?;
    let Some(rating_key) = req.get("ratingKey").filter(|k| !k.is_empty()) else {
        return req.reply(El::container().a("size", 0).a("playbackState", "ignore"));
    };
    let item: Id = rating_key.parse().map_err(|_| Fail::MISSING)?;
    let kind = {
        let lib = app.store.lib.read();
        lib.items.get(&item).filter(|i| crate::edit::may_see(&lib, i, &req.user)).ok_or(Fail::MISSING)?.kind
    };
    let client = req.client();
    let id = req.plex("Session-Identifier").filter(|s| !s.is_empty()).unwrap_or_else(|| client.clone());
    let duration = req.num::<i64>("duration").unwrap_or(0);
    let limit = watched_at(kind, duration, app.prefs.int("LibraryVideoPlayedThreshold"));
    let mut verdict = Verdict::Ignore;
    let mut happened = None;
    let playing = app.play.sessions.report(
        &id,
        req.user.id,
        item,
        |p| {
            p.state = state;
            p.key = req.get("key").unwrap_or("").to_owned();
            p.queue_item = req.num("playQueueItemID").or(p.queue_item);
            happened = news(&mut p.told, state);
            if let Some(time) = time {
                p.time = time;
                if playable(kind) && p.ended.is_none() {
                    verdict = judge(&mut p.seen, time, duration, limit);
                }
            }
        },
        Player::of(req),
    );
    let word = record(app, req.user.id, item, &verdict, &client);
    if let Some(what) = happened {
        signal(app, &playing, what);
    }
    if verdict == (Verdict::Complete { first: true }) {
        signal(app, &playing, signals::Playing::Watched);
    }
    let conversion = conversion(app, &playing);
    announce(app, &playing, state, conversion.as_ref());

    let (skips, count, offset) = {
        let lib = app.store.lib.read();
        let watch = lib.items.get(&item).and_then(|i| lib.watch(req.user.id, i));
        watch.map_or((0, 0, 0), |w| (w.skip_count, w.count, w.offset))
    };
    let offset = match verdict {
        Verdict::Progress(Some(at)) => at,
        _ if offset > 0 => offset,
        _ => -1,
    };
    let mut el = El::container().a("size", 0).a("playbackState", word).a("skipCount", skips).a("viewCount", count).a("viewOffset", offset);
    if let Some(reason) = &playing.ended {
        el = el.a("terminationCode", TERMINATED).a("terminationText", reason.clone());
    }
    if let Some(session) = conversion {
        session.touch();
        if state == "stopped" {
            engine::stop(app, &session.spec.key);
        } else {
            let resolution = session.spec.conversion.video.as_ref().map_or_else(String::new, |v| format!("{}p", v.height));
            let used = El::new("Bandwidth").a("time", 0).a("bandwidth", bandwidth(&session)).a("resolution", resolution);
            el.set("size", 2);
            el.add_list("Bandwidths", vec![El::new("Bandwidths").list("Bandwidth", vec![used])]);
            el.add_list("TranscodeSession", vec![notify::describe(&session)]);
        }
    }
    req.reply(el)
}

/// `/:/progress`: moves the resume point and nothing else.
pub fn progress(app: &Shared, req: &Req) -> R {
    let key = req.need("key")?;
    req.need("identifier")?;
    // Plex answers 500, not 400, when the time is missing.
    let time: i64 = req.get("time").and_then(|t| t.parse().ok()).ok_or(Fail::BROKEN)?;
    let Ok(item) = key.rsplit('/').next().unwrap_or(key).parse::<Id>() else { return empty() };
    let mut lib = app.store.lib.write();
    let known = lib.items.get(&item).is_some_and(|i| playable(i.kind) && i.kind != kind::TRACK && crate::edit::may_see(&lib, i, &req.user));
    if known && time >= RESUME_FROM {
        app.store.set_watch(&mut lib, req.user.id, item, |w| {
            w.offset = time;
            w.last_viewed_at = Some(crate::util::now());
        });
    }
    empty()
}

fn flag_selected(video: &mut El) {
    let Some(first) = video.children_mut("Media").and_then(|m| m.first_mut()) else { return };
    first.set("selected", true);
    for part in first.children_mut("Part").into_iter().flatten().take(1) {
        part.set("selected", true);
        part.set("decision", "directplay");
    }
}

fn entry(app: &Shared, playing: &Playing) -> Option<El> {
    let conversion = conversion(app, playing);
    let lib = app.store.lib.read();
    let item = lib.items.get(&playing.item)?;
    let mut video = View::detail(&lib, playing.account).item(item);
    video.set("viewOffset", playing.time);
    video.set("sessionKey", playing.number.to_string());
    let mut kbps = item.media().first().and_then(|m| m.bitrate).map_or(0, |b| b / 1000);
    match &conversion {
        Some(session) => {
            kbps = bandwidth(session);
            let part = session.spec.part;
            let holds_part = |m: &El| m.children("Part").iter().any(|p| matches!(p.get("id"), Some(V::I(i)) if *i == i64::from(part)));
            if let Some(medias) = video.children_mut("Media") {
                if let Some(chosen) = medias.iter().find(|m| holds_part(m)).map(|m| reply::converted_media(m, &session.spec.conversion, part)) {
                    *medias = vec![chosen];
                }
            }
        }
        None => flag_selected(&mut video),
    }
    let name = lib.accounts.iter().find(|a| a.id == playing.account).map(|a| a.name.to_string()).unwrap_or_default();
    let mut video = watched_by(video, (playing.account, &name), &playing.player, playing.state, &playing.id, kbps);
    if let Some(found) = conversion {
        video = video.json_object("TranscodeSession", notify::describe(&found));
    }
    Some(video)
}

pub fn watched_by(video: El, (account, name): (Id, &str), player: &Player, state: &str, session: &str, kbps: i64) -> El {
    let user = El::new("User").a("id", account.to_string()).non_empty("title", name);
    let local = player.local();
    let mut on = El::new("Player").a("address", player.address.to_string()).a("machineIdentifier", player.identifier.clone());
    for (field, value) in &player.fields {
        on = on.a(field, value.clone());
    }
    let on = on.a("state", state.to_owned()).a("local", local).a("relayed", false).a("secure", false).a("userID", i64::from(account));
    let session = El::new("Session").a("id", session.to_owned()).a("bandwidth", kbps).a("location", if local { "lan" } else { "wan" });
    video.json_object("User", user).json_object("Player", on).json_object("Session", session)
}

fn owner_only(req: &Req) -> Result<(), Fail> {
    if req.user.admin { Ok(()) } else { Err(Fail::DENIED) }
}

pub fn status(app: &Shared, req: &Req) -> R {
    owner_only(req)?;
    let mut entries: Vec<El> = app.play.sessions.current().iter().filter_map(|p| entry(app, p)).collect();
    entries.extend(crate::tv::watching(app));
    if entries.is_empty() {
        return req.reply(El::container().a("size", 0));
    }
    req.list(El::container(), "Metadata", entries)
}

pub fn terminate(app: &Shared, req: &Req) -> R {
    let id = req.get("sessionId").filter(|s| !s.is_empty()).ok_or(Fail::BAD)?;
    owner_only(req)?;
    let reason = req.get("reason").filter(|r| !r.is_empty()).unwrap_or("The server owner stopped this playback.");
    if crate::tv::stop_watching(app, id, reason) {
        return empty();
    }
    let playing = app.play.sessions.end(id, reason).ok_or(Fail::MISSING)?;
    let conversion = conversion(app, &playing);
    announce(app, &playing, "stopped", conversion.as_ref());
    if let Some(session) = conversion {
        engine::stop(app, &session.spec.key);
    }
    empty()
}

pub fn conversions(app: &Shared, req: &Req, key: Option<&str>) -> R {
    owner_only(req)?;
    let found = match key {
        Some(key) => vec![app.play.engine.get(key).ok_or(Fail::MISSING)?],
        None => app.play.engine.all(),
    };
    let list = found.iter().map(|s| {
        let mut el = notify::describe(s);
        el.set("key", s.spec.key.clone());
        el
    });
    req.list(El::container(), "TranscodeSession", list.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(times: &[i64]) -> (Vec<Verdict>, Seen) {
        let mut seen = Seen::default();
        let out = times.iter().map(|t| judge(&mut seen, *t, 120_000, 108_000)).collect();
        (out, seen)
    }

    #[test]
    fn the_first_minute_is_not_a_resume_point() {
        use Verdict::*;
        assert_eq!(play(&[1_000, 70_000, 30_000, 75_000]).0, [Ignore, Progress(Some(70_000)), Progress(None), Progress(Some(75_000))]);
    }

    #[test]
    fn a_playback_counts_once_and_only_after_being_seen_before_the_end() {
        use Verdict::*;
        assert_eq!(play(&[112_000, 114_000]).0, [Ignore, Ignore]);
        assert_eq!(play(&[10_000, 112_000, 113_000, 5_000]).0, [Ignore, Complete { first: true }, Complete { first: false }, Complete { first: false }]);
        assert_eq!(judge(&mut Seen::default(), 70_000, 0, 0), Ignore);
    }

    #[test]
    fn listeners_hear_each_change_once() {
        use signals::Playing::*;
        let mut told = Told::Nothing;
        let heard: Vec<_> =
            ["buffering", "playing", "playing", "buffering", "paused", "paused", "playing", "stopped", "stopped"].iter().filter_map(|s| news(&mut told, s)).collect();
        assert_eq!(heard, [Started, Paused, Resumed, Stopped]);
    }

    #[test]
    fn music_counts_from_half_way() {
        assert_eq!(watched_at(kind::TRACK, 200_000, 90), 100_000);
        assert_eq!(watched_at(kind::MOVIE, 200_000, 0), 180_000);
        assert_eq!(watched_at(kind::MOVIE, 200_000, 75), 150_000);
    }
}
