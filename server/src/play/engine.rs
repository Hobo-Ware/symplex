//! Conversion sessions: one ffmpeg run at a time each, restarted wherever the client jumps to.

use super::burn::{self, TextTrack};
use super::command::{self, Burn, Encoding, Job};
use super::decide::{Action, Conversion, Protocol};
use super::hardware::Accel;
use super::layout::Layout;
use super::tools::FFMPEG;
use super::tonemap;
use crate::app::Shared;
use crate::http::Fail;
use crate::model::Id;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Once};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader, ReadBuf};
use tokio::process::{Child, ChildStdout, Command};

/// A run nobody has asked anything of for this long is killed; its finished segments stay.
const IDLE_RUN: Duration = Duration::from_secs(120);
/// A session nobody has touched for this long is forgotten and its files deleted.
const IDLE_SESSION: Duration = Duration::from_secs(300);
/// How far past the newest finished segment a request may be and still wait for the current run instead of restarting it.
const REACH: usize = 4;
const WAIT_FOR_SEGMENT: Duration = Duration::from_secs(40);
/// Finished segments further behind the player than this are deleted.
const KEEP_BEHIND: usize = 100;
const MOST_SESSIONS: usize = 32;
/// A shared account past this many gives up its longest untouched conversion.
const MOST_PER_SHARED_ACCOUNT: usize = 6;

const PREFIX: &str = "session-";

#[derive(Debug, Clone)]
pub enum BurnSource {
    Picture { file: Option<PathBuf>, index: i32 },
    Text(TextTrack),
}

/// A subtitle track served as its own WebVTT file.
pub struct Sidecar {
    pub language: String,
    pub name: String,
    pub stream: u32,
    pub vtt: String,
}

/// Everything about a conversion that stays the same however often ffmpeg is restarted.
pub struct Spec {
    pub key: String,
    pub account: Id,
    pub client: String,
    pub item: Id,
    pub part: Id,
    pub input: PathBuf,
    pub video_start: f64,
    /// Set for copied video and for codecs that can only be decoded from a keyframe.
    pub keyframes: Option<Vec<f64>>,
    pub conversion: Conversion,
    pub layout: Layout,
    pub encoding: Encoding,
    pub burn: Option<BurnSource>,
    pub sidecar: Option<Sidecar>,
    /// The source is HLG, not PQ; only matters when tone mapping.
    pub hlg: bool,
    /// Seconds of converted video to stay ahead of the player before ffmpeg is paused.
    pub buffer: f64,
}

impl Spec {
    fn signature(&self) -> String {
        let burn = match &self.burn {
            None => String::new(),
            Some(BurnSource::Picture { file, index }) => format!("{file:?}{index}"),
            Some(BurnSource::Text(t)) => t.signature(),
        };
        let sidecar = self.sidecar.as_ref().map_or(0, |s| s.stream);
        format!("{}|{:?}|{}|{}|{sidecar}|{burn}", self.input.display(), self.conversion, self.encoding.crf, self.layout.len())
    }

    fn encodes_video(&self) -> bool {
        self.conversion.video.as_ref().is_some_and(|v| v.action == Action::Encode)
    }

    fn outputs(&self) -> &'static [&'static str] {
        match (self.conversion.protocol, &self.conversion.video, &self.conversion.audio) {
            (Protocol::Dash, Some(_), Some(_)) => &["v", "a"],
            (Protocol::Dash, Some(_), None) => &["v"],
            (Protocol::Dash, None, _) => &["a"],
            _ => &[""],
        }
    }
}

struct Run {
    generation: u64,
    first: usize,
    /// The first segment from `first` on that is not finished yet.
    head: usize,
    pid: i32,
    paused: bool,
    /// Set when the process has ended: whether it ended well.
    exited: Option<bool>,
    dir: PathBuf,
}

impl Run {
    fn signal(&self, signal: i32) {
        if self.exited.is_none() && self.pid > 0 {
            unsafe {
                libc::killpg(self.pid, signal);
            }
        }
    }

