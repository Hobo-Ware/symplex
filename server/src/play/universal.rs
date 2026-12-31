//! `/{video,music,photo}/:/transcode/universal/…`: the decision, the start of a conversion and the files of its session.

use super::ask::{self, Asked};
use super::decide::{Action, Protocol, SubtitleAction};
use super::engine::{self, BurnSource, Session, Sidecar, Spec};
use super::files;
use super::layout::{self, Layout};
use super::library::Source;
use super::playlist::{self, Manifest, Master, Rendition};
use super::{burn, command, fmp4, hardware, reply, streams, subs};
use crate::app::Shared;
use crate::http::{Fail, R, Req, Response, bytes_reply, empty};
use crate::model::Stream;
use axum::body::Body;
use futures_util::StreamExt;
use http::{HeaderValue, StatusCode, header};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::io::ReaderStream;

const PLAYLIST_TYPE: &str = "application/vnd.apple.mpegurl";
const CHUNK: usize = 64 * 1024;
/// From the request arriving: as long as a segment is waited for.
const FIRST_OUTPUT: Duration = Duration::from_secs(40);
/// What ffmpeg still gets when preparing the stream used up most of the time, as reading subtitles out of a large file can.
const LEAST_FIRST_OUTPUT: Duration = Duration::from_secs(12);
/// A stream that is wanted but gets nothing for this long has a stuck ffmpeg behind it.
const SILENT_STREAM: Duration = Duration::from_secs(60);

fn protocol(req: &Req, extension: &str) -> Protocol {
    match (extension, req.get("protocol")) {
        ("m3u8", _) | ("", Some("hls")) => Protocol::Hls,
        ("mpd", _) | ("", Some("dash")) => Protocol::Dash,
        _ => Protocol::Http,
    }
}

fn setting_on(app: &Shared, id: &str) -> bool {
    app.prefs.raw(id).is_none_or(|v| !matches!(v.as_str(), "0" | "false"))
}

/// x264 preset and quality level behind each choice of the "Transcoder quality" setting.
fn quality(choice: i64) -> (&'static str, u8) {
    match choice {
        1 => ("superfast", 23),
        2 => ("faster", 21),
        3 => ("medium", 19),
        _ => ("veryfast", 23),
    }
}

/// None for a track with nothing readable in it: the film then plays without it.
async fn text_cues(app: &Shared, source: &Source, stream: &Stream) -> Option<Vec<subs::Cue>> {
    let cues = streams::cues(app, source, stream).await.ok().filter(|c| !c.is_empty());
    if cues.is_none() {
        tracing::warn!("subtitle stream {} of item {} has nothing readable, playing without it", stream.id, source.item);
    }
    cues
}

fn subtitle_name(stream: &Stream) -> (String, String) {
    let language = stream.language.to_string();
    let name = stream.extra.get("ma:title").map_or_else(|| if language.is_empty() { "Subtitles".into() } else { language.clone() }, str::to_owned);
    (language, name)
}

