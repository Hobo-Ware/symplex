//! `/photo/:/transcode` and the composite pictures made from several posters.

use super::remote;
use crate::app::Shared;
use crate::http::{Fail, R, Req, bytes_reply};
use crate::model::*;
use bytes::Bytes;
use fast_image_resize::{ResizeOptions, Resizer};
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Rgba, RgbaImage, imageops};
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::Semaphore;

/// Plex tells clients to keep a transcoded picture for three days.
const CACHE_CONTROL: &str = "max-age=259200";
/// The box used when a client asks for 0 by 0; Plex answers with a picture this tall.
const DEFAULT_BOX: u32 = 256;
const LARGEST_SIDE: u32 = 8192;
const LARGEST_PIXELS: u64 = 40_000_000;
/// Room for a 100 megapixel photograph; more is refused before it is unpacked.
const LARGEST_SOURCE_PIXELS: u64 = 101_000_000;
/// Side of a composite when the client names none; Plex draws them 512 square.
const COMPOSITE_SIDE: u32 = 512;
const MEMORY_LIMIT: usize = 64 * 1024 * 1024;
const JPEG_QUALITY: u8 = 90;
const DISK_LIMIT: u64 = 1024 * 1024 * 1024;

static WORKERS: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(std::thread::available_parallelism().map_or(4, |n| n.get())));

/// Recently made pictures, oldest first out.
#[derive(Default)]
pub struct Memory(Mutex<(HashMap<String, Bytes>, VecDeque<String>, usize)>, AtomicU64);

impl Memory {
    fn get(&self, key: &str) -> Option<Bytes> {
        self.0.lock().0.get(key).cloned()
    }