    fn pause(&mut self, pause: bool) {
        if self.paused != pause {
            self.signal(if pause { libc::SIGSTOP } else { libc::SIGCONT });
            self.paused = pause;
        }
    }
}

struct Live {
    run: Option<Run>,
    generation: u64,
    done: HashMap<(&'static str, usize), PathBuf>,
    requested: usize,
    touched: Instant,
    speed: f64,
    /// When the current run last reported on itself.
    heard: Instant,
    accel: Accel,
    closed: bool,
}

impl Live {
    fn kill(&mut self) {
        if let Some(run) = &self.run {
            run.signal(libc::SIGKILL);
        }
    }
}

pub struct Session {
    pub spec: Spec,
    pub dir: PathBuf,
    live: Mutex<Live>,
}

/// How a session is doing, for the session lists and notifications.
pub struct Progress {
    pub throttled: bool,
    pub complete: bool,
    pub failed: bool,
    pub speed: f64,
    pub reached: f64,
    pub hardware: bool,
}

#[derive(Default)]
pub struct State {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    reaper: Once,
}

fn ours(pid: i32, dir: &Path) -> bool {
    let listed = std::process::Command::new("ps").args(["-ww", "-o", "command=", "-p"]).arg(pid.to_string()).output();
    listed.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&*dir.to_string_lossy()))
}

fn alive(pid: i32) -> bool {
    pid > 0 && unsafe { libc::kill(pid, 0) == 0 }
}

/// Removes what a server that did not stop cleanly left in the transcode folder, ffmpeg processes included.
pub fn clear_leftovers(transcode: &Path) {
    let Ok(entries) = std::fs::read_dir(transcode) else { return };
    for dir in entries.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(PREFIX))) {
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok().and_then(|t| t.trim().parse::<i32>().ok());
        if read("server.pid").is_some_and(|pid| pid != std::process::id() as i32 && alive(pid)) {
            continue;
        }
        if let Some(pid) = read("ffmpeg.pid").filter(|pid| alive(*pid) && ours(*pid, &dir)) {
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

impl State {
    pub fn get(&self, key: &str) -> Option<Arc<Session>> {
        self.sessions.lock().get(key).cloned()
    }

    pub fn all(&self) -> Vec<Arc<Session>> {
        let mut all: Vec<_> = self.sessions.lock().values().cloned().collect();
        all.sort_by(|a, b| a.spec.key.cmp(&b.spec.key));
        all
    }

    pub fn processor_encodes(&self, besides: &str) -> usize {
        self.sessions.lock().values().filter(|s| s.spec.key != besides && s.spec.encodes_video() && s.live.lock().accel == Accel::Software).count()
    }

    fn make_room(&self, app: &Shared, account: Id) {
        let own: Vec<_> = self.all().into_iter().filter(|s| s.spec.account == account).collect();
        if own.len() >= MOST_PER_SHARED_ACCOUNT {
            if let Some(oldest) = own.iter().min_by_key(|s| s.live.lock().touched) {
                stop(app, &oldest.spec.key);
            }
        }
    }

    pub fn video_encodes(&self, besides: &str) -> usize {
        self.sessions.lock().values().filter(|s| s.spec.key != besides && s.spec.encodes_video()).count()
    }
}

/// Starts a session, or hands back the running one if the same client asks for the same thing again.
pub fn open(app: &Shared, spec: Spec, admin: bool) -> Result<Arc<Session>, Fail> {
    let state = &app.play.engine;
    if let Some(existing) = state.get(&spec.key) {
        if existing.spec.account != spec.account && !admin {
            return Err(Fail::FORBIDDEN);
        }
        if existing.spec.signature() == spec.signature() {
            existing.touch();
            return Ok(existing);
        }
        stop(app, &spec.key);
    }
    if !admin {
        state.make_room(app, spec.account);
    }
    state.reaper.call_once(|| reap(app.clone()));
    let dir = app.dirs.transcode.join(format!("{PREFIX}{}", crate::util::sha1_hex(format!("{}:{}", spec.key, crate::util::random_token(8)))));
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("server.pid"), std::process::id().to_string())?;
    if spec.conversion.video.as_ref().is_some_and(|v| v.tone_map) {
        std::fs::write(dir.join("tonemap.cube"), tonemap::cube(spec.hlg))?;
    }
    let live = Live {
        run: None,
        generation: 0,
        done: HashMap::new(),
        requested: 0,
        touched: Instant::now(),
        speed: 0.0,
        heard: Instant::now(),
        accel: spec.encoding.accel,
        closed: false,
    };
    let session = Arc::new(Session { spec, dir, live: Mutex::new(live) });
    let replaced = {
        let mut sessions = state.sessions.lock();
        if sessions.len() >= MOST_SESSIONS && !sessions.contains_key(&session.spec.key) {
            let _ = std::fs::remove_dir_all(&session.dir);
            return Err(Fail(http::StatusCode::SERVICE_UNAVAILABLE));
        }
        sessions.insert(session.spec.key.clone(), session.clone())
    };
    // Two starts for one key can arrive together; the later one wins and the other is put away.
    if let Some(old) = replaced {
        old.close();
        let _ = std::fs::remove_dir_all(&old.dir);
    }
    super::notify::transcode(app, "transcodeSession.start", &session);
    Ok(session)
}

pub fn stop(app: &Shared, key: &str) -> bool {
    let Some(session) = app.play.engine.sessions.lock().remove(key) else { return false };
    session.close();
    super::notify::transcode(app, "transcodeSession.end", &session);
    let dir = session.dir.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let _ = tokio::fs::remove_dir_all(dir).await;
    });
    true
}

