//! Routes that act on items: refresh, analyze, fix match, seek previews, colours and butler tasks.

use super::events::{self, Change, Task};
use super::routes::{id_of, picture};
use super::{analyze, apply, bif, butler, meta};
use crate::api::image_path;
use crate::app::{LIBRARY_ID, Shared};
use crate::el::El;
use crate::http::{Fail, R, Req, User, bytes_reply, empty};
use crate::model::*;
use http::{Method, StatusCode};
use image::ImageEncoder;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const IMAGE_LIMIT: (u32, u32) = (3840, 2160);

/// Extras belong to no library, so they are as visible as what they are extras of.
pub fn visible(lib: &Library, user: &User, item: &Item) -> bool {
    if item.section != 0 {
        return user.can_see(item.section);
    }
    let owner = lib.extras.iter().find(|(_, list)| list.contains(&item.id)).and_then(|(owner, _)| lib.items.get(owner));
    owner.map_or(user.admin, |o| user.can_see(o.section))
}

/// The ids in `1,2,3` that exist and the caller can see.
fn items(app: &Shared, req: &Req, list: &str) -> Result<Vec<Id>, Fail> {
    let lib = app.store.lib.read();
    let ids: Vec<Id> = list.split(',').map(id_of).collect::<Result<_, _>>()?;
    let seen = |id: &Id| lib.items.get(id).is_some_and(|i| visible(&lib, &req.user, i));
    if ids.iter().all(seen) { Ok(ids) } else { Err(Fail::MISSING) }
}

/// An item and everything below it.
fn tree(app: &Shared, id: Id) -> Vec<Id> {
    let lib = app.store.lib.read();
    let mut out = vec![id];
    let mut at = 0;
    while at < out.len() {
        out.extend(lib.items.get(&out[at]).map(|i| i.children.clone()).unwrap_or_default());
        at += 1;
    }
    out
}

fn refresh(app: &Shared, ids: Vec<Id>) {
    let app = app.clone();
    tokio::spawn(async move {
        let task = Task::start(&app, "library.refresh.items", "Refreshing metadata".to_owned(), None, Arc::new(AtomicBool::new(false)));
        for (done, id) in ids.iter().enumerate() {
            if task.cancelled() {
                break;
            }
            let title = app.store.lib.read().items.get(id).map(|i| i.title.to_string()).unwrap_or_default();
            task.progress(done, ids.len(), &title);
            let _ = meta::refresh(&app, *id, meta::Options { force: true, ..Default::default() }).await;
            events::timeline(&app, Change::Updated, [*id]);
        }
    });
}

fn analyze_items(app: &Shared, ids: Vec<Id>) {
    for id in &ids {
        app.store.update(*id, |_, item| item.media.iter_mut().for_each(|m| m.analysis_version = 0));
    }
    let app = app.clone();
    tokio::spawn(async move {
        let jobs = analyze::pending(&app.store.lib.read(), ids.iter().copied());
        let task = Task::start(&app, "media.analyze", "Analyzing media".to_owned(), None, Arc::new(AtomicBool::new(false)));
        analyze::run(&app, jobs, Some(&task)).await;
        events::timeline(&app, Change::Updated, ids);
    });
}

fn result(candidate: &meta::Candidate, kind_name: &'static str) -> El {
    El::new("SearchResult")
        .non_empty("thumb", &candidate.thumb)
        .a("type", kind_name)
        .a("guid", candidate.guid.clone())
        .a("name", candidate.title.clone())
        .opt("year", candidate.year.map(i64::from))
        .non_empty("summary", &candidate.summary)
        .a("score", i64::from(candidate.score))
}

async fn results(app: &Shared, req: &Req, q: meta::Query, agent: &str) -> R {
    let name = kind::NAMES.iter().find(|(k, _)| *k == q.kind).map_or("", |(_, n)| n);
    let found = if q.title.is_empty() { Vec::new() } else { meta::search(app, &q, agent).await.unwrap_or_default() };
    req.list(El::container().a("identifier", LIBRARY_ID), "SearchResult", found.iter().map(|c| result(c, name)).collect())
}

/// `/library/metadata/{id}/matches`
async fn matches_for(app: &Shared, req: &Req, id: &str) -> R {
    req.admin()?;
    let id = items(app, req, id)?[0];
    let (mut q, mut agent) = meta::query_for(app, id).ok_or(Fail::MISSING)?;
    if let Some(title) = req.get("title").filter(|t| !t.is_empty()) {
        (q.title, q.year) = (title.to_owned(), None);
    }
    q.year = req.num("year").or(q.year);
    if let Some(artist) = req.get("parentTitle").filter(|a| !a.is_empty()) {
        q.parent = artist.to_owned();
    }
    q.language = req.get("language").and_then(|l| l.split(['-', '_']).next()).filter(|l| l.len() == 2 && l.bytes().all(|b| b.is_ascii_lowercase())).map_or(q.language, str::to_owned);
    if let Some(wanted) = req.get("agent").filter(|a| !a.is_empty()) {
        agent = wanted.to_owned();
    }
    results(app, req, q, &agent).await
}

