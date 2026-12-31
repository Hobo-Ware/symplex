//! One scan at a time per library: walk, compare, apply, then look closer at what is new.

use super::analyze;
use super::apply::{self, Builder, Details, Outcome, Plan};
use super::events::{self, Change, Task};
use super::walk::{self, Stamps, Walk};
use super::{hash, markers, meta, names, tags};
use crate::app::Shared;
use crate::model::*;
use crate::util;
use futures_util::StreamExt;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

const MOST_SIGNALS: usize = 100;
const RETRY_LOOKUPS: Duration = Duration::from_secs(30 * 60);

#[derive(Default, Clone, PartialEq)]
pub struct Request {
    pub scope: Option<String>,
    pub force: bool,
}

pub fn request_scan(app: &Shared, section: Id) {
    request(app, section, Request::default());
}

pub fn request(app: &Shared, section: Id, wanted: Request) {
    let mut queue = app.scan.queue.lock();
    let pending = queue.entry(section).or_default();
    if !pending.contains(&wanted) {
        pending.push(wanted);
    }
    let mut running = app.refreshing.lock();
    if running.contains_key(&section) {
        return;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    running.insert(section, cancel.clone());
    tokio::spawn(drain(app.clone(), section, cancel));
}

pub fn cancel(app: &Shared, section: Id) {
    app.scan.queue.lock().remove(&section);
    if let Some(flag) = app.refreshing.lock().get(&section) {
        flag.store(true, Ordering::Relaxed);
    }
}

async fn drain(app: Shared, section: Id, mut cancel: Arc<AtomicBool>) {
    loop {
        let wanted = {
            let mut queue = app.scan.queue.lock();
            let next = queue.get_mut(&section).and_then(|q| (!q.is_empty()).then(|| q.remove(0)));
            if next.is_none() {
                queue.remove(&section);
                app.refreshing.lock().remove(&section);
            }
            next
        };
        let Some(wanted) = wanted else { return };
        if cancel.load(Ordering::Relaxed) {
            cancel = Arc::new(AtomicBool::new(false));
            app.refreshing.lock().insert(section, cancel.clone());
        }
        let scanned = tokio::spawn(scan(app.clone(), section, wanted, cancel.clone())).await;
        if let Err(e) = scanned {
            tracing::error!("scan of section {section} stopped: {e}");
        }
    }
}

pub async fn read_db<T: Send + 'static>(app: &Shared, f: impl FnOnce(&rusqlite::Transaction) -> rusqlite::Result<T> + Send + 'static) -> Option<T> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.store.db.run(move |t| {
        let _ = tx.send(f(t)?);
        Ok(())
    });
    rx.await.ok()
}

async fn load_stamps(app: &Shared, section: Id) -> Stamps {
    let rows = read_db(app, move |t| {
        let mut statement = t.prepare("SELECT key, value FROM kv WHERE scope=?1")?;
        let rows = statement.query_map([format!("scan:{section}")], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
    });
    let parse = |(key, value): (String, String)| {
        let (location, rel) = key.split_once('\t')?;
        let (time, count) = value.split_once(' ')?;
        Some(((location.parse().ok()?, rel.to_owned()), (time.parse().ok()?, count.parse().ok()?)))
    };
    rows.await.unwrap_or_default().into_iter().filter_map(parse).collect()
}

fn save_stamps(app: &Shared, section: &Section, walk: Walk, replace: bool) {
    let counts = files_per_folder(&apply::known_files(&app.store.lib.read(), section.id));
    let roots: FxHashMap<Id, String> = section.locations.iter().map(|l| (l.id, l.path.to_string())).collect();
    let rows: Vec<(String, String)> = walk
        .stamps
        .into_iter()
        .map(|((location, rel), (time, _))| {
            let stored = walk::join(roots.get(&location).map_or("", |r| r.trim_end_matches('/')), &rel);
            (format!("{location}\t{rel}"), format!("{time} {}", counts.get(&stored).copied().unwrap_or(0)))
        })
        .collect();
    let scope = format!("scan:{}", section.id);
    app.store.db.run(move |t| {
        if replace {
            t.execute("DELETE FROM kv WHERE scope=?1", [&scope])?;
        }
        let mut add = t.prepare("INSERT OR REPLACE INTO kv (scope,key,value) VALUES (?1,?2,?3)")?;
        for (key, value) in &rows {
            add.execute([&scope, key, value])?;
        }
        Ok(())
    });
}

fn files_per_folder(known: &apply::Known) -> FxHashMap<String, usize> {
    let mut out: FxHashMap<String, usize> = Default::default();
    for path in known.keys() {
        *out.entry(walk::parent_of(path).to_owned()).or_default() += 1;
    }
    out
}

/// Tags and EXIF are read before the library is locked.
async fn details(app: &Shared, section_kind: u8, plan: &Plan) -> FxHashMap<String, Details> {
    if !matches!(section_kind, kind::ARTIST | kind::PHOTO) {
        return Default::default();
    }
    let files: Vec<(String, std::path::PathBuf)> = plan.fresh.iter().map(|f| (f.path(), app.real_path(&f.path()))).collect();
    let reads = files.into_iter().map(|(path, real)| {
        async move {
            let read = tokio::task::spawn_blocking(move || {
                let ext = real.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
                match section_kind {
                    kind::ARTIST => Some(Details::Audio(tags::audio(&real))),
                    _ => (!names::VIDEO.contains(&ext.as_str())).then(|| Details::Photo(tags::photo(&real))),
                }
            });
            read.await.ok().flatten().map(|d| (path, d))
        }
    });
    futures_util::stream::iter(reads).buffer_unordered(workers()).filter_map(|x| async { x }).collect().await
}

pub fn workers() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 16)
}

