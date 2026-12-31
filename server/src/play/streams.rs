use super::library::{self, Source};
use super::subs::{self, Cue, Format};
use super::tools;
use crate::app::{App, Shared};
use crate::el::El;
use crate::http::{Fail, R, Req, bytes_reply, empty};
use crate::model::*;
use crate::util;
use http::StatusCode;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

const UPLOAD_LIMIT: usize = 10 * 1024 * 1024;
const NOT_SERVED: Fail = Fail(StatusCode::NOT_IMPLEMENTED);
const SUBTITLE: u8 = 3;
const LYRICS: u8 = 4;

struct Found {
    source: Source,
    stream: Stream,
}

fn find(app: &App, req: &Req, id: Id) -> Result<Found, Fail> {
    let part = {
        let lib = app.store.lib.read();
        let owner = *lib.stream_owner.get(&id).ok_or(Fail::MISSING)?;
        let item = library::item_for(&lib, req, owner)?;
        item.parts().find(|p| p.streams.iter().any(|s| s.id == id)).map(|p| p.id).ok_or(Fail::MISSING)?
    };
    let source = library::by_part(app, req, part)?;
    let stream = source.part.streams.iter().find(|s| s.id == id).cloned().ok_or(Fail::MISSING)?;
    Ok(Found { source, stream })
}

fn split_name(name: &str) -> Result<(Id, Option<&str>), Fail> {
    let (id, ext) = match name.split_once('.') {
        Some((id, ext)) => (id, Some(ext)),
        None => (name, None),
    };
    Ok((id.parse().map_err(|_| Fail::MISSING)?, ext))
}

/// Where the file of a sidecar or uploaded stream is on this computer.
pub fn external_file(app: &App, kind: u8, guid: &str, url: &str) -> Option<PathBuf> {
    if let Some(path) = url.strip_prefix("file://") {
        return Some(app.real_path(&util::path_decode(path)));
    }
    let inside = |base: PathBuf, rest: &str| (!rest.split('/').any(|p| p == "..")).then(|| base.join(rest));
    if let Some(rest) = url.strip_prefix("upload://") {
        return inside(app.dirs.bundle(kind, guid).join("Uploads"), rest);
    }
    if let Some(rest) = url.strip_prefix("media://") {
        return inside(app.dirs.data.join("Media/localhost"), rest);
    }
    if let Some(rest) = url.strip_prefix("metadata://") {
        let base = app.dirs.bundle(kind, guid).join("Contents");
        return ["_combined", "_stored"].iter().filter_map(|d| inside(base.join(d), rest)).find(|p| p.exists());
    }
    None
}

async fn extract(app: &App, part: &Part, stream: &Stream, format: Format) -> Result<Vec<u8>, Fail> {
    let index = stream.index.ok_or(Fail::MISSING)?;
    let file = app.real_path(&part.file);
    let meta = tokio::fs::metadata(&file).await?;
    let stamp = meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let key = util::sha1_hex(format!("{}:{}:{stamp}:{index}", file.display(), meta.len()));
    let dir = app.dirs.cache.join("Subtitles");
    let cached = dir.join(format!("{key}.{}", format.extension()));
    if let Ok(bytes) = tokio::fs::read(&cached).await {
        return Ok(bytes);
    }
    tokio::fs::create_dir_all(&dir).await?;
    let temp = dir.join(format!("{key}.{}.{}", util::random_token(6), format.extension()));
    let mut command = tokio::process::Command::new(&*tools::FFMPEG);
    command.args(["-v", "error", "-nostdin", "-y", "-i"]).arg(&file).args(["-map", &format!("0:{index}")]);
    command.arg(&temp).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(120), command.output()).await.map_err(|_| Fail::BROKEN)??;
    if !output.status.success() {
        tracing::warn!("subtitle extraction failed: {}", String::from_utf8_lossy(&output.stderr).trim());
        let _ = tokio::fs::remove_file(&temp).await;
        return Err(Fail::BROKEN);
    }
    tokio::fs::rename(&temp, &cached).await?;
    Ok(tokio::fs::read(&cached).await?)
}

