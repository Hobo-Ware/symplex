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
use parking_lot::Mutex;
use std::io::Cursor;
use std::net::IpAddr;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::Semaphore;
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
/// Room for a player to open its next stream before the last one has closed.
const MOST_PER_PLAYER: usize = 2;
/// A player that reads nothing for this long, paused or gone, loses its conversion; it can ask again from any time.
const STALL: Duration = Duration::from_secs(300);
static DECODING: Semaphore = Semaphore::const_new(4);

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

/// Whether players of the DLNA era decode both the picture and the sound.
fn decodes(file: &File) -> bool {
    let picture = matches!(file.video_codec.as_str(), "h264" | "mpeg2video" | "mpeg4" | "") && file.bit_depth <= 8;
    picture && matches!(file.audio_codec.as_str(), "aac" | "ac3" | "eac3" | "mp2" | "mp3" | "")
}

/// The even size that fits a larger picture into 1920x1080, or nothing when it already does.
fn fitted(width: i32, height: i32) -> Option<(i64, i64)> {
    let (w, h) = (f64::from(width), f64::from(height));
    if w <= 1920.0 && h <= 1080.0 {
        return None;
    }
    let scale = (1920.0 / w).min(1080.0 / h);
    let even = |x: f64| (x * scale / 2.0).round() as i64 * 2;
    Some((even(w), even(h)))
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
        Sort::Audio if plays && file.audio_codec != "alac" => vec![direct],
        Sort::Audio => vec![made(MP3, "mp3"), direct],
        Sort::Video if plays && decodes(file) => vec![direct, made(TS, "ts")],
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

/// The addresses of the players being converted for.
pub type Running = Arc<Mutex<Vec<IpAddr>>>;

/// One place among the running conversions, given back when the stream ends.
struct Slot(Running, IpAddr);

impl Slot {
    fn take(running: &Running, player: IpAddr) -> Option<Slot> {
        let mut taken = running.lock();
        if taken.len() >= MOST_CONVERSIONS || taken.iter().filter(|p| **p == player).count() >= MOST_PER_PLAYER {
            return None;
        }
        taken.push(player);
        Some(Slot(running.clone(), player))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut taken = self.0.lock();
        if let Some(at) = taken.iter().position(|p| *p == self.1) {
            taken.swap_remove(at);
        }
    }
}

async fn arguments(app: &Shared, file: &File, path: &Path, from: f64, work: &Path) -> std::io::Result<Vec<std::ffi::OsString>> {
    let mut args: Vec<std::ffi::OsString> = ["-nostdin", "-hide_banner", "-loglevel", "error"].map(Into::into).into();
    let size = fitted(file.width, file.height);
    let copied = file.sort == Sort::Video && file.video_codec == "h264" && file.bit_depth <= 8 && size.is_none() && file.hdr.is_empty();
    let (before, video) = if file.sort != Sort::Video || copied {
        Default::default()
    } else {
        let wanted = app.prefs.raw("HardwareAcceleratedCodecs").is_none_or(|v| matches!(v.as_str(), "1" | "true"));
        let accel = if wanted { crate::play::detect_accel(false).await } else { Accel::Software };
        if !file.hdr.is_empty() {
            tokio::fs::create_dir_all(work).await?;
            tokio::fs::write(work.join("tonemap.cube"), crate::play::tonemap_cube(file.hdr == "arib-std-b67")).await?;
        }
        let tone_map = !file.hdr.is_empty();
        let resize = size.or_else(|| tone_map.then(|| (i64::from(file.width), i64::from(file.height))));
        let resize = resize.map(|(width, height)| crate::play::Resize { width, height, tone_map });
        crate::play::live_video(accel, file.bitrate.clamp(4000, 12_000), false, resize)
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
        return Ok(args);
    }
    add(&mut args, &["-map", "0:v:0", "-map", "0:a:0?"]);
    if copied {
        add(&mut args, &["-c:v", "copy", "-bsf:v", "h264_mp4toannexb"]);
    } else {
        args.extend(video);
    }
    // After a seek, copied sound would begin at the keyframe before the picture does.
    let broadcast = path.extension().is_some_and(|e| ["ts", "m2ts", "mts"].iter().any(|ts| e.eq_ignore_ascii_case(ts)));
    let sturdy = crate::play::survives_copying(if broadcast { "mpegts" } else { "" }, &file.audio_codec);
    if sturdy && matches!(file.audio_codec.as_str(), "ac3" | "aac" | "mp3") && (copied || from == 0.0) {
        add(&mut args, &["-c:a", "copy"]);
    } else {
        add(&mut args, &["-c:a", "ac3", "-b:a", "192k", "-ac", "2"]);
    }
    add(&mut args, &["-sn", "-f", "mpegts", "pipe:1"]);
    Ok(args)
}

/// A file made playable as it is sent: MPEG-TS with H.264 for video, MP3 for music.
pub async fn convert(app: &Shared, running: &Running, player: IpAddr, file: &File, path: &Path, method: &Method, headers: &HeaderMap) -> Response {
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
        r = r.header("TimeSeekRange.dlna.org", format!("npt={from:.3}-{duration:.3}/{duration:.3}"));
    }
    let broken = || empty(StatusCode::INTERNAL_SERVER_ERROR);
    if method == Method::HEAD {
        // A body of unknown length, so that no `Content-Length: 0` tells the player there is nothing to play.
        let unknown = futures_util::stream::empty::<std::io::Result<Vec<u8>>>();
        return r.body(Body::from_stream(unknown)).unwrap_or_else(|_| broken());
    }
    let Some(slot) = Slot::take(running, player) else { return empty(StatusCode::SERVICE_UNAVAILABLE) };
    let work = app.dirs.cache.join(if file.hdr == "arib-std-b67" { "dlna-hlg" } else { "dlna-pq" });
    let Ok(args) = arguments(app, file, path, from, &work).await else { return broken() };
    let mut command = tokio::process::Command::new(&*crate::play::FFMPEG);
    if !file.hdr.is_empty() {
        command.current_dir(&work);
    }
    let child = command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn();
    let Ok(mut child) = child else { return broken() };
    let Some(out) = child.stdout.take() else { return broken() };
    let (sender, receiver) = tokio::sync::mpsc::channel(4);
    let app = app.clone();
    tokio::spawn(async move {
        let _slot = slot;
        let mut chunks = ReaderStream::with_capacity(out, CHUNK);
        loop {
            let chunk = tokio::select! {
                chunk = chunks.next() => chunk,
                () = sender.closed() => None,
            };
            let Some(chunk) = chunk else { break };
            if !app.prefs.flag("DlnaEnabled") || sender.send_timeout(chunk, STALL).await.is_err() {
                break;
            }
        }
        let _ = child.kill().await;
    });
    let body = futures_util::stream::unfold(receiver, |mut receiver| async move { receiver.recv().await.map(|chunk| (chunk, receiver)) });
    r.body(Body::from_stream(body)).unwrap_or_else(|_| broken())
}

