//! Carries out the recording rules: plans them against the guide and the tuners, records, and hands files to the library.

use super::config::{self, Config, Grab, Listed, Map, Status, Subscription};
use super::guide::Airing;
use super::naming;
use super::schedule::{self, Want};
use super::stream::{self, Lease, Purpose, Source};
use crate::app::{Activity, Shared};
use crate::model::{Id, Library, kind};
use crate::util;
use parking_lot::Mutex;
use serde_json::json;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::broadcast::error::RecvError;

/// How long a plan is trusted when nothing has been changed; programmes come into reach with time.
const REPLAN: Duration = Duration::from_secs(30);
/// Missing more than this of a programme, at either end or in the middle, makes a recording partial.
const TOLERATED: i64 = 15;
const GAP: Duration = Duration::from_secs(8);
/// Less than this is not a recording: a few hundred stream packets.
const SMALLEST: u64 = 188 * 500;
const SAVE_EVERY: Duration = Duration::from_secs(5);
const GRAB_FOLDER: &str = ".grab";
const OPEN_AGAIN: Duration = Duration::from_secs(5);
/// A schedule change rarely moves a programme further than this, so within it the showing is still the same one.
const SHIFT: i64 = 3600;

/// One showing a rule will record, or cannot.
#[derive(Debug, Clone)]
pub struct Scheduled {
    pub subscription: u32,
    pub airing: Airing,
    pub begin: i64,
    pub end: i64,
    /// Device and device channel; nothing when every tuner is taken.
    pub tuner: Option<(u32, String)>,
    pub active: bool,
}

#[derive(Default)]
pub struct Control {
    stop: AtomicBool,
    end: AtomicI64,
}

#[derive(Default)]
pub struct Recorder {
    running: Mutex<HashMap<u32, Arc<Control>>>,
    plan: Mutex<Option<(Instant, Arc<Vec<Scheduled>>)>>,
}

/// Forgets the plan after anything it depends on has changed.
pub fn changed(app: &Shared) {
    app.tv.recorder.plan.lock().take();
}

pub fn padding(prefs: &Map, edge: &str) -> i64 {
    let number = |name: String| prefs.get(&name).and_then(|v| v.parse::<i64>().ok());
    let seconds = number(format!("{edge}OffsetMinutes")).map(|m| m.saturating_mul(60)).or_else(|| number(format!("{edge}OffsetSeconds")));
    seconds.unwrap_or(0).clamp(0, 3 * 3600)
}

pub fn switch(prefs: &Map, name: &str, unset: bool) -> bool {
    prefs.get(name).map_or(unset, |v| matches!(v.as_str(), "1" | "true"))
}

/// The tuners that carry the guide channel of a showing and satisfy the rule.
fn options(listed: &[Listed], airing: &Airing, rule: &Map) -> Vec<(u32, String)> {
    let wanted = rule.get("lineupChannel").map(String::as_str).unwrap_or("");
    let hd_only = rule.get("minVideoQuality").and_then(|v| v.parse::<i64>().ok()).is_some_and(|q| q >= 720);
    listed
        .iter()
        .filter(|l| l.lineup == airing.lineup && l.station.as_ref().is_some_and(|s| s.id == airing.channel))
        .filter(|l| wanted.is_empty() || wanted == l.key() || wanted.starts_with(&format!("{}:", l.key())))
        .filter(|l| !hd_only || l.channel.hd)
        .map(|l| (l.device, l.channel.identifier.clone()))
        .collect()
}

fn same_name(a: &str, b: &str) -> bool {
    util::fold(&naming::clean(a)) == util::fold(&naming::clean(b))
}

/// Whether the target library already holds this film or numbered episode.
fn in_library(lib: &Library, section: Id, a: &Airing) -> bool {
    let items = |k: u8| lib.of_kind(section, k).iter().filter_map(|id| lib.items.get(id));
    if a.movie {
        return items(kind::MOVIE).any(|m| same_name(&m.title, &a.title) && a.year.is_none_or(|y| m.year == Some(y)));
    }
    let (Some(season), Some(episode)) = (a.season, a.episode) else { return false };
    items(kind::SHOW).filter(|s| same_name(&s.title, &a.show)).any(|show| {
        let seasons = show.children.iter().filter_map(|c| lib.items.get(c)).filter(|s| s.index == Some(season));
        seasons.flat_map(|s| &s.children).any(|c| lib.items.get(c).is_some_and(|e| e.index == Some(episode)))
    })
}

