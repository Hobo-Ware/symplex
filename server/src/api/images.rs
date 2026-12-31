use crate::app::{App, Shared};
use crate::http::{Fail, R, Req, bytes_reply};
use crate::model::*;
use http::{HeaderValue, StatusCode, header};
use std::path::PathBuf;

pub const ELEMENTS: &[&str] = &["thumb", "art", "banner", "theme", "clearLogo", "squareArt", "composite"];

pub enum Source {
    File(PathBuf),
    Remote(String),
}

pub fn stored_url<'a>(i: &'a Item, what: &str) -> &'a str {
    match what {
        "thumb" | "composite" => &i.thumb,
        "art" => &i.art,
        "banner" => &i.banner,
        "theme" => &i.theme,
        "clearLogo" => &i.clear_logo,
        "squareArt" => &i.square_art,
        _ => "",
    }
}

pub fn resolve(app: &App, i: &Item, url: &str) -> Option<Source> {
    if url.starts_with("http://") || url.starts_with("https://") {
        return Some(Source::Remote(url.to_owned()));
    }
    if let Some(rest) = url.strip_prefix("metadata://") {
        let base = app.dirs.bundle(i.kind, &i.guid).join("Contents");
        return ["_combined", "_stored"].iter().map(|d| base.join(d).join(rest)).find(|p| p.exists()).map(Source::File);
    }
    if let Some(rest) = url.strip_prefix("upload://") {
        let path = app.dirs.bundle(i.kind, &i.guid).join("Uploads").join(rest);
        return path.exists().then_some(Source::File(path));
    }
    if let Some(rest) = url.strip_prefix("media://") {
        let path = app.dirs.data.join("Media/localhost").join(rest);
        return path.exists().then_some(Source::File(path));
    }
    None
}