async fn scan(app: Shared, section_id: Id, wanted: Request, cancel: Arc<AtomicBool>) {
    let started = std::time::Instant::now();
    let Some(section) = app.store.lib.read().section(section_id).cloned() else { return };
    let task = Task::start(&app, "library.update.section", format!("Scanning {}", section.name), Some(section_id), cancel);
    let previous = load_stamps(&app, section_id).await;
    let known = apply::known_files(&app.store.lib.read(), section_id);
    let (walk, known, plan, section) = {
        let (app, wanted) = (app.clone(), wanted.clone());
        let walked = tokio::task::spawn_blocking(move || {
            let counts = files_per_folder(&known);
            let real = |p: &str| app.real_path(p);
            let options = walk::Options { previous: &previous, known: &counts, force: wanted.force, real: &real };
            let has_files = |root: &str| known.keys().any(|k| walk::within(k, root));
            let walk = walk::walk(&section.locations, wanted.scope.as_deref(), &options, has_files);
            let plan = apply::compare(&known, &section, &walk, wanted.scope.as_deref(), |p| real(p).exists());
            (walk, known, plan, section)
        });
        match walked.await {
            Ok(x) => x,
            Err(e) => return tracing::error!("could not walk section {section_id}: {e}"),
        }
    };
    if task.cancelled() {
        return;
    }
    let (fresh, missing) = (plan.fresh.len(), plan.missing.len());
    task.progress(10, 100, &format!("{fresh} new files"));
    let details = details(&app, section.kind, &plan).await;
    let outcome = apply_plan(&app, section.clone(), reach(&section, &walk, wanted.scope.as_deref()), known, plan, details).await;
    update_section(&app, &section, &walk, !outcome.created.is_empty() || !outcome.removed.is_empty());
    events::timeline(&app, Change::Created, outcome.created.iter().copied());
    let created: FxHashSet<Id> = outcome.created.iter().copied().collect();
    events::timeline(&app, Change::Updated, outcome.changed.iter().copied().filter(|id| !created.contains(id)));
    events::removed(&app, section_id, &outcome.removed);
    tracing::info!("scanned section {section_id} in {:?}: {fresh} new files, {missing} missing", started.elapsed());
    if task.cancelled() {
        return;
    }
    save_stamps(&app, &section, walk, wanted.scope.is_none());
    let jobs = {
        let lib = app.store.lib.read();
        analyze::pending(&lib, apply::section_items(&lib, section_id))
    };
    if !jobs.is_empty() {
        let files = jobs.len();
        analyze::run(&app, jobs, Some(&task)).await;
        tracing::info!("analysed {files} files of section {section_id} after {:?}", started.elapsed());
    }
    look_up(&app, section_id, wanted.force, &task, started).await;
    if section.scanned_at != 0 {
        signal_added(&app, &created);
    }
    markers::added(&app, created.into_iter().collect());
}