/// Stops every conversion and removes its files before the server exits.
pub fn shutdown(app: &Shared) {
    let sessions: Vec<_> = app.play.engine.sessions.lock().drain().map(|(_, s)| s).collect();
    for session in &sessions {
        session.close();
    }
    std::thread::sleep(Duration::from_millis(if sessions.is_empty() { 0 } else { 150 }));
    for session in sessions {
        let _ = std::fs::remove_dir_all(&session.dir);
    }
}

fn reap(app: Shared) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(10)).await;
            for session in app.play.engine.all() {
                if session.live.lock().touched.elapsed() > IDLE_SESSION {
                    stop(&app, &session.spec.key);
                }
            }
        }
    });
}

impl Session {
    pub fn touch(&self) {
        self.live.lock().touched = Instant::now();
    }

    fn close(&self) {
        if let Some(BurnSource::Text(track)) = &self.spec.burn {
            track.stop_drawing();
        }
        let mut live = self.live.lock();
        live.closed = true;
        live.kill();
    }

    /// A segment the current run has or will soon have, to take the shared header from.
    pub fn requested(&self) -> Option<usize> {
        let live = self.live.lock();
        live.run.as_ref().map(|r| r.first)
    }

    pub fn progress(&self) -> Progress {
        let live = self.live.lock();
        let run = live.run.as_ref();
        let finished = run.is_some_and(|r| r.exited == Some(true));
        Progress {
            throttled: run.is_some_and(|r| r.paused),
            complete: finished,
            failed: run.is_some_and(|r| r.exited == Some(false)),
            speed: live.speed,
            reached: self.spec.layout.start(run.map_or(0, |r| if finished { self.spec.layout.len() } else { r.head })),
            hardware: live.accel != Accel::Software,
        }
    }

