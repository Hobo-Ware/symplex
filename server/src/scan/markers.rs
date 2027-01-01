//! Finds intros and end credits and keeps them the way Plex does: taggings of the marker tag.

mod audio;
mod credits;

use super::events::{self, Change, Task};
use super::{manage, runner, tools};
use crate::app::Shared;
use crate::http::{R, Req, empty};
use crate::model::*;
use crate::store::NewTag;
use crate::util;
use futures_util::StreamExt;
use http::Method;
use rustc_hash::{FxHashMap, FxHashSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(1800);
/// Titles are looked for in the first half of an episode, and never further in than this.
const INTRO_WINDOW: f64 = 600.0;
const LONGEST_INTRO: f64 = 125.0;
const LONGEST_END_MUSIC: f64 = 300.0;
/// Shared end music counts only when it plays until this close to the end of the file.
const MUSIC_TAIL: f64 = 10.0;
/// How many neighbouring episodes each one is compared with, which keeps very long seasons affordable.
const PARTNERS: usize = 8;
/// With this many to compare with, a title theme turns up in at least two of them; a replayed scene does not.
const ENOUGH_TO_ASK_FOR_TWO: usize = 4;
/// Seconds of pictures that may be missing before the end of a file counts as cut off.
const CUT_OFF: usize = 10;
/// Decoding starts this much early, because some files only give clean pictures a while after a seek.
const RUN_UP: usize = 15;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Marker {
    Intro,
    Credits,
}

const BOTH: [Marker; 2] = [Marker::Intro, Marker::Credits];

impl Marker {
    fn text(self) -> &'static str {
        match self {
            Marker::Intro => "intro",
            Marker::Credits => "credits",
        }
    }

    fn behavior(self) -> &'static str {
        match self {
            Marker::Intro => "GenerateIntroMarkerBehavior",
            Marker::Credits => "GenerateCreditsMarkerBehavior",
        }
    }

    fn library_switch(self) -> &'static str {
        match self {
            Marker::Intro => "pr:enableIntroMarkerGeneration",
            Marker::Credits => "pr:enableCreditsMarkerGeneration",
        }
    }

    fn extra(self, to_the_end: bool) -> Extra {
        let version = match self {
            Marker::Intro => "5",
            Marker::Credits => "4",
        };
        to_the_end.then_some(("pv:final", "1")).into_iter().chain([("pv:version", version)]).collect()
    }
}

/// Why the work was started, which decides the settings it has to obey.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Cause {
    Asked { force: bool },
    Analyze,
    Scheduled,
    Added,
}

impl Cause {
    /// An unset preference reads as "" here and stands for Plex's default, "asap".
    fn allowed(self, behavior: &str) -> bool {
        match self {
            Cause::Asked { .. } => true,
            Cause::Added => matches!(behavior, "asap" | ""),
            Cause::Analyze | Cause::Scheduled => behavior != "never",
        }
    }

    fn force(self) -> bool {
        self == Cause::Asked { force: true }
    }
}

/// One detection runs at a time, so together they never take more than their share of the machine.
#[derive(Default)]
pub struct State {
    busy: tokio::sync::Mutex<()>,
}

/// Milliseconds in the item's own time.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    start: i64,
    end: i64,
    to_the_end: bool,
}

struct Video {
    id: Id,
    title: String,
    path: PathBuf,
    signature: String,
    seconds: f64,
    /// Milliseconds of the item that come before this file.
    before: i64,
    height: usize,
    sound: bool,
    markers: Vec<(i64, i64)>,
    made: Option<Made>,
}

/// What an earlier run found in one file; an empty list is remembered too.
#[derive(Clone, Debug, PartialEq)]
struct Made {
    signature: String,
    spans: Vec<(i64, i64)>,
}

impl Made {
    fn parse(value: &str) -> Option<Made> {
        let (signature, list) = value.split_once('\t')?;
        let span = |s: &str| s.split_once('-').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
        Some(Made { signature: signature.to_owned(), spans: list.split(',').filter_map(span).collect() })
    }

