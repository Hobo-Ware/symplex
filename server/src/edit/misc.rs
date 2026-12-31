use super::{fields, number, visible_item};
use crate::app::{App, LIBRARY_ID, Shared};
use crate::el::El;
use crate::http::{Fail, R, Req, empty, parse_query};
use crate::model::*;
use serde_json::Value;

const BOOKMARKS: &str = "pv:bookmarks";
const MOST_BOOKMARKS: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bookmark {
    pub id: Id,
    pub start: i64,
    pub end: i64,
}

/// A person's own bookmarks on an item, kept with their watch state.
pub fn bookmarks(lib: &Library, account: Id, i: &Item) -> Vec<Bookmark> {
    let stored = lib.watch(account, i).and_then(|w| w.extra.get(BOOKMARKS)).unwrap_or("");
    stored
        .split(';')
        .filter_map(|entry| {
            let mut n = entry.split(',');
            Some(Bookmark { id: n.next()?.parse().ok()?, start: n.next()?.parse().ok()?, end: n.next()?.parse().ok()? })
        })
        .collect()
}

fn store(app: &App, lib: &mut Library, account: Id, item: Id, list: &[Bookmark]) {
    let joined = list.iter().map(|b| format!("{},{},{}", b.id, b.start, b.end)).collect::<Vec<_>>().join(";");
    app.store.set_watch(lib, account, item, |w| {
        if joined.is_empty() {
            w.extra.remove(BOOKMARKS);
        } else {
            w.extra.set(BOOKMARKS, joined);
        }
    });
}

fn offsets(req: &Req) -> Result<(i64, i64), Fail> {
    if req.get("type") != Some("bookmark") {
        return Err(Fail::BAD);
    }
    let start = req.num::<i64>("startTimeOffset").filter(|s| *s >= 0).ok_or(Fail::BAD)?;
    let end = req.num::<i64>("endTimeOffset").unwrap_or(start);
    if end < start { Err(Fail::BAD) } else { Ok((start, end)) }
}

fn answer(req: &Req, mark: Bookmark, numbered: bool) -> R {
    let mut attributes = El::new("Attributes");
    if numbered {
        attributes = attributes.a("id", mark.id);
    }
    let el = El::new("Marker").a("type", "bookmark").a("startTimeOffset", mark.start).a("endTimeOffset", mark.end).json_object("Attributes", attributes);
    req.list(El::container().a("identifier", LIBRARY_ID), "Marker", vec![el])
}

pub fn add_marker(app: &Shared, req: &Req, item: Id) -> R {
    let (start, end) = offsets(req)?;
    let mut lib = app.store.lib.write();
    let mut list = bookmarks(&lib, req.user.id, visible_item(&lib, req, item)?);
    if list.len() >= MOST_BOOKMARKS {
        return Err(Fail::BAD);
    }
    let mark = Bookmark { id: list.iter().map(|b| b.id).max().unwrap_or(0) + 1, start, end };
    list.push(mark);
    store(app, &mut lib, req.user.id, item, &list);
    answer(req, mark, false)
}

pub fn change_marker(app: &Shared, req: &Req, item: Id, marker: &str) -> R {
    let marker = number(marker)?;
    let (start, end) = offsets(req)?;
    let mut lib = app.store.lib.write();
    let mut list = bookmarks(&lib, req.user.id, visible_item(&lib, req, item)?);
    let mark = list.iter_mut().find(|b| b.id == marker).ok_or(Fail::MISSING)?;
    (mark.start, mark.end) = (start, end);
    let mark = *mark;
    store(app, &mut lib, req.user.id, item, &list);
    answer(req, mark, true)
}

pub fn remove_marker(app: &Shared, req: &Req, item: Id, marker: &str) -> R {
    let marker = number(marker)?;
    let mut lib = app.store.lib.write();
    let mut list = bookmarks(&lib, req.user.id, visible_item(&lib, req, item)?);
    let before = list.len();
    list.retain(|b| b.id != marker);
    if list.len() == before {
        return Err(Fail::MISSING);
    }
    store(app, &mut lib, req.user.id, item, &list);
    empty()
}

/// One client log line: `level=&source=&message=`, where the message may also stand on its own.
fn log_line(pairs: &[(String, String)]) -> Option<(u8, String)> {
    let field = |name: &str| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    let known = |k: &str| matches!(k, "level" | "source" | "message") || k.starts_with("X-Plex-");
    let message = field("message").or_else(|| pairs.iter().find(|(k, v)| v.is_empty() && !known(k)).map(|(k, _)| k.as_str()))?;
    let level = field("level").and_then(|l| l.parse().ok()).unwrap_or(3);
    let text = format!("[{}] {message}", field("source").unwrap_or("client"));
    Some((level, text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(2000).collect()))
}

pub fn log(req: &Req) -> R {
    if req.user.id == 0 {
        return Err(Fail::DENIED);
    }
    let lines: Vec<_> = if req.method == http::Method::POST {
        String::from_utf8_lossy(&req.body).lines().take(100).filter_map(|l| log_line(&parse_query(l.trim()))).collect()
    } else {
        log_line(&req.query).into_iter().collect()
    };
    if lines.is_empty() {
        return Err(Fail::BAD);
    }
    for (level, text) in lines {
        match level {
            0 => tracing::error!("{text}"),
            1 => tracing::warn!("{text}"),
            2 => tracing::info!("{text}"),
            _ => tracing::debug!("{text}"),
        }
    }
    empty()
}

/// `PATCH /:/settings` takes a JSON object; it is checked and saved like `PUT /:/prefs`.
pub fn patch_settings(app: &Shared, req: &Req) -> R {
    req.admin()?;
    let body: serde_json::Map<String, Value> = serde_json::from_slice(&req.body).map_err(|_| Fail::BAD)?;
    let mut changes = Vec::new();
    for (name, value) in body {
        let value = match value {
            Value::String(s) => s,
            Value::Bool(b) => u8::from(b).to_string(),
            Value::Number(n) => n.to_string(),
            _ => return Err(Fail::BAD),
        };
        changes.push((name, value));
    }
    if changes.is_empty() {
        return Err(Fail::BAD);
    }
    let mut as_put = fields::narrowed(req, changes);
    as_put.method = http::Method::PUT;
    crate::api::preferences(app, &as_put, &[])
}

/// `DELETE /library/caches` forgets pictures fetched from the internet.
pub async fn clear_caches(app: &Shared, req: &Req) -> R {
    req.admin()?;
    match tokio::fs::remove_dir_all(app.dirs.cache.join("Remote")).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_log_lines() {
        let line = |raw: &str| log_line(&parse_query(raw));
        assert_eq!(line("level=3&source=diskless%20client&Things%20are%20OK"), Some((3, "[diskless client] Things are OK".into())));
        assert_eq!(line("level=0&message=a%0Ab"), Some((0, "[client] a b".into())));
        assert_eq!(line("level=1&source=x"), None);
    }
}