    fn put(&self, key: String, picture: Bytes) {
        if picture.len() > MEMORY_LIMIT / 8 {
            return;
        }
        let (map, order, held) = &mut *self.0.lock();
        *held += picture.len();
        if let Some(old) = map.insert(key.clone(), picture) {
            *held -= old.len();
        } else {
            order.push_back(key);
        }
        while *held > MEMORY_LIMIT {
            let Some(oldest) = order.pop_front() else { break };
            *held -= map.remove(&oldest).map_or(0, |p| p.len());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Format {
    Jpeg,
    Png,
    Webp,
}

impl Format {
    fn mime(self) -> &'static str {
        match self {
            Format::Jpeg => "image/jpeg",
            Format::Png => "image/png",
            Format::Webp => "image/webp",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Format::Jpeg => "jpg",
            Format::Png => "png",
            Format::Webp => "webp",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Recipe {
    width: u32,
    height: u32,
    cover: bool,
    upscale: bool,
    format: Format,
    quality: u8,
    blur: u32,
    opacity: u8,
    background: [u8; 3],
    saturation: u16,
}

fn hex_color(text: &str) -> Option<[u8; 3]> {
    let text = text.trim_start_matches('#');
    if text.len() != 6 || !text.is_ascii() {
        return None;
    }
    let channel = |i: usize| u8::from_str_radix(&text[i..i + 2], 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?])
}

fn recipe<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Option<Recipe> {
    let number = |name: &str| get(name).map(|v| v.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0));
    let side = |name: &str| number(name)?.map(|n| (n as u32).min(LARGEST_SIDE));
    let extra = |name: &str, unset: f64, most: f64| number(name).map_or(Some(unset), |n| n.map(|n| n.min(most)));
    let (mut width, mut height) = (side("width")?, side("height")?);
    if width == 0 || height == 0 {
        (width, height) = (DEFAULT_BOX, DEFAULT_BOX);
    }
    let on = |name: &str| matches!(get(name), Some("1" | "true"));
    Some(Recipe {
        width,
        height,
        cover: on("minSize"),
        upscale: on("upscale"),
        format: match get("format") {
            Some("png") => Format::Png,
            Some("webp") => Format::Webp,
            _ => Format::Jpeg,
        },
        quality: match extra("quality", f64::from(JPEG_QUALITY), 100.0)? as u8 {
            0 => JPEG_QUALITY,
            q => q,
        },
        blur: extra("blur", 0.0, 100.0)? as u32,
        opacity: extra("opacity", 100.0, 100.0)? as u8,
        background: get("background").and_then(hex_color).unwrap_or([0; 3]),
        saturation: extra("saturation", 100.0, 300.0)? as u16,
    })
}

/// The size a picture is scaled to: inside the box, or covering it, never stretched.
fn target(width: u32, height: u32, r: &Recipe) -> (u32, u32) {
    let (across, down) = (f64::from(r.width) / f64::from(width.max(1)), f64::from(r.height) / f64::from(height.max(1)));
    let mut scale = if r.cover { across.max(down) } else { across.min(down) };
    if !r.upscale {
        scale = scale.min(1.0);
    }
    let pixels = f64::from(width) * f64::from(height) * scale * scale;
    if pixels > LARGEST_PIXELS as f64 {
        scale *= (LARGEST_PIXELS as f64 / pixels).sqrt();
    }
    let side = |v: u32| ((f64::from(v) * scale).round() as u32).clamp(1, LARGEST_SIDE);
    (side(width), side(height))
}

/// Reads a picture, turned upright as its camera data says.
fn decode(data: &[u8]) -> Option<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(30_000);
    limits.max_image_height = Some(30_000);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    // `from_decoder` allocates whatever the header claims; `limits` does not cover it.
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > LARGEST_SOURCE_PIXELS {
        return None;
    }
    let orientation = decoder.orientation().ok();
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        picture.apply_orientation(orientation);
    }
    Some(match picture {
        DynamicImage::ImageRgb8(_) | DynamicImage::ImageRgba8(_) => picture,
        p if p.color().has_alpha() => DynamicImage::ImageRgba8(p.to_rgba8()),
        p => DynamicImage::ImageRgb8(p.to_rgb8()),
    })
}

fn resize(source: &DynamicImage, width: u32, height: u32, crop: bool) -> Option<DynamicImage> {
    if (width, height) == (source.width(), source.height()) {
        return Some(source.clone());
    }
    let mut out = DynamicImage::new(width, height, source.color());
    let options = ResizeOptions::new();
    let options = if crop { options.fit_into_destination(None) } else { options };
    Resizer::new().resize(source, &mut out, &options).ok()?;
    Some(out)
}

fn adjust(picture: DynamicImage, r: &Recipe) -> DynamicImage {
    let mut picture = picture;
    if r.blur > 0 {
        picture = picture.fast_blur(r.blur as f32);
    }
    if r.saturation == 100 && r.opacity == 100 && !(r.format == Format::Jpeg && picture.color().has_alpha()) {
        return picture;
    }
    let mut pixels = picture.into_rgba8();
    let amount = f32::from(r.saturation) / 100.0;
    let opacity = f32::from(r.opacity) / 100.0;
    for pixel in pixels.pixels_mut() {
        let [red, green, blue, alpha] = pixel.0.map(f32::from);
        let grey = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
        let shown = alpha / 255.0 * opacity;
        let mix = |c: f32, back: u8| {
            let saturated = (grey + (c - grey) * amount).clamp(0.0, 255.0);
            (saturated * shown + f32::from(back) * (1.0 - shown)).round() as u8
        };
        *pixel = Rgba([mix(red, r.background[0]), mix(green, r.background[1]), mix(blue, r.background[2]), 255]);
    }
    DynamicImage::ImageRgba8(pixels)
}

fn encode(picture: &DynamicImage, format: Format, quality: u8) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    match format {
        Format::Jpeg => DynamicImage::ImageRgb8(picture.to_rgb8()).write_with_encoder(JpegEncoder::new_with_quality(&mut out, quality)).ok()?,
        Format::Png => picture.write_to(&mut Cursor::new(&mut out), ImageFormat::Png).ok()?,
        Format::Webp => picture.write_to(&mut Cursor::new(&mut out), ImageFormat::WebP).ok()?,
    }
    Some(out)
}

fn render(data: &[u8], r: &Recipe) -> Option<Vec<u8>> {
    let source = decode(data)?;
    let (width, height) = target(source.width(), source.height(), r);
    encode(&adjust(resize(&source, width, height, false)?, r), r.format, r.quality)
}

/// Lays pictures out two by two; with fewer than four they repeat, and a single one fills the frame.
fn grid(pictures: &[Vec<u8>], width: u32, height: u32) -> Option<Vec<u8>> {
    let decoded: Vec<DynamicImage> = pictures.iter().filter_map(|p| decode(p)).take(4).collect();
    let cells = if decoded.len() > 1 { 2 } else { 1 };
    let mut canvas = RgbaImage::new(width, height);
    for slot in 0..cells * cells {
        let picture = decoded.get(slot as usize % decoded.len().max(1))?;
        let (column, row) = (slot % cells, slot / cells);
        let (left, top) = (width * column / cells, height * row / cells);
        let (right, bottom) = (width * (column + 1) / cells, height * (row + 1) / cells);
        let tile = resize(picture, (right - left).max(1), (bottom - top).max(1), true)?;
        imageops::replace(&mut canvas, &tile.to_rgba8(), left.into(), top.into());
    }
    encode(&DynamicImage::ImageRgba8(canvas), Format::Jpeg, JPEG_QUALITY)
}