/// `/library/matches`, for something that is not in the library yet.
async fn matches_of(app: &Shared, req: &Req) -> R {
    let asked = req.get("type").and_then(|t| kind::parse(t)).unwrap_or(kind::MOVIE);
    let (wanted, title) = match asked {
        kind::EPISODE | kind::SEASON => (kind::SHOW, req.get("grandparentTitle").or_else(|| req.get("parentTitle")).or_else(|| req.get("title"))),
        kind::TRACK => (kind::ALBUM, req.get("parentTitle").or_else(|| req.get("title"))),
        k => (k, req.get("title")),
    };
    let q = meta::Query { kind: wanted, title: title.unwrap_or("").to_owned(), year: req.num("year"), language: "en".to_owned(), ..Default::default() };
    results(app, req, q, "").await
}

fn match_item(app: &Shared, req: &Req, id: &str) -> R {
    req.admin()?;
    let id = items(app, req, id)?[0];
    let guid = req.need("guid")?.to_owned();
    let name = req.get("name").filter(|n| !n.is_empty()).map(str::to_owned);
    let app = app.clone();
    tokio::spawn(async move {
        let _ = meta::refresh(&app, id, meta::Options { force: true, guid: Some(guid), name }).await;
        events::timeline(&app, Change::Updated, [id]);
    });
    empty()
}

fn part_hash(app: &Shared, req: &Req, part: &str) -> Result<String, Fail> {
    let part = id_of(part)?;
    let lib = app.store.lib.read();
    let item = lib.part_owner.get(&part).and_then(|i| lib.items.get(i)).ok_or(Fail::MISSING)?;
    if !visible(&lib, &req.user, item) {
        return Err(Fail::MISSING);
    }
    let found = item.media.iter().flat_map(|m| m.parts.iter()).find(|p| p.id == part).ok_or(Fail::MISSING)?;
    if found.hash.is_empty() { Err(Fail::MISSING) } else { Ok(found.hash.to_string()) }
}

async fn previews(app: &Shared, req: &Req, part: &str, offset: Option<&str>) -> R {
    let path = butler::index_path(app, &part_hash(app, req, part)?);
    let data = tokio::fs::read(path).await.map_err(|_| Fail::MISSING)?;
    match offset {
        Some(at) => {
            let at: u64 = at.parse().map_err(|_| Fail::BAD)?;
            picture(bif::picture_at(&data, at).ok_or(Fail::MISSING)?.to_vec())
        }
        None => Ok(bytes_reply(StatusCode::OK, "application/octet-stream", data)),
    }
}

/// `/services/ultrablur/colors?url=` for a library picture. Addresses elsewhere are not fetched.
fn colours(app: &Shared, req: &Req) -> R {
    let url = req.need("url")?;
    let path = url.split_once("://").map_or(url, |(_, rest)| rest.find('/').map_or("", |at| &rest[at..]));
    let path = path.split('?').next().unwrap_or("");
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let ["library", "metadata", id, what @ ("thumb" | "art"), ..] = segments[..] else { return Err(Fail::MISSING) };
    let id = items(app, req, id)?[0];
    let file = {
        let lib = app.store.lib.read();
        let item = lib.items.get(&id).ok_or(Fail::MISSING)?;
        let address = if what == "art" { &item.art } else { &item.thumb };
        image_path(app, item, address).ok_or(Fail::MISSING)?
    };
    let found = std::fs::read(file).ok().and_then(|b| meta::colours(&b)).ok_or(Fail::MISSING)?;
    let mut el = El::new("UltraBlurColors");
    for (name, value) in ["topLeft", "topRight", "bottomRight", "bottomLeft"].into_iter().zip(found) {
        el.set(name, value);
    }
    req.list(El::container(), "UltraBlurColors", vec![el])
}

fn hex(text: &str) -> Option<[f32; 3]> {
    let text = text.trim_start_matches('#');
    if text.len() != 6 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&text[at..at + 2], 16).ok().map(f32::from);
    Some([channel(0)?, channel(2)?, channel(4)?])
}

