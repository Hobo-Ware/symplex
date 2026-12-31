//! Turns a transcode request into the file it names and the decision for it.

use super::decide::{self, Action, Decision, Facts, Protocol, SubtitleMode, Wish};
use super::library::{self, Source};
use super::profile;
use crate::app::App;
use crate::auth::is_private;
use crate::http::{Fail, Req};
use crate::model::*;

pub struct Asked {
    pub source: Source,
    pub wish: Wish,
    pub decision: Decision,
    /// Names the conversion session of this request.
    pub session: String,
    pub subtitle: Option<Stream>,
    /// Seconds into the file where playback starts.
    pub offset: f64,
}

fn text<'a>(req: &'a Req, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|n| req.get(n)).filter(|v| !v.is_empty())
}

fn number(req: &Req, names: &[&str]) -> Option<i64> {
    text(req, names).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.0).map(|v| v as i64)
}

fn switch(req: &Req, name: &str, unset: bool) -> bool {
    req.get(name).map_or(unset, |v| matches!(v, "1" | "true"))
}

fn setting(app: &App, id: &str, unset: bool) -> bool {
    app.prefs.raw(id).map_or(unset, |v| matches!(v.as_str(), "1" | "true"))
}

pub fn client_name(req: &Req) -> String {
    req.plex("Client-Profile-Name").or_else(|| req.plex("Platform")).unwrap_or_default()
}

pub fn wish(app: &App, req: &Req, protocol: Protocol, direct_play_unset: bool) -> Wish {
    let remote = matches!(req.get("location"), Some("wan" | "cellular")) || !is_private(req.peer);
    let size = text(req, &["videoResolution"]).and_then(|r| r.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    let limit = app.prefs.int("WanPerStreamMaxUploadRate");
    Wish {
        protocol,
        direct_play: switch(req, "directPlay", direct_play_unset),
        direct_stream: switch(req, "directStream", true),
        direct_stream_audio: switch(req, "directStreamAudio", true),
        subtitles: match req.get("subtitles") {
            Some("burn") => SubtitleMode::Burn,
            Some("embedded") => SubtitleMode::Embedded,
            Some("segmented") => SubtitleMode::Segmented,
            Some("sidecar") => SubtitleMode::Sidecar,
            Some("none") => SubtitleMode::None,
            _ => SubtitleMode::Auto,
        },
        width: size.map(|s| s.0),
        height: size.map(|s| s.1),
        bitrate: [number(req, &["videoBitrate", "maxVideoBitrate"]), number(req, &["peakBitrate"])].into_iter().flatten().min(),
        remote_limit: (remote && limit > 0).then_some(limit),
        remote,
        channels: number(req, &["audioChannelCount", "maxAudioChannels"]),
        audio_bitrate: number(req, &["musicBitrate", "audioBitrate", "maxAudioBitrate"]),
        audio_boost: number(req, &["audioBoost"]).unwrap_or(100),
        subtitle_size: number(req, &["subtitleSize"]).unwrap_or(100).clamp(25, 400),
        hevc_allowed: setting(app, "TranscoderHEVCEncoding", false),
        tone_mapping: setting(app, "TranscoderToneMapping", true),
        remux_only: setting(app, "TranscoderCanOnlyRemuxVideo", false),
        offline: req.path == super::downloads::PATH,
    }
}

/// The id in a `path` parameter, which may be a key or a full address of this server.
pub fn item_id(path: &str) -> Option<Id> {
    let rest = &path[path.find("/library/metadata/")? + "/library/metadata/".len()..];
    rest.split(['/', '?', ',']).next()?.parse().ok()
}

/// The part of a player's session id that sessions are filed under.
pub fn tidy_session(named: &str) -> String {
    named.chars().filter(|c| !c.is_control() && !matches!(c, '/' | '\\')).take(128).collect()
}

fn session_key(req: &Req) -> String {
    let named = text(req, &["transcodeSessionId", "session", "X-Plex-Session-Identifier"]).map(str::to_owned);
    let key = named.or_else(|| req.plex("Session-Identifier")).unwrap_or_else(|| req.client());
    let key = tidy_session(&key);
    if key.is_empty() || key.starts_with('.') { crate::util::random_token(24) } else { key }
}

pub fn ask(app: &App, req: &Req, protocol: Protocol, direct_play_unset: bool) -> Result<Asked, Fail> {
    let id = req.get("path").and_then(item_id).ok_or(Fail::BAD)?;
    let index = |name: &str| req.num::<i64>(name).map_or(0, |n| n.clamp(0, 1000) as usize);
    let source = library::by_item(app, req, id, index("mediaIndex"), index("partIndex")).map_err(|_| Fail::BAD)?;
    let wish = wish(app, req, protocol, direct_play_unset);
    let extra = req.plex("Client-Profile-Extra").unwrap_or_default();
    let profile = profile::of(&client_name(req), &extra);
    let (audio_id, subtitle_id) = library::selected_streams(app, req.user.id, &source.part);
    let audio_id = req.num("audioStreamID").or(audio_id);
    let subtitle_id = req.num("subtitleStreamID").or(subtitle_id);
    let find = |id: Option<Id>, kind: u8| source.part.streams.iter().find(|s| Some(s.id) == id && s.kind == kind).cloned();
    let (audio, subtitle) = (find(audio_id, 2), find(subtitle_id, 3));
    let video = source.part.streams.iter().find(|s| s.kind == 1).filter(|_| source.kind != kind::TRACK);
    let facts = Facts { source: &source, video, audio: audio.as_ref(), subtitle: subtitle.as_ref() };
    let mut decision = decide::decide(&facts, &wish, &profile);
    let session = session_key(req);
    let limit = app.prefs.int("TranscodeCountLimit");
    let encodes = decision.conversion.as_ref().is_some_and(|c| c.video.as_ref().is_some_and(|v| v.action == Action::Encode));
    let on_processor = app.prefs.int("_CPU-TranscodeCountLimit");
    let uses_chip = app.prefs.flag("HardwareAcceleratedCodecs") && super::hardware::is_working();
    let full = limit > 0 && app.play.engine.video_encodes(&session) as i64 >= limit;
    let processor_full = on_processor > 0 && !uses_chip && app.play.engine.processor_encodes(&session) as i64 >= on_processor;
    if encodes && (full || processor_full) {
        decision.conversion = None;
        decision.conversion_refusal = Some("the server is already converting as many videos as it allows".into());
    }
    let offset = req.num::<f64>("offset").filter(|o| o.is_finite() && *o > 0.0).unwrap_or(0.0);
    Ok(Asked { source, wish, decision, session, subtitle, offset })
}
