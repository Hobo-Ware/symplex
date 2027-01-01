//! Watching: tuning, `/livetv/sessions/...`, and the same streams through the universal transcoder TV apps use.

use super::api_guide::{programme, provider_name};
use super::guide::Window;
use super::live::{self, About, Info, Live, Refusal, Stage};
use super::stream::Source;
use super::{number, ready};
use crate::app::Shared;
use crate::el::El;
use crate::http::{Fail, R, Req, bytes_reply, empty};
use crate::play::{Player, TERMINATED, watched_by};
use crate::util;
use http::{Method, StatusCode};
use std::sync::Arc;

const PLAYLIST: &str = "application/vnd.apple.mpegurl";
const SESSION_PATH: &str = "/livetv/sessions/";

fn failed(req: &Req, why: &str) -> R {
    req.reply_status(StatusCode::INTERNAL_SERVER_ERROR, El::container().a("size", 0).a("message", why.to_owned()).a("status", -1))
}

fn viewer_name(req: &Req) -> String {
    let name = req.client();
    let name = if name.is_empty() { req.plex("Session-Identifier").unwrap_or_default() } else { name };
    let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).take(64).collect();
    let safe = safe.trim_start_matches('.');
    if safe.is_empty() { util::random_token(16) } else { safe.to_owned() }
}

/// The picture and sound a viewer receives, which the buffer converts to when the broadcast needs it.
fn streams(info: &Info) -> Vec<El> {
    let mut out = Vec::new();
    if !info.video_codec.is_empty() {
        out.push(
            El::new("Stream")
                .a("id", 1)
                .a("streamType", 1)
                .a("codec", "h264")
                .a("index", 0)
                .a("width", info.width)
                .a("height", info.height)
                .a("frameRate", (info.fps * 1000.0).round() / 1000.0),
        );
    }
    if !info.audio_codec.is_empty() {
        let channels = if info.audio_codec == "aac" { info.channels.min(2) } else { 2 };
        out.push(El::new("Stream").a("id", 2).a("streamType", 2).a("codec", "aac").a("index", 1).a("channels", channels).a("samplingRate", info.rate).a("selected", true));
    }
    out
}

fn session_el(live: &Live, viewer: Option<&str>) -> El {
    let about = &live.about;
    let key = format!("{SESSION_PATH}{}", live.id);
    let mut el = match &about.airing {
        Some(a) => programme(&provider_name(about.dvr), a, None, util::now()),
        None => El::new("Video").a("type", "clip").a("title", about.channel_title.clone()).non_empty("thumb", about.logo.as_deref().unwrap_or("")),
    };
    el.remove_list("Media");
    el.set("ratingKey", live.id.clone());
    el.set("key", key.clone());
    el.set("live", true);
    el.set("genuineMediaAnalysis", true);
    let mut media = El::new("Media")
        .a("id", 1)
        .a("uuid", live.id.clone())
        .a("protocol", "livetv")
        .a("container", "mpegts")
        .a("channelTitle", about.channel_title.clone())
        .a("channelIdentifier", about.key.clone())
        .a("channelVcn", about.channel_number.clone());
    if let Some(a) = &about.airing {
        media = media.a("beginsAt", a.start).a("endsAt", a.stop);
    }
    let part_key = viewer.map_or_else(|| key.clone(), |v| format!("{key}/{v}/index.m3u8"));
    let mut part = El::new("Part").a("id", 1).a("key", part_key).a("container", "mpegts");
    if let Stage::Ready(info) = live.stage() {
        let height = info.height;
        media = media
            .a("videoCodec", "h264")
            .a("audioCodec", "aac")
            .a("audioChannels", if info.audio_codec == "aac" { info.channels.min(2) } else { 2 })
            .a("width", info.width)
            .a("height", height)
            .a("bitrate", info.kbps())
            .a(
                "videoResolution",
                if height > 720 {
                    "1080"
                } else if height > 576 {
                    "720"
                } else {
                    "sd"
                },
            );
        part.add_list("Stream", streams(&info));
    }
    media.add_list("Part", vec![part]);
    el.add_list("Media", vec![media]);
    el
}

