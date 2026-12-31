//! Scans that start by themselves: when a library folder changes, and on a schedule.

use super::names;
use super::runner::{self, Request};
use crate::app::Shared;
use crate::model::{Id, kind};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use rustc_hash::FxHashMap;
use std::collections::hash_map::Entry;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// How long a folder must stay still before it is read, so copies can finish.
const QUIET: Duration = Duration::from_secs(5);
/// Read anyway after this long, so an endless stream of changes cannot hold a scan back.
const LONGEST_WAIT: Duration = Duration::from_secs(60);
const SHORTEST_SCHEDULE: i64 = 60;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Root {
    section: Id,
    /// The folder as the library stores it, and where it is on this computer.
    stored: String,
    real: PathBuf,
}

fn wanted_roots(app: &Shared) -> Vec<Root> {
    if !app.prefs.flag("FSEventLibraryUpdatesEnabled") {
        return Vec::new();
    }
    let music = app.prefs.flag("watchMusicSections");
    let locations: Vec<(Id, String)> = app.store.lib.read().sections.iter().filter(|s| music || s.kind != kind::ARTIST).flat_map(|s| s.locations.iter().map(|l| (s.id, l.path.to_string()))).collect();
    locations
        .into_iter()
        .filter_map(|(section, stored)| Some(Root { section, real: std::fs::canonicalize(app.real_path(&stored)).ok()?, stored }))
        .collect()
}

/// The library and folder to read again for a change at `path`; no folder means all of it.
fn affected(roots: &[Root], path: &Path, partial: bool) -> Vec<(Id, Option<String>)> {
    roots
        .iter()
        .filter_map(|root| {
            let inside = path.strip_prefix(&root.real).ok()?;
            let parts: Vec<&str> = inside.components().map(|c| if let Component::Normal(p) = c { p.to_str() } else { None }).collect::<Option<_>>()?;
            if parts.iter().any(|p| names::is_hidden(p)) {
                return None;
            }
            if !partial {
                return Some((root.section, None));
            }
            // The folder holding the change, or the nearest one that is still there.
            let mut keep = parts.len().saturating_sub(1);
            while keep > 0 && !parts[..keep].iter().fold(root.real.clone(), |dir, p| dir.join(p)).is_dir() {
                keep -= 1;
            }
            let folder = parts[..keep].iter().fold(root.stored.trim_end_matches('/').to_owned(), |dir, p| format!("{dir}/{p}"));
            Some((root.section, (keep > 0).then_some(folder)))
        })
        .collect()
}

/// The deepest folder holding both; `None` is the whole library.
fn common(a: Option<String>, b: Option<String>) -> Option<String> {
    let (a, b) = (a?, b?);
    let shared: Vec<&str> = a.split('/').zip(b.split('/')).take_while(|(x, y)| x == y).map(|(x, _)| x).collect();
    let shared = shared.join("/");
    (!shared.is_empty()).then_some(shared)
}

/// One scan per library, so a file moved between folders is seen leaving and arriving together.
fn gather(waiting: &mut FxHashMap<Id, Option<String>>, found: Vec<(Id, Option<String>)>) {
    for (section, folder) in found {
        match waiting.entry(section) {
            Entry::Vacant(e) => {
                e.insert(folder);
            }
            Entry::Occupied(mut e) => {
                let joined = common(e.get().clone(), folder);
                e.insert(joined);
            }
        }
    }
}

struct Watch {
    watcher: Option<notify::RecommendedWatcher>,
    roots: Vec<Root>,
}

impl Watch {
    fn new(changes: UnboundedSender<PathBuf>) -> Watch {
        let watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let Ok(event) = event else { return };
            if !matches!(event.kind, EventKind::Access(_)) {
                for path in event.paths {
                    let _ = changes.send(path);
                }
            }
        });
        Watch { watcher: watcher.inspect_err(|e| tracing::warn!("cannot watch folders: {e}")).ok(), roots: Vec::new() }
    }

    /// Follows libraries being added and removed, and the setting being switched.
    fn follow(&mut self, wanted: Vec<Root>) {
        let Some(watcher) = &mut self.watcher else { return };
        if wanted == self.roots {
            return;
        }
        for gone in self.roots.iter().filter(|r| !wanted.contains(r)) {
            let _ = watcher.unwatch(&gone.real);
        }
        for new in wanted.iter().filter(|r| !self.roots.contains(r)) {
            if let Err(e) = watcher.watch(&new.real, RecursiveMode::Recursive) {
                tracing::warn!("cannot watch a library folder: {e}");
            }
        }
        self.roots = wanted;
    }
}

pub async fn run(app: Shared) {
    let (sender, mut changes) = unbounded_channel();
    let mut watch = Watch::new(sender);
    let mut waiting: FxHashMap<Id, Option<String>> = Default::default();
    let mut first_change = Instant::now();
    let mut last_change = Instant::now();
    let mut last_scheduled = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    loop {
        tokio::select! {
            Some(path) = changes.recv() => {
                let found = affected(&watch.roots, &path, app.prefs.flag("FSEventLibraryPartialScanEnabled"));
                if !found.is_empty() {
                    if waiting.is_empty() {
                        first_change = Instant::now();
                    }
                    last_change = Instant::now();
                    gather(&mut waiting, found);
                }
            }
            _ = tick.tick() => {
                watch.follow(wanted_roots(&app));
                if last_change.elapsed() >= QUIET || first_change.elapsed() >= LONGEST_WAIT {
                    for (section, scope) in waiting.drain() {
                        runner::request(&app, section, Request { scope, force: false });
                    }
                }
                let every = app.prefs.int("ScheduledLibraryUpdateInterval").max(SHORTEST_SCHEDULE);
                if app.prefs.flag("ScheduledLibraryUpdatesEnabled") && last_scheduled.elapsed().as_secs() >= every as u64 {
                    last_scheduled = Instant::now();
                    let sections: Vec<Id> = app.store.lib.read().sections.iter().map(|s| s.id).collect();
                    sections.into_iter().for_each(|s| runner::request_scan(&app, s));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_maps_to_the_nearest_folder_that_exists() {
        let dir = std::env::temp_dir().join(format!("symplex-watch-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Show/Season 01")).unwrap();
        let roots = [Root { section: 4, stored: "/data/TV".into(), real: dir.clone() }];
        let changed = |p: &str, partial| affected(&roots, &dir.join(p), partial);
        assert_eq!(changed("Show/Season 01/e.mkv", true), [(4, Some("/data/TV/Show/Season 01".to_owned()))]);
        assert_eq!(changed("Gone/film.mkv", true), [(4, None)]);
        assert_eq!(changed("Show/Season 01/e.mkv", false), [(4, None)]);
        assert!(changed("Show/.DS_Store", true).is_empty() && affected(&roots, Path::new("/elsewhere"), true).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
        let mut waiting = FxHashMap::default();
        gather(&mut waiting, vec![(4, Some("/data/TV/A/S1".into())), (4, Some("/data/TV/B".into()))]);
        assert_eq!(waiting[&4].as_deref(), Some("/data/TV"));
        gather(&mut waiting, vec![(4, None)]);
        assert_eq!(waiting[&4], None);
    }
}