    fn write(&self) -> String {
        let spans: Vec<String> = self.spans.iter().map(|(a, b)| format!("{a}-{b}")).collect();
        format!("{}\t{}", self.signature, spans.join(","))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Status {
    Done,
    /// Looked at before with nothing found; a new neighbour may change that.
    Nothing,
    Todo,
}

impl Video {
    fn made_spans(&self) -> &[(i64, i64)] {
        self.made.as_ref().map_or(&[], |m| &m.spans)
    }

    fn status(&self) -> Status {
        if self.markers.iter().any(|m| !self.made_spans().contains(m)) {
            return Status::Done;
        }
        match &self.made {
            Some(made) if made.signature == self.signature && made.spans.is_empty() => Status::Nothing,
            Some(made) if made.signature == self.signature && !self.markers.is_empty() => Status::Done,
            _ => Status::Todo,
        }
    }
}

/// A season, or a single film.
struct Group {
    videos: Vec<Video>,
    targets: Vec<usize>,
}

/// Which of a season need looking at: the new ones asked for, and with them those that had nothing to show so far.
fn targets(states: &[(bool, Status)], force: bool) -> Vec<usize> {
    let picked = |want: fn(bool, Status, bool) -> bool| {
        let states = states.iter().enumerate();
        states.filter(move |(_, (asked, status))| want(*asked, *status, force)).map(|(i, _)| i)
    };
    let mut out: Vec<usize> = picked(|asked, status, force| asked && (force || status == Status::Todo)).collect();
    if !out.is_empty() {
        out.extend(picked(|asked, status, force| status == Status::Nothing && !(asked && force)));
        out.sort_unstable();
    }
    out
}

fn marker_taggings<'a>(lib: &'a Library, item: &'a Item, marker: Marker) -> impl Iterator<Item = &'a Tagging> {
    lib.tags_of(item, tag::MARKER).map(|(t, _)| t).filter(move |t| *t.text == *marker.text())
}

fn times(t: &Tagging) -> (i64, i64) {
    (t.more().start.unwrap_or(0), t.more().end.unwrap_or(0))
}

/// The height of a frame `credits::WIDTH` wide with the shape of the film.
fn frame_height(width: Option<i32>, height: Option<i32>) -> usize {
    match (width, height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => (credits::WIDTH * h as usize / w as usize / 2 * 2).clamp(90, 480),
        _ => 180,
    }
}

fn video(app: &Shared, lib: &Library, item: &Item, marker: Marker) -> Option<Video> {
    let media = item.media.iter().find(|m| m.deleted_at.is_none() && !m.video_codec.is_empty())?;
    let parts: Vec<&Part> = media.parts.iter().filter(|p| p.deleted_at.is_none() && !p.file.is_empty()).collect();
    let at = if marker == Marker::Intro { 0 } else { parts.len().checked_sub(1)? };
    let part = parts.get(at)?;
    let length = part.duration.or(media.duration.filter(|_| parts.len() == 1)).filter(|d| *d > 0)?;
    Some(Video {
        id: item.id,
        title: item.title.to_string(),
        path: app.real_path(&part.file),
        signature: format!("{}:{}", part.size, part.hash),
        seconds: length as f64 / 1000.0,
        before: parts[..at].iter().map(|p| p.duration).sum::<Option<i64>>()?,
        height: frame_height(media.width, media.height),
        sound: !media.audio_codec.is_empty(),
        markers: marker_taggings(lib, item, marker).map(times).collect(),
        made: None,
    })
}

fn record_key(marker: Marker, id: Id) -> String {
    format!("{}:{id}", marker.text())
}

async fn records(app: &Shared) -> FxHashMap<String, Made> {
    let rows = runner::read_db(app, |t| {
        let mut statement = t.prepare("SELECT key, value FROM kv WHERE scope = 'markers'")?;
        statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()
    });
    rows.await.unwrap_or_default().into_iter().filter_map(|(key, value)| Some((key, Made::parse(&value)?))).collect()
}

/// The episodes and films under the ids, gathered into the seasons they are compared within; true marks those asked for.
fn seasons(app: &Shared, marker: Marker, ids: &[Id], cause: Cause, made: &FxHashMap<String, Made>) -> Vec<Vec<(bool, Video)>> {
    let lib = app.store.lib.read();
    let wanted: FxHashSet<Id> = ids.iter().flat_map(|id| lib.leaves(*id)).collect();
    let switched_on = |i: &Item| cause.force() || lib.section(i.section).is_some_and(|s| s.user_fields.get(marker.library_switch()) != Some("0"));
    let fits = |i: &Item| i.deleted_at.is_none() && (i.kind == kind::EPISODE || i.kind == kind::MOVIE && marker == Marker::Credits);
    let season = |i: &Item| lib.parent(i).filter(|p| i.kind == kind::EPISODE && p.kind == kind::SEASON).map_or(i.id, |p| p.id);
    let mut wanted: Vec<&Item> = wanted.iter().filter_map(|id| lib.items.get(id)).filter(|i| fits(i) && switched_on(i)).collect();
    wanted.sort_by_key(|i| (i.section, season(i), i.index, i.id));
    let asked: FxHashSet<Id> = wanted.iter().map(|i| i.id).collect();
    let mut seen: FxHashSet<Id> = FxHashSet::default();
    wanted
        .iter()
        .filter(|i| seen.insert(season(i)))
        .filter_map(|i| {
            let key = season(i);
            let members = if key == i.id { vec![i.id] } else { lib.items.get(&key)?.children.clone() };
            let of = |id: &Id| {
                let found = video(app, &lib, lib.items.get(id).filter(|m| fits(m))?, marker)?;
                Some((asked.contains(id), Video { made: made.get(&record_key(marker, *id)).cloned(), ..found }))
            };
            Some(members.iter().filter_map(of).collect())
        })
        .collect()
}

/// What there is to do. The library is unlocked again before any file is looked at.
fn plan(app: &Shared, marker: Marker, ids: &[Id], cause: Cause, made: &FxHashMap<String, Made>) -> Vec<Group> {
    let group = |season: Vec<(bool, Video)>| {
        let states: Vec<(bool, Status)> = season.iter().map(|(asked, v)| (*asked && v.path.is_file(), v.status())).collect();
        let targets = targets(&states, cause.force());
        (!targets.is_empty()).then(|| Group { videos: season.into_iter().map(|(_, v)| v).collect(), targets })
    };
    seasons(app, marker, ids, cause, made).into_iter().filter_map(group).collect()
}

fn half_the_cores() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get() / 2).max(1)
}