/// Removes the oldest files under `folder` until what is left fits in `limit`.
fn prune(folder: &Path, limit: u64) {
    let mut pending = vec![folder.to_path_buf()];
    let mut files = Vec::new();
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            match entry.metadata() {
                Ok(m) if m.is_dir() => pending.push(entry.path()),
                Ok(m) => files.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), entry.path())),
                Err(_) => {}
            }
        }
    }
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, size, path) in files {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

/// Keeps the picture cache within its size: checked again after every tenth of it written.
pub fn wrote(app: &Shared, bytes: usize) {
    let written = &app.play.pictures.1;
    if written.fetch_add(bytes as u64, Ordering::Relaxed) + bytes as u64 >= DISK_LIMIT / 10 {
        written.store(0, Ordering::Relaxed);
        let folder = app.dirs.cache.join("PhotoTranscoder");
        tokio::task::spawn_blocking(move || prune(&folder, DISK_LIMIT));
    }
}

fn cache_file(app: &Shared, key: &str, format: Format) -> PathBuf {
    app.dirs.cache.join("PhotoTranscoder").join(&key[..2]).join(format!("{key}.{}", format.extension()))
}

fn reply(req: &Req, key: &str, format: Format, body: Bytes, cache_control: &'static str) -> R {
    let tag = format!("\"{key}\"");
    let unchanged = req.headers.get(header::IF_NONE_MATCH).is_some_and(|v| v.to_str().is_ok_and(|v| v.contains(&tag)));
    let mut response = if unchanged {
        bytes_reply(StatusCode::NOT_MODIFIED, format.mime(), Bytes::new())
    } else {
        bytes_reply(StatusCode::OK, format.mime(), body)
    };
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_control));
    if let Ok(tag) = HeaderValue::from_str(&tag) {
        response.headers_mut().insert(header::ETAG, tag);
    }
    Ok(response)
}

/// The picture for `key`, from memory, from disk, or made now.
async fn cached(app: &Shared, key: &str, format: Format, make: impl FnOnce() -> Option<Vec<u8>> + Send + 'static) -> Result<Bytes, Fail> {
    if let Some(found) = app.play.pictures.get(key) {
        return Ok(found);
    }
    let file = cache_file(app, key, format);
    if let Ok(found) = tokio::fs::read(&file).await {
        let found = Bytes::from(found);
        app.play.pictures.put(key.to_owned(), found.clone());
        return Ok(found);
    }
    let _turn = WORKERS.acquire().await.map_err(|_| Fail::BROKEN)?;
    let made = Bytes::from(tokio::task::spawn_blocking(make).await.map_err(|_| Fail::BROKEN)?.ok_or(Fail::MISSING)?);
    if let Some(dir) = file.parent() {
        let partial = file.with_extension(crate::util::random_token(8));
        if tokio::fs::create_dir_all(dir).await.is_ok() && tokio::fs::write(&partial, &made).await.is_ok() {
            let _ = tokio::fs::rename(&partial, &file).await;
        }
    }
    wrote(app, made.len());
    app.play.pictures.put(key.to_owned(), made.clone());
    Ok(made)
}

/// Paths of this server that answer with a picture. Anything else is refused: some other paths change things on a GET.
fn is_picture_path(segments: &[String]) -> bool {
    let parts: Vec<&str> = segments.iter().map(String::as_str).collect();
    let element = |e: &str| matches!(e, "thumb" | "art" | "banner" | "clearLogo" | "squareArt" | "composite" | "file" | "theme");
    match parts.as_slice() {
        ["library", "metadata" | "sections" | "collections", _, what, ..] => element(what),
        ["playlists", _, "composite", ..] => true,
        ["library", "media", ..] | [":", "resources", ..] => true,
        ["library", "parts", _, "indexes", ..] => true,
        _ => false,
    }
}

/// The bytes a path of this server answers with, asked for on behalf of the same user.
async fn own_picture(app: &Shared, req: &Req, address: &str) -> Result<Bytes, Fail> {
    let (path, query) = address.split_once('?').unwrap_or((address, ""));
    let segments: Vec<String> = path.split('/').filter(|s| !s.is_empty()).map(crate::util::path_decode).collect();
    if !is_picture_path(&segments) {
        return Err(Fail::MISSING);
    }
    let inner = Req {
        method: Method::GET,
        path: path.to_owned(),
        segments,
        query: crate::http::parse_query(query),
        headers: HeaderMap::new(),
        body: Bytes::new(),
        peer: req.peer,
        user: req.user.clone(),
        wants_json: false,
        shows_files: false,
    };
    let response = Box::pin(crate::api::route(app, &inner)).await?;
    if !response.status().is_success() {
        return Err(Fail(response.status()));
    }
    axum::body::to_bytes(response.into_body(), remote::size_limit(app)).await.map_err(|_| Fail::MISSING)
}

