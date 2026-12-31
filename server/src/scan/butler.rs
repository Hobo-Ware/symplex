//! Maintenance tasks: the ones `/butler` starts, and the same ones run nightly.

use super::events::Task;
use super::{analyze, apply, bif, markers, meta, runner};
use crate::api::TASKS;
use crate::app::Shared;
use crate::model::*;
use crate::util;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const DAY: i64 = 24 * 3600;
const BACKUPS_KEPT: usize = 4;
const BACKUP_PREFIX: &str = "symplex.db-";
/// Plex's "every N days" refresh of metadata that may have changed since.
const STALE_METADATA: i64 = 30 * DAY;

pub fn known(name: &str) -> Option<&'static str> {
    TASKS.iter().map(|t| t.name).find(|n| *n == name)
}

/// Starts a task unless it is already running.
pub fn start(app: &Shared, name: &'static str) -> bool {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut running = app.scan.tasks.lock();
        if running.contains_key(name) {
            return false;
        }
        running.insert(name, cancel.clone());
    }
    let app = app.clone();
    tokio::spawn(async move {
        let run = tokio::spawn({
            let (app, cancel) = (app.clone(), cancel);
            async move { perform(&app, name, cancel).await }
        });
        if let Err(e) = run.await {
            tracing::error!("task {name} stopped: {e}");
        }
        app.scan.tasks.lock().remove(name);
        app.store.db.run(move |t| {
            t.execute("INSERT OR REPLACE INTO kv (scope, key, value) VALUES ('butler', ?1, ?2)", (name, util::now().to_string()))?;
            Ok(())
        });
    });
    true
}

pub fn stop(app: &Shared, name: Option<&str>) {
    for (task, cancel) in app.scan.tasks.lock().iter() {
        if name.is_none_or(|n| n == *task) {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

pub fn enabled(app: &Shared, name: &str) -> bool {
    TASKS.iter().find(|t| t.name == name).is_some_and(|t| t.setting.filter(|s| crate::prefs::definition(s).is_some()).map_or(t.on, |s| app.prefs.flag(s)))
}

fn title(name: &str) -> String {
    let words = name.trim_start_matches("ButlerTask");
    words.char_indices().fold(String::new(), |mut out, (at, c)| {
        if at > 0 && c.is_uppercase() {
            out.push(' ');
        }
        out.push(c);
        out
    })
}

async fn perform(app: &Shared, name: &'static str, cancel: Arc<AtomicBool>) {
    let task = Task::start(app, "butler", title(name), None, cancel);
    let sections: Vec<Id> = app.store.lib.read().sections.iter().map(|s| s.id).collect();
    match name {
        "BackupDatabase" => backup(app).await,
        "OptimizeDatabase" => optimize(app).await,
        "CleanOldCacheFiles" => clean_cache(app).await,
        "RefreshLibraries" | "RefreshLocalMedia" => sections.iter().for_each(|s| runner::request_scan(app, *s)),
        "RefreshPeriodicMetadata" => {
            expire_metadata(app);
            sections.iter().for_each(|s| runner::request_scan(app, *s));
        }
        "DeepMediaAnalysis" | "UpgradeMediaAnalysis" => {
            for section in sections {
                let jobs = {
                    let lib = app.store.lib.read();
                    analyze::pending(&lib, apply::section_items(&lib, section))
                };
                analyze::run(app, jobs, Some(&task)).await;
            }
        }
        "GenerateMediaIndexFiles" | "GenerateChapterThumbs" => {
            let videos: Vec<Id> = {
                let lib = app.store.lib.read();
                sections.iter().flat_map(|s| apply::section_items(&lib, *s)).filter(|id| lib.items.get(id).is_some_and(|i| matches!(i.kind, kind::MOVIE | kind::EPISODE))).collect()
            };
            let wanted = name == "GenerateChapterThumbs" || app.prefs.get("GenerateBIFBehavior") != "never";
            for (done, id) in videos.iter().enumerate().filter(|_| wanted) {
                if task.cancelled() {
                    break;
                }
                task.progress(done, videos.len(), "");
                if name == "GenerateChapterThumbs" {
                    chapter_thumbs(app, *id).await;
                } else {
                    index(app, *id, false).await;
                }
            }
        }
        "ButlerTaskGenerateIntroMarkers" => markers::scheduled(app, markers::Marker::Intro, &task).await,
        "ButlerTaskGenerateCreditsMarkers" => markers::scheduled(app, markers::Marker::Credits, &task).await,
        _ => {}
    }
}

/// Makes the seek bar previews for every file of an item that has none.
pub async fn index(app: &Shared, id: Id, force: bool) {
    let parts: Vec<(Id, String, String)> = {
        let lib = app.store.lib.read();
        let Some(item) = lib.items.get(&id) else { return };
        item.media
            .iter()
            .filter(|m| !m.video_codec.is_empty())
            .flat_map(|m| m.parts.iter())
            .filter(|p| !p.hash.is_empty() && (force || p.extra.get("ma:indexes").is_none()))
            .map(|p| (p.id, p.file.to_string(), p.hash.to_string()))
            .collect()
    };
    let apart = app.prefs.int("GenerateBIFFrameInterval").clamp(1, 60) as u32;
    for (part, file, hash) in parts {
        let path = index_path(app, &hash);
        let Some(data) = bif::make(&app.real_path(&file), apart, app.prefs.flag("GenerateBIFKeyframesOnly")).await else { continue };
        let written = path.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(&path, data).is_ok();
        if written {
            app.store.update(id, |_, item| {
                if let Some(p) = item.media.iter_mut().flat_map(|m| m.parts.iter_mut()).find(|p| p.id == part) {
                    p.extra.set("ma:indexes", "sd");
                }
            });
        }
    }
}

pub fn index_path(app: &Shared, part_hash: &str) -> PathBuf {
    app.dirs.media_bundle(part_hash).join("Contents/Indexes/index-sd.bif")
}

async fn chapter_thumbs(app: &Shared, id: Id) {
    let media: Vec<(Id, usize)> = {
        let lib = app.store.lib.read();
        let Some(item) = lib.items.get(&id) else { return };
        item.media
            .iter()
            .filter_map(|m| {
                let chapters: serde_json::Value = serde_json::from_str(m.parts.first()?.extra.get("pv:chapters")?).ok()?;
                Some((m.id, chapters["Chapters"]["Chapter"].as_array()?.len()))
            })
            .collect()
    };
    for (media, count) in media {
        for chapter in 1..=count {
            super::routes::chapter_picture(app, media, chapter).await;
        }
    }
}

/// Lets the next scan ask the services again about what SymPlex itself looked up long ago.
fn expire_metadata(app: &Shared) {
    let before = util::now() - STALE_METADATA;
    let stale: Vec<Id> = {
        let lib = app.store.lib.read();
        lib.items.values().filter(|i| i.guid.starts_with("symplex://") && i.refreshed_at > 0 && i.refreshed_at < before).map(|i| i.id).collect()
    };
    for id in stale {
        app.store.update(id, |_, item| item.refreshed_at = 0);
    }
}

fn database(app: &Shared) -> PathBuf {
    app.dirs.data.join("symplex.db")
}

async fn backup(app: &Shared) {
    app.store.db.flush().await;
    let source = database(app);
    let chosen = app.prefs.get("ButlerDatabaseBackupPath");
    let dir = if chosen.is_empty() { app.dirs.data.join("Plug-in Support/Databases") } else { app.real_path(&chosen) };
    let target = dir.join(format!("{BACKUP_PREFIX}{}", util::date_string(util::now())));
    let done = tokio::task::spawn_blocking(move || -> Result<(), String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&target);
        let conn = rusqlite::Connection::open(source).map_err(|e| e.to_string())?;
        conn.execute("VACUUM INTO ?1", [target.to_string_lossy()]).map_err(|e| e.to_string())?;
        let mut old: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(BACKUP_PREFIX))
            .map(|e| e.path())
            .collect();
        old.sort();
        for path in old.iter().rev().skip(BACKUPS_KEPT) {
            let _ = std::fs::remove_file(path);
        }
        Ok(())
    })
    .await;
    if let Ok(Err(e)) = done {
        tracing::warn!("database backup failed: {e}");
    }
}