/// `POST /livetv/dvrs/{dvr}/channels/{channel}/tune`.
pub async fn tune(app: &Shared, req: &Req, dvr: &str, channel: &str) -> R {
    let dvr = number(dvr)?;
    let (about, sources) = {
        let config = app.tv.config.read();
        let lineups = config.dvr(dvr).ok_or(Fail::MISSING)?.lineups.clone();
        let listed = config.listed(app.tv.guide(app), Some(dvr));
        let found = listed
            .iter()
            .find(|l| l.key() == channel)
            .or_else(|| listed.iter().find(|l| l.channel.identifier == channel))
            .or_else(|| listed.iter().find(|l| l.station.as_ref().is_some_and(|s| s.number == channel)))
            .ok_or(Fail::MISSING)?;
        let key = found.key();
        let sources: Vec<Source> = listed.iter().filter(|l| l.key() == key).filter_map(|l| Source::of(config.device(l.device)?, &l.channel.identifier)).collect();
        let now = util::now();
        let airing = found.station.as_ref().and_then(|s| {
            let window = Window { lineups, channels: Some(vec![s.id.clone()]), from: now, to: now + 1, movie: None };
            app.tv.guide(app).window(&window, 0, 1).1.into_iter().next()
        });
        let about = About { dvr, key, channel_title: found.title(), channel_number: found.channel.identifier.clone(), logo: found.logo(), airing };
        (about, sources)
    };
    let viewer = viewer_name(req);
    match live::tune(app, &sources, about, &viewer, req.user.id, &Player::of(req)).await {
        Ok((live, viewer)) => {
            let el = El::container().a("status", 0).a("message", "");
            req.list(el, "Metadata", vec![session_el(&live, Some(&viewer))])
        }
        Err(Refusal::Busy) => failed(req, "All tuners are busy. Stop another stream or recording and try again."),
        Err(Refusal::NoSignal(why)) => failed(req, &format!("The channel could not be tuned: {why}.")),
    }
}

/// Other people's viewing is only the administrator's business.
fn visible(req: &Req, live: &Live) -> bool {
    req.user.admin || live.accounts().contains(&req.user.id)
}

async fn playlist(req: &Req, live: &Live) -> R {
    let text = tokio::fs::read_to_string(live.file("index.m3u8")).await.map_err(|_| Fail::MISSING)?;
    let query = req.get("X-Plex-Token").map_or_else(String::new, |t| format!("?X-Plex-Token={}", util::url_encode(t)));
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        out.push_str(line);
        if !line.starts_with('#') {
            out.push_str(&query);
        }
        out.push('\n');
    }
    if matches!(live.stage(), Stage::Over(_)) {
        out.push_str("#EXT-X-ENDLIST\n");
    }
    Ok(bytes_reply(StatusCode::OK, PLAYLIST, out))
}

