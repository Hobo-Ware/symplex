use super::{announce, items};
use crate::app::{App, Shared};
use crate::http::{Fail, R, Req, empty};
use crate::model::*;
use crate::store::next;
use crate::util;
use http::StatusCode;

const DEFAULTS: &[(u8, &str, &str)] = &[
    (kind::MOVIE, "tv.plex.agents.movie", "Plex Movie"),
    (kind::SHOW, "tv.plex.agents.series", "Plex TV Series"),
    (kind::ARTIST, "tv.plex.agents.music", "Plex Music"),
    (kind::PHOTO, "tv.plex.agents.none", "Plex Photo Scanner"),
];

/// `prefs[id]=value` pairs, as section creation and editing send them.
fn bracketed(query: &[(String, String)]) -> impl Iterator<Item = (&str, &str)> {
    query.iter().filter_map(|(k, v)| Some((k.strip_prefix("prefs[")?.strip_suffix(']')?, v.as_str())))
}

/// Turns the requested folders into stored paths, refusing any that are not folders on this computer.
fn folders(app: &App, req: &Req) -> Result<Vec<String>, Fail> {
    let mut out: Vec<String> = Vec::new();
    for raw in req.all("location") {
        let trimmed = raw.trim_end_matches('/');
        let path = if trimmed.is_empty() && raw.starts_with('/') { "/" } else { trimmed };
        let climbs = path.split(['/', '\\']).any(|part| part == "..");
        if climbs || !std::path::Path::new(path).has_root() || !app.real_path(path).is_dir() {
            return Err(Fail::BAD);
        }
        if !out.iter().any(|p| p == path) {
            out.push(path.to_owned());
        }
    }
    Ok(out)
}

fn locations(app: &App, old: &[Location], paths: Vec<String>) -> Vec<Location> {
    paths
        .into_iter()
        .map(|p| old.iter().find(|l| *l.path == *p).cloned().unwrap_or_else(|| Location { id: next(&app.store.ids.location), path: p.into(), available: true, scanned_at: 0 }))
        .collect()
}

pub fn create(app: &Shared, req: &Req) -> R {
    req.admin()?;
    let name = req.get("name").map(str::trim).filter(|n| !n.is_empty()).ok_or(Fail::BAD)?;
    let kind = req.get("type").and_then(kind::parse).filter(|k| DEFAULTS.iter().any(|d| d.0 == *k)).ok_or(Fail::BAD)?;
    let paths = folders(app, req)?;
    if paths.is_empty() {
        return Err(Fail::BAD);
    }
    let (_, agent, scanner) = DEFAULTS.iter().find(|d| d.0 == kind).ok_or(Fail::BAD)?;
    let given = |key: &str, fallback: &str| -> Str { req.get(key).filter(|v| !v.is_empty()).unwrap_or(fallback).into() };
    let now = util::now();
    let mut user_fields = Extra::default();
    for (id, value) in bracketed(&req.query) {
        user_fields.set(&format!("pr:{id}"), value);
    }
    let section = Section {
        id: next(&app.store.ids.section),
        name: name.into(),
        kind,
        language: given("language", "en-US"),
        agent: given("agent", agent),
        scanner: given("scanner", scanner),
        uuid: uuid::Uuid::new_v4().to_string().into(),
        user_fields,
        created_at: now,
        updated_at: now,
        content_changed_at: now,
        locations: locations(app, &[], paths),
        ..Default::default()
    };
    let id = section.id;
    app.store.save_section(&mut app.store.lib.write(), section.clone());
    crate::scan::request_scan(app, id);
    let el = crate::el::El::container().a("size", 1).list("Directory", vec![crate::api::section_el(app, &section)]);
    req.reply_status(StatusCode::CREATED, el)
}

fn change(app: &Shared, req: &Req, id: Id, f: impl FnOnce(&mut Section) -> Result<(), Fail>) -> Result<(), Fail> {
    let mut lib = app.store.lib.write();
    let mut section = lib.section(id).filter(|s| req.user.can_see(s.id)).cloned().ok_or(Fail::MISSING)?;
    f(&mut section)?;
    section.updated_at = util::now();
    app.store.save_section(&mut lib, section);
    Ok(())
}