fn offset_of(stream: &Stream) -> i64 {
    stream.extra.get("ma:offset").and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// The raw bytes of a subtitle stream and the format they are in.
async fn original(app: &App, source: &Source, stream: &Stream) -> Result<(Vec<u8>, Format), Fail> {
    let format = Format::parse(&stream.codec);
    if stream.url.is_empty() {
        if !subs::is_text_codec(&stream.codec) {
            return Err(NOT_SERVED);
        }
        let wanted = if format == Some(Format::Ass) { Format::Ass } else { Format::Srt };
        return Ok((extract(app, &source.part, stream, wanted).await?, wanted));
    }
    let path = external_file(app, source.kind, &source.guid, &stream.url).ok_or(Fail::MISSING)?;
    if tokio::fs::metadata(&path).await?.len() > UPLOAD_LIMIT as u64 * 4 {
        return Err(Fail::MISSING);
    }
    let format = format.or_else(|| path.extension().and_then(|e| e.to_str()).and_then(Format::parse));
    Ok((tokio::fs::read(&path).await?, format.ok_or(NOT_SERVED)?))
}

/// Cues of a text stream with its stored delay applied, for burning in and for HLS.
pub async fn cues(app: &App, source: &Source, stream: &Stream) -> Result<Vec<Cue>, Fail> {
    let (bytes, _) = original(app, source, stream).await?;
    let mut cues = subs::parse(&subs::decode(&bytes));
    subs::shift(&mut cues, offset_of(stream));
    Ok(cues)
}

pub async fn serve(app: &Shared, req: &Req, name: &str) -> R {
    let (id, ext) = split_name(name)?;
    let found = find(app, req, id)?;
    if !matches!(found.stream.kind, SUBTITLE | LYRICS) {
        return Err(NOT_SERVED);
    }
    if found.stream.kind == LYRICS {
        let path = external_file(app, found.source.kind, &found.source.guid, &found.stream.url).ok_or(Fail::MISSING)?;
        return Ok(bytes_reply(StatusCode::OK, "text/plain; charset=utf-8", tokio::fs::read(path).await?));
    }
    let (bytes, native) = original(app, &found.source, &found.stream).await?;
    let wanted = req.get("format").and_then(Format::parse).or_else(|| ext.and_then(Format::parse)).unwrap_or(native);
    let encoding = req.get("encoding");
    if wanted == native && encoding.is_none() && offset_of(&found.stream) == 0 {
        return Ok(bytes_reply(StatusCode::OK, "text/html", bytes));
    }
    let mut cues = subs::parse(&subs::decode(&bytes));
    subs::shift(&mut cues, offset_of(&found.stream));
    let (body, charset) = subs::encode(&subs::write(&cues, wanted), encoding.unwrap_or("utf-8"));
    let kind = if wanted == Format::Vtt { "text/vtt" } else { "text/plain" };
    Ok(bytes_reply(StatusCode::OK, &format!("{kind}; charset={charset}"), body))
}

pub fn offset(app: &Shared, req: &Req, name: &str) -> R {
    req.admin()?;
    let (id, _) = split_name(name)?;
    let found = find(app, req, id)?;
    let offset: i64 = req.num("offset").ok_or(Fail::BAD)?;
    if found.stream.kind != SUBTITLE || !subs::is_text_codec(&found.stream.codec) {
        return Err(Fail::BAD);
    }
    app.store.update(found.source.item, |_, item| {
        for stream in item.media.iter_mut().flat_map(|m| m.parts.iter_mut()).flat_map(|p| p.streams.iter_mut()).filter(|s| s.id == id) {
            stream.extra.set("ma:offset", offset.to_string());
        }
    });
    empty()
}

/// A sidecar file is only deleted when it is a subtitle file in the folder of the video or below it.
fn may_delete(file: &Path, video: &Path) -> bool {
    let subtitle = file.extension().and_then(|e| e.to_str()).is_some_and(|e| ["srt", "ass", "ssa", "vtt", "smi", "sub", "idx", "sup"].contains(&e.to_ascii_lowercase().as_str()));
    let beside = video.parent().is_some_and(|dir| file.starts_with(dir));
    subtitle && beside && !file.components().any(|c| c == std::path::Component::ParentDir)
}

async fn delete(app: &Shared, found: Found) -> R {
    let Found { source, stream } = found;
    if stream.kind != SUBTITLE || stream.index.is_some() || stream.url.is_empty() {
        return Err(Fail::FORBIDDEN);
    }
    if let Some(file) = external_file(app, source.kind, &source.guid, &stream.url) {
        let uploaded = stream.url.starts_with("upload://") || stream.url.starts_with("media://");
        if uploaded || may_delete(&file, &app.real_path(&source.part.file)) {
            if let Err(e) = tokio::fs::remove_file(&file).await {
                tracing::warn!("could not delete a subtitle file: {e}");
            }
        }
    }
    app.store.update(source.item, |_, item| {
        for part in item.media.iter_mut().flat_map(|m| m.parts.iter_mut()) {
            part.streams.retain(|s| s.id != stream.id);
        }
    });
    empty()
}

pub async fn remove(app: &Shared, req: &Req, name: &str) -> R {
    req.admin()?;
    let (id, _) = split_name(name)?;
    let found = find(app, req, id)?;
    delete(app, found).await
}

pub async fn remove_from(app: &Shared, req: &Req, item: &str, stream: &str) -> R {
    req.admin()?;
    let item: Id = item.parse().map_err(|_| Fail::MISSING)?;
    let (id, _) = split_name(stream)?;
    let found = find(app, req, id)?;
    if found.source.item != item {
        return Err(Fail::MISSING);
    }
    delete(app, found).await
}

/// Online subtitle search has no provider here, so it always finds nothing.
pub fn search(app: &Shared, req: &Req, id: &str) -> R {
    let id: Id = id.parse().map_err(|_| Fail::MISSING)?;
    library::item_for(&app.store.lib.read(), req, id)?;
    req.reply(El::container().a("size", 0))
}

pub async fn upload(app: &Shared, req: &Req, id: &str) -> R {
    req.admin()?;
    let id: Id = id.parse().map_err(|_| Fail::MISSING)?;
    if req.body.is_empty() || req.body.len() > UPLOAD_LIMIT {
        return Err(Fail::BAD);
    }
    let title = req.get("title").unwrap_or("");
    let named = title.rsplit_once('.').and_then(|(stem, ext)| Format::parse(ext).map(|f| (stem, f)));
    let format = match req.get("format") {
        Some(f) => Format::parse(f).ok_or(Fail::BAD)?,
        None => named.map_or(Format::Srt, |(_, f)| f),
    };
    if subs::parse(&subs::decode(&req.body)).is_empty() {
        return Err(Fail::BAD);
    }
    let title = named.map_or(title, |(stem, _)| stem).to_owned();
    let language = req.get("language").and_then(crate::lang::find).map_or("", |l| if l.two.is_empty() { l.three } else { l.two });
    let wanted_media = req.num::<Id>("mediaItemID");
    let (kind, guid, part) = {
        let lib = app.store.lib.read();
        let item = library::item_for(&lib, req, id)?;
        let media = item.media.iter().find(|m| wanted_media.is_none_or(|w| w == m.id)).ok_or(Fail::MISSING)?;
        (item.kind, item.guid.clone(), media.parts.first().map(|p| p.id).ok_or(Fail::MISSING)?)
    };
    let folder = if language.is_empty() { "unknown" } else { language };
    let relative = format!("subtitles/{folder}/{}.{}", util::sha1_hex(&req.body), format.extension());
    let target = app.dirs.bundle(kind, &guid).join("Uploads").join(&relative);
    if let Some(dir) = target.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    tokio::fs::write(&target, &req.body).await?;
    let url = format!("upload://{relative}");
    let mut stream = Stream { kind: SUBTITLE, url: url.into(), codec: format.extension().into(), language: language.into(), ..Stream::default() };
    stream.forced = req.flag("forced");
    stream.extra.set("ma:format", format.extension());
    stream.extra.set("ma:transient", "0");
    if !title.is_empty() {
        stream.extra.set("ma:title", title);
    }
    if req.flag("hearingImpaired") {
        stream.extra.set("ma:hearingImpaired", "1");
    }
    let stream_id = app
        .store
        .update(id, |_, item| {
            let target = item.media.iter_mut().flat_map(|m| m.parts.iter_mut()).find(|p| p.id == part)?;
            if let Some(same) = target.streams.iter().find(|s| s.url == stream.url) {
                return Some(same.id);
            }
            stream.id = crate::store::next(&app.store.ids.stream);
            target.streams.push(stream.clone());
            Some(stream.id)
        })
        .flatten()
        .ok_or(Fail::MISSING)?;
    super::files::choose(app, req.user.id, part, None, Some(stream_id));
    empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_subtitles_beside_the_video_are_deleted() {
        let video = Path::new("/m/Film/Film.mkv");
        assert!(may_delete(Path::new("/m/Film/Film.en.srt"), video));
        assert!(may_delete(Path::new("/m/Film/Subs/en.ass"), video));
        assert!(!may_delete(Path::new("/m/Film/Film.mkv"), video));
        assert!(!may_delete(Path::new("/m/Other/x.srt"), video));
        assert!(!may_delete(Path::new("/m/Film/../Other/x.srt"), video));
    }
}