    /// Notes the finished segments the current run has listed.
    fn collect(&self, live: &mut Live) {
        let Some(run) = &mut live.run else { return };
        let mut head = usize::MAX;
        for &prefix in self.spec.outputs() {
            let listed = std::fs::read_to_string(run.dir.join(format!("{prefix}list.csv"))).unwrap_or_default();
            let mut next = run.first;
            for line in listed.split_inclusive('\n').filter(|l| l.ends_with('\n')) {
                let Some(name) = line.split(',').next().and_then(|n| Path::new(n).file_name()?.to_str()) else { continue };
                let number = name.strip_prefix(prefix).and_then(|n| n.split('.').next()).and_then(|n| n.parse::<usize>().ok());
                if let Some(n) = number.filter(|n| *n >= run.first) {
                    live.done.entry((prefix, n)).or_insert_with(|| run.dir.join(name));
                    next = next.max(n + 1);
                }
            }
            head = head.min(next);
        }
        run.head = head.clamp(run.first, self.spec.layout.len());
    }

    fn arguments(&self, live: &Live, first: usize, dir: &Path) -> std::io::Result<Vec<OsString>> {
        let spec = &self.spec;
        let encoding = Encoding { accel: live.accel, ..spec.encoding.clone() };
        let seek = command::origin(&spec.conversion, &spec.layout, first).1;
        let burn = match &spec.burn {
            None => None,
            Some(BurnSource::Picture { file, index }) => Some(Burn::Picture { file: file.clone(), index: *index }),
            Some(BurnSource::Text(track)) => Some(Burn::Text { list: burn::write_list(track, &self.dir, dir, seek)? }),
        };
        let job = Job { input: &spec.input, video_start: spec.video_start, keyframes: spec.keyframes.as_deref(), conversion: &spec.conversion, burn: burn.as_ref(), encoding: &encoding };
        Ok(command::segmented(&job, &spec.layout, first, dir))
    }

    /// Kills the current run and starts one that delivers segment `first` next.
    fn start(self: &Arc<Self>, app: &Shared, live: &mut Live, first: usize) -> Result<(), Fail> {
        live.kill();
        live.generation += 1;
        let generation = live.generation;
        let dir = self.dir.join(format!("r{generation}"));
        std::fs::create_dir_all(&dir)?;
        let args = self.arguments(live, first, &dir)?;
        let mut child = spawn(&args, &self.dir)?;
        let pid = child.id().map_or(0, |p| p as i32);
        std::fs::write(self.dir.join("ffmpeg.pid"), pid.to_string())?;
        live.run = Some(Run { generation, first, head: first, pid, paused: false, exited: None, dir });
        live.heard = Instant::now();
        tracing::debug!(session = %self.spec.key, first, "conversion run started");
        tokio::spawn(follow(self.clone(), generation, child.stdout.take(), child));
        tokio::spawn(supervise(app.clone(), self.clone(), generation));
        Ok(())
    }

