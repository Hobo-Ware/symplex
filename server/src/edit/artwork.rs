use super::{UPDATED, announce, editable, visible_item};
use crate::app::{App, Shared};
use crate::http::{Fail, R, Req, empty};
use crate::model::*;
use crate::util;
use http::{Method, StatusCode};
use std::path::{Component, Path};

const LARGEST: usize = 64 << 20;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Element {
    folder: &'static str,
    field: &'static str,
}

const ELEMENTS: &[(&str, &str, &str)] = &[
    ("posters", "poster", "thumb"),
    ("art", "art", "art"),
    ("themes", "theme", "theme"),
    ("banners", "banner", "banner"),
    ("clearLogos", "clearLogo", "clearLogo"),
    ("squareArt", "squareArt", "squareArt"),
];

/// The list name an upload goes to, such as `posters` or `arts`.
pub fn collection(name: &str) -> Option<Element> {
    let name = match name {
        "arts" => "art",
        "squareArts" => "squareArt",
        "art" | "squareArt" => return None,
        other => other,
    };
    ELEMENTS.iter().find(|e| e.0 == name).map(|e| Element { folder: e.0, field: e.2 })
}

/// The name that picks or clears one image, such as `poster`, `thumb` or `art`.
pub fn single(name: &str) -> Option<Element> {
    ELEMENTS.iter().find(|e| e.1 == name || e.2 == name).map(|e| Element { folder: e.0, field: e.2 })
}

pub fn known(name: &str) -> bool {
    collection(name).is_some() || single(name).is_some()
}

fn slot<'a>(i: &'a mut Full, field: &str) -> &'a mut Str {
    match field {
        "art" => &mut i.art,
        "banner" => &mut i.banner,
        "theme" => &mut i.theme,
        "clearLogo" => &mut i.clear_logo,
        "squareArt" => &mut i.square_art,
        _ => &mut i.thumb,
    }
}

fn acceptable(element: Element, bytes: &[u8]) -> bool {
    if element.field == "theme" {
        let frame = matches!(bytes, [0xff, b, ..] if b & 0xe0 == 0xe0);
        let tagged = [b"ID3".as_slice(), b"OggS", b"fLaC"].iter().any(|m| bytes.starts_with(m));
        return frame || tagged || bytes.get(4..8) == Some(b"ftyp") || bytes.get(8..12) == Some(b"WAVE");
    }
    matches!(crate::api::sniff(bytes), "image/jpeg" | "image/png" | "image/gif" | "image/webp")
}

/// A stored artwork address that cannot reach outside its own folder.
fn stored(url: &str) -> bool {
    let rest = ["upload://", "metadata://", "media://"].iter().find_map(|s| url.strip_prefix(s));
    rest.is_some_and(|r| !r.is_empty() && !r.contains('\\') && Path::new(r).components().all(|c| matches!(c, Component::Normal(_))))
}

fn web(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Only an administrator may send the server to an address, even for a playlist of their own.
fn may_fetch(req: &Req, url: Option<&str>) -> Result<(), Fail> {
    if url.is_some_and(web) { req.admin() } else { Ok(()) }
}

async fn download(app: &App, url: &str) -> Result<Vec<u8>, Fail> {
    let unreachable = |_| Fail(StatusCode::BAD_GATEWAY);
    let mut reply = app.http.get(url).send().await.map_err(unreachable)?;
    if !reply.status().is_success() {
        return Err(Fail::MISSING);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = reply.chunk().await.map_err(unreachable)? {
        if bytes.len() + chunk.len() > LARGEST {
            return Err(Fail(StatusCode::PAYLOAD_TOO_LARGE));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn choose(app: &App, req: &Req, id: Id, element: Element, url: &str) -> Result<(), Fail> {
    let mut lib = app.store.lib.write();
    let mut item = editable(&lib, req, id)?.full();
    *slot(&mut item, element.field) = url.into();
    item.updated_at = util::now();
    if !url.is_empty() {
        item.set_lock(element.field, true);
    }
    app.store.save(&mut lib, item.clone());
    announce(app, &item, UPDATED);
    Ok(())
}

pub async fn upload(app: &Shared, req: &Req, id: Id, element: Element) -> R {
    editable(&app.store.lib.read(), req, id)?;
    may_fetch(req, req.get("url"))?;
    let bytes = match req.get("url") {
        Some(url) if web(url) => download(app, url).await?,
        Some(_) => return Err(Fail::BAD),
        None => req.body.to_vec(),
    };
    if !acceptable(element, &bytes) {
        return Err(Fail::BAD);
    }
    let bundle = {
        let lib = app.store.lib.read();
        let i = visible_item(&lib, req, id)?;
        app.dirs.bundle(i.kind, &i.guid())
    };
    let name = util::sha1_hex(&bytes);
    let folder = bundle.join("Uploads").join(element.folder);
    tokio::fs::create_dir_all(&folder).await?;
    tokio::fs::write(folder.join(&name), &bytes).await?;
    choose(app, req, id, element, &format!("upload://{}/{name}", element.folder))?;
    empty()
}

pub fn select(app: &Shared, req: &Req, id: Id, element: Element) -> R {
    let url = req.need("url")?;
    if url == "default://" {
        choose(app, req, id, element, "")?;
        return empty();
    }
    if !web(url) && !stored(url) {
        return Err(Fail::BAD);
    }
    may_fetch(req, Some(url))?;
    choose(app, req, id, element, url)?;
    empty()
}

pub fn clear(app: &Shared, req: &Req, id: Id, element: Element) -> R {
    choose(app, req, id, element, "")?;
    empty()
}

/// `GET /library/metadata/{id}/file?url=`: the bytes behind one entry of an artwork list.
pub async fn file(app: &Shared, req: &Req, id: Id) -> R {
    if req.method != Method::GET && req.method != Method::HEAD {
        return Err(Fail::MISSING);
    }
    let url = req.need("url")?;
    let source = {
        let lib = app.store.lib.read();
        let item = visible_item(&lib, req, id)?;
        let full = item.full();
        let listed = || ELEMENTS.iter().any(|e| *crate::api::stored_url(&full, e.2) == *url);
        if !(stored(url) || (web(url) && (req.user.admin || listed()))) {
            return Err(Fail::BAD);
        }
        crate::api::resolve(app, item, url).ok_or(Fail::MISSING)?
    };
    crate::api::image_reply(crate::api::load(app, source).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_addresses_stay_inside_their_folder() {
        assert!(stored("upload://posters/abc"));
        assert!(stored("metadata://posters/tv.plex.agents.movie_1"));
        assert!(!stored("upload:///etc/passwd"));
        assert!(!stored("upload://posters/../../x"));
        assert!(!stored("file:///etc/passwd"));
        assert!(!stored("upload://"));
    }

    #[test]
    fn list_and_single_names() {
        assert_eq!(collection("arts"), single("art"));
        assert_eq!(collection("posters"), single("thumb"));
        assert_eq!(single("poster"), single("thumb"));
        assert_eq!(collection("art"), None);
        assert_eq!(single("media"), None);
    }

    #[test]
    fn only_pictures_and_sounds_are_kept() {
        let poster = collection("posters").unwrap();
        let theme = collection("themes").unwrap();
        assert!(acceptable(poster, &[0xff, 0xd8, 0xff]));
        assert!(!acceptable(poster, b"<svg onload=alert(1)>"));
        assert!(acceptable(theme, b"ID3\x04"));
        assert!(!acceptable(theme, b"<html>"));
    }
}