fn intro_window(seconds: f64) -> (f64, f64) {
    (0.0, (seconds / 2.0).min(INTRO_WINDOW))
}

/// The end of a file worth looking at: the last 15 percent, more for short ones, never over 15 minutes.
fn credits_window(seconds: f64) -> (f64, f64) {
    let length = (seconds * 0.15).max((seconds * 0.4).min(180.0)).min(900.0).floor();
    ((seconds - length).floor().max(0.0), length)
}

async fn sound(path: PathBuf, (from, length): (f64, f64)) -> Option<audio::Print> {
    let mut args: Vec<OsString> = ["-threads", "1", "-ss"].map(Into::into).into();
    args.extend([format!("{from:.3}").into(), "-t".into(), format!("{length:.3}").into(), "-i".into(), tools::input(&path)]);
    // Raw samples carry no times, so a late start or a gap is filled with silence to keep them.
    args.extend(["-vn", "-sn", "-dn", "-map", "0:a:0", "-af", "aresample=async=1:first_pts=0", "-ac", "1", "-ar"].map(Into::into));
    args.extend([audio::RATE.to_string().into(), "-f".into(), "f32le".into(), "pipe:1".into()]);
    let raw = tools::ffmpeg_in_background(&args, LIMIT).await?;
    tokio::task::spawn_blocking(move || {
        let samples: Vec<f32> = raw.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        audio::print(&samples)
    })
    .await
    .ok()
}