pub async fn spec(app: &Shared, req: &Req, asked: &Asked) -> Result<Spec, Fail> {
    let source = &asked.source;
    let mut conversion = asked.decision.conversion.clone().ok_or(Fail::BAD)?;
    let input = app.real_path(&source.part.file);
    if !input.is_file() {
        return Err(Fail::MISSING);
    }
    let duration = match source.part.duration.or(source.media.duration).filter(|d| *d > 0) {
        Some(ms) => ms as f64 / 1000.0,
        None => layout::probe_duration(&input).await.ok_or(Fail::BROKEN)?,
    };
    let copied = conversion.video.as_ref().is_some_and(|v| v.action == Action::Copy);
    // ffmpeg seeks Theora to frames it cannot decode, which comes out as a green picture.
    let rough = conversion.video.as_ref().is_some_and(|v| v.action == Action::Encode && v.source_codec == "theora");
    let copied = copied && conversion.protocol != Protocol::Http;
    let keyframes = match copied || rough {
        true => Some(layout::keyframe_times(app, &input, &source.part.hash, duration).await.ok_or(Fail::BROKEN)?),
        false => None,
    };
    let layout = match &keyframes {
        Some(times) if copied => Layout::keyframes(times, duration),
        _ => Layout::even(duration),
    };
    let encoded = conversion.video.as_ref().is_some_and(|v| v.action == Action::Encode);
    let (video_start, picture_end) = match encoded {
        true => tokio::join!(layout::first_video_time(&input), layout::last_video_time(&input, duration)),
        // A file cut short keeps the index of the whole film, which would list segments that cannot exist.
        false if copied => (0.0, layout::last_video_time(&input, duration).await),
        false => (0.0, None),
    };
    let layout = match picture_end {
        Some(end) => layout.until_picture_ends(end),
        None => layout,
    };
    let (mut burn_source, mut sidecar) = (None, None);
    let chosen = asked.subtitle.as_ref().zip(conversion.subtitle.as_ref().map(|s| s.action));
    match chosen {
        Some((stream, SubtitleAction::Burn)) => {
            if let Some(v) = &conversion.video {
                burn_source = if subs::is_text_codec(&stream.codec) {
                    if !burn::available() {
                        return Err(Fail::BROKEN);
                    }
                    let cues = text_cues(app, source, stream).await;
                    cues.map(|cues| BurnSource::Text(burn::TextTrack::new(stream.id, cues, v.width, v.height, asked.wish.subtitle_size)))
                } else {
                    Some(match stream.index {
                        Some(index) => BurnSource::Picture { file: None, index },
                        None => BurnSource::Picture { file: Some(streams::external_file(app, source.kind, &source.guid, &stream.url).ok_or(Fail::MISSING)?), index: 0 },
                    })
                };
            }
        }
        Some((stream, SubtitleAction::Segmented)) => {
            if let Some(cues) = text_cues(app, source, stream).await {
                let body = String::from_utf8_lossy(&subs::write(&cues, subs::Format::Vtt).into_bytes()).into_owned();
                let body = body.replacen("WEBVTT\n", "WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000\n", 1);
                let (language, name) = subtitle_name(stream);
                sidecar = Some(Sidecar { language, name, stream: stream.id, vtt: body });
            }
        }
        _ => {}
    }
    let (preset, crf) = quality(app.prefs.int("TranscoderQuality"));
    let encodes = conversion.video.as_ref().filter(|v| v.action == Action::Encode);
    let accel = match encodes {
        Some(v) if setting_on(app, "HardwareAcceleratedCodecs") => hardware::detect(v.codec == "hevc").await,
        _ => hardware::Accel::Software,
    };
    let hlg = source.part.streams.iter().any(|s| s.kind == 1 && s.extra.get("ma:colorTrc") == Some("arib-std-b67"));
    if let Some(s) = conversion.subtitle.as_mut().filter(|s| s.action == SubtitleAction::Embed && s.index.is_none()) {
        s.action = SubtitleAction::Sidecar;
    }
    let buffer = app.prefs.int("TranscoderThrottleBuffer");
    Ok(Spec {
        key: asked.session.clone(),
        account: req.user.id,
        client: req.client(),
        item: source.item,
        part: source.part.id,
        input,
        video_start,
        keyframes,
        conversion,
        layout,
        encoding: command::Encoding { accel, preset: preset.into(), crf },
        burn: burn_source,
        sidecar,
        hlg,
        buffer: if buffer > 0 { buffer as f64 } else { 60.0 },
    })
}

/// Repeats the token on child addresses when it came in the query, for players that cannot send headers.
fn child_query(req: &Req) -> String {
    req.get("X-Plex-Token").map_or_else(String::new, |t| format!("?X-Plex-Token={}", utf8_percent_encode(t, NON_ALPHANUMERIC)))
}