pub fn update(app: &Shared, req: &Req, id: Id) -> R {
    req.admin()?;
    let paths = folders(app, req)?;
    let mut moved = false;
    change(app, req, id, |s| {
        let take = |key: &str, slot: &mut Str| {
            if let Some(v) = req.get(key).filter(|v| !v.is_empty()) {
                *slot = v.into();
            }
        };
        take("name", &mut s.name);
        take("agent", &mut s.agent);
        take("scanner", &mut s.scanner);
        take("language", &mut s.language);
        for (id, value) in bracketed(&req.query) {
            s.user_fields.set(&format!("pr:{id}"), value);
        }
        if !paths.is_empty() {
            let fresh = locations(app, &s.locations, paths);
            moved = fresh.iter().map(|l| l.id).ne(s.locations.iter().map(|l| l.id));
            s.locations = fresh;
        }
        Ok(())
    })?;
    if moved {
        crate::scan::request_scan(app, id);
    }
    empty()
}

pub fn set_prefs(app: &Shared, req: &Req, id: Id) -> R {
    req.admin()?;
    change(app, req, id, |s| {
        let known = crate::api::section_definitions(s.kind);
        let plain = req.query.iter().filter(|(k, _)| !k.starts_with("X-Plex-") && !k.starts_with("prefs[")).map(|(k, v)| (k.as_str(), v.as_str()));
        for (name, value) in plain.chain(bracketed(&req.query)) {
            if !known.iter().any(|d| d["id"] == name) && !crate::scan::is_library_switch(s.kind, name) {
                return Err(Fail::BAD);
            }
            s.user_fields.set(&format!("pr:{name}"), value);
        }
        Ok(())
    })?;
    empty()
}

pub fn delete_keeping_files(app: &Shared, req: &Req, id: Id) -> R {
    req.admin()?;
    let mut lib = app.store.lib.write();
    if !req.user.can_see(id) || lib.section(id).is_none() {
        return Err(Fail::MISSING);
    }
    let top: Vec<Id> = lib.items.values().filter(|i| i.section == id && i.parent == 0).map(|i| i.id).collect();
    for item in top {
        app.store.delete(&mut lib, item);
    }
    let rest: Vec<Id> = lib.items.values().filter(|i| i.section == id).map(|i| i.id).collect();
    for item in rest {
        app.store.delete(&mut lib, item);
    }
    lib.sections.retain(|s| s.id != id);
    lib.directories.retain(|_, d| d.section != id);
    lib.change += 1;
    app.store.db.run(move |t| {
        t.execute("DELETE FROM library_sections WHERE id=?1", [id])?;
        t.execute("DELETE FROM section_locations WHERE library_section_id=?1", [id])?;
        t.execute("DELETE FROM directories WHERE library_section_id=?1", [id])?;
        Ok(())
    });
    empty()
}

/// Forgets media the scanner marked as deleted, and items left with nothing.
pub fn empty_trash(app: &Shared, req: &Req, id: Id) -> R {
    req.admin()?;
    let mut lib = app.store.lib.write();
    lib.section(id).filter(|s| req.user.can_see(s.id)).ok_or(Fail::MISSING)?;
    let trashed = |m: &Media| m.deleted_at.is_some() || m.parts.iter().any(|p| p.deleted_at.is_some());
    let stale: Vec<Id> = lib.items.values().filter(|i| i.section == id && (i.deleted_at.is_some() || i.media().iter().any(trashed))).map(|i| i.id).collect();
    for item in stale {
        let Some(mut i) = lib.full(item) else { continue };
        let had_media = !i.media.is_empty();
        for m in &mut i.media {
            m.parts.retain(|p| p.deleted_at.is_none());
        }
        i.media.retain(|m| m.deleted_at.is_none() && !m.parts.is_empty());
        if i.deleted_at.is_some() || (had_media && i.media.is_empty()) {
            items::remove_with_empty_parents(app, &mut lib, item);
        } else {
            app.store.save(&mut lib, i.clone());
            announce(app, &i, super::UPDATED);
        }
    }
    empty()
}

pub async fn delete_unused_artwork(app: &Shared, req: &Req) -> R {
    req.admin()?;
    let mut live: std::collections::HashSet<GuidKey> = app.store.lib.read().items.values().map(|i| i.guid_key).collect();
    if !live.is_empty() {
        live.extend(bundle_key(&util::sha1_hex("")));
        let root = app.dirs.data.join("Metadata");
        let done = tokio::task::spawn_blocking(move || orphans(&root, &live).iter().try_for_each(std::fs::remove_dir_all));
        if let Ok(Err(e)) = done.await {
            tracing::warn!("could not remove old artwork: {e}");
        }
    }
    empty()
}