    /// The file holding segment `n` of one output, converting it first if nothing has yet.
    pub async fn segment(self: &Arc<Self>, app: &Shared, output: &str, n: usize) -> Result<PathBuf, Fail> {
        let &output = self.spec.outputs().iter().find(|o| **o == output).ok_or(Fail::MISSING)?;
        if n >= self.spec.layout.len() {
            return Err(Fail::MISSING);
        }
        let asked = Instant::now();
        let mut waiting_for = None;
        loop {
            {
                let mut live = self.live.lock();
                if live.closed {
                    return Err(Fail::MISSING);
                }
                live.touched = Instant::now();
                live.requested = n;
                self.collect(&mut live);
                if let Some(path) = live.done.get(&(output, n)) {
                    match std::fs::metadata(path) {
                        Ok(found) if found.len() > 0 => return Ok(path.clone()),
                        // A full disk leaves segments that are listed and empty, so the run is given up and the next request tries again.
                        Ok(_) => {
                            live.kill();
                            live.run = None;
                            live.done.retain(|_, p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0));
                            return Err(Fail::BROKEN);
                        }
                        Err(_) => {}
                    }
                }
                live.done.remove(&(output, n));
                let covered = live.run.as_ref().is_some_and(|r| n >= r.first && n <= r.head + REACH && r.exited.is_none());
                if covered {
                    let run = live.run.as_mut().expect("a covering run");
                    run.pause(false);
                    waiting_for = Some(run.generation);
                } else {
                    let ended = live.run.as_ref().filter(|r| Some(r.generation) == waiting_for).map(|r| r.exited);
                    let given_up = waiting_for.is_some() && live.run.is_none();
                    match ended {
                        Some(Some(false)) if live.accel != Accel::Software => {
                            tracing::warn!("hardware conversion failed, using software");
                            live.accel = Accel::Software;
                            self.start(app, &mut live, n)?;
                        }
                        Some(Some(false)) => return Err(Fail::BROKEN),
                        Some(Some(true)) => return Err(Fail::MISSING),
                        _ if given_up => return Err(Fail(http::StatusCode::SERVICE_UNAVAILABLE)),
                        _ if waiting_for.is_some() => return Err(Fail::MISSING),
                        _ => self.start(app, &mut live, n)?,
                    }
                    waiting_for = Some(live.generation);
                }
            }
            if asked.elapsed() > WAIT_FOR_SEGMENT {
                let mut live = self.live.lock();
                // Silent for the whole wait means ffmpeg is stuck, and the next request is better off with a new one.
                if live.heard < asked {
                    live.kill();
                    live.run = None;
                }
                return Err(Fail(http::StatusCode::SERVICE_UNAVAILABLE));
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }

    /// Starts converting at `n` before anything asks for it.
    pub fn prime(self: &Arc<Self>, app: &Shared, n: usize) -> Result<(), Fail> {
        let mut live = self.live.lock();
        live.requested = n;
        self.collect(&mut live);
        let ready = self.spec.outputs().iter().all(|o| live.done.contains_key(&(*o, n)));
        let covered = live.run.as_ref().is_some_and(|r| n >= r.first && n <= r.head + REACH && r.exited.is_none());
        if !ready && !covered && !live.closed && n < self.spec.layout.len() {
            self.start(app, &mut live, n)?;
        }
        Ok(())
    }

    fn prune(&self, live: &mut Live) {
        let requested = live.requested;
        if live.done.len() <= KEEP_BEHIND * 2 {
            return;
        }
        live.done.retain(|(_, n), path| {
            let keep = *n + KEEP_BEHIND >= requested;
            if !keep {
                let _ = std::fs::remove_file(path);
            }
            keep
        });
    }
}

pub fn spawn(args: &[OsString], dir: &Path) -> std::io::Result<Child> {
    Command::new(&*FFMPEG)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
}

/// Reads the run's progress reports until it ends. Reading them through a pipe also means ffmpeg cannot outlive the server for long.
async fn follow(session: Arc<Session>, generation: u64, stdout: Option<ChildStdout>, mut child: Child) {
    let stderr = child.stderr.take();
    let errors = tokio::spawn(async move {
        let mut tail = Vec::new();
        if let Some(mut stderr) = stderr {
            let mut chunk = [0; 4096];
            while let Ok(n @ 1..) = stderr.read(&mut chunk).await {
                tail.extend_from_slice(&chunk[..n]);
                let extra = tail.len().saturating_sub(4096);
                tail.drain(..extra);
            }
        }
        String::from_utf8_lossy(&tail).into_owned()
    });
    if let Some(stdout) = stdout {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let speed = line.strip_prefix("speed=").and_then(|v| v.trim().trim_end_matches('x').parse().ok());
            let mut live = session.live.lock();
            if live.generation == generation {
                live.speed = speed.unwrap_or(live.speed);
                live.heard = Instant::now();
            }
        }
    }
    let ok = child.wait().await.is_ok_and(|s| s.success());
    let log = errors.await.unwrap_or_default();
    let mut live = session.live.lock();
    if let Some(run) = live.run.as_mut().filter(|r| r.generation == generation) {
        run.exited = Some(ok);
        if !ok && !live.closed {
            tracing::warn!(session = %session.spec.key, "ffmpeg failed: {}", log.trim());
        }
        session.collect(&mut live);
    }
}

