use super::art;
use super::runner::{self, Request};
use crate::app::Shared;
use crate::http::{Fail, R, Req, bytes_reply, empty};
use crate::model::Id;
use http::{HeaderValue, Method, StatusCode, header};

const CHAPTER_WIDTH: u32 = 320;

pub fn id_of(text: &str) -> Result<Id, Fail> {
    text.parse().map_err(|_| Fail::BAD)
}

fn section_ids(app: &Shared, req: &Req) -> Vec<Id> {
    app.store.lib.read().sections.iter().map(|s| s.id).filter(|s| req.user.can_see(*s)).collect()
}

/// A `path=` scan must stay inside one of the section's folders.
fn scope_of(app: &Shared, section: Id, path: &str) -> Result<Option<String>, Fail> {
    let path = path.trim_end_matches('/');
    if path.split('/').any(|p| p == "..") {
        return Err(Fail::BAD);
    }
    let lib = app.store.lib.read();
    let s = lib.section(section).ok_or(Fail::MISSING)?;
    let inside = s.locations.iter().any(|l| super::walk::within(path, &l.path));
    if inside { Ok(Some(path.to_owned())) } else { Err(Fail::BAD) }
}

fn refresh_section(app: &Shared, req: &Req, section: &str) -> R {
    req.admin()?;
    let section = id_of(section)?;
    if app.store.lib.read().section(section).is_none() {
        return Err(Fail::MISSING);
    }
    if req.method == Method::DELETE {
        runner::cancel(app, section);
        return empty();
    }
    let scope = match req.get("path").filter(|p| !p.is_empty()) {
        Some(p) => scope_of(app, section, p)?,
        None => None,
    };
    runner::request(app, section, Request { scope, force: req.flag("force") });
    empty()
}

fn refresh_all(app: &Shared, req: &Req) -> R {
    req.admin()?;
    for section in section_ids(app, req) {
        if req.method == Method::DELETE {
            runner::cancel(app, section);
        } else {
            runner::request(app, section, Request { scope: None, force: req.flag("force") });
        }
    }
    empty()
}

pub fn picture(bytes: Vec<u8>) -> R {
    let mut r = bytes_reply(StatusCode::OK, "image/jpeg", bytes);
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=2678400"));
    Ok(r)
}

/// A frame from the start of a chapter, made the first time it is asked for.
pub async fn chapter_picture(app: &Shared, media: Id, chapter: usize) -> Option<Vec<u8>> {
    let (file, hash, start) = {
        let lib = app.store.lib.read();
        let item = lib.media_owner.get(&media).and_then(|i| lib.items.get(i))?;
        let part = item.media.iter().find(|m| m.id == media)?.parts.first()?;
        let chapters: serde_json::Value = serde_json::from_str(part.extra.get("pv:chapters")?).ok()?;
        let start = chapters["Chapters"]["Chapter"][chapter.checked_sub(1)?]["start"].as_f64()?;
        (part.file.clone(), part.hash.clone(), start)
    };
    let cached = (!hash.is_empty()).then(|| app.dirs.media_bundle(&hash).join(format!("Contents/Chapters/chapter{chapter}.jpg")));
    if let Some(bytes) = cached.as_ref().and_then(|p| std::fs::read(p).ok()) {
        return Some(bytes);
    }
    let bytes = art::frame(&app.real_path(&file), start + 0.5, CHAPTER_WIDTH).await?;
    if let Some(path) = cached {
        let _ = path.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(path, &bytes);
    }
    Some(bytes)
}

async fn chapter_image(app: &Shared, req: &Req, media: &str, chapter: &str) -> R {
    let (media, chapter) = (id_of(media)?, chapter.parse::<usize>().map_err(|_| Fail::BAD)?);
    {
        let lib = app.store.lib.read();
        let item = lib.media_owner.get(&media).and_then(|i| lib.items.get(i)).ok_or(Fail::MISSING)?;
        if !super::manage::visible(&lib, &req.user, item) {
            return Err(Fail::MISSING);
        }
    }
    picture(chapter_picture(app, media, chapter).await.ok_or(Fail::MISSING)?)
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    let get = req.method == Method::GET;
    let post = req.method == Method::POST;
    let delete = req.method == Method::DELETE;
    Some(match path {
        ["library", "sections", "all", "refresh"] if get || post || delete => refresh_all(app, req),
        ["library", "sections", "refresh"] if post => refresh_all(app, req),
        ["library", "sections", id, "refresh"] if get || post || delete => refresh_section(app, req, id),
        ["library", "media", media, "chapterImages", chapter] if get => chapter_image(app, req, media, chapter).await,
        _ => {
            if let Some(found) = super::manage::route(app, req, path).await {
                return Some(found);
            }
            return super::providers::route(app, req, path).await;
        }
    })
}