pub fn sniff(bytes: &[u8]) -> &'static str {
    match bytes {
        [0xff, 0xd8, ..] => "image/jpeg",
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [b'G', b'I', b'F', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        [b'I', b'D', b'3', ..] | [0xff, 0xfb, ..] => "audio/mpeg",
        [b'<', ..] => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

pub async fn load(app: &App, source: Source) -> Result<Vec<u8>, Fail> {
    match source {
        Source::File(p) => Ok(tokio::fs::read(p).await?),
        Source::Remote(url) => {
            let cached = app.dirs.cache.join("Remote").join(crate::util::sha1_hex(&url));
            if let Ok(bytes) = tokio::fs::read(&cached).await {
                return Ok(bytes);
            }
            let reply = app.http.get(&url).send().await.map_err(|_| Fail(StatusCode::BAD_GATEWAY))?;
            if !reply.status().is_success() {
                return Err(Fail::MISSING);
            }
            let bytes = reply.bytes().await.map_err(|_| Fail(StatusCode::BAD_GATEWAY))?.to_vec();
            if let Some(dir) = cached.parent() {
                let _ = tokio::fs::create_dir_all(dir).await;
            }
            let _ = tokio::fs::write(&cached, &bytes).await;
            Ok(bytes)
        }
    }
}

/// Answers 304 when the client already holds this picture.
fn revalidated(req: &Req, bytes: Vec<u8>) -> R {
    let tag = format!("\"{}\"", crate::util::sha1_hex(&bytes));
    let held = req.headers.get(header::IF_NONE_MATCH).is_some_and(|v| v.to_str().is_ok_and(|v| v.contains(&tag)));
    let mut r = image_reply(bytes)?;
    if held {
        *r.status_mut() = StatusCode::NOT_MODIFIED;
        *r.body_mut() = axum::body::Body::empty();
    }
    if let Ok(tag) = HeaderValue::from_str(&tag) {
        r.headers_mut().insert(header::ETAG, tag);
    }
    Ok(r)
}

pub fn image_reply(bytes: Vec<u8>) -> R {
    let mut r = bytes_reply(StatusCode::OK, sniff(&bytes), bytes);
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=2678400"));
    Ok(r)
}

pub async fn item_image(app: &Shared, req: &Req, id: Id, what: &str, _stamp: Option<&str>) -> R {
    let source = {
        let lib = app.store.lib.read();
        let i = lib.items.get(&id).ok_or(Fail::MISSING)?;
        let mut url = stored_url(i, what);
        let mut owner = i;
        if url.is_empty() && (i.kind == kind::PHOTO_ALBUM || i.kind == kind::COLLECTION) {
            let first = lib.leaves(id).first().copied().or_else(|| lib.collection_items(i).first().copied());
            if let Some(x) = first.and_then(|f| lib.items.get(&f)) {
                url = stored_url(x, "thumb");
                owner = x;
            }
        }
        for _ in 0..4 {
            let Some((lender, element)) = borrowed(url) else { break };
            owner = lib.items.get(&lender).ok_or(Fail::MISSING)?;
            url = stored_url(owner, element);
        }
        resolve(app, owner, url).ok_or(Fail::MISSING)?
    };
    revalidated(req, load(app, source).await?)
}

/// Photo albums in a Plex database point at the picture of another item, as in `id://67/thumb`.
fn borrowed(url: &str) -> Option<(Id, &str)> {
    let (id, element) = url.strip_prefix("id://")?.split_once('/')?;
    Some((id.parse().ok()?, element))
}

pub async fn section_image(app: &Shared, req: &Req, id: Id, _what: &str) -> R {
    let source = {
        let lib = app.store.lib.read();
        let s = lib.section(id).ok_or(Fail::MISSING)?;
        lib.of_kind(id, s.kind)
            .iter()
            .filter_map(|i| lib.items.get(i))
            .find_map(|i| resolve(app, i, &i.thumb))
            .ok_or(Fail::MISSING)?
    };
    revalidated(req, load(app, source).await?)
}

fn image_folder(what: &str) -> (&'static str, &'static str) {
    match what {
        "posters" => ("posters", "thumb"),
        "arts" => ("art", "art"),
        "themes" => ("themes", "theme"),
        "banners" => ("banners", "banner"),
        "clearLogos" => ("clearLogos", "clearLogo"),
        _ => ("squareArt", "squareArt"),
    }
}

fn provider_of(url: &str) -> &'static str {
    const HOSTS: &[(&str, &str)] = &[
        ("image.tmdb.org", "tmdb"),
        ("fanart.tv", "fanarttv"),
        ("thetvdb.com", "tvdb"),
        ("tvmaze", "tvmaze"),
        ("media-amazon.com", "imdb"),
        ("coverartarchive.org", "musicbrainz"),
        ("plex.tv", "plex"),
    ];
    if url.starts_with("metadata://") && url.contains("/tv.plex.agents.") {
        return "plex";
    }
    HOSTS.iter().find(|(host, _)| url.contains(host)).map_or("local", |(_, name)| name)
}

pub fn choices(app: &App, i: &Item, what: &str) -> Vec<crate::el::El> {
    let (folder, field) = image_folder(what);
    let current = stored_url(i, field);
    let bundle = app.dirs.bundle(i.kind, &i.guid);
    let mut found: Vec<String> = Vec::new();
    for (dir, scheme) in [("Contents/_combined", "metadata"), ("Uploads", "upload")] {
        if let Ok(entries) = std::fs::read_dir(bundle.join(dir).join(folder)) {
            let mut names: Vec<String> = entries.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| !n.starts_with('.')).collect();
            names.sort();
            found.extend(names.into_iter().map(|n| format!("{scheme}://{folder}/{n}")));
        }
    }
    if !current.is_empty() && !current.starts_with("id://") && !found.iter().any(|f| f == current) {
        found.insert(0, current.to_owned());
    }
    let remembered = i.extra.get(&format!("pv:choices.{folder}")).unwrap_or("");
    found.extend(remembered.split('\n').filter(|u| !u.is_empty()).map(str::to_owned));
    found.dedup();
    let composite = (folder == "posters" && i.kind == kind::COLLECTION).then(|| {
        let key = format!("/library/collections/{}/composite/{}?width=400&height=600", i.id, i.updated_at);
        crate::el::El::new("Photo").a("key", key.clone()).a("ratingKey", "default://").a("thumb", key).a("selected", current.is_empty())
    });
    let listed = found
        .into_iter()
        .map(|u| {
            let key = if u.starts_with("http") { crate::play::shown(&u) } else { format!("/library/metadata/{}/file?url={}", i.id, crate::util::url_encode(&u)) };
            let provider = (!u.starts_with("upload://")).then(|| provider_of(&u));
            crate::el::El::new(if folder == "themes" { "Track" } else { "Photo" })
                .a("key", key.clone())
                .a("ratingKey", u.clone())
                .a("thumb", key)
                .a("selected", u == current)
                .opt("provider", provider)
        });
    composite.into_iter().chain(listed).collect()
}