/// The showings a rule covers, before asking whether they are still wanted.
fn showings(app: &Shared, rule: &Subscription, now: i64) -> Vec<Airing> {
    let Some(guid) = rule.hints.get("guid") else { return Vec::new() };
    let whole_show = matches!(rule.kind, 2 | 3);
    let mut found = app.tv.guide(app).upcoming(guid, whole_show, now);
    if rule.kind == 3 {
        let season = rule.hints.get("parentIndex").or_else(|| rule.hints.get("index")).and_then(|v| v.parse::<i32>().ok());
        found.retain(|a| a.season == season);
    }
    if let Some(slot) = rule.prefs.get("startTimeslot").and_then(|v| v.parse::<i64>().ok()).filter(|s| *s >= 0) {
        found.retain(|a| ((a.start - slot + 900).rem_euclid(86_400)) <= 1800);
    }
    found
}

fn wants(app: &Shared, config: &Config, now: i64) -> (Vec<Want>, Vec<Airing>) {
    let listed = config.listed(app.tv.guide(app), None);
    let (mut wants, mut airings) = (Vec::new(), Vec::new());
    let mut tried = Vec::new();
    let (mut recorded, mut in_part) = (HashSet::new(), HashSet::new());
    for g in &config.grabs {
        if g.status == Status::InProgress {
            wants.push(Want {
                subscription: g.subscription,
                rank: 0,
                guid: g.airing.guid.clone(),
                start: g.begin,
                stop: g.end,
                begin: g.begin,
                end: g.end,
                options: vec![(g.device, g.channel.clone())],
                active: true,
                showing: airings.len(),
            });
            airings.push(g.airing.clone());
            continue;
        }
        tried.push(&g.airing);
        if g.partial || g.status != Status::Complete { in_part.insert(g.airing.guid.as_str()) } else { recorded.insert(g.airing.guid.as_str()) };
    }
    for (rank, rule) in config.ranked().into_iter().enumerate() {
        let (before, after) = (padding(&rule.prefs, "start"), padding(&rule.prefs, "end"));
        for a in showings(app, rule, now) {
            let same = |t: &&Airing| t.guid == a.guid && t.channel == a.channel && (t.start - a.start).abs() <= SHIFT;
            let done = recorded.contains(a.guid.as_str()) || tried.iter().any(same);
            let too_late = !switch(&rule.prefs, "recordPartials", true) && now > a.start + TOLERATED;
            let repeat = switch(&rule.prefs, "onlyNewAirings", false) && a.repeat;
            if done || too_late || repeat || a.stop + after <= now {
                continue;
            }
            let options = options(&listed, &a, &rule.prefs);
            if options.is_empty() || (!in_part.contains(a.guid.as_str()) && in_library(&app.store.lib.read(), rule.section, &a)) {
                continue;
            }
            wants.push(Want {
                subscription: rule.id,
                rank: rank + 1,
                guid: a.guid.clone(),
                start: a.start,
                stop: a.stop,
                begin: a.start - before,
                end: a.stop + after,
                options,
                active: false,
                showing: airings.len(),
            });
            airings.push(a);
        }
    }
    (wants, airings)
}

/// What will be recorded, in order of time.
pub fn scheduled(app: &Shared) -> Arc<Vec<Scheduled>> {
    let mut kept = app.tv.recorder.plan.lock();
    if let Some((at, plan)) = kept.as_ref() {
        if at.elapsed() < REPLAN {
            return plan.clone();
        }
    }
    let config = app.tv.config.read();
    let (wants, airings) = wants(app, &config, util::now());
    let tuners = config.devices.iter().filter(|d| d.enabled).map(|d| (d.id, d.tuner_count())).collect();
    let plan: Vec<Scheduled> = schedule::plan(wants, &tuners)
        .into_iter()
        .map(|p| Scheduled {
            subscription: p.want.subscription,
            airing: airings[p.want.showing].clone(),
            begin: p.want.begin,
            end: p.want.end,
            tuner: p.tuner,
            active: p.want.active,
        })
        .collect();
    let plan = Arc::new(plan);
    *kept = Some((Instant::now(), plan.clone()));
    plan
}