async fn rolls(video: &Video, threads: usize) -> Option<Vec<Span>> {
    let (from, length) = credits_window(video.seconds);
    let early = (from as usize).min(RUN_UP);
    let mut args: Vec<OsString> = ["-filter_threads", "1", "-skip_loop_filter", "all", "-threads"].map(Into::into).into();
    args.push(threads.to_string().into());
    args.extend(["-ss".into(), format!("{}", from as usize - early).into(), "-t".into(), format!("{}", length as usize + early + 2).into()]);
    args.extend(["-i".into(), tools::input(&video.path)]);
    args.extend(["-an", "-sn", "-dn", "-map", "0:V:0", "-vf"].map(Into::into));
    args.push(format!("fps=1:start_time=0,scale={}:{},format=gray", credits::WIDTH, video.height).into());
    args.extend(["-f", "rawvideo", "pipe:1"].map(Into::into));
    let raw = tools::ffmpeg_in_background(&args, LIMIT).await?;
    let (height, before, total) = (video.height, video.before, (video.seconds * 1000.0) as i64);
    tokio::task::spawn_blocking(move || {
        let frames = credits::read(raw.get(early * credits::WIDTH * height..).unwrap_or_default(), height);
        if frames.len() + CUT_OFF < length as usize {
            return Vec::new();
        }
        let at = |frame: usize| before + ((from as usize + frame) as i64 * 1000).min(total);
        let span = |r: credits::Roll| Span { start: at(r.start), end: if r.to_the_end { before + total } else { at(r.end) }, to_the_end: r.to_the_end };
        credits::find(&frames).into_iter().map(span).collect()
    })
    .await
    .ok()
}

/// The nearest other episodes with their own file.
fn partners(videos: &[Video], of: usize) -> Vec<usize> {
    let mut others: Vec<usize> = (0..videos.len()).filter(|i| videos[*i].sound && videos[*i].path != videos[of].path).collect();
    others.sort_by_key(|i| (i.abs_diff(of), *i));
    others.truncate(PARTNERS);
    others
}

fn agreement_needed(videos: &[Video], of: usize) -> usize {
    if partners(videos, of).len() >= ENOUGH_TO_ASK_FOR_TWO { 2 } else { 1 }
}

/// What each target shares with its neighbours in the given window of each file. None when it, or every neighbour it
/// has, could not be read: that is not the same as sharing nothing.
async fn compared(videos: &[Video], targets: &[usize], window: fn(f64) -> (f64, f64), longest: f64, step: impl Fn(&str)) -> Vec<(usize, Option<Vec<(usize, (f64, f64))>>)> {
    let usable: Vec<usize> = targets.iter().copied().filter(|t| videos[*t].sound).collect();
    let mut needed: Vec<usize> = usable.iter().flat_map(|t| partners(videos, *t).into_iter().chain([*t])).collect();
    needed.sort_unstable();
    needed.dedup();
    let step = &step;
    let prints: FxHashMap<usize, Arc<audio::Print>> = futures_util::stream::iter(needed)
        .map(|i| async move {
            step(&videos[i].title);
            sound(videos[i].path.clone(), window(videos[i].seconds)).await.map(|p| (i, Arc::new(p)))
        })
        .buffer_unordered(half_the_cores())
        .filter_map(|x| async { x })
        .collect()
        .await;
    let jobs: Vec<(usize, Option<Arc<audio::Print>>, usize, Vec<(usize, Arc<audio::Print>)>)> = targets
        .iter()
        .map(|t| {
            let near = partners(videos, *t);
            let others = near.iter().filter_map(|p| Some((*p, prints.get(p)?.clone()))).collect();
            (*t, prints.get(t).cloned(), near.len(), others)
        })
        .collect();
    futures_util::stream::iter(jobs)
        .map(|(t, own, near, others)| async move {
            let Some(own) = own else { return (t, (!videos[t].sound).then(Vec::new)) };
            if near > 0 && others.is_empty() {
                return (t, None);
            }
            let found = tokio::task::spawn_blocking(move || {
                let heard = others.iter().filter_map(|(p, other)| Some((*p, audio::shared(&own, other, longest)?)));
                heard.flat_map(|(p, list)| list.into_iter().map(move |s| (p, s.a))).collect()
            });
            (t, found.await.ok())
        })
        .buffer_unordered(half_the_cores())
        .collect()
        .await
}

async fn intros(group: &Group, step: impl Fn(&str)) -> Vec<(usize, Vec<Span>)> {
    let found = compared(&group.videos, &group.targets, intro_window, LONGEST_INTRO, step).await;
    found
        .into_iter()
        .filter_map(|(t, heard)| {
            let v = &group.videos[t];
            let span = audio::agreed(&heard?, agreement_needed(&group.videos, t)).map(|(start, end)| {
                let start = if start < 3.0 { 0.0 } else { start };
                Span { start: v.before + (start * 1000.0) as i64, end: v.before + (end * 1000.0) as i64, to_the_end: false }
            });
            Some((t, span.into_iter().collect()))
        })
        .collect()
}

