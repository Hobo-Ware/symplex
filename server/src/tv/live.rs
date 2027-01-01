//! Channels being watched: one conversion into a rolling HLS buffer per channel, however many watch it.

use super::guide::Airing;
use super::stream::{self, Feed, Lease, Purpose, Source};
use crate::app::Shared;
use crate::model::Id;
use crate::play::{Accel, FFMPEG, FFPROBE, Player};
use crate::util;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::{broadcast, watch};
use tokio::task::AbortHandle;

const MOST_DISMISSED: usize = 32;
/// Players reload a live playlist every few seconds, paused or not, so one this quiet has left.
const IDLE_VIEWER: Duration = Duration::from_secs(45);
const SEGMENT_SECONDS: u32 = 2;
/// How far back a viewer can go unless the `SymPlexLiveBufferSeconds` preference says otherwise.
const BUFFER_SECONDS: i64 = 1800;
/// Segments a playlist needs before a player can start without stalling.
const READY_SEGMENTS: usize = 2;
/// Enough of a broadcast to tell which codecs it carries.
const SAMPLE_BYTES: usize = 3 << 20;
const SAMPLE_TIME: Duration = Duration::from_secs(3);
const NO_SIGNAL: Duration = Duration::from_secs(15);
const START_LIMIT: Duration = Duration::from_secs(30);

/// What the broadcast carries.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub video_codec: String,
    pub audio_codec: String,
    pub width: i64,
    pub height: i64,
    pub fps: f64,
    pub interlaced: bool,
    pub channels: i64,
    pub rate: i64,
}

impl Info {
    fn copies_video(&self) -> bool {
        self.video_codec == "h264"
    }

    fn copies_audio(&self) -> bool {
        self.audio_codec == "aac" && self.channels <= 2
    }

    pub fn kbps(&self) -> i64 {
        if self.height > 720 { 8000 } else { 4000 }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    Starting,
    Ready(Info),
    /// The buffer that exists can still be played to its end.
    Over(String),
}

/// Films count up from one, so live playbacks start far above them.
static NEXT_NUMBER: AtomicU32 = AtomicU32::new(1_000_000);

pub struct Viewer {
    /// What `/status/sessions` calls this playback.
    pub id: String,
    pub number: u32,
    name: String,
    pub account: Id,
    pub player: Player,
    pub state: &'static str,
    seen: Instant,
    /// Conversion session names a client uses for this channel.
    sessions: Vec<String>,
}

/// What a session is showing, for lists and tune answers.
#[derive(Debug, Clone, Default)]
pub struct About {
    pub dvr: u32,
    pub key: String,
    pub channel_title: String,
    pub channel_number: String,
    pub logo: Option<String>,
    pub airing: Option<Airing>,
}

pub struct Live {
    pub id: String,
    pub about: About,
    dir: PathBuf,
    stage: watch::Sender<Stage>,
    viewers: Mutex<Vec<Viewer>>,
    task: Mutex<Option<AbortHandle>>,
    lease: Mutex<Option<Lease>>,
}

impl Live {
    pub fn stage(&self) -> Stage {
        self.stage.borrow().clone()
    }

    pub fn accounts(&self) -> Vec<Id> {
        self.viewers.lock().iter().map(|v| v.account).collect()
    }

    fn watch(&self, name: &str, account: Id, player: &Player) -> bool {
        let mut viewers = self.viewers.lock();
        match viewers.iter_mut().find(|v| v.name == name) {
            Some(v) if v.account != account => return false,
            Some(v) => v.seen = Instant::now(),
            None => viewers.push(Viewer {
                id: util::random_token(16),
                number: NEXT_NUMBER.fetch_add(1, Ordering::Relaxed),
                name: name.to_owned(),
                account,
                player: player.clone(),
                state: "playing",
                seen: Instant::now(),
                sessions: Vec::new(),
            }),
        }
        true
    }