/// Pauses a run that is far ahead of the player and kills one the player has left alone.
async fn supervise(app: Shared, session: Arc<Session>, generation: u64) {
    let mut ticks = 0u32;
    loop {
        tokio::time::sleep(Duration::from_millis(200)).await;
        ticks += 1;
        {
            let mut live = session.live.lock();
            if live.closed || live.generation != generation {
                return;
            }
            session.collect(&mut live);
            session.prune(&mut live);
            let idle = live.touched.elapsed();
            let requested = live.requested;
            let layout = &session.spec.layout;
            let Some(run) = live.run.as_mut() else { return };
            if run.exited.is_some() {
                break;
            }
            if idle > IDLE_RUN {
                run.signal(libc::SIGKILL);
                live.run = None;
                return;
            }
            let ahead = layout.start(run.head) - layout.start(requested + 1);
            if ahead > session.spec.buffer {
                run.pause(true);
            } else if ahead < session.spec.buffer * 0.75 {
                run.pause(false);
            }
        }
        if ticks.is_multiple_of(5) {
            super::notify::transcode(&app, "transcodeSession.update", &session);
        }
    }
    super::notify::transcode(&app, "transcodeSession.update", &session);
}

/// A running progressive conversion. Dropping it ends the session.
pub struct Stream {
    app: Shared,
    session: Arc<Session>,
    generation: u64,
    stdout: ChildStdout,
    _child: Child,
}

impl Drop for Stream {
    fn drop(&mut self) {
        let same = self.app.play.engine.get(&self.session.spec.key).is_some_and(|s| Arc::ptr_eq(&s, &self.session));
        // A player that asked again from another offset has its own run now.
        if same && self.session.live.lock().generation == self.generation {
            stop(&self.app, &self.session.spec.key);
        }
    }
}

impl tokio::io::AsyncRead for Stream {
    fn poll_read(mut self: Pin<&mut Self>, context: &mut Context<'_>, buffer: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdout).poll_read(context, buffer)
    }
}

/// Converts into one continuous stream starting `offset` seconds in.
pub fn progressive(app: &Shared, session: &Arc<Session>, offset: f64) -> Result<Stream, Fail> {
    let spec = &session.spec;
    let mut live = session.live.lock();
    live.kill();
    live.generation += 1;
    let generation = live.generation;
    let burn = match &spec.burn {
        None => None,
        Some(BurnSource::Picture { file, index }) => Some(Burn::Picture { file: file.clone(), index: *index }),
        Some(BurnSource::Text(track)) => Some(Burn::Text { list: burn::write_list(track, &session.dir, &session.dir, offset)? }),
    };
    let encoding = Encoding { accel: live.accel, ..spec.encoding.clone() };
    let job = Job { input: &spec.input, video_start: spec.video_start, keyframes: spec.keyframes.as_deref(), conversion: &spec.conversion, burn: burn.as_ref(), encoding: &encoding };
    let mut child = spawn(&command::progressive(&job, offset), &session.dir)?;
    let pid = child.id().map_or(0, |p| p as i32);
    std::fs::write(session.dir.join("ffmpeg.pid"), pid.to_string())?;
    live.run = Some(Run { generation, first: 0, head: 0, pid, paused: false, exited: None, dir: session.dir.clone() });
    drop(live);
    let stdout = child.stdout.take().ok_or(Fail::BROKEN)?;
    let stderr = child.stderr.take();
    tokio::spawn(async move {
        let mut log = String::new();
        if let Some(stderr) = stderr {
            let _ = stderr.take(64 * 1024).read_to_string(&mut log).await;
        }
        if !log.trim().is_empty() {
            tracing::warn!("ffmpeg: {}", log.trim());
        }
    });
    Ok(Stream { app: app.clone(), session: session.clone(), generation, stdout, _child: child })
}