fn renditions(session: &Session) -> (Option<Rendition>, Option<Rendition>) {
    let c = &session.spec.conversion;
    let video = c.video.as_ref().map(|v| Rendition {
        codecs: playlist::codec_string(&v.codec, &v.profile, v.level),
        bandwidth: v.kbps * 1000,
        width: v.width,
        height: v.height,
        fps: v.fps,
        channels: 0,
        rate: 0,
    });
    let audio = c.audio.as_ref().map(|a| Rendition {
        codecs: playlist::codec_string(&a.codec, "", 0),
        bandwidth: a.kbps * 1000,
        width: 0,
        height: 0,
        fps: 0.0,
        channels: a.channels,
        rate: a.rate,
    });
    (video, audio)
}

fn manifest(req: &Req, session: &Session) -> R {
    let spec = &session.spec;
    let name = utf8_percent_encode(&spec.key, NON_ALPHANUMERIC).to_string();
    let query = child_query(req);
    let (video, audio) = renditions(session);
    if spec.conversion.protocol == Protocol::Dash {
        let subtitles = spec.sidecar.as_ref().map(|s| s.language.as_str());
        let body = playlist::mpd(&spec.layout, &Manifest { session: &name, video, audio, subtitles, query: &query });
        return Ok(bytes_reply(StatusCode::OK, "application/dash+xml", body));
    }
    let codecs: Vec<&str> = [&video, &audio].into_iter().flatten().map(|r| r.codecs.as_str()).collect();
    let body = playlist::master(&Master {
        session: &name,
        bandwidth: [&video, &audio].into_iter().flatten().map(|r| r.bandwidth).sum(),
        resolution: video.as_ref().map(|v| (v.width, v.height)),
        fps: video.as_ref().map_or(0.0, |v| v.fps),
        codecs: codecs.join(","),
        subtitles: spec.sidecar.as_ref().map(|s| (s.language.as_str(), s.name.as_str())),
        query: &query,
    });
    Ok(bytes_reply(StatusCode::OK, PLAYLIST_TYPE, body))
}

fn content_type(container: &str) -> &'static str {
    match container {
        "mp4" | "mov" => "video/mp4",
        "mpegts" | "ts" => "video/MP2T",
        "mp3" => "audio/mpeg",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "ogg" => "audio/ogg",
        "webm" => "video/webm",
        _ => "video/x-matroska",
    }
}

/// Answers only once ffmpeg has produced something, so a conversion that cannot run is an error and not an empty film.
async fn continuous(app: &Shared, session: &Arc<Session>, offset: f64, deadline: Instant) -> R {
    let stream = engine::progressive(app, session, offset)?;
    let kind = content_type(&session.spec.conversion.container);
    let mut reader = ReaderStream::with_capacity(stream, CHUNK);
    let first = match tokio::time::timeout_at(deadline.max(Instant::now() + LEAST_FIRST_OUTPUT), reader.next()).await {
        Ok(Some(Ok(chunk))) => chunk,
        _ => return Err(Fail::BROKEN),
    };
    let rest = futures_util::stream::unfold(Some((reader, session.clone())), |state| async move {
        let (mut reader, session) = state?;
        session.touch();
        match tokio::time::timeout(SILENT_STREAM, reader.next()).await {
            Ok(chunk) => chunk.map(|c| (c, Some((reader, session)))),
            // Ending quietly would tell the player the film is over.
            Err(_) => Some((Err(std::io::ErrorKind::TimedOut.into()), None)),
        }
    });
    let chunks = futures_util::stream::iter([Ok(first)]).chain(rest);
    let mut response = Response::new(Body::from_stream(chunks));
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(response)
}

async fn start(app: &Shared, req: &Req, extension: &str) -> R {
    let asked = ask::ask(app, req, protocol(req, extension), false)?;
    // A HEAD must not start, or replace, a conversion.
    if req.method == http::Method::HEAD && asked.decision.conversion.as_ref().is_some_and(|c| c.protocol == Protocol::Http) {
        return empty();
    }
    let deadline = Instant::now() + FIRST_OUTPUT;
    let spec = spec(app, req, &asked).await?;
    let session = engine::open(app, spec, req.user.admin)?;
    if session.spec.conversion.protocol == Protocol::Http {
        return continuous(app, &session, asked.offset, deadline).await;
    }
    session.prime(app, session.spec.layout.segment_at(asked.offset))?;
    manifest(req, &session)
}

