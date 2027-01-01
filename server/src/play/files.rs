use super::library;
use crate::app::Shared;
use crate::http::{Fail, R, Req, bytes_reply, empty};
use crate::model::*;
use crate::util;
use axum::body::Body;
use http::{HeaderValue, StatusCode, header};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::path::Path;
use std::time::UNIX_EPOCH;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

const CHUNK: usize = 256 * 1024;

#[derive(Debug, PartialEq)]
pub enum Range {
    Whole,
    Span(u64, u64),
    Unsatisfiable,
}

/// Several ranges at once are answered like Plex does: one range that covers the whole file.
pub fn parse_range(header: &str, length: u64) -> Range {
    let Some(spec) = header.trim().strip_prefix("bytes=") else { return Range::Whole };
    if spec.contains(',') {
        return if length == 0 { Range::Whole } else { Range::Span(0, length - 1) };
    }
    let Some((from, to)) = spec.split_once('-') else { return Range::Whole };
    let (from, to) = (from.trim(), to.trim());
    let last = length.saturating_sub(1);
    let span = if from.is_empty() {
        match to.parse::<u64>() {
            Ok(0) => return Range::Unsatisfiable,
            Ok(n) => (length.saturating_sub(n), last),
            Err(_) => return Range::Whole,
        }
    } else {
        let Ok(start) = from.parse::<u64>() else { return Range::Whole };
        let end = match to {
            "" => last,
            _ => match to.parse::<u64>() {
                Ok(end) if end >= start => end.min(last),
                _ => return Range::Whole,
            },
        };
        (start, end)
    };
    if span.0 >= length { Range::Unsatisfiable } else { Range::Span(span.0, span.1) }
}

pub fn content_type(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "ts" | "m2ts" | "mts" => "video/MP2T",
        "webm" => "video/webm",
        "wmv" => "video/x-ms-wmv",
        "mpg" | "mpeg" => "video/mpeg",
        "mp3" => "audio/mpeg",
        "m4a" | "m4b" => "audio/mp4",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "aac" => "audio/aac",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        _ => "application/octet-stream",
    }
}

fn disposition(name: &str) -> Option<HeaderValue> {
    let quoted: String = name.chars().filter(|c| !c.is_control()).map(|c| if c == '"' || c == '\\' { '_' } else { c }).collect();
    let encoded = utf8_percent_encode(name, NON_ALPHANUMERIC);
    HeaderValue::from_bytes(format!("attachment; filename=\"{quoted}\"; filename*=UTF-8''{encoded}").as_bytes()).ok()
}

fn http_date(secs: i64) -> String {
    jiff::Timestamp::from_second(secs)
        .map(|t| t.to_zoned(jiff::tz::TimeZone::UTC).strftime("%a, %d %b %Y %H:%M:%S GMT").to_string())
        .unwrap_or_default()
}

/// Sends a file from disk with ranges and validators, without reading it into memory.
pub async fn send(req: &Req, path: &Path, kind: &str, download: Option<&str>) -> R {
    // Opening a named pipe would wait for someone to write into it.
    if !tokio::fs::metadata(path).await?.is_file() {
        return Err(Fail::MISSING);
    }
    let mut file = tokio::fs::File::open(path).await?;
    let meta = file.metadata().await?;
    let length = meta.len();
    let modified = meta.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    let tag = format!("\"{}\"", util::sha1_hex(format!("{}:{length}:{modified}", path.display())));
    let date = http_date(modified);
    let text = |name: header::HeaderName| req.headers.get(name).and_then(|v| v.to_str().ok());

    if text(header::IF_NONE_MATCH).is_some_and(|v| v.split(',').any(|t| t.trim() == tag)) {
        let mut r = bytes_reply(StatusCode::NOT_MODIFIED, kind, "");
        r.headers_mut().insert(header::ETAG, HeaderValue::from_str(&tag).map_err(|_| Fail::BROKEN)?);
        return Ok(r);
    }
    let fresh = text(header::IF_RANGE).is_none_or(|v| v == tag || v == date);
    let range = match text(header::RANGE).filter(|_| fresh) {
        Some(value) => parse_range(value, length),
        None => Range::Whole,
    };
    let (status, start, count) = match range {
        Range::Whole => (StatusCode::OK, 0, length),
        Range::Span(a, b) => (StatusCode::PARTIAL_CONTENT, a, b - a + 1),
        Range::Unsatisfiable => {
            let mut r = Fail(StatusCode::RANGE_NOT_SATISFIABLE).response();
            r.headers_mut().insert(header::CONTENT_RANGE, HeaderValue::from_str(&format!("bytes */{length}")).map_err(|_| Fail::BROKEN)?);
            return Ok(r);
        }
    };
    if start > 0 {
        file.seek(std::io::SeekFrom::Start(start)).await?;
    }
    let body = Body::from_stream(tokio_util::io::ReaderStream::with_capacity(file.take(count), CHUNK));
    let mut r = http::Response::new(body);
    *r.status_mut() = status;
    let h = r.headers_mut();
    let mut set = |name: header::HeaderName, value: String| {
        if let Ok(v) = HeaderValue::from_str(&value) {
            h.insert(name, v);
        }
    };
    set(header::CONTENT_TYPE, kind.to_owned());
    set(header::CONTENT_LENGTH, count.to_string());
    set(header::ACCEPT_RANGES, "bytes".into());
    set(header::ETAG, tag);
    set(header::LAST_MODIFIED, date);
    if status == StatusCode::PARTIAL_CONTENT {
        set(header::CONTENT_RANGE, format!("bytes {start}-{}/{length}", start + count - 1));
    }
    if let Some(value) = download.and_then(disposition) {
        h.insert(header::CONTENT_DISPOSITION, value);
    }
    Ok(r)
}