/// A soft gradient between four corner colours; `noise` dithers away the banding.
fn gradient(corners: [[f32; 3]; 4], width: u32, height: u32, noise: bool) -> Vec<u8> {
    let [top_left, top_right, bottom_right, bottom_left] = corners;
    let mut out = Vec::with_capacity((width * height * 3) as usize);
    let mut seed = 0x2545_f491u32;
    for y in 0..height {
        let down = y as f32 / (height.max(2) - 1) as f32;
        for x in 0..width {
            let across = x as f32 / (width.max(2) - 1) as f32;
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let grain = if noise { (seed % 5) as f32 - 2.0 } else { 0.0 };
            for c in 0..3 {
                let top = top_left[c] + (top_right[c] - top_left[c]) * across;
                let bottom = bottom_left[c] + (bottom_right[c] - bottom_left[c]) * across;
                out.push((top + (bottom - top) * down + grain).round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    out
}

async fn blurred(req: &Req) -> R {
    let corner = |name: &str| req.get(name).and_then(hex).ok_or(Fail::BAD);
    let corners = [corner("topLeft")?, corner("topRight")?, corner("bottomRight")?, corner("bottomLeft")?];
    let width = req.num::<u32>("width").unwrap_or(1920).clamp(1, IMAGE_LIMIT.0);
    let height = req.num::<u32>("height").unwrap_or(1080).clamp(1, IMAGE_LIMIT.1);
    let noise = req.flag("noise");
    let png = tokio::task::spawn_blocking(move || {
        let mut png = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut png);
        encoder.write_image(&gradient(corners, width, height, noise), width, height, image::ExtendedColorType::Rgb8).map(|()| png)
    })
    .await
    .ok()
    .and_then(Result::ok)
    .ok_or(Fail::BROKEN)?;
    Ok(bytes_reply(StatusCode::OK, "image/png", png))
}

fn butler_task(app: &Shared, req: &Req, name: Option<&str>) -> R {
    req.admin()?;
    let wanted = name.map(|n| butler::known(n).ok_or(Fail::MISSING)).transpose()?;
    match (&req.method, wanted) {
        (&Method::DELETE, _) => butler::stop(app, wanted),
        (_, Some(task)) => {
            butler::start(app, task);
        }
        (_, None) => {
            for task in crate::api::TASKS.iter().filter(|t| butler::enabled(app, t.name)) {
                butler::start(app, task.name);
            }
        }
    }
    empty()
}

async fn index_items(app: &Shared, req: &Req, list: &str) -> R {
    req.admin()?;
    let ids: Vec<Id> = items(app, req, list)?.into_iter().flat_map(|id| tree(app, id)).collect();
    let force = req.flag("force");
    let app = app.clone();
    tokio::spawn(async move {
        let task = Task::start(&app, "media.index", "Creating video previews".to_owned(), None, Arc::new(AtomicBool::new(false)));
        for (done, id) in ids.iter().enumerate() {
            if task.cancelled() {
                break;
            }
            task.progress(done, ids.len(), "");
            butler::index(&app, *id, force).await;
        }
    });
    empty()
}

fn section_items(app: &Shared, req: &Req, section: &str) -> Result<Vec<Id>, Fail> {
    req.admin()?;
    let section = id_of(section)?;
    let lib = app.store.lib.read();
    lib.section(section).ok_or(Fail::MISSING)?;
    Ok(apply::section_items(&lib, section))
}

fn remove_previews(app: &Shared, req: &Req, section: &str) -> R {
    for id in section_items(app, req, section)? {
        let hashes: Vec<String> = {
            let lib = app.store.lib.read();
            let parts = lib.items.get(&id).into_iter().flat_map(|i| i.parts());
            parts.filter(|p| p.extra.get("ma:indexes").is_some()).map(|p| p.hash.to_string()).collect()
        };
        if hashes.is_empty() {
            continue;
        }
        for hash in hashes {
            let _ = std::fs::remove_file(butler::index_path(app, &hash));
        }
        app.store.update(id, |_, item| item.media.iter_mut().flat_map(|m| m.parts.iter_mut()).for_each(|p| p.extra.remove("ma:indexes")));
    }
    empty()
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    let get = req.method == Method::GET;
    let put = req.method == Method::PUT;
    let post = req.method == Method::POST;
    let delete = req.method == Method::DELETE;
    Some(match path {
        ["library", "metadata", ids, "refresh"] if put => req.admin().and_then(|()| items(app, req, ids)).and_then(|ids| {
            refresh(app, ids);
            empty()
        }),
        ["library", "metadata", ids, "analyze"] if put => req.admin().and_then(|()| items(app, req, ids)).and_then(|ids| {
            analyze_items(app, ids.into_iter().flat_map(|id| tree(app, id)).collect());
            empty()
        }),
        ["library", "sections", id, "analyze"] if put => section_items(app, req, id).and_then(|ids| {
            analyze_items(app, ids);
            empty()
        }),
        ["library", "metadata", ids, "index"] if put => index_items(app, req, ids).await,
        ["library", "sections", id, "indexes"] if delete => remove_previews(app, req, id),
        ["library", "metadata", id, "matches"] if get || put => matches_for(app, req, id).await,
        ["library", "metadata", id, "match"] if put => match_item(app, req, id),
        ["library", "metadata", id, "unmatch"] if put => req.admin().and_then(|()| items(app, req, id)).and_then(|ids| {
            meta::unmatch(app, ids[0], None);
            events::timeline(app, Change::Updated, [ids[0]]);
            empty()
        }),
        ["library", "matches"] if get => matches_of(app, req).await,
        ["library", "parts", part, "indexes", "sd"] if get => previews(app, req, part, None).await,
        ["library", "parts", part, "indexes", "sd", offset] if get => previews(app, req, part, Some(offset)).await,
        ["services", "ultrablur", "colors"] if get && req.get("url").is_some() => colours(app, req),
        ["services", "ultrablur", "image"] if get => blurred(req).await,
        ["butler"] if post || delete => butler_task(app, req, None),
        ["butler", name] if post || delete => butler_task(app, req, Some(name)),
        _ => return None,
    })
}