fn create(app: &Shared, s: &Scheduled) -> Option<u32> {
    let (device, channel) = s.tuner.clone()?;
    let mut config = app.tv.config.write();
    if config.grabs.iter().any(|g| g.status == Status::InProgress && g.airing.guid == s.airing.guid) {
        return None;
    }
    let rule = config.subscriptions.iter().find(|r| r.id == s.subscription)?;
    let (section, location) = (rule.section, rule.location);
    let channel_name = config.device(device).and_then(|d| d.channel(&channel)).map(|c| c.name.clone()).unwrap_or_default();
    let grab = config.add_grab(Grab {
        uuid: uuid::Uuid::new_v4().to_string(),
        subscription: s.subscription,
        airing: s.airing.clone(),
        device,
        channel,
        channel_name,
        begin: s.begin,
        end: s.end,
        section,
        location,
        created_at: util::now(),
        ..Default::default()
    });
    config::save_grab(app, &grab);
    Some(grab.id)
}

fn start(app: &Shared, id: u32) {
    let control = Arc::new(Control::default());
    let Some(end) = app.tv.config.read().grabs.iter().find(|g| g.id == id).map(|g| g.end) else { return };
    control.end.store(end, Ordering::Relaxed);
    match app.tv.recorder.running.lock().entry(id) {
        Entry::Occupied(_) => return,
        Entry::Vacant(free) => free.insert(control.clone()),
    };
    let app = app.clone();
    // The entry stays until the file is in the library, so a recording is never handled twice at once.
    tokio::spawn(async move {
        record(&app, id, &control).await;
        let finishing = app.clone();
        let _ = tokio::task::spawn_blocking(move || finish(&finishing, id)).await;
        app.tv.recorder.running.lock().remove(&id);
    });
}

/// Ends a running recording now, keeping what it has.
pub fn cancel(app: &Shared, id: u32) {
    if let Some(control) = app.tv.recorder.running.lock().get(&id) {
        control.stop.store(true, Ordering::Relaxed);
    }
    update(app, id, |g| g.ended = Some(true));
}

/// Moves the end of running recordings when a newer guide says the programme now ends at another time.
pub fn follow(app: &Shared) {
    let running: Vec<Grab> = app.tv.config.read().grabs.iter().filter(|g| g.status == Status::InProgress && g.ended.is_none()).cloned().collect();
    for grab in running {
        let old = &grab.airing;
        let showings = app.tv.guide(app).upcoming(&old.guid, false, util::now());
        let near = showings.into_iter().filter(|a| a.lineup == old.lineup && a.channel == old.channel && (a.start - old.start).abs() <= SHIFT);
        let Some(new) = near.min_by_key(|a| (a.start - old.start).abs()).filter(|a| a.stop != old.stop) else { continue };
        let after = app.tv.config.read().subscriptions.iter().find(|r| r.id == grab.subscription).map_or(0, |r| padding(&r.prefs, "end"));
        let end = new.stop + after;
        if let Some(control) = app.tv.recorder.running.lock().get(&grab.id) {
            control.end.store(end, Ordering::Relaxed);
        }
        update(app, grab.id, |g| (g.airing, g.end) = (new, end));
    }
}

/// A rule's new padding also moves the end of what it is recording.
pub fn repad(app: &Shared, rule: &Subscription) {
    let after = padding(&rule.prefs, "end");
    let running = app.tv.recorder.running.lock();
    let mut config = app.tv.config.write();
    for g in config.grabs.iter_mut().filter(|g| g.subscription == rule.id && g.status == Status::InProgress) {
        g.end = g.airing.stop + after;
        if let Some(control) = running.get(&g.id) {
            control.end.store(g.end, Ordering::Relaxed);
        }
        config::save_grab(app, g);
    }
}

/// Starts what is due and picks up what a stopped server or an unreachable library left unfinished.
pub fn tick(app: &Shared) {
    let now = util::now();
    let waiting: Vec<u32> = {
        let running = app.tv.recorder.running.lock();
        app.tv.config.read().grabs.iter().filter(|g| g.status == Status::InProgress && !running.contains_key(&g.id)).map(|g| g.id).collect()
    };
    for id in waiting {
        start(app, id);
    }
    for s in scheduled(app).iter().filter(|s| !s.active && s.begin <= now && now < s.end) {
        if let Some(id) = create(app, s) {
            start(app, id);
            changed(app);
        }
    }
}