pub async fn serve(app: &Shared, req: &Req, id: &str) -> R {
    let id: Id = id.parse().map_err(|_| Fail::MISSING)?;
    let source = library::by_part(app, req, id)?;
    if source.part.file.is_empty() {
        return Err(Fail::MISSING);
    }
    let path = app.real_path(&source.part.file);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    send(req, &path, content_type(&path), req.flag("download").then_some(name.as_str())).await
}

fn matching(part: &Part, model: &Stream) -> Option<Id> {
    let same_kind = part.streams.iter().filter(|s| s.kind == model.kind);
    same_kind
        .clone()
        .find(|s| s.language == model.language && s.codec == model.codec && s.forced == model.forced)
        .or_else(|| same_kind.clone().find(|s| s.language == model.language))
        .map(|s| s.id)
}

/// Stores the audio and subtitle choice of one account, the way Plex keeps it in `media_part_settings`.
pub fn choose(app: &Shared, account: Id, part: Id, audio: Option<Id>, subtitle: Option<Id>) {
    let now = util::now();
    let mut lib = app.store.lib.write();
    let choice = lib.part_choices.entry((account, part)).or_default();
    choice.audio = audio.or(choice.audio);
    choice.subtitle = subtitle.or(choice.subtitle);
    let (audio, subtitle) = (choice.audio, choice.subtitle);
    lib.change += 1;
    app.store.db.run(move |t| {
        t.execute(
            "INSERT INTO media_part_settings (account_id,media_part_id,selected_audio_stream_id,selected_subtitle_stream_id,created_at,updated_at)
             VALUES (?1,?2,?3,?4,?5,?5) ON CONFLICT(account_id,media_part_id) DO UPDATE SET
             selected_audio_stream_id=?3, selected_subtitle_stream_id=?4, updated_at=?5",
            rusqlite::params![account, part, audio, subtitle, now],
        )
        .map(|_| ())
    });
}

pub fn select(app: &Shared, req: &Req, id: &str) -> R {
    let id: Id = id.parse().map_err(|_| Fail::MISSING)?;
    let source = library::by_part(app, req, id)?;
    let pick = |key: &str, kind: u8| -> Result<Option<Stream>, Fail> {
        let Some(wanted) = req.num::<Id>(key) else { return Ok(None) };
        if wanted == 0 {
            return Ok(Some(Stream::default()));
        }
        source.part.streams.iter().find(|s| s.id == wanted && s.kind == kind).cloned().map(Some).ok_or(Fail::BAD)
    };
    let (audio, subtitle) = (pick("audioStreamID", 2)?, pick("subtitleStreamID", 3)?);
    if audio.is_none() && subtitle.is_none() {
        return empty();
    }
    choose(app, req.user.id, id, audio.as_ref().map(|s| s.id), subtitle.as_ref().map(|s| s.id));
    if req.flag("allParts") {
        let others: Vec<Part> = {
            let lib = app.store.lib.read();
            let media = lib.items.get(&source.item).and_then(|i| i.media.get(source.media_index));
            media.map(|m| m.parts.iter().filter(|p| p.id != id).cloned().collect()).unwrap_or_default()
        };
        for other in others {
            let carry = |s: &Option<Stream>| s.as_ref().and_then(|s| if s.id == 0 { Some(0) } else { matching(&other, s) });
            choose(app, req.user.id, other.id, carry(&audio), carry(&subtitle));
        }
    }
    empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-99", 1000), Range::Span(0, 99));
        assert_eq!(parse_range("bytes=-100", 1000), Range::Span(900, 999));
        assert_eq!(parse_range("bytes=-5000", 1000), Range::Span(0, 999));
        assert_eq!(parse_range("bytes=990-", 1000), Range::Span(990, 999));
        assert_eq!(parse_range("bytes=990-5000", 1000), Range::Span(990, 999));
        assert_eq!(parse_range("bytes=1000-", 1000), Range::Unsatisfiable);
        assert_eq!(parse_range("bytes=-0", 1000), Range::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-", 0), Range::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-10,20-30", 1000), Range::Span(0, 999));
        assert_eq!(parse_range("bytes=5-2", 1000), Range::Whole);
        assert_eq!(parse_range("items=0-1", 1000), Range::Whole);
        assert_eq!(parse_range("bytes=a-b", 1000), Range::Whole);
    }

    #[test]
    fn download_names_are_safe() {
        let v = disposition("A \"B\" (2008).mp4").unwrap();
        assert_eq!(v.to_str().unwrap(), "attachment; filename=\"A _B_ (2008).mp4\"; filename*=UTF-8''A%20%22B%22%20%282008%29%2Emp4");
    }

    #[test]
    fn damaged_range_headers_stay_inside_the_file() {
        for seed in ["bytes=0-499", "bytes=-500", "bytes=500-", "bytes=0-0,2-3", "bytes=18446744073709551615-18446744073709551615"] {
            for data in crate::util::mangled(seed.as_bytes(), 600) {
                let header = String::from_utf8_lossy(&data);
                for length in [0, 1, 1000, u64::MAX] {
                    if let Range::Span(from, to) = parse_range(&header, length) {
                        assert!(from <= to && to < length, "{header:?} of {length} gave {from}-{to}");
                    }
                }
            }
        }
    }
}