    /// Adds a viewer and gives the name it goes by here. Names come from clients, so two accounts may send the same.
    fn join(&self, name: &str, account: Id, player: &Player) -> String {
        if self.watch(name, account, player) {
            return name.to_owned();
        }
        let own = format!("{name}-{account}");
        self.watch(&own, account, player);
        own
    }

    /// Notes that a viewer is still there. False when this account has no such viewer.
    pub fn touch(&self, name: &str, account: Id, admin: bool) -> bool {
        let mut viewers = self.viewers.lock();
        let found = viewers.iter_mut().find(|v| (v.name == name || v.sessions.iter().any(|s| s == name)) && (admin || v.account == account));
        found.map(|v| v.seen = Instant::now()).is_some()
    }

    pub fn report(&self, name: &str, account: Id, state: &'static str) {
        if let Some(v) = self.viewers.lock().iter_mut().find(|v| v.name == name && v.account == account) {
            v.state = state;
        }
    }

    pub fn viewers<T>(&self, show: impl FnMut(&Viewer) -> T) -> Vec<T> {
        self.viewers.lock().iter().map(show).collect()
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

/// Someone the owner stopped, kept so that their player can be told why.
struct Dismissed {
    live: String,
    name: String,
    account: Id,
    reason: String,
}

#[derive(Default)]
pub struct Lives {
    all: Mutex<Vec<Arc<Live>>>,
    dismissed: Mutex<VecDeque<Dismissed>>,
    reaper: Once,
}

#[derive(Debug, PartialEq)]
pub enum Refusal {
    Busy,
    NoSignal(String),
}

pub fn all(app: &Shared) -> Vec<Arc<Live>> {
    app.tv.lives.all.lock().clone()
}

pub fn get(app: &Shared, id: &str) -> Option<Arc<Live>> {
    app.tv.lives.all.lock().iter().find(|l| l.id == id).cloned()
}

/// The session a viewer's conversion name belongs to.
pub fn by_session(app: &Shared, session: &str) -> Option<Arc<Live>> {
    all(app).into_iter().find(|l| l.viewers.lock().iter().any(|v| v.sessions.iter().any(|s| s == session)))
}

/// Ties a client's conversion session name to its view of a channel.
pub fn adopt(live: &Live, viewer: &str, account: Id, player: &Player, session: &str) {
    let viewer = live.join(viewer, account, player);
    if let Some(v) = live.viewers.lock().iter_mut().find(|v| v.name == viewer) {
        if !v.sessions.iter().any(|s| s == session) {
            v.sessions.push(session.to_owned());
        }
    }
}

fn close(app: &Shared, live: &Arc<Live>) {
    app.tv.lives.all.lock().retain(|l| !Arc::ptr_eq(l, live));
    if let Some(task) = live.task.lock().take() {
        task.abort();
    }
    live.lease.lock().take();
    let dir = live.dir.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let _ = tokio::fs::remove_dir_all(dir).await;
    });
}

/// Removes a viewer, by its own name or by a session name, and frees the tuner when it was the last.
pub fn leave(app: &Shared, name: &str, account: Id, except: Option<&str>) {
    for live in all(app) {
        if except == Some(live.id.as_str()) {
            continue;
        }
        let emptied = {
            let mut viewers = live.viewers.lock();
            let before = viewers.len();
            viewers.retain(|v| !((v.name == name || v.sessions.iter().any(|s| s == name)) && v.account == account));
            before > 0 && viewers.is_empty()
        };
        if emptied {
            close(app, &live);
        }
    }
}

pub fn dismiss(app: &Shared, session: &str, reason: &str) -> bool {
    for live in all(app) {
        let (gone, emptied) = {
            let mut viewers = live.viewers.lock();
            let Some(at) = viewers.iter().position(|v| v.id == session) else { continue };
            (viewers.remove(at), viewers.is_empty())
        };
        let mut dismissed = app.tv.lives.dismissed.lock();
        dismissed.truncate(MOST_DISMISSED - 1);
        dismissed.push_front(Dismissed { live: live.id.clone(), name: gone.name, account: gone.account, reason: reason.to_owned() });
        drop(dismissed);
        if emptied {
            close(app, &live);
        }
        return true;
    }
    false
}

/// Why the owner stopped this viewer, if that is what happened.
pub fn dismissal(app: &Shared, live: &str, name: &str, account: Id) -> Option<String> {
    app.tv.lives.dismissed.lock().iter().find(|d| d.live == live && d.name == name && d.account == account).map(|d| d.reason.clone())
}

/// Puts a viewer on a channel: an existing session of it, or a new one on a free tuner.
pub async fn tune(app: &Shared, sources: &[Source], about: About, viewer: &str, account: Id, player: &Player) -> Result<(Arc<Live>, String), Refusal> {
    let running = |l: &Arc<Live>| l.about.dvr == about.dvr && l.about.key == about.key && !matches!(l.stage(), Stage::Over(_));
    let keep = all(app).into_iter().find(running).map(|l| l.id.clone());
    leave(app, viewer, account, keep.as_deref());
    let live = {
        let mut all = app.tv.lives.all.lock();
        match all.iter().find(|l| running(l)) {
            Some(found) => found.clone(),
            None => {
                let lease = stream::acquire(app, sources, Purpose::Viewing).ok_or(Refusal::Busy)?;
                let live = start(app, about.clone(), lease).map_err(|e| Refusal::NoSignal(e.to_string()))?;
                all.push(live.clone());
                live
            }
        }
    };
    app.tv.lives.reaper.call_once(|| {
        tokio::spawn(reap(app.clone()));
    });
    let viewer = live.join(viewer, account, player);
    let mut stage = live.stage.subscribe();
    let settled = tokio::time::timeout(START_LIMIT, stage.wait_for(|s| *s != Stage::Starting)).await.map(|r| r.map(|s| s.clone()));
    match settled {
        Ok(Ok(Stage::Ready(_))) => Ok((live, viewer)),
        Ok(Ok(Stage::Over(why))) => {
            close(app, &live);
            Err(Refusal::NoSignal(why))
        }
        _ => {
            close(app, &live);
            Err(Refusal::NoSignal("the channel did not start".into()))
        }
    }
}

fn start(app: &Shared, about: About, lease: Lease) -> std::io::Result<Arc<Live>> {
    let id = uuid::Uuid::new_v4().to_string();
    // The prefix and pid files let the conversion clean-up of the next start remove what a crash leaves.
    let dir = app.dirs.transcode.join(format!("session-live-{id}"));
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("server.pid"), std::process::id().to_string())?;
    let live = Arc::new(Live { id, about, dir, stage: watch::channel(Stage::Starting).0, viewers: Mutex::default(), task: Mutex::default(), lease: Mutex::default() });
    let (feed, packets) = (lease.feed.clone(), lease.listen());
    *live.lease.lock() = Some(lease);
    let app = app.clone();
    let running = live.clone();
    let task = tokio::spawn(async move {
        let why = match pump(&app, &running, &feed, packets).await {
            Ok(()) => "the broadcast ended".to_owned(),
            Err(why) => why,
        };
        tracing::info!("live channel {} stopped: {why}", running.about.channel_title);
        running.lease.lock().take();
        running.stage.send_replace(Stage::Over(why));
    });
    *live.task.lock() = Some(task.abort_handle());
    Ok(live)
}