fn library_root(app: &Shared, grab: &Grab) -> Option<String> {
    let lib = app.store.lib.read();
    let section = lib.section(grab.section)?;
    let location = section.locations.iter().find(|l| l.id == grab.location).or_else(|| section.locations.first())?;
    Some(location.path.trim_end_matches('/').to_owned())
}

/// The file a recording grows in, inside a folder the scanner does not look into.
fn working_file(app: &Shared, grab: &Grab) -> Result<PathBuf, String> {
    let root = library_root(app, grab).ok_or("the library it records into is gone")?;
    // Creating folders under a missing mount would fill the disk that holds the mount point.
    if !app.real_path(&root).is_dir() {
        return Err("the library folder cannot be reached".into());
    }
    let stored = if grab.file.is_empty() { format!("{root}/{GRAB_FOLDER}/{}/{}.ts", grab.uuid, naming::place(&grab.airing).1) } else { grab.file.clone() };
    let real = app.real_path(&stored);
    std::fs::create_dir_all(real.parent().ok_or("the recording has no folder")?).map_err(|e| e.to_string())?;
    update(app, grab.id, |g| g.file = stored);
    Ok(real)
}

async fn open(app: &Shared, id: u32) -> Result<(tokio::fs::File, u64), String> {
    let grab = app.tv.config.read().grabs.iter().find(|g| g.id == id).cloned().ok_or("the recording is gone")?;
    let path = working_file(app, &grab)?;
    let file = tokio::fs::OpenOptions::new().create(true).append(true).open(&path).await.map_err(|e| e.to_string())?;
    // A crash can leave half a packet at the end.
    let size = file.metadata().await.map_err(|e| e.to_string())?.len() / 188 * 188;
    file.set_len(size).await.map_err(|e| e.to_string())?;
    Ok((file, size))
}

fn update(app: &Shared, id: u32, change: impl FnOnce(&mut Grab)) {
    let mut config = app.tv.config.write();
    if let Some(g) = config.grabs.iter_mut().find(|g| g.id == id) {
        change(g);
        config::save_grab(app, g);
    }
}

fn sources(app: &Shared, grab: &Grab) -> Vec<Source> {
    let config = app.tv.config.read();
    let listed = config.listed(app.tv.guide(app), None);
    let others = options(&listed, &grab.airing, &Map::new());
    std::iter::once((grab.device, grab.channel.clone()))
        .chain(others)
        .filter_map(|(device, channel)| Source::of(config.device(device)?, &channel))
        .collect()
}

/// The entry under `/activities` for one recording.
struct Shown {
    app: Shared,
    uuid: String,
    cancelled: Arc<AtomicBool>,
}

impl Shown {
    fn new(app: &Shared, grab: &Grab) -> Shown {
        let cancelled = Arc::new(AtomicBool::new(false));
        let title = if grab.airing.movie { grab.airing.title.clone() } else { format!("{} - {}", grab.airing.show, grab.airing.title) };
        let activity = Activity {
            uuid: grab.uuid.clone(),
            kind: "grabber.grab",
            title: format!("Recording {title}"),
            subtitle: grab.channel_name.clone(),
            progress: 0,
            cancellable: true,
            section: Some(grab.section),
            cancelled: cancelled.clone(),
        };
        app.activities.lock().push(activity);
        notify(app, grab, "started");
        Shown { app: app.clone(), uuid: grab.uuid.clone(), cancelled }
    }

    fn progress(&self, percent: i32) {
        if let Some(a) = self.app.activities.lock().iter_mut().find(|a| a.uuid == self.uuid) {
            a.progress = percent;
        }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.app.activities.lock().retain(|a| a.uuid != self.uuid);
    }
}

fn notify(app: &Shared, grab: &Grab, state: &str) {
    let entry = json!({ "key": format!("/media/grabbers/operations/{}", grab.uuid), "mediaSubscriptionID": grab.subscription, "status": state });
    app.emit("media.grab", json!({ "NotificationContainer": { "type": "media.grab", "size": 1, "MediaGrabOperation": [entry] } }));
}