fn owned(app: &Shared, req: &Req, key: &str) -> Result<Arc<Session>, Fail> {
    let session = app.play.engine.get(key).ok_or(Fail::MISSING)?;
    if session.spec.account != req.user.id && !req.user.admin {
        return Err(Fail::MISSING);
    }
    Ok(session)
}

pub fn stop(app: &Shared, req: &Req, key: Option<&str>) -> R {
    let key = key.or_else(|| req.get("transcodeSessionId")).or_else(|| req.get("session")).ok_or(Fail::BAD)?;
    let key = super::ask::tidy_session(key);
    owned(app, req, &key)?;
    engine::stop(app, &key);
    empty()
}

fn number_of(name: &str) -> Result<usize, Fail> {
    name.split('.').next().and_then(|n| n.parse().ok()).ok_or(Fail::MISSING)
}

async fn whole_file(req: &Req, path: std::path::PathBuf, kind: &str) -> R {
    let mut response = files::send(req, &path, kind, None).await?;
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(response)
}

/// The shared header or one bare fragment out of a fragmented segment file.
async fn fragment(app: &Shared, session: &Arc<Session>, output: &str, name: &str, kind: &str) -> R {
    let header_wanted = name.starts_with("header");
    let n = if header_wanted { session.spec.layout.segment_at(0.0) } else { number_of(name)? };
    let n = if header_wanted { session.requested().unwrap_or(n) } else { n };
    let data = tokio::fs::read(session.segment(app, output, n).await?).await?;
    let body = if header_wanted { fmp4::header(&data) } else { fmp4::fragments(&data) };
    Ok(bytes_reply(StatusCode::OK, kind, body))
}

async fn session_file(app: &Shared, req: &Req, key: &str, rendition: &str, name: &str) -> R {
    let session = owned(app, req, key)?;
    let spec = &session.spec;
    let fragmented = spec.conversion.container == "mp4";
    session.touch();
    match (spec.conversion.protocol, rendition, name) {
        (Protocol::Hls, "base", "index.m3u8") => Ok(bytes_reply(StatusCode::OK, PLAYLIST_TYPE, playlist::index(&spec.layout, fragmented, &child_query(req)))),
        (_, "base", "subtitles.m3u8") if spec.sidecar.is_some() => {
            Ok(bytes_reply(StatusCode::OK, PLAYLIST_TYPE, playlist::subtitle_index(spec.layout.end(), &child_query(req))))
        }
        (_, "base", "subtitles.vtt") => {
            let sidecar = spec.sidecar.as_ref().ok_or(Fail::MISSING)?;
            Ok(bytes_reply(StatusCode::OK, "text/vtt; charset=utf-8", sidecar.vtt.clone()))
        }
        (Protocol::Hls, "base", _) if fragmented => fragment(app, &session, "", name, "video/mp4").await,
        (Protocol::Hls, "base", _) => {
            let path = session.segment(app, "", number_of(name)?).await?;
            whole_file(req, path, "video/MP2T").await
        }
        (Protocol::Dash, "0", _) => fragment(app, &session, "v", name, "video/mp4").await,
        (Protocol::Dash, "1", _) => fragment(app, &session, "a", name, "audio/mp4").await,
        _ => Err(Fail::MISSING),
    }
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> R {
    match path {
        ["decision"] => reply::decision(app, req, &ask::ask(app, req, protocol(req, ""), true)?),
        ["start.m3u8"] => start(app, req, "m3u8").await,
        ["start.mpd"] => start(app, req, "mpd").await,
        ["start" | "start.mkv" | "start.mp4" | "start.mp3" | "start.ts"] => start(app, req, "").await,
        ["ping"] => {
            if let Some(key) = req.get("transcodeSessionId").or_else(|| req.get("session")) {
                if let Ok(session) = owned(app, req, &ask::tidy_session(key)) {
                    session.touch();
                }
            }
            empty()
        }
        ["stop"] => stop(app, req, None),
        ["session", key, rendition, name] => session_file(app, req, key, rendition, name).await,
        _ => Err(Fail::MISSING),
    }
}