/// A poster or photo as a JPEG no larger than players expect.
pub async fn picture(app: &Shared, item: u32, own: Option<&Path>, method: &Method) -> Response {
    let source = {
        let lib = app.store.lib.read();
        lib.items.get(&item).and_then(|i| crate::api::resolve(app, i, crate::api::stored_url(i, "thumb")))
    };
    let Ok(_turn) = DECODING.acquire().await else { return empty(StatusCode::SERVICE_UNAVAILABLE) };
    let large = own.is_some();
    let mut whole = None;
    if let Some(path) = own {
        whole = tokio::fs::read(path).await.ok().filter(|b| image::guess_format(b).is_ok());
    }
    let bytes = match (whole, source) {
        (Some(bytes), _) => bytes,
        (None, Some(source)) => match crate::api::load(app, source).await {
            Ok(bytes) => bytes,
            Err(_) => return empty(StatusCode::NOT_FOUND),
        },
        (None, None) => return empty(StatusCode::NOT_FOUND),
    };
    // `JPEG_TN` allows 160 pixels a side.
    let side = if large { 1920 } else { 160 };
    let shrunk = tokio::task::spawn_blocking(move || {
        let picture = image::load_from_memory(&bytes).ok()?;
        let picture = if picture.width() > side || picture.height() > side { picture.thumbnail(side, side) } else { picture };
        let mut out = Cursor::new(Vec::new());
        picture.to_rgb8().write_to(&mut out, ImageFormat::Jpeg).ok()?;
        Some(out.into_inner())
    });
    let Ok(Some(jpeg)) = shrunk.await else { return empty(StatusCode::NOT_FOUND) };
    let features = features(Sort::Image, "image/jpeg", true);
    let features = if large { features } else { features.replace("JPEG_LRG", "JPEG_TN") };
    let r = reply(StatusCode::OK, "image/jpeg", &features, Sort::Image).header(header::CONTENT_LENGTH, jpeg.len());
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
            bit_depth: 8,
            hdr: String::new(),
        };
        let accepts = "http-get:*:video/x-matroska:*";
        let urls: Vec<String> = resources(&file, "http://s", accepts).into_iter().map(|r| r.url).collect();
        assert_eq!(urls, ["http://s/convert/5/9.ts", "http://s/media/5/9.mkv"]);
        let plain = File { video_codec: "h264".into(), audio_codec: "aac".into(), ..file };
        assert_eq!(resources(&plain, "http://s", accepts)[0].url, "http://s/media/5/9.mkv");
        let deep = File { bit_depth: 10, ..plain.clone() };
        assert_eq!(resources(&deep, "http://s", accepts)[0].url, "http://s/convert/5/9.ts");
        let loud = File { audio_codec: "truehd".into(), ..plain };
        assert_eq!(resources(&loud, "http://s", accepts)[0].url, "http://s/convert/5/9.ts");
    }

    #[test]
    fn large_pictures_are_brought_down_to_full_hd() {
        assert_eq!(fitted(3840, 2160), Some((1920, 1080)));
        assert_eq!(fitted(4096, 1716), Some((1920, 804)));
        assert_eq!(fitted(1920, 800), None);
        assert_eq!(fitted(0, 0), None);
    }

    #[test]
    fn one_address_cannot_take_every_conversion() {
        let running: Running = Default::default();
        let (a, b): (IpAddr, IpAddr) = ("10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap());
        let first: Vec<_> = (0..3).filter_map(|_| Slot::take(&running, a)).collect();
        assert_eq!(first.len(), 2);
        assert!(Slot::take(&running, b).is_some());
        drop(first);
        assert!(Slot::take(&running, a).is_some());
    }

    #[test]
    fn the_icon_is_a_picture() {
        assert_eq!(&icon(48, false).unwrap()[1..4], b"PNG");
        assert_eq!(&icon(120, true).unwrap()[..2], [0xff, 0xd8]);
    }
}