fn bundle_key(sha1: &str) -> Option<GuidKey> {
    Some(GuidKey::from_str_radix(sha1.get(..16)?, 16).ok()?.swap_bytes())
}

/// Bundles are stored as `<group>/<first hex digit>/<other digits>.bundle`.
fn orphans(root: &std::path::Path, live: &std::collections::HashSet<GuidKey>) -> Vec<std::path::PathBuf> {
    const GROUPS: &[&str] = &["Movies", "TV Shows", "Artists", "Albums", "Collections", "Playlists"];
    let mut out = Vec::new();
    for group in GROUPS {
        for first in std::fs::read_dir(root.join(group)).into_iter().flatten().flatten() {
            for bundle in std::fs::read_dir(first.path()).into_iter().flatten().flatten() {
                let name = bundle.file_name().to_string_lossy().into_owned();
                let Some(rest) = name.strip_suffix(".bundle") else { continue };
                let hash = format!("{}{rest}", first.file_name().to_string_lossy());
                if hash.len() == 40 && bundle_key(&hash).is_some_and(|key| !live.contains(&key)) {
                    out.push(bundle.path());
                }
            }
        }
    }
    out
}

pub fn optimize(app: &Shared, req: &Req) -> R {
    req.admin()?;
    app.store.db.run(|t| t.execute_batch("PRAGMA optimize"));
    empty()
}

fn section_parts(app: &Shared, req: &Req, id: Id) -> Result<Vec<String>, Fail> {
    let lib = app.store.lib.read();
    lib.section(id).filter(|s| req.user.can_see(s.id)).ok_or(Fail::MISSING)?;
    Ok(lib.items.values().filter(|i| i.section == id).flat_map(|i| i.media()).flat_map(|m| m.parts).map(|p| p.hash.to_string()).filter(|h| !h.is_empty()).collect())
}

pub async fn delete_previews(app: &Shared, req: &Req, id: Id) -> R {
    req.admin()?;
    let folders: Vec<_> = section_parts(app, req, id)?.iter().map(|h| app.dirs.media_bundle(h).join("Contents/Indexes")).collect();
    for folder in folders {
        match tokio::fs::remove_dir_all(&folder).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => tracing::warn!("could not delete {}: {e}", folder.display()),
            _ => {}
        }
    }
    empty()
}

pub fn delete_intros(app: &Shared, req: &Req, id: Id) -> R {
    req.admin()?;
    let mut lib = app.store.lib.write();
    lib.section(id).filter(|s| req.user.can_see(s.id)).ok_or(Fail::MISSING)?;
    let intro = |lib: &Library, t: &Tagging| &*t.text == "intro" && lib.tags.get(&t.tag).is_some_and(|g| g.kind == tag::MARKER);
    let marked: Vec<Id> =
        lib.items.values().filter(|i| i.section == id && lib.tagged(i, tag::MARKER).next().is_some() && i.full().tags.iter().any(|t| intro(&lib, t))).map(|i| i.id).collect();
    for item in marked {
        let Some(mut i) = lib.full(item) else { continue };
        i.tags.retain(|t| !intro(&lib, t));
        app.store.save(&mut lib, i);
    }
    empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_artwork_of_missing_items_is_unused() {
        let root = tempfile::tempdir().unwrap();
        let bundle = |guid: &str| {
            let hash = util::sha1_hex(guid);
            let path = root.path().join("Movies").join(&hash[..1]).join(format!("{}.bundle", &hash[1..]));
            std::fs::create_dir_all(&path).unwrap();
            path
        };
        let guids: Vec<String> = (0..50).map(|n| format!("plex://movie/{n}")).collect();
        let paths: Vec<_> = guids.iter().map(|g| bundle(g)).collect();
        std::fs::create_dir_all(root.path().join("Movies/a/notes.bundle")).unwrap();
        let live = guids.iter().skip(1).map(|g| guid_key(g)).collect();
        assert_eq!(orphans(root.path(), &live), [paths[0].clone()]);
    }
}