pub async fn transcode(app: &Shared, req: &Req) -> R {
    let address = req.get("url").filter(|u| !u.is_empty()).ok_or(Fail::BAD)?;
    let recipe = recipe(|name| req.get(name)).ok_or(Fail::BAD)?;
    let host = req.headers.get(header::HOST).and_then(|h| h.to_str().ok());
    let guide = match reqwest::Url::parse(address) {
        Ok(url) if crate::tv::is_guide_server(app, &url).await => Some(remote::Address::Elsewhere(url)),
        _ => None,
    };
    let source = match guide.or_else(|| remote::classify(address, host)).ok_or(Fail::MISSING)? {
        remote::Address::Own(path) => own_picture(app, req, &path).await?,
        remote::Address::Elsewhere(url) => remote::fetch(app, url).await?,
    };
    let key = crate::util::sha1_hex(format!("{}:{recipe:?}", crate::util::sha1_hex(&source)));
    let work = recipe.clone();
    let picture = cached(app, &key, recipe.format, move || render(&source, &work)).await?;
    reply(req, &key, recipe.format, picture, CACHE_CONTROL)
}

/// The items whose posters stand for a playlist, collection, album, show or library.
fn members(lib: &Library, user: &crate::http::User, owner: &str, id: Id) -> Vec<Id> {
    let ids = match (owner, lib.items.get(&id)) {
        ("sections", _) => {
            let Some(section) = lib.section(id) else { return Vec::new() };
            lib.of_kind(id, section.kind).to_vec()
        }
        (_, Some(item)) if !crate::edit::may_see(lib, item, user) => Vec::new(),
        (_, Some(item)) if item.kind == kind::PLAYLIST => {
            let listed = lib.generators.get(&id).into_iter().flatten().filter_map(|g| g.item);
            listed.flat_map(|i| lib.leaves(i)).collect()
        }
        (_, Some(item)) if item.kind == kind::COLLECTION => lib.collection_items(item),
        (_, Some(item)) if !item.children.is_empty() => lib.leaves(id),
        (_, Some(_)) => vec![id],
        _ => Vec::new(),
    };
    ids.into_iter().filter(|i| lib.items.get(i).is_some_and(|i| crate::edit::may_see(lib, i, user))).collect()
}

/// The picture that best shows an item in a tile: a poster rather than a film still, an album cover rather than a track.
fn poster(lib: &Library, id: Id) -> Option<Id> {
    let item = lib.items.get(&id)?;
    let upper = match item.kind {
        kind::EPISODE => lib.grandparent(item),
        kind::TRACK => lib.parent(item),
        _ => None,
    };
    let shown = upper.filter(|u| !u.thumb.is_empty()).unwrap_or(item);
    (!shown.thumb.is_empty()).then_some(shown.id)
}