/// Writes the broadcast to disk until the recording's end, then notes how it went.
async fn record(app: &Shared, id: u32, control: &Control) {
    let Some(grab) = app.tv.config.read().grabs.iter().find(|g| g.id == id).cloned() else { return };
    if grab.ended.is_some() {
        return;
    }
    if util::now() >= grab.end {
        update(app, id, |g| (g.partial, g.ended) = (true, Some(false)));
        return;
    }
    let shown = Shown::new(app, &grab);
    let stopped = || control.stop.load(Ordering::Relaxed) || shown.cancelled.load(Ordering::Relaxed);
    let mut failed = false;
    let (mut file, mut size) = loop {
        match open(app, id).await {
            Ok(opened) => break opened,
            Err(why) => {
                if !std::mem::replace(&mut failed, true) {
                    tracing::error!("cannot record {}: {why}", grab.airing.title);
                    update(app, id, |g| g.error = why);
                }
                if stopped() || util::now() >= control.end.load(Ordering::Relaxed) {
                    update(app, id, |g| (g.partial, g.ended) = (true, Some(stopped())));
                    return;
                }
                tokio::time::sleep(OPEN_AGAIN).await;
            }
        }
    };
    update(app, id, |g| g.error.clear());
    let airing = grab.airing.clone();
    // Taking up a file again means something is missing from the middle.
    let mut partial = grab.partial || size > 0;
    let mut heard_at = 0;
    let mut heard = Instant::now();
    let mut saved = Instant::now();
    let mut lease: Option<(Lease, tokio::sync::broadcast::Receiver<bytes::Bytes>)> = None;
    loop {
        let now = util::now();
        let end = control.end.load(Ordering::Relaxed);
        if now >= end || stopped() {
            break;
        }
        if lease.as_ref().is_none_or(|l| l.0.lost()) {
            lease = stream::acquire(app, &sources(app, &grab), Purpose::Recording).map(|l| {
                let listen = l.listen();
                (l, listen)
            });
        }
        let Some((_, feed)) = lease.as_mut() else {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        };
        match tokio::time::timeout(Duration::from_millis(500), feed.recv()).await {
            Ok(Ok(chunk)) => {
                let first = heard_at == 0;
                let stop = control.end.load(Ordering::Relaxed).min(airing.stop);
                partial |= if first { now > airing.start + TOLERATED } else { heard.elapsed() > GAP && now < stop };
                if let Err(e) = file.write_all(&chunk).await {
                    tracing::error!("cannot write the recording of {}: {e}", airing.title);
                    update(app, id, |g| g.error = e.to_string());
                    break;
                }
                size += chunk.len() as u64;
                (heard_at, heard) = (now, Instant::now());
            }
            Ok(Err(RecvError::Lagged(_))) => partial |= now > airing.start && now < airing.stop,
            Ok(Err(RecvError::Closed)) => lease = None,
            Err(_) => {}
        }
        if saved.elapsed() > SAVE_EVERY {
            saved = Instant::now();
            let _ = file.flush().await;
            shown.progress(((now - grab.begin) * 100 / (end - grab.begin).max(1)).clamp(0, 100) as i32);
            update(app, id, |g| (g.size, g.partial) = (size, partial));
        }
    }
    drop(lease);
    let _ = file.flush().await;
    drop(file);
    // A newer guide may have moved the programme's end while it was being recorded.
    let stop = app.tv.config.read().grabs.iter().find(|g| g.id == id).map_or(airing.stop, |g| g.airing.stop);
    partial |= heard_at < stop - TOLERATED;
    let cancelled = stopped();
    update(app, id, |g| (g.partial, g.size, g.ended) = (partial, size, Some(cancelled)));
}

/// Claims a name no other file has, by creating it.
fn free_name(folder: &Path, stem: &str, partial: bool) -> std::io::Result<String> {
    let mark = if partial { " [partial]" } else { "" };
    let mut name = format!("{stem}{mark}.ts");
    let mut n = 2;
    loop {
        match std::fs::OpenOptions::new().write(true).create_new(true).open(folder.join(&name)) {
            Ok(_) => return Ok(name),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => name = format!("{stem}{mark} [{n}].ts"),
            Err(e) => return Err(e),
        }
        n += 1;
    }
}

