//! Fills in what the scanner could not know from names: codecs, streams, hashes and photo thumbnails.

use super::events::Task;
use super::probe::{self, Probe};
use super::{hash, runner, tools};
use crate::app::{App, Shared};
use crate::model::*;
use crate::util;
use futures_util::StreamExt;
use image::ImageDecoder;
use rustc_hash::FxHashMap;
use std::path::Path;

const VIDEO_VERSION: i32 = 8;
const AUDIO_VERSION: i32 = 4;
const PHOTO_VERSION: i32 = 6;
/// Marks a file that could not be read, so every scan does not try it again.
const FAILED_VERSION: i32 = 1;
const THUMBNAIL_EDGE: u32 = 720;

pub struct Job {
    path: String,
    photo: bool,
    targets: Vec<(Id, Id)>,
}

pub fn pending(lib: &Library, items: impl IntoIterator<Item = Id>) -> Vec<Job> {
    let mut jobs: FxHashMap<String, Job> = Default::default();
    for item in items.into_iter().filter_map(|id| lib.items.get(&id)) {
        for m in item.media().iter().filter(|m| m.analysis_version == 0 && m.deleted_at.is_none()) {
            for p in m.parts.iter().filter(|p| !p.file.is_empty() && p.deleted_at.is_none()) {
                let job = jobs.entry(p.file.to_string()).or_insert_with(|| Job { path: p.file.to_string(), photo: item.kind == kind::PHOTO, targets: Vec::new() });
                job.targets.push((item.id, p.id));
            }
        }
    }
    let mut out: Vec<Job> = jobs.into_values().collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn put_part(app: &App, item: &mut Full, part_id: Id, probe: Option<&Probe>) {
    let Some(media) = item.media.iter_mut().find(|m| m.parts.iter().any(|p| p.id == part_id)) else { return };
    let Some(at) = media.parts.iter().position(|p| p.id == part_id) else { return };
    let Some(probe) = probe else {
        media.analysis_version = FAILED_VERSION;
        return;
    };
    let part = &mut media.parts[at];
    let old: FxHashMap<(u8, Option<i32>, Str), (Id, Stream)> = part.streams.drain(..).map(|s| ((s.kind, s.index, s.url.clone()), (s.id, s))).collect();
    part.streams = probe
        .streams
        .iter()
        .map(|s| {
            let mut s = s.clone();
            let before = old.get(&(s.kind, s.index, s.url.clone()));
            s.id = before.map_or_else(|| crate::store::next(&app.store.ids.stream), |(id, _)| *id);
            s
        })
        .collect();
    part.duration = probe.duration;
    part.hash = probe.hash.as_str().into();
    part.subtitle_hash = probe.subtitle_hash.as_str().into();
    part.extra.remove("ma:indexes");
    for (k, v) in &probe.media_extra {
        part.extra.set(k, v.as_str());
    }
    part.extra.set("ma:container", probe.container.as_str());
    if probe.optimized {
        part.extra.set("ma:optimizedForStreaming", "1");
    }
    part.extra.set("pv:chapters", probe.chapters.as_str());
    if at == 0 {
        media.width = probe.width;
        media.height = probe.height;
        media.aspect = probe.aspect;
        media.fps = probe.fps;
        media.channels = probe.channels;
        media.video_codec = probe.video_codec.as_str().into();
        media.audio_codec = probe.audio_codec.as_str().into();
        media.container = probe.container.as_str().into();
        media.interlaced = probe.interlaced;
        media.color_trc = probe.color_trc.as_str().into();
        media.optimized = probe.optimized;
        media.bitrate = probe.bitrate;
        for (k, v) in &probe.media_extra {
            media.extra.set(k, v.as_str());
        }
    }
    let durations: Option<i64> = media.parts.iter().map(|p| p.duration).sum();
    media.duration = durations;
    media.size = media.parts.iter().map(|p| p.size).sum();
    if media.parts.len() > 1 {
        media.bitrate = durations.filter(|d| *d > 0).map(|d| media.size * 8000 / d);
    }
    media.analysis_version = if probe.video_codec.is_empty() { AUDIO_VERSION } else { VIDEO_VERSION };
    media.updated_at = util::now();
    if item.media.first().is_some_and(|m| m.parts.iter().any(|p| p.id == part_id)) && item.kind != kind::SHOW {
        item.duration = item.media[0].duration.into();
    }
}

/// Room for the 200 megapixel pictures some phones take.
const LARGEST_SCANNED_PIXELS: u64 = 250_000_000;

/// Decoding allocates what the header claims, so a picture claiming more than a camera makes is left alone.
fn oversized(path: &Path) -> bool {
    let claimed = image::ImageReader::open(path).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.into_dimensions().ok());
    claimed.is_some_and(|(w, h)| u64::from(w) * u64::from(h) > LARGEST_SCANNED_PIXELS)
}