async fn endings(group: &Group, step: impl Fn(&str)) -> Vec<(usize, Vec<Span>)> {
    let step = &step;
    let videos = &group.videos;
    let jobs = half_the_cores().min(group.targets.len()).max(1);
    let threads = (half_the_cores() / jobs).max(1);
    let mut out: Vec<(usize, Vec<Span>)> = futures_util::stream::iter(group.targets.iter().copied())
        .map(|t| async move {
            step(&videos[t].title);
            rolls(&videos[t], threads).await.map(|found| (t, found))
        })
        .buffer_unordered(jobs)
        .filter_map(|x| async { x })
        .collect()
        .await;
    let unseen: Vec<usize> = out.iter().filter(|(t, found)| found.is_empty() && !partners(videos, *t).is_empty()).map(|(t, _)| *t).collect();
    if videos.len() < 2 || unseen.is_empty() {
        return out;
    }
    for (t, heard) in compared(videos, &unseen, credits_window, LONGEST_END_MUSIC, step).await {
        let Some(heard) = heard else {
            out.retain(|(i, _)| *i != t);
            continue;
        };
        let v = &videos[t];
        let (from, length) = credits_window(v.seconds);
        let to_the_end: Vec<(usize, (f64, f64))> = heard.into_iter().filter(|(_, s)| s.1 >= length - MUSIC_TAIL).collect();
        let span = audio::agreed(&to_the_end, agreement_needed(videos, t)).map(|(start, _)| {
            let total = (v.seconds * 1000.0) as i64;
            Span { start: v.before + ((from + start) * 1000.0) as i64, end: v.before + total, to_the_end: true }
        });
        if let Some(slot) = out.iter_mut().find(|(i, _)| *i == t) {
            slot.1.extend(span);
        }
    }
    out
}

/// Puts what was found on the item and remembers it. Markers that came from elsewhere stay unless forced.
fn keep(app: &Shared, marker: Marker, video: &Video, found: &[Span], force: bool) -> bool {
    let changed = {
        let mut lib = app.store.lib.write();
        let Some(mut item) = lib.items.get(&video.id).cloned() else { return false };
        let present: Vec<(Id, (i64, i64))> = marker_taggings(&lib, &item, marker).map(|t| (t.id, times(t))).collect();
        let ours = video.made_spans();
        if !force && present.iter().any(|(_, t)| !ours.contains(t)) {
            return false;
        }
        let replace_all = force && !found.is_empty();
        let gone: Vec<Id> = present.iter().filter(|(_, t)| replace_all || ours.contains(t)).map(|(id, _)| *id).collect();
        let changed = !gone.is_empty() || !found.is_empty();
        if changed {
            item.tags.retain(|t| !gone.contains(&t.id));
            let tag = app.store.tag_id(&mut lib, &NewTag::named(tag::MARKER, ""));
            for span in found {
                let tagging = Tagging { id: crate::store::next(&app.store.ids.tagging), tag, text: marker.text().into(), created_at: util::now(), ..Default::default() };
                let more = TaggingMore { start: Some(span.start), end: Some(span.end), extra: marker.extra(span.to_the_end), ..Default::default() };
                item.tags.push(tagging.with_more(more));
            }
            let is_marker = |t: &Tagging| lib.tags.get(&t.tag).is_some_and(|g| g.kind == tag::MARKER);
            let (mut marks, mut rest): (Vec<Tagging>, Vec<Tagging>) = std::mem::take(&mut item.tags).into_iter().partition(is_marker);
            marks.sort_by_key(times);
            marks.iter_mut().zip(0..).for_each(|(t, at)| t.index = at);
            rest.append(&mut marks);
            item.tags = rest;
            app.store.save(&mut lib, item);
        }
        changed
    };
    let spans = found.iter().map(|s| (s.start, s.end)).collect();
    let (key, value) = (record_key(marker, video.id), Made { signature: video.signature.clone(), spans }.write());
    app.store.db.run(move |t| {
        t.execute("INSERT OR REPLACE INTO kv (scope, key, value) VALUES ('markers', ?1, ?2)", (key, value))?;
        Ok(())
    });
    changed
}