pub async fn composite(app: &Shared, req: &Req, owner: &str, id: &str) -> R {
    let id: Id = id.parse().map_err(|_| Fail::MISSING)?;
    let side = |name: &str| req.num::<u32>(name).filter(|v| *v > 0).unwrap_or(COMPOSITE_SIDE).clamp(16, 2048);
    let (width, height) = (side("width"), side("height"));
    let chosen = {
        let lib = app.store.lib.read();
        let mut chosen: Vec<Id> = Vec::new();
        for member in members(&lib, &req.user, owner, id) {
            if let Some(shown) = poster(&lib, member).filter(|s| !chosen.contains(s)) {
                chosen.push(shown);
            }
            if chosen.len() == 4 {
                break;
            }
        }
        chosen
    };
    let mut pictures = Vec::new();
    for item in chosen {
        if let Ok(picture) = own_picture(app, req, &format!("/library/metadata/{item}/thumb")).await {
            pictures.push(picture);
        }
    }
    if pictures.is_empty() {
        return Err(Fail::MISSING);
    }
    let seen: String = pictures.iter().map(crate::util::sha1_hex).collect();
    let key = crate::util::sha1_hex(format!("composite:{seen}:{width}x{height}"));
    let picture = cached(app, &key, Format::Jpeg, move || {
        let pictures: Vec<Vec<u8>> = pictures.iter().map(|p| p.to_vec()).collect();
        grid(&pictures, width, height)
    })
    .await?;
    reply(req, &key, Format::Jpeg, picture, "no-cache")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(query: &str) -> Option<Recipe> {
        let pairs = crate::http::parse_query(query);
        recipe(|name| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()))
    }

    fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        encode(&DynamicImage::ImageRgba8(RgbaImage::from_pixel(width, height, Rgba(color))), Format::Png, 90).unwrap()
    }

    #[test]
    fn both_sides_are_needed() {
        assert!(asked("width=100").is_none() && asked("height=100").is_none() && asked("width=-5&height=abc").is_none());
        let zero = asked("width=0&height=0").unwrap();
        assert_eq!((zero.width, zero.height), (DEFAULT_BOX, DEFAULT_BOX));
        assert_eq!(asked("width=999999&height=10").unwrap().width, LARGEST_SIDE);
    }

    #[test]
    fn sizes_match_plex() {
        let size = |query: &str| target(1920, 2880, &asked(query).unwrap());
        assert_eq!(size("width=100&height=100"), (67, 100));
        assert_eq!(size("width=100&height=100&minSize=1"), (100, 150));
        assert_eq!(size("width=4000&height=4000"), (1920, 2880));
        assert_eq!(size("width=4000&height=4000&upscale=1"), (2667, 4000));
    }

    #[test]
    fn renders_each_format_and_effect() {
        let source = png(40, 60, [200, 100, 50, 255]);
        for (format, mime) in [("jpeg", "image/jpeg"), ("png", "image/png"), ("webp", "image/webp")] {
            let out = render(&source, &asked(&format!("width=20&height=20&format={format}&blur=3")).unwrap()).unwrap();
            assert_eq!(crate::api::images::sniff(&out), mime);
        }
        let grey = render(&source, &asked("width=4&height=4&saturation=0&format=png").unwrap()).unwrap();
        let [r, g, b, _] = decode(&grey).unwrap().to_rgba8().get_pixel(0, 0).0;
        assert!(r == g && g == b);
        let faded = render(&source, &asked("width=4&height=4&opacity=0&background=ff0000&format=png").unwrap()).unwrap();
        assert_eq!(decode(&faded).unwrap().to_rgba8().get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert!(render(b"not a picture", &asked("width=4&height=4").unwrap()).is_none());
    }

    #[test]
    fn a_grid_fills_the_frame() {
        let out = grid(&[png(10, 10, [255, 0, 0, 255]), png(10, 30, [0, 0, 255, 255])], 40, 40).unwrap();
        let picture = decode(&out).unwrap().to_rgb8();
        assert!(picture.get_pixel(5, 5).0[0] > 200 && picture.get_pixel(35, 5).0[2] > 200 && picture.get_pixel(5, 35).0[0] > 200);
        assert!(grid(&[], 40, 40).is_none());
    }

    #[test]
    fn a_picture_claiming_to_be_enormous_is_not_unpacked() {
        let mut bomb = png(1, 1, [0; 4]);
        bomb[16..24].copy_from_slice(&[0, 0, 0x75, 0x30, 0, 0, 0x75, 0x30]);
        let crc = crc32(&bomb[12..29]);
        bomb[29..33].copy_from_slice(&crc.to_be_bytes());
        assert!(decode(&bomb).is_none());
    }

    fn crc32(data: &[u8]) -> u32 {
        !data.iter().fold(!0u32, |crc, byte| (0..8).fold(crc ^ u32::from(*byte), |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())))
    }

    #[test]
    fn the_cache_drops_its_oldest_files() {
        let dir = std::env::temp_dir().join(format!("symplex-prune-{}", crate::util::random_token(8)));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        for (i, name) in ["a/old", "new"].iter().enumerate() {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            file.set_len(100).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(i as u64 + 1)).unwrap();
        }
        prune(&dir, 150);
        assert!(!dir.join("a/old").exists() && dir.join("new").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_picture_paths_are_followed() {
        let allowed = |path: &str| is_picture_path(&path.split('/').filter(|s| !s.is_empty()).map(str::to_owned).collect::<Vec<_>>());
        assert!(allowed("/library/metadata/1/thumb/2") && allowed("/:/resources/movie.png") && allowed("/playlists/3/composite/4"));
        assert!(!allowed("/:/scrobble") && !allowed("/library/parts/1/2/file.mkv") && !allowed("/photo/:/transcode") && !allowed("/"));
    }
}