fn thumbnail(source: &Path, target: &Path) -> Option<()> {
    let mut decoder = image::ImageReader::open(source).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    if picture.width().max(picture.height()) > THUMBNAIL_EDGE {
        picture = picture.thumbnail(THUMBNAIL_EDGE, THUMBNAIL_EDGE);
    }
    std::fs::create_dir_all(target.parent()?).ok()?;
    image::DynamicImage::ImageRgb8(picture.into_rgb8()).save_with_format(target, image::ImageFormat::Jpeg).ok()
}

async fn photo(app: &Shared, path: &Path) -> Option<(String, String)> {
    let source = path.to_owned();
    if tokio::task::spawn_blocking(move || oversized(&source)).await.ok()? {
        return None;
    }
    let source = path.to_owned();
    let hashed = tokio::task::spawn_blocking(move || hash::photo(&source)).await.ok()?.ok()?;
    let (a, b) = hashed.split_at(1);
    let relative = format!("{a}/{b}.bundle/Contents/Thumbnails/thumb1.jpg");
    let target = app.dirs.media_bundle(&hashed).join("Contents/Thumbnails/thumb1.jpg");
    let (source, made) = (path.to_owned(), target.clone());
    let drawn = tokio::task::spawn_blocking(move || made.is_file() || thumbnail(&source, &made).is_some()).await.ok()?;
    if !drawn {
        let filter = format!("scale='min({THUMBNAIL_EDGE},iw)':-2");
        let args = ["-i".into(), tools::input(path), "-frames:v".into(), "1".into(), "-vf".into(), filter.into(), tools::input(&target)];
        std::fs::create_dir_all(target.parent()?).ok()?;
        tools::ffmpeg(&args, std::time::Duration::from_secs(60)).await?;
    }
    Some((hashed, format!("media://{relative}")))
}

fn put_photo(app: &App, id: Id, part_id: Id, made: Option<(String, String)>) {
    app.store.update(id, |_, item| {
        for m in item.media.iter_mut().filter(|m| m.parts.iter().any(|p| p.id == part_id)) {
            m.analysis_version = if made.is_some() { PHOTO_VERSION } else { FAILED_VERSION };
            for p in m.parts.iter_mut().filter(|p| p.id == part_id) {
                if let Some((hash, _)) = &made {
                    p.hash = hash.as_str().into();
                }
            }
        }
        if let Some((_, thumb)) = &made {
            if !item.is_locked("thumb") {
                item.thumb = thumb.as_str().into();
            }
        }
    });
}

async fn one(app: Shared, job: Job) {
    let real = app.real_path(&job.path);
    if job.photo {
        let made = photo(&app, &real).await;
        for (item, part) in job.targets {
            put_photo(&app, item, part, made.clone());
        }
        return;
    }
    let found = probe::file(&real, &job.path).await;
    // A file is only written off when the tool that could not read it is known to work.
    if found.is_none() && !tools::ffprobe_works().await {
        return tracing::warn!("ffprobe does not work, files are left for a later scan");
    }
    if found.is_none() {
        tracing::warn!("could not analyse a file of item {}", job.targets[0].0);
    }
    for (item, part) in job.targets {
        app.store.update(item, |_, i| put_part(&app, i, part, found.as_ref()));
    }
}

/// Analyses with a fixed number of files open at once, stopping early when the task is cancelled.
pub async fn run(app: &Shared, jobs: Vec<Job>, task: Option<&Task>) {
    let total = jobs.len();
    let mut done = 0;
    let mut running = futures_util::stream::iter(jobs).map(|job| one(app.clone(), job)).buffer_unordered(runner::workers());
    while running.next().await.is_some() {
        done += 1;
        if let Some(t) = task {
            if t.cancelled() {
                return;
            }
            t.progress(20 + done * 60 / total.max(1), 100, "Analyzing");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_claiming_to_be_enormous_is_not_unpacked() {
        let file = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
        let header = |side: u32| [b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".as_slice(), &side.to_be_bytes(), &side.to_be_bytes(), b"\x08\0\0\0\0"].concat();
        let crc = |mut png: Vec<u8>| {
            let mut sum = flate2::Crc::new();
            sum.update(&png[12..]);
            png.extend(sum.sum().to_be_bytes());
            png.extend(*b"\0\0\0\0IDAT\x35\xaf\x06\x1e");
            png
        };
        std::fs::write(file.path(), crc(header(20_000))).unwrap();
        assert!(oversized(file.path()));
        std::fs::write(file.path(), crc(header(64))).unwrap();
        assert!(!oversized(file.path()));
    }

    #[test]
    fn damaged_pictures_never_panic_when_sized() {
        let file = tempfile::NamedTempFile::new().unwrap();
        for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg, image::ImageFormat::Gif, image::ImageFormat::WebP, image::ImageFormat::Bmp, image::ImageFormat::Tiff] {
            let mut seed = std::io::Cursor::new(Vec::new());
            image::RgbImage::new(8, 8).write_to(&mut seed, format).unwrap();
            for data in crate::util::mangled(seed.get_ref(), 200) {
                std::fs::write(file.path(), data).unwrap();
                if !oversized(file.path()) {
                    let _ = image::ImageReader::open(file.path()).unwrap().with_guessed_format().unwrap().decode();
                }
            }
        }
    }
}