/// One signal for a new show or album, not one more for each episode or track in it.
fn signal_added(app: &Shared, created: &FxHashSet<Id>) {
    let topmost: Vec<Id> = {
        let lib = app.store.lib.read();
        created.iter().filter_map(|id| lib.items.get(id)).filter(|i| i.section != 0 && !created.contains(&i.parent)).map(|i| i.id).take(MOST_SIGNALS).collect()
    };
    topmost.into_iter().for_each(|item| app.signal(crate::link::Signal::Added { item }));
}

/// The folders this scan may delete from.
fn reach(section: &Section, walk: &Walk, scope: Option<&str>) -> Vec<String> {
    let online = section.locations.iter().filter(|l| !walk.offline.contains(&l.id));
    online
        .filter_map(|l| {
            let root = l.path.trim_end_matches('/');
            match scope {
                Some(s) => walk::within(s, root).then(|| s.to_owned()),
                None => Some(root.to_owned()),
            }
        })
        .collect()
}

async fn apply_plan(app: &Shared, section: Section, reach: Vec<String>, known: apply::Known, mut plan: Plan, details: FxHashMap<String, Details>) -> Outcome {
    let worker = app.clone();
    let applied = tokio::task::spawn_blocking(move || {
        let app = &*worker;
        let empty_trash = app.prefs.flag("autoEmptyTrash");
        let mut builder = Builder::new(app, section);
        builder.follow_moves(&known, &mut plan, |path| hash::media(&app.real_path(path)).ok().map(|h| h.part));
        builder.refresh_parts(&known, &plan);
        builder.add_files(&plan.fresh, &details);
        if empty_trash {
            let ignored_but_on_disk: FxHashSet<&str> = plan.missing.iter().map(String::as_str).filter(|p| app.real_path(p).is_file()).collect();
            let reachable = |file: &str| reach.iter().any(|r| walk::within(file, r));
            builder.purge(|p| ignored_but_on_disk.contains(&*p.file) || reachable(&p.file) && walk::really_gone(&app.real_path(&p.file)));
        }
        builder.finish()
    });
    applied.await.unwrap_or_else(|e| {
        tracing::error!("could not update the library: {e}");
        Outcome::default()
    })
}

fn update_section(app: &Shared, section: &Section, walk: &Walk, content_changed: bool) {
    let mut lib = app.store.lib.write();
    let change = lib.change;
    let Some(mut s) = lib.section(section.id).cloned() else { return };
    s.scanned_at = util::now();
    for l in &mut s.locations {
        l.available = !walk.offline.contains(&l.id);
        if l.available {
            l.scanned_at = s.scanned_at;
        }
    }
    if content_changed {
        s.content_changed_at = change;
    }
    app.store.save_section(&mut lib, s);
}

async fn look_up(app: &Shared, section_id: Id, force: bool, task: &Task, started: std::time::Instant) {
    let waiting = meta::pending(&app.store.lib.read(), section_id, force);
    let total = waiting.len();
    let done = AtomicUsize::new(0);
    let done = &done;
    let unanswered = &AtomicBool::new(false);
    // The services are paced per host, so this mostly overlaps picture work.
    futures_util::stream::iter(waiting)
        .for_each_concurrent(workers(), |id| async move {
            // A newer scan goes first; it comes back here for what is left.
            if task.cancelled() || app.scan.queue.lock().get(&section_id).is_some_and(|q| !q.is_empty()) {
                return;
            }
            let title = app.store.lib.read().items.get(&id).map(|i| i.title.to_string()).unwrap_or_default();
            task.progress(80 + done.fetch_add(1, Ordering::Relaxed) * 20 / total.max(1), 100, &title);
            if meta::refresh(app, id, meta::Options { force, ..Default::default() }).await.is_err() {
                unanswered.store(true, Ordering::Relaxed);
            }
            events::timeline(app, Change::Updated, [id]);
        })
        .await;
    if total > 0 {
        tracing::info!("looked up {total} items of section {section_id} after {:?}", started.elapsed());
    }
    if unanswered.load(Ordering::Relaxed) && app.scan.retrying.lock().insert(section_id) {
        let app = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(RETRY_LOOKUPS).await;
            app.scan.retrying.lock().remove(&section_id);
            request_scan(&app, section_id);
        });
    }
}