/// Moves the finished file into the library and records the outcome.
fn finish(app: &Shared, id: u32) {
    let found = {
        let config = app.tv.config.read();
        config.grabs.iter().find(|g| g.id == id).map(|g| {
            let rule = config.subscriptions.iter().find(|r| r.id == g.subscription);
            (g.clone(), rule.map(|r| (r.kind, switch(&r.prefs, "recordPartials", true))))
        })
    };
    let Some((grab, rule)) = found else { return };
    let (partial, cancelled) = (grab.partial, grab.ended == Some(true));
    if grab.status != Status::InProgress {
        return;
    }
    // With the library out of reach the file cannot be judged or moved, so this is tried again.
    if !grab.file.is_empty() && library_root(app, &grab).is_some_and(|root| !app.real_path(&root).is_dir()) {
        return;
    }
    let working = (!grab.file.is_empty()).then(|| app.real_path(&grab.file));
    let size = working.as_ref().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
    let kept = size >= SMALLEST && (!partial || rule.is_none_or(|r| r.1));
    let moved = match (&working, kept) {
        (Some(from), true) => publish(app, &grab, from, partial),
        _ => Err(if size < SMALLEST { "nothing was received from the tuner" } else { "only part of it was received" }.to_owned()),
    };
    if let Some(folder) = working.as_ref().and_then(|p| p.parent()) {
        if moved.is_ok() || !kept {
            let _ = working.as_ref().map(std::fs::remove_file);
            let _ = std::fs::remove_dir(folder);
            let _ = folder.parent().map(std::fs::remove_dir);
        }
    }
    let status = match (&moved, cancelled) {
        (_, true) => Status::Cancelled,
        (Ok(_), false) => Status::Complete,
        (Err(_), false) => Status::Error,
    };
    update(app, id, |g| {
        (g.status, g.partial, g.size) = (status, partial, size);
        match &moved {
            Ok(stored) => g.file = stored.clone(),
            Err(why) => {
                if g.error.is_empty() {
                    g.error = why.clone();
                }
                if !kept {
                    g.file.clear();
                }
            }
        }
    });
    if let Ok(stored) = &moved {
        let folder = stored.rsplit_once('/').map(|p| p.0.to_owned());
        crate::scan::request(app, grab.section, crate::scan::Request { scope: folder, force: false });
    }
    {
        let mut config = app.tv.config.write();
        // A rule for one programme has done its work once that is safely in the library.
        if status == Status::Complete && !partial && rule.is_some_and(|r| matches!(r.0, 1 | 4)) {
            config.subscriptions.retain(|r| r.id != grab.subscription);
            config::delete_subscription(app, grab.subscription);
        }
        config::trim_history(app, &mut config);
    }
    notify(app, &grab, "ended");
    changed(app);
}

fn publish(app: &Shared, grab: &Grab, from: &Path, partial: bool) -> Result<String, String> {
    let root = library_root(app, grab).ok_or("the library it records into is gone")?;
    let (folder, stem) = naming::place(&grab.airing);
    let real_folder = app.real_path(&format!("{root}/{folder}"));
    std::fs::create_dir_all(&real_folder).map_err(|e| e.to_string())?;
    let name = free_name(&real_folder, &stem, partial).map_err(|e| e.to_string())?;
    let to = real_folder.join(&name);
    if std::fs::rename(from, &to).is_err() {
        std::fs::copy(from, &to).map_err(|e| {
            let _ = std::fs::remove_file(&to);
            format!("the recording could not be moved into the library: {e}")
        })?;
    }
    Ok(format!("{root}/{folder}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_accepts_minutes_or_seconds() {
        let prefs = |k: &str, v: &str| Map::from([(k.to_owned(), v.to_owned())]);
        assert_eq!(padding(&prefs("startOffsetMinutes", "2"), "start"), 120);
        assert_eq!(padding(&prefs("endOffsetSeconds", "90"), "end"), 90);
        assert_eq!(padding(&prefs("endOffsetMinutes", "-5"), "end"), 0);
        assert_eq!(padding(&Map::new(), "start"), 0);
    }
}
