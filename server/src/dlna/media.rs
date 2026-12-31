//! What a player downloads: files as they are, converted streams, posters and the server's icon.

use super::directory::{File, Sort};
use super::soap::Resource;
use crate::app::Shared;
use crate::play::{Accel, Range, parse_range};
use axum::body::Body;
use axum::response::Response;
use futures_util::StreamExt;
use http::{HeaderMap, Method, StatusCode, header};
use image::{ImageFormat, Rgba, RgbaImage};
use std::io::Cursor;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

/// Streaming, background transfer and stalling allowed, DLNA 1.5.
const FLAGS: &str = "01700000000000000000000000000000";
/// The same for pictures, which are fetched rather than streamed.
const PICTURE_FLAGS: &str = "00d00000000000000000000000000000";
pub const TS: &str = "video/mpeg";
pub const MP3: &str = "audio/mpeg";
const CHUNK: usize = 256 * 1024;
/// Anyone on the network can ask, so only this many conversions run at once.
const MOST_CONVERSIONS: usize = 4;

pub fn mime(path: &str) -> &'static str {
    match crate::play::content_type(Path::new(path)) {
        "video/MP2T" => "video/vnd.dlna.mpeg-tts",
        "video/x-msvideo" => "video/avi",
        other => other,
    }
}

/// Whether a `GetProtocolInfo` list names the type.
pub fn accepted(list: &str, mime: &str) -> bool {
    list.split(',').any(|entry| entry.split([':', '*', ';']).any(|piece| piece.eq_ignore_ascii_case(mime)))
}

/// The fourth field of a `protocolInfo`, also sent as `contentFeatures.dlna.org`.
pub fn features(sort: Sort, mime: &str, converted: bool) -> String {
    let profile = match mime {
        "image/jpeg" => "DLNA.ORG_PN=JPEG_LRG;",
        MP3 => "DLNA.ORG_PN=MP3;",
        _ => "",
    };
    let (seek, made) = if converted { ("10", "1") } else { ("01", "0") };
    let flags = if sort == Sort::Image { PICTURE_FLAGS } else { FLAGS };
    format!("{profile}DLNA.ORG_OP={seek};DLNA.ORG_CI={made};DLNA.ORG_FLAGS={flags}")
}