fn is_segment(name: &str) -> bool {
    name.strip_prefix("seg").and_then(|n| n.strip_suffix(".ts")).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

async fn file(req: &Req, live: &Live, name: &str) -> R {
    if name == "index.m3u8" {
        return playlist(req, live).await;
    }
    if !is_segment(name) {
        return Err(Fail::MISSING);
    }
    let data = tokio::fs::read(live.file(name)).await.map_err(|_| Fail::MISSING)?;
    Ok(bytes_reply(StatusCode::OK, "video/MP2T", data))
}

pub fn watching(app: &Shared) -> Vec<El> {
    let names: std::collections::HashMap<_, _> = app.store.lib.read().accounts.iter().map(|a| (a.id, a.name.to_string())).collect();
    let entries = live::all(app).into_iter().flat_map(|live| {
        let kbps = if let Stage::Ready(info) = live.stage() { info.kbps() } else { 0 };
        live.viewers(|v| {
            let name = names.get(&v.account).map_or("", String::as_str);
            watched_by(session_el(&live, None), (v.account, name), &v.player, v.state, &v.id, kbps).a("sessionKey", v.number.to_string())
        })
    });
    entries.collect()
}

pub async fn sessions(app: &Shared, req: &Req, path: &[&str]) -> R {
    if req.method != Method::GET {
        return Err(Fail::MISSING);
    }
    match path {
        [] => {
            let list: Vec<El> = live::all(app).iter().filter(|l| visible(req, l)).map(|l| session_el(l, None)).collect();
            if list.is_empty() {
                return req.reply(El::container().a("size", 0));
            }
            req.list(El::container(), "Metadata", list)
        }
        [id] => {
            let live = live::get(app, id).filter(|l| visible(req, l)).ok_or(Fail::MISSING)?;
            req.list(El::container(), "Metadata", vec![session_el(&live, None)])
        }
        [id, viewer, name] => {
            let live = live::get(app, id).ok_or(Fail::MISSING)?;
            if !live.touch(viewer, req.user.id, req.user.admin) {
                return Err(Fail::MISSING);
            }
            file(req, &live, name).await
        }
        _ => Err(Fail::MISSING),
    }
}

fn conversion_name(req: &Req) -> Option<String> {
    req.get("session")
        .or_else(|| req.get("transcodeSessionId"))
        .map(str::to_owned)
        .or_else(|| req.plex("Session-Identifier"))
        .or_else(|| req.plex("Client-Identifier"))
        .filter(|s| !s.is_empty())
}

fn decision(req: &Req, live: &Live) -> R {
    let mut video = session_el(live, None);
    if let Some(media) = video.children_mut("Media").and_then(|m| m.first_mut()) {
        media.set("selected", true);
        if let Some(part) = media.children_mut("Part").and_then(|p| p.first_mut()) {
            part.set("decision", "transcode");
            part.set("selected", true);
            for s in part.children_mut("Stream").into_iter().flatten() {
                s.set("decision", "transcode");
                s.set("location", "segments-av");
            }
        }
    }
    let el = El::container()
        .a("identifier", crate::app::LIBRARY_ID)
        .a("directPlayDecisionCode", 3000)
        .a("directPlayDecisionText", "A live broadcast is played through the server's buffer.")
        .a("generalDecisionCode", 1001)
        .a("generalDecisionText", "Playing the broadcast as it is will not work, converting it will.")
        .a("transcodeDecisionCode", 1001)
        .a("transcodeDecisionText", "Playing the broadcast as it is will not work, converting it will.");
    req.list(el, "Metadata", vec![video])
}

fn master(req: &Req, live: &Arc<Live>, session: &str) -> R {
    let Stage::Ready(info) = live.stage() else { return Err(Fail::MISSING) };
    let query = req.get("X-Plex-Token").map_or_else(String::new, |t| format!("?X-Plex-Token={}", util::url_encode(t)));
    let resolution = if info.width > 0 { format!(",RESOLUTION={}x{}", info.width, info.height) } else { String::new() };
    let body = format!("#EXTM3U\n#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH={}{resolution}\nsession/{}/base/index.m3u8{query}\n", info.kbps() * 1000, util::url_encode(session));
    Ok(bytes_reply(StatusCode::OK, PLAYLIST, body))
}

/// Takes the universal transcoder requests that are about a live session, and leaves the rest alone.
pub async fn universal(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    if let ["session", key, "base", name] = path {
        let live = live::by_session(app, key)?;
        if !live.touch(key, req.user.id, req.user.admin) {
            return Some(Err(Fail::MISSING));
        }
        return Some(file(req, &live, name).await);
    }
    if let ["ping" | "stop"] = path {
        let name = conversion_name(req)?;
        let live = live::by_session(app, &name)?;
        if path == ["stop"] {
            live::leave(app, &name, req.user.id, None);
        } else {
            live.touch(&name, req.user.id, req.user.admin);
        }
        return Some(empty());
    }
    let id = req.get("path")?.split_once(SESSION_PATH)?.1.split(['/', '?']).next()?.to_owned();
    ready(app).await;
    Some((|| {
        let live = live::get(app, &id).ok_or(Fail::MISSING)?;
        let session = conversion_name(req).ok_or(Fail::BAD)?;
        match path {
            ["decision"] => decision(req, &live),
            ["start.m3u8"] => {
                live::adopt(&live, &viewer_name(req), req.user.id, &Player::of(req), &session);
                master(req, &live, &session)
            }
            _ => Err(Fail::BAD),
        }
    })())
}

/// Playback reports keep a viewer's channel open, and `stopped` gives the tuner back. Reports about anything else are left alone.
pub fn timeline(app: &Shared, req: &Req) -> Option<R> {
    let name = viewer_name(req);
    let named = || ["key", "ratingKey"].iter().filter_map(|k| req.get(k)).filter_map(|v| v.strip_prefix(SESSION_PATH).unwrap_or(v).split('/').next());
    if let Some(reason) = named().find_map(|id| live::dismissal(app, id, &name, req.user.id)) {
        return Some(req.reply(El::container().a("size", 0).a("terminationCode", TERMINATED).a("terminationText", reason)));
    }
    let id = named().find_map(|id| live::get(app, id).map(|l| l.id.clone()))?;
    if req.get("state") == Some("stopped") {
        live::leave(app, &name, req.user.id, None);
    } else if let Some(live) = live::get(app, &id) {
        live.touch(&name, req.user.id, false);
        live.report(&name, req.user.id, if req.get("state") == Some("paused") { "paused" } else { "playing" });
    }
    Some(req.reply(El::container().a("size", 0)))
}