async fn optimize(app: &Shared) {
    app.store.db.flush().await;
    let source = database(app);
    let _ = tokio::task::spawn_blocking(move || {
        let conn = rusqlite::Connection::open(source)?;
        conn.busy_timeout(Duration::from_secs(30))?;
        conn.execute_batch("PRAGMA optimize; PRAGMA wal_checkpoint(PASSIVE);")
    })
    .await;
}

/// Drops remembered answers from the outside services once they are too old to be used.
async fn clean_cache(app: &Shared) {
    let dir = app.dirs.cache.join("Metadata/Http");
    let _ = tokio::task::spawn_blocking(move || {
        for entry in std::fs::read_dir(dir)?.flatten() {
            let old = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > meta::net::CACHE_LIFE);
            if old {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        std::io::Result::Ok(())
    })
    .await;
}

fn local_time() -> (String, i64) {
    let now = util::now();
    let local = now + super::tags::local_offset(now);
    (util::date_string(local), local.rem_euclid(DAY) / 3600)
}

fn in_window(hour: i64, from: i64, to: i64) -> bool {
    if from <= to { hour >= from && hour < to } else { hour >= from || hour < to }
}

/// Once a day, inside the owner's maintenance hours, runs whatever is due.
pub async fn nightly(app: Shared) {
    let mut ran_on = String::new();
    loop {
        tokio::time::sleep(Duration::from_secs(600)).await;
        let (day, hour) = local_time();
        if day == ran_on || !in_window(hour, app.prefs.int("ButlerStartHour"), app.prefs.int("ButlerEndHour")) {
            continue;
        }
        ran_on = day;
        let last: Vec<(String, String)> = runner::read_db(&app, |t| {
            t.prepare("SELECT key, value FROM kv WHERE scope = 'butler'")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
        })
        .await
        .unwrap_or_default();
        for task in TASKS.iter().filter(|t| enabled(&app, t.name)) {
            let ran = last.iter().find(|(k, _)| k == task.name).and_then(|(_, v)| v.parse::<i64>().ok()).unwrap_or(0);
            if util::now() - ran > task.every_days * DAY - DAY / 2 {
                start(&app, task.name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maintenance_window_may_cross_midnight() {
        assert!(in_window(3, 2, 5) && !in_window(5, 2, 5));
        assert!(in_window(23, 22, 4) && in_window(1, 22, 4) && !in_window(12, 22, 4));
        assert_eq!(title("ButlerTaskGenerateIntroMarkers"), "Generate Intro Markers");
    }
}