async fn next(feed: &mut broadcast::Receiver<bytes::Bytes>) -> Option<bytes::Bytes> {
    loop {
        match feed.recv().await {
            Ok(chunk) => return Some(chunk),
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => return None,
        }
    }
}

async fn probe(file: &Path) -> Option<Info> {
    let run = tokio::process::Command::new(&*FFPROBE)
        .args(["-v", "error", "-f", "mpegts", "-show_entries"])
        .arg("stream=codec_type,codec_name,width,height,avg_frame_rate,field_order,channels,sample_rate")
        .args(["-of", "json"])
        .arg(file)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(10), run).await.ok()?.ok()?;
    parse_probe(&out.stdout)
}

fn parse_probe(json: &[u8]) -> Option<Info> {
    let value: serde_json::Value = serde_json::from_slice(json).ok()?;
    let mut info = Info::default();
    for s in value["streams"].as_array()? {
        let codec = s["codec_name"].as_str().unwrap_or("").to_owned();
        match s["codec_type"].as_str() {
            Some("video") if info.video_codec.is_empty() => {
                info.video_codec = codec;
                info.width = s["width"].as_i64().unwrap_or(0);
                info.height = s["height"].as_i64().unwrap_or(0);
                info.interlaced = matches!(s["field_order"].as_str(), Some("tt" | "bb" | "tb" | "bt"));
                let rate = s["avg_frame_rate"].as_str().and_then(|r| r.split_once('/'));
                info.fps = rate.and_then(|(n, d)| Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok().filter(|d| *d > 0.0)?)).unwrap_or(0.0);
            }
            Some("audio") if info.audio_codec.is_empty() => {
                info.audio_codec = codec;
                info.channels = s["channels"].as_i64().unwrap_or(2);
                info.rate = s["sample_rate"].as_str().and_then(|r| r.parse().ok()).unwrap_or(48000);
            }
            _ => {}
        }
    }
    (!info.video_codec.is_empty() || !info.audio_codec.is_empty()).then_some(info)
}