pub fn clock(ms: i64) -> String {
    let ms = ms.max(0);
    format!("{}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// Every way a player can fetch a file, the one it most likely plays first.
pub fn resources(file: &File, base: &str, accepts: &str) -> Vec<Resource> {
    let mime = mime(&file.path);
    let mut about = Vec::new();
    if file.duration > 0 && file.sort != Sort::Image {
        about.push(("duration", clock(file.duration)));
    }
    if file.width > 0 && file.height > 0 && file.sort != Sort::Audio {
        about.push(("resolution", format!("{}x{}", file.width, file.height)));
    }
    if file.channels > 0 && file.sort != Sort::Image {
        about.push(("nrAudioChannels", file.channels.to_string()));
    }
    if file.bitrate > 0 && file.sort != Sort::Image {
        // DIDL counts bytes a second.
        about.push(("bitrate", (file.bitrate * 125).to_string()));
    }
    let extension = Path::new(&file.path).extension().and_then(|e| e.to_str()).filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("bin");
    let mut own = about.clone();
    own.push(("size", file.size.to_string()));
    let direct = Resource {
        url: format!("{base}/media/{}/{}.{extension}", file.item, file.part),
        protocol: format!("http-get:*:{mime}:{}", features(file.sort, mime, false)),
        attributes: own,
    };
    let made = |mime: &str, extension: &str| Resource {
        url: format!("{base}/convert/{}/{}.{extension}", file.item, file.part),
        protocol: format!("http-get:*:{mime}:{}", features(file.sort, mime, true)),
        attributes: about.iter().filter(|a| a.0 != "bitrate").cloned().collect(),
    };
    let plays = accepted(accepts, mime);
    match file.sort {
        Sort::Image if matches!(mime, "image/jpeg" | "image/png" | "image/gif") => vec![direct],
        Sort::Image => vec![Resource {
            url: format!("{base}/art/{}.jpg?large", file.item),
            protocol: format!("http-get:*:image/jpeg:{}", features(Sort::Image, "image/jpeg", true)),
            attributes: Vec::new(),
        }],
        Sort::Audio if plays => vec![direct],
        Sort::Audio => vec![made(MP3, "mp3"), direct],
        // A player that names a container may still lack the decoder for newer codecs, so a converted stream is listed too.
        Sort::Video if plays && matches!(file.video_codec.as_str(), "h264" | "mpeg2video" | "mpeg4" | "") => vec![direct, made(TS, "ts")],
        Sort::Video => vec![made(TS, "ts"), direct],
    }
}

fn reply(status: StatusCode, mime: &str, features: &str, sort: Sort) -> http::response::Builder {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header("contentFeatures.dlna.org", features)
        .header("transferMode.dlna.org", if sort == Sort::Image { "Interactive" } else { "Streaming" })
}

fn empty(status: StatusCode) -> Response {
    let mut r = Response::new(Body::empty());
    *r.status_mut() = status;
    r
}

/// A file from disk, whole or the range asked for.
pub async fn send(path: &Path, sort: Sort, method: &Method, headers: &HeaderMap) -> Response {
    let mime = mime(&path.to_string_lossy());
    let opened = async {
        let file = tokio::fs::File::open(path).await?;
        let meta = file.metadata().await?;
        Ok::<_, std::io::Error>((file, meta))
    };
    let Ok((mut file, meta)) = opened.await else { return empty(StatusCode::NOT_FOUND) };
    if !meta.is_file() {
        return empty(StatusCode::NOT_FOUND);
    }
    let length = meta.len();
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).map_or(Range::Whole, |v| parse_range(v, length));
    let (status, start, count) = match range {
        Range::Whole => (StatusCode::OK, 0, length),
        Range::Span(a, b) => (StatusCode::PARTIAL_CONTENT, a, b - a + 1),
        Range::Unsatisfiable => {
            let mut r = empty(StatusCode::RANGE_NOT_SATISFIABLE);
            if let Ok(value) = format!("bytes */{length}").parse() {
                r.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            return r;
        }
    };
    if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return empty(StatusCode::INTERNAL_SERVER_ERROR);
    }
    let mut r = reply(status, mime, &features(sort, mime, false), sort).header(header::ACCEPT_RANGES, "bytes").header(header::CONTENT_LENGTH, count);
    if status == StatusCode::PARTIAL_CONTENT {
        r = r.header(header::CONTENT_RANGE, format!("bytes {start}-{}/{length}", start + count - 1));
    }
    let body = if method == Method::HEAD { Body::empty() } else { Body::from_stream(ReaderStream::with_capacity(file.take(count), CHUNK)) };
    r.body(body).unwrap_or_else(|_| empty(StatusCode::INTERNAL_SERVER_ERROR))
}

/// `npt=62.5-` or `npt=0:01:02.500-`, as `TimeSeekRange.dlna.org` carries it.
pub fn seconds(header: &str) -> Option<f64> {
    let from = header.trim().strip_prefix("npt=")?.split('-').next()?;
    let total = from.split(':').try_fold(0.0, |total, piece| Some(total * 60.0 + piece.parse::<f64>().ok().filter(|p| p.is_finite() && *p >= 0.0)?))?;
    (from.split(':').count() <= 3).then_some(total)
}

/// One place among the running conversions, given back when the stream ends.
struct Slot(Arc<AtomicUsize>);

impl Slot {
    fn take(running: &Arc<AtomicUsize>) -> Option<Slot> {
        let slot = Slot(running.clone());
        (running.fetch_add(1, Ordering::SeqCst) < MOST_CONVERSIONS).then_some(slot)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn arguments(app: &Shared, file: &File, path: &Path, from: f64) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = ["-nostdin", "-hide_banner", "-loglevel", "error"].map(Into::into).into();
    let copied = file.sort == Sort::Video && file.video_codec == "h264";
    let (before, video) = if file.sort != Sort::Video || copied {
        Default::default()
    } else {
        let wanted = app.prefs.raw("HardwareAcceleratedCodecs").is_none_or(|v| matches!(v.as_str(), "1" | "true"));
        let accel = if wanted { crate::play::detect_accel(false).await } else { Accel::Software };
        crate::play::live_video(accel, file.bitrate.clamp(4000, 12_000), false)
    };
    args.extend(before);
    let add = |args: &mut Vec<std::ffi::OsString>, list: &[&str]| args.extend(list.iter().map(Into::into));
    if from > 0.0 {
        add(&mut args, &["-ss", &format!("{from:.3}")]);
    }
    add(&mut args, &["-i"]);
    let mut input = std::ffi::OsString::from("file:");
    input.push(path);
    args.push(input);
    if file.sort == Sort::Audio {
        add(&mut args, &["-map", "0:a:0", "-c:a", "libmp3lame", "-b:a", "256k", "-ac", "2", "-f", "mp3", "pipe:1"]);
        return args;
    }
    add(&mut args, &["-map", "0:v:0", "-map", "0:a:0?"]);
    if copied {
        add(&mut args, &["-c:v", "copy"]);
    } else {
        args.extend(video);
    }
    // After a seek, copied sound would begin at the keyframe before the picture does.
    if matches!(file.audio_codec.as_str(), "ac3" | "aac" | "mp3") && (copied || from == 0.0) {
        add(&mut args, &["-c:a", "copy"]);
    } else {
        add(&mut args, &["-c:a", "ac3", "-b:a", "192k", "-ac", "2"]);
    }
    add(&mut args, &["-sn", "-f", "mpegts", "pipe:1"]);
    args
}

/// A file made playable as it is sent: MPEG-TS with H.264 for video, MP3 for music.
pub async fn convert(app: &Shared, running: &Arc<AtomicUsize>, file: &File, path: &Path, method: &Method, headers: &HeaderMap) -> Response {
    let sort = file.sort;
    let mime = if sort == Sort::Audio { MP3 } else { TS };
    if sort == Sort::Image || !tokio::fs::metadata(path).await.is_ok_and(|m| m.is_file()) {
        return empty(StatusCode::NOT_FOUND);
    }
    let asked = headers.get("TimeSeekRange.dlna.org").and_then(|v| v.to_str().ok());
    let duration = file.duration as f64 / 1000.0;
    let from = match asked {
        Some(value) => match seconds(value).filter(|s| duration <= 0.0 || *s < duration) {
            Some(from) => from,
            None => return empty(StatusCode::RANGE_NOT_SATISFIABLE),
        },
        None => 0.0,
    };
    let mut r = reply(StatusCode::OK, mime, &features(sort, mime, true), sort);
    if asked.is_some() && duration > 0.0 {
        let range = format!("npt={from:.3}-{duration:.3}/{duration:.3}");
        r = r.header("TimeSeekRange.dlna.org", range);
    }
    let broken = || empty(StatusCode::INTERNAL_SERVER_ERROR);
    if method == Method::HEAD {
        return r.body(Body::empty()).unwrap_or_else(|_| broken());
    }
    let Some(slot) = Slot::take(running) else { return empty(StatusCode::SERVICE_UNAVAILABLE) };
    let child = tokio::process::Command::new(&*crate::play::FFMPEG)
        .args(arguments(app, file, path, from).await)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    let Ok(mut child) = child else { return broken() };
    let Some(out) = child.stdout.take() else { return broken() };
    // The process and its place live exactly as long as the response body.
    let held = (child, slot);
    let stream = ReaderStream::with_capacity(out, CHUNK).map(move |chunk| {
        let _held = &held;
        chunk
    });
    r.body(Body::from_stream(stream)).unwrap_or_else(|_| broken())
}

/// A poster or photo as a JPEG no larger than players expect.
pub async fn picture(app: &Shared, item: u32, large: bool, method: &Method) -> Response {
    let source = {
        let lib = app.store.lib.read();
        lib.items.get(&item).and_then(|i| crate::api::resolve(app, i, crate::api::stored_url(i, "thumb")))
    };
    let Some(source) = source else { return empty(StatusCode::NOT_FOUND) };
    let Ok(bytes) = crate::api::load(app, source).await else { return empty(StatusCode::NOT_FOUND) };
    let side = if large { 1920 } else { 320 };
    let shrunk = tokio::task::spawn_blocking(move || {
        let picture = image::load_from_memory(&bytes).ok()?;
        let picture = if picture.width() > side || picture.height() > side { picture.thumbnail(side, side) } else { picture };
        let mut out = Cursor::new(Vec::new());
        picture.to_rgb8().write_to(&mut out, ImageFormat::Jpeg).ok()?;
        Some(out.into_inner())
    });
    let Ok(Some(jpeg)) = shrunk.await else { return empty(StatusCode::NOT_FOUND) };
    let r = reply(StatusCode::OK, "image/jpeg", &features(Sort::Image, "image/jpeg", true), Sort::Image).header(header::CONTENT_LENGTH, jpeg.len());
    let body = if method == Method::HEAD { Body::empty() } else { Body::from(jpeg) };
    r.body(body).unwrap_or_else(|_| empty(StatusCode::INTERNAL_SERVER_ERROR))
}

/// SymPlex's mark, a play triangle on a dark rounded square, drawn at the size asked for.
pub fn icon(size: u32, jpeg: bool) -> Option<Vec<u8>> {
    let s = size as f32;
    let corner = s * 0.23;
    let picture = RgbaImage::from_fn(size, size, |x, y| {
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        let (dx, dy) = ((corner - x.min(s - x)).max(0.0), (corner - y.min(s - y)).max(0.0));
        if dx.hypot(dy) > corner {
            return Rgba([0, 0, 0, 0]);
        }
        let along = (x / s - 0.28) / 0.50;
        if (0.0..=1.0).contains(&along) && (y / s - 0.5).abs() <= 0.29 * (1.0 - along) {
            let mix = |a: f32, b: f32| (a + (b - a) * y / s) as u8;
            return Rgba([mix(143.0, 63.0), mix(240.0, 184.0), mix(214.0, 166.0), 255]);
        }
        Rgba([16, 24, 26, 255])
    });
    let mut out = Cursor::new(Vec::new());
    if jpeg {
        image::DynamicImage::ImageRgba8(picture).to_rgb8().write_to(&mut out, ImageFormat::Jpeg).ok()?;
    } else {
        picture.write_to(&mut out, ImageFormat::Png).ok()?;
    }
    Some(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_lists_are_read_as_players_write_them() {
        let list = "http-get:*:video/mp4:*,http-get:*image/jpeg:*,http-get:*:audio/x-ms-wma*";
        assert!(accepted(list, "video/mp4") && accepted(list, "image/jpeg") && accepted(list, "audio/x-ms-wma"));
        assert!(!accepted(list, "video/x-matroska") && !accepted("", "video/mp4"));
    }

    #[test]
    fn times_are_read_and_written() {
        assert_eq!(seconds("npt=62.5-"), Some(62.5));
        assert_eq!(seconds("npt=1:02:03-1:10:00"), Some(3723.0));
        assert_eq!(seconds("npt=-5"), None);
        assert_eq!(seconds("npt=nan-"), None);
        assert_eq!(seconds("bytes=1-"), None);
        assert_eq!(clock(3_723_045), "1:02:03.045");
    }

    #[test]
    fn unplayable_formats_get_a_converted_stream_first() {
        let file = File {
            item: 5,
            part: 9,
            path: "/m/film.mkv".into(),
            sort: Sort::Video,
            size: 10,
            duration: 60_000,
            width: 1920,
            height: 1080,
            bitrate: 8000,
            channels: 6,
            video_codec: "hevc".into(),
            audio_codec: "dca".into(),
        };
        let accepts = "http-get:*:video/x-matroska:*";
        let urls: Vec<String> = resources(&file, "http://s", accepts).into_iter().map(|r| r.url).collect();
        assert_eq!(urls, ["http://s/convert/5/9.ts", "http://s/media/5/9.mkv"]);
        let plain = File { video_codec: "h264".into(), ..file };
        assert_eq!(resources(&plain, "http://s", accepts)[0].url, "http://s/media/5/9.mkv");
    }

    #[test]
    fn the_icon_is_a_picture() {
        assert_eq!(&icon(48, false).unwrap()[1..4], b"PNG");
        assert_eq!(&icon(120, true).unwrap()[..2], [0xff, 0xd8]);
    }
}