async fn work(app: &Shared, marker: Marker, groups: Vec<Group>, force: bool, task: &Task) {
    let total: usize = groups.iter().map(|g| g.videos.len()).sum();
    let done = AtomicUsize::new(0);
    let step = |title: &str| task.progress(done.fetch_add(1, Ordering::Relaxed).min(total.saturating_sub(1)), total, title);
    for group in &groups {
        let found = match marker {
            Marker::Intro => intros(group, step).await,
            Marker::Credits => endings(group, step).await,
        };
        let changed: Vec<Id> = found.iter().filter(|(t, spans)| keep(app, marker, &group.videos[*t], spans, force)).map(|(t, _)| group.videos[*t].id).collect();
        events::timeline(app, Change::Updated, changed);
    }
}

async fn cancelled(task: &Task) {
    while !task.cancelled() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Plans once it is this run's turn, so nothing another run just did is done again. False when it was stopped.
async fn run(app: &Shared, marker: Marker, ids: &[Id], cause: Cause, task: Option<&Task>) -> bool {
    if !cause.allowed(&app.prefs.get(marker.behavior())) {
        return true;
    }
    let turn = app.scan.markers.busy.lock();
    let _turn = match task {
        // A maintenance task that is stopped while another run holds the turn must not wait for it.
        Some(task) => tokio::select! {
            turn = turn => turn,
            () = cancelled(task) => return false,
        },
        None => turn.await,
    };
    let groups = plan(app, marker, ids, cause, &records(app).await);
    if groups.is_empty() {
        return true;
    }
    let started = std::time::Instant::now();
    let count: usize = groups.iter().map(|g| g.targets.len()).sum();
    let own = task.is_none().then(|| {
        let (kind, title) = match marker {
            Marker::Intro => ("media.generate.intros", "Detecting intros"),
            Marker::Credits => ("media.generate.credits", "Detecting credits"),
        };
        Task::start(app, kind, title.to_owned(), None, Arc::new(AtomicBool::new(false)))
    });
    let Some(task) = task.or(own.as_ref()) else { return true };
    let finished = tokio::select! {
        () = work(app, marker, groups, cause.force(), task) => true,
        () = cancelled(task) => false,
    };
    let what = if finished { "looked for" } else { "stopped looking for" };
    tracing::info!("{what} {} in {count} videos after {:?}", marker.text(), started.elapsed());
    finished
}

fn request(app: &Shared, ids: Vec<Id>, markers: &'static [Marker], cause: Cause) {
    let app = app.clone();
    tokio::spawn(async move {
        for marker in markers {
            if !run(&app, *marker, &ids, cause, None).await {
                break;
            }
        }
    });
}

/// The per-library settings a library of this kind has for markers.
pub fn is_library_switch(section: u8, name: &str) -> bool {
    let of = |m: Marker| m.library_switch().strip_prefix("pr:") == Some(name);
    section == kind::SHOW && BOTH.into_iter().any(of) || section == kind::MOVIE && of(Marker::Credits)
}

/// For what a scan has just added.
pub fn added(app: &Shared, ids: Vec<Id>) {
    request(app, ids, &BOTH, Cause::Added);
}

/// For what the owner asked to have analyzed.
pub fn analyzed(app: &Shared, ids: Vec<Id>) {
    request(app, ids, &BOTH, Cause::Analyze);
}

/// The maintenance task, over every library.
pub async fn scheduled(app: &Shared, marker: Marker, task: &Task) {
    let ids: Vec<Id> = {
        let lib = app.store.lib.read();
        lib.sections.iter().flat_map(|s| [kind::MOVIE, kind::SHOW].into_iter().flat_map(|k| lib.of_kind(s.id, k).to_vec())).collect()
    };
    run(app, marker, &ids, Cause::Scheduled, Some(task)).await;
}

pub fn route(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    let ["library", "metadata", ids, what] = path else { return None };
    let markers: &'static [Marker] = match *what {
        "intro" => &[Marker::Intro],
        "credits" => &[Marker::Credits],
        _ => return None,
    };
    (req.method == Method::PUT).then(|| {
        req.admin()?;
        request(app, manage::items(app, req, ids)?, markers, Cause::Asked { force: req.flag("force") });
        empty()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(signature: &str, markers: &[(i64, i64)], made: Option<&str>) -> Status {
        let made = made.and_then(Made::parse);
        let video = Video {
            id: 1,
            title: String::new(),
            path: PathBuf::new(),
            signature: signature.into(),
            seconds: 60.0,
            before: 0,
            height: 180,
            sound: true,
            markers: markers.to_vec(),
            made,
        };
        video.status()
    }

    #[test]
    fn remembers_what_was_done_until_the_file_or_the_marker_changes() {
        assert_eq!(at("a", &[], None), Status::Todo);
        assert_eq!(at("a", &[], Some("a\t")), Status::Nothing);
        assert_eq!(at("a", &[(1, 2)], Some("a\t1-2")), Status::Done);
        assert_eq!(at("a", &[], Some("a\t1-2")), Status::Todo, "the marker was deleted");
        assert_eq!(at("b", &[(1, 2)], Some("a\t1-2")), Status::Todo, "the file was replaced");
        assert_eq!(at("a", &[(5, 9)], None), Status::Done, "a marker from Plex stays");
        assert_eq!(at("a", &[(5, 9)], Some("a\t")), Status::Done);
    }

    #[test]
    fn a_season_is_compared_again_only_when_it_gains_an_episode() {
        use Status::{Done, Nothing, Todo};
        assert_eq!(targets(&[(true, Done), (true, Nothing)], false), Vec::<usize>::new());
        assert_eq!(targets(&[(true, Done), (true, Nothing), (true, Todo)], false), [1, 2]);
        assert_eq!(targets(&[(false, Nothing), (true, Todo), (false, Todo)], false), [0, 1]);
        assert_eq!(targets(&[(true, Done), (false, Nothing), (false, Done)], true), [0, 1]);
    }

    #[test]
    fn settings_decide_what_runs_by_itself() {
        assert!(Cause::Added.allowed("asap") && Cause::Added.allowed("") && !Cause::Added.allowed("scheduled"));
        assert!(Cause::Scheduled.allowed("scheduled") && !Cause::Scheduled.allowed("never") && !Cause::Analyze.allowed("never"));
        assert!(Cause::Asked { force: false }.allowed("never"));
    }

    #[test]
    fn markers_from_elsewhere_stay_until_forced() {
        let data = tempfile::tempdir().unwrap();
        let app = crate::app::App::open(data.path(), None, &[]).unwrap();
        app.store.save(&mut app.store.lib.write(), Item { id: 10, kind: kind::EPISODE, section: 1, ..Default::default() });
        let stored = || {
            let lib = app.store.lib.read();
            marker_taggings(&lib, &lib.items[&10], Marker::Intro).map(times).collect::<Vec<_>>()
        };
        let keep = |made: Option<&str>, found: &[(i64, i64)], force| {
            let video = Video {
                id: 10,
                title: String::new(),
                path: PathBuf::new(),
                signature: "a".into(),
                seconds: 60.0,
                before: 0,
                height: 180,
                sound: true,
                markers: stored(),
                made: made.and_then(Made::parse),
            };
            let found: Vec<Span> = found.iter().map(|(start, end)| Span { start: *start, end: *end, to_the_end: false }).collect();
            super::keep(&app, Marker::Intro, &video, &found, force)
        };
        assert!(keep(None, &[(1, 2)], false));
        assert!(!keep(None, &[(5, 6)], false), "a marker nothing here made is not replaced");
        assert!(keep(Some("a\t1-2"), &[(3, 4)], false));
        assert_eq!(stored(), [(3, 4)]);
        assert!(!keep(None, &[], true), "forced but nothing found leaves the other marker");
        assert!(keep(None, &[(7, 9)], true));
        assert_eq!(stored(), [(7, 9)]);
        assert!(keep(Some("a\t7-9"), &[], true));
        assert_eq!(stored(), []);
    }

    #[test]
    fn looks_only_near_the_ends() {
        assert_eq!(credits_window(150.0), (90.0, 60.0));
        assert_eq!(credits_window(734.0), (554.0, 180.0));
        assert_eq!(credits_window(2700.0), (2295.0, 405.0));
        assert_eq!(credits_window(9000.0), (8100.0, 900.0));
        assert_eq!(intro_window(2700.0), (0.0, 600.0));
        assert_eq!((frame_height(Some(1920), Some(818)), frame_height(None, None)), (136, 180));
    }
}
