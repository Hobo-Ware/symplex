use super::{REMOVED, UPDATED, announce, id_list, visible_item};
use crate::app::{App, Shared};
use crate::http::{Fail, R, Req, empty};
use crate::model::*;
use crate::store::next;
use crate::util;
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

fn under(root: &str, file: &str) -> bool {
    let plain = !Path::new(file).components().any(|c| c == Component::ParentDir);
    plain && file.strip_prefix(root.trim_end_matches('/')).is_some_and(|rest| rest.starts_with('/'))
}

/// Part paths are stored as they are on disk; sidecar subtitle addresses are percent-encoded.
fn files_of(media: &Media) -> impl Iterator<Item = String> {
    media.parts.iter().flat_map(|p| {
        let subtitles = p.streams.iter().filter_map(|s| s.url.strip_prefix("file://")).map(util::path_decode);
        std::iter::once(p.file.to_string()).chain(subtitles)
    })
}

/// Files that belong to the given media and to nothing else, and lie inside their library's folders.
fn own_files(app: &App, lib: &Library, doomed: &HashSet<Id>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut shared: HashSet<String> = HashSet::new();
    for i in lib.items.values() {
        for m in i.media.iter().filter(|m| !doomed.contains(&m.id)) {
            shared.extend(files_of(m));
        }
    }
    for i in lib.items.values() {
        let Some(section) = lib.section(i.section) else { continue };
        for m in i.media.iter().filter(|m| doomed.contains(&m.id)) {
            for file in files_of(m) {
                if shared.contains(&file) || !section.locations.iter().any(|l| under(&l.path, &file)) {
                    continue;
                }
                out.push(app.real_path(&file));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

async fn remove_files(files: Vec<PathBuf>) -> Result<(), Fail> {
    let mut failed = false;
    for file in files {
        match tokio::fs::remove_file(&file).await {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!("could not delete {}: {e}", file.display());
                failed = true;
            }
        }
    }
    if failed { Err(Fail::FORBIDDEN) } else { Ok(()) }
}

fn family(lib: &Library, id: Id, out: &mut Vec<Id>) {
    out.push(id);
    for child in lib.items.get(&id).into_iter().flat_map(|i| &i.children) {
        family(lib, *child, out);
    }
}

pub fn remove_with_empty_parents(app: &App, lib: &mut Library, id: Id) {
    let Some(item) = lib.items.get(&id).cloned() else { return };
    if item.kind == kind::COLLECTION {
        super::collections::release(app, lib, &item);
    }
    let mut all = Vec::new();
    family(lib, id, &mut all);
    let extras: Vec<Id> = all.iter().flat_map(|i| lib.extras.get(i).cloned().unwrap_or_default()).collect();
    for extra in extras {
        app.store.delete(lib, extra);
    }
    app.store.delete(lib, id);
    announce(app, &item, REMOVED);
    let hollow = lib.items.get(&item.parent).is_some_and(|p| {
        p.children.is_empty() && p.media.is_empty() && matches!(p.kind, kind::SHOW | kind::SEASON | kind::ARTIST | kind::ALBUM)
    });
    if hollow {
        remove_with_empty_parents(app, lib, item.parent);
    }
}

pub async fn delete(app: &Shared, req: &Req, ids: &[Id]) -> R {
    req.admin()?;
    let (targets, files) = {
        let lib = app.store.lib.read();
        let targets: Vec<Id> = ids.iter().copied().filter(|id| visible_item(&lib, req, *id).is_ok()).collect();
        if targets.is_empty() {
            return Err(Fail::MISSING);
        }
        let mut all = Vec::new();
        for id in &targets {
            family(&lib, *id, &mut all);
        }
        let media: HashSet<Id> = all.iter().filter_map(|i| lib.items.get(i)).flat_map(|i| i.media.iter().map(|m| m.id)).collect();
        if !media.is_empty() && !app.prefs.flag("allowMediaDeletion") {
            return Err(Fail::BAD);
        }
        (targets, own_files(app, &lib, &media))
    };
    remove_files(files).await?;
    let mut lib = app.store.lib.write();
    for id in targets {
        remove_with_empty_parents(app, &mut lib, id);
    }
    empty()
}

pub fn delete_collection(app: &Shared, req: &Req, id: Id) -> R {
    req.admin()?;
    let mut lib = app.store.lib.write();
    visible_item(&lib, req, id).ok().filter(|i| i.kind == kind::COLLECTION).ok_or(Fail::MISSING)?;
    remove_with_empty_parents(app, &mut lib, id);
    empty()
}

pub async fn delete_media(app: &Shared, req: &Req, id: Id, media: Id) -> R {
    req.admin()?;
    let files = {
        let lib = app.store.lib.read();
        let i = visible_item(&lib, req, id)?;
        if !i.media.iter().any(|m| m.id == media) {
            return Err(Fail::MISSING);
        }
        if !app.prefs.flag("allowMediaDeletion") {
            return Err(Fail::BAD);
        }
        own_files(app, &lib, &HashSet::from([media]))
    };
    remove_files(files).await?;
    let mut lib = app.store.lib.write();
    let mut item = lib.items.get(&id).cloned().ok_or(Fail::MISSING)?;
    item.media.retain(|m| m.id != media);
    if item.media.is_empty() {
        remove_with_empty_parents(app, &mut lib, id);
    } else {
        app.store.save(&mut lib, item.clone());
        announce(app, &item, UPDATED);
    }
    empty()
}

fn same_place(a: &Item, b: &Item) -> bool {
    a.kind == b.kind && if a.kind == kind::ALBUM { a.title.eq_ignore_ascii_case(&b.title) } else { a.index.is_some() && a.index == b.index }
}

fn is_inside(lib: &Library, id: Id, holder: Id) -> bool {
    let mut above = lib.items.get(&id).map_or(0, |i| i.parent);
    for _ in 0..lib.items.len() {
        if above == 0 || above == holder {
            break;
        }
        above = lib.items.get(&above).map_or(0, |i| i.parent);
    }
    above == holder
}

fn move_extras(app: &App, lib: &mut Library, into: Id, from: Id) {
    let Some(extras) = lib.extras.remove(&from) else { return };
    lib.extras.entry(into).or_default().extend(extras);
    lib.relations.iter_mut().filter(|r| r.0 == from).for_each(|r| r.0 = into);
    app.store.db.run(move |t| t.execute("UPDATE metadata_relations SET metadata_item_id=?1 WHERE metadata_item_id=?2", [into, from]).map(|_| ()));
}

/// Moves everything `from` holds into `into` and drops `from`.
fn absorb(app: &App, lib: &mut Library, into: Id, from: Id) {
    let Some(mut source) = lib.items.get(&from).cloned() else { return };
    for child in source.children.clone() {
        let Some(mut moved) = lib.items.get(&child).cloned() else { continue };
        let twin = lib.items.get(&into).and_then(|t| t.children.iter().copied().find(|c| lib.items.get(c).is_some_and(|c| same_place(c, &moved))));
        match twin {
            Some(twin) => absorb(app, lib, twin, child),
            None => {
                moved.parent = into;
                app.store.save(lib, moved);
            }
        }
    }
    let media = std::mem::take(&mut source.media);
    source.children.clear();
    app.store.save(lib, source);
    if let Some(mut target) = lib.items.get(&into).cloned() {
        target.media.extend(media);
        target.updated_at = util::now();
        app.store.save(lib, target);
    }
    if let Some(gone) = lib.items.get(&from).cloned() {
        move_extras(app, lib, into, from);
        app.store.delete(lib, from);
        announce(app, &gone, REMOVED);
    }
}

pub fn merge(app: &Shared, req: &Req, id: Id) -> R {
    req.admin()?;
    let others = id_list(req.need("ids")?);
    let mut lib = app.store.lib.write();
    let target = visible_item(&lib, req, id)?;
    let (kind, section) = (target.kind, target.section);
    if others.iter().any(|o| *o != id && (is_inside(&lib, id, *o) || is_inside(&lib, *o, id))) {
        return Err(Fail::BAD);
    }
    for other in others.into_iter().filter(|o| *o != id) {
        if lib.items.get(&other).is_some_and(|o| o.kind == kind && o.section == section) {
            absorb(app, &mut lib, id, other);
        }
    }
    if let Some(target) = lib.items.get(&id) {
        announce(app, target, UPDATED);
    }
    empty()
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Gives every version of a merged item its own entry again.
pub async fn split(app: &Shared, req: &Req, id: Id) -> R {
    req.admin()?;
    let bundles = {
        let mut lib = app.store.lib.write();
        let mut original = visible_item(&lib, req, id)?.clone();
        if original.media.len() < 2 {
            return empty();
        }
        let rest = original.media.split_off(1);
        original.updated_at = util::now();
        app.store.save(&mut lib, original.clone());
        let mut bundles = Vec::new();
        for media in rest {
            let mut copy = original.clone();
            copy.id = next(&app.store.ids.item);
            copy.guid = format!("local://{}", copy.id).into();
            copy.media = vec![media];
            for t in &mut copy.tags {
                t.id = next(&app.store.ids.tagging);
            }
            bundles.push((app.dirs.bundle(original.kind, &original.guid), app.dirs.bundle(copy.kind, &copy.guid)));
            app.store.save(&mut lib, copy.clone());
            announce(app, &copy, UPDATED);
        }
        announce(app, &original, UPDATED);
        bundles
    };
    let copied = tokio::task::spawn_blocking(move || {
        bundles.iter().filter(|(from, _)| from.is_dir()).try_for_each(|(from, to)| copy_tree(from, to))
    });
    if let Ok(Err(e)) = copied.await {
        tracing::warn!("could not copy artwork for a split item: {e}");
    }
    empty()
}

pub fn set_prefs(app: &Shared, req: &Req, ids: &[Id]) -> R {
    req.admin()?;
    let changes: Vec<(&str, &str)> =
        req.query.iter().filter(|(k, _)| !k.starts_with("X-Plex-")).map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let mut lib = app.store.lib.write();
    let mut found = false;
    for id in ids {
        let Ok(mut item) = visible_item(&lib, req, *id).cloned() else { continue };
        found = true;
        let known = crate::api::item_definitions(item.kind);
        for (name, value) in &changes {
            if !known.iter().any(|d| d["id"] == *name) {
                return Err(Fail::BAD);
            }
            if value.is_empty() {
                item.extra.remove(&format!("pr:{name}"));
            } else {
                item.extra.set(&format!("pr:{name}"), *value);
            }
        }
        app.store.save(&mut lib, item.clone());
        announce(app, &item, UPDATED);
    }
    if found { empty() } else { Err(Fail::MISSING) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_subtitle_addresses_are_decoded() {
        let subtitle = Stream { url: "file:///m/a%20b.srt".into(), ..Default::default() };
        let part = Part { file: "/m/100%25.mkv".into(), streams: vec![subtitle], ..Default::default() };
        let media = Media { parts: vec![part], ..Default::default() };
        assert_eq!(files_of(&media).collect::<Vec<_>>(), ["/m/100%25.mkv", "/m/a b.srt"]);
    }

    #[test]
    fn only_files_inside_the_library_may_go() {
        assert!(under("/data/Movies", "/data/Movies/A (2000).mkv"));
        assert!(under("/data/Movies/", "/data/Movies/x/A.mkv"));
        assert!(!under("/data/Movies", "/data/Movies2/A.mkv"));
        assert!(!under("/data/Movies", "/data/Movies/../secrets"));
        assert!(!under("/data/Movies", "/data/Movies"));
    }
}