async fn arguments(app: &Shared, info: &Info, dir: &Path) -> Vec<OsString> {
    let accel = if info.video_codec.is_empty() || info.copies_video() {
        None
    } else {
        let wanted = app.prefs.raw("HardwareAcceleratedCodecs").is_none_or(|v| matches!(v.as_str(), "1" | "true"));
        Some(if wanted { crate::play::detect_accel(false).await } else { Accel::Software })
    };
    let buffer = app.prefs.raw("SymPlexLiveBufferSeconds").and_then(|v| v.parse::<i64>().ok()).unwrap_or(BUFFER_SECONDS).clamp(10, 6 * 3600);
    let (before, video) = accel.map_or_else(Default::default, |a| crate::play::live_video(a, info.kbps(), info.interlaced, None));
    let mut args: Vec<OsString> = Vec::new();
    let mut add = |list: &[&str]| args.extend(list.iter().map(OsString::from));
    add(&["-hide_banner", "-loglevel", "error", "-fflags", "+genpts+discardcorrupt", "-analyzeduration", "2000000", "-probesize", "4000000"]);
    args.extend(before);
    let mut add = |list: &[&str]| args.extend(list.iter().map(OsString::from));
    add(&["-f", "mpegts", "-i", "pipe:0", "-map", "0:v:0?", "-map", "0:a:0?", "-sn", "-dn"]);
    if accel.is_none() {
        add(&["-c:v", "copy"]);
    } else {
        args.extend(video);
        let mut add = |list: &[&str]| args.extend(list.iter().map(OsString::from));
        add(&["-force_key_frames", &format!("expr:gte(t,n_forced*{SEGMENT_SECONDS})")]);
    }
    let mut add = |list: &[&str]| args.extend(list.iter().map(OsString::from));
    if info.copies_audio() {
        add(&["-c:a", "copy"]);
    } else {
        add(&["-c:a", "aac", "-ac", "2", "-b:a", "192k", "-af", "aresample=async=1"]);
    }
    let kept = (buffer / i64::from(SEGMENT_SECONDS)).max(READY_SEGMENTS as i64 + 1);
    add(&["-f", "hls", "-hls_time", &SEGMENT_SECONDS.to_string(), "-hls_list_size", &kept.to_string()]);
    add(&["-hls_flags", "delete_segments+program_date_time+temp_file+omit_endlist", "-hls_segment_filename"]);
    args.push(dir.join("seg%08d.ts").into());
    args.push(dir.join("index.m3u8").into());
    args
}

fn segments(playlist: &Path) -> usize {
    std::fs::read_to_string(playlist).map_or(0, |t| t.lines().filter(|l| l.ends_with(".ts")).count())
}

/// Feeds the tuner's stream to the converter until something ends it.
async fn pump(app: &Shared, live: &Arc<Live>, source: &Feed, mut feed: broadcast::Receiver<bytes::Bytes>) -> Result<(), String> {
    let lost = || source.preempted.load(Ordering::Relaxed);
    let mut sample = Vec::with_capacity(SAMPLE_BYTES);
    let waited = Instant::now();
    let mut first_data = None;
    while sample.len() < SAMPLE_BYTES && first_data.is_none_or(|at: Instant| at.elapsed() < SAMPLE_TIME) {
        if lost() {
            return Err("a recording needs this tuner".into());
        }
        match tokio::time::timeout(Duration::from_millis(250), next(&mut feed)).await {
            Ok(Some(chunk)) => {
                first_data.get_or_insert_with(Instant::now);
                sample.extend_from_slice(&chunk);
            }
            Ok(None) => return Err("the tuner stopped".into()),
            Err(_) if first_data.is_none() && waited.elapsed() > NO_SIGNAL => {
                let why = source.problem();
                return Err(if why.is_empty() { "the tuner sends nothing".into() } else { format!("the tuner sends nothing: {why}") });
            }
            Err(_) => {}
        }
    }
    let probe_file = live.file("probe.ts");
    tokio::fs::write(&probe_file, &sample).await.map_err(|e| e.to_string())?;
    let info = probe(&probe_file).await.ok_or("the broadcast has no picture or sound that can be read")?;
    let _ = tokio::fs::remove_file(&probe_file).await;

    let mut child = tokio::process::Command::new(&*FFMPEG)
        .args(arguments(app, &info, &live.dir).await)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("ffmpeg could not start: {e}"))?;
    let _ = std::fs::write(live.file("ffmpeg.pid"), child.id().unwrap_or(0).to_string());
    let mut input = child.stdin.take().ok_or("ffmpeg has no input")?;
    if let Some(mut errors) = child.stderr.take() {
        let title = live.about.channel_title.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut chunk = [0; 2048];
            while let Ok(n @ 1..) = errors.read(&mut chunk).await {
                tracing::debug!("ffmpeg, live {title}: {}", String::from_utf8_lossy(&chunk[..n]).trim());
            }
        });
    }
    let feeding = async move {
        if input.write_all(&sample).await.is_err() {
            return;
        }
        while let Some(chunk) = next(&mut feed).await {
            if input.write_all(&chunk).await.is_err() {
                return;
            }
        }
    };
    let watching = async {
        let playlist = live.file("index.m3u8");
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        loop {
            tick.tick().await;
            if lost() {
                return "a recording needs this tuner";
            }
            if *live.stage.borrow() == Stage::Starting && segments(&playlist) >= READY_SEGMENTS {
                live.stage.send_replace(Stage::Ready(info.clone()));
            }
        }
    };
    tokio::select! {
        _ = feeding => Err("the converter stopped".into()),
        why = watching => Err(why.into()),
        _ = child.wait() => Err("the converter stopped".into()),
    }
}

async fn reap(app: Shared) {
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        for live in all(&app) {
            let empty = {
                let mut viewers = live.viewers.lock();
                viewers.retain(|v| v.seen.elapsed() < IDLE_VIEWER);
                viewers.is_empty()
            };
            if empty {
                close(&app, &live);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_a_broadcast_carries() {
        let json = br#"{"streams":[{"codec_type":"video","codec_name":"mpeg2video","width":1920,"height":1080,"avg_frame_rate":"30000/1001","field_order":"tt"},
            {"codec_type":"audio","codec_name":"ac3","channels":6,"sample_rate":"48000"}]}"#;
        let info = parse_probe(json).unwrap();
        assert!(info.interlaced && !info.copies_video() && !info.copies_audio());
        assert_eq!((info.height, info.channels, info.fps.round() as i64), (1080, 6, 30));
        assert_eq!(parse_probe(br#"{"streams":[{"codec_type":"data"}]}"#), None);
    }
}
