//! `/downloadQueue`: files converted ahead of time for players that keep a copy.

use super::engine::{self, BurnSource};
use super::{ask, burn, command, decide::Protocol, files, reply, tonemap, universal};
use crate::app::Shared;
use crate::el::El;
use crate::http::{Fail, R, Req, User};
use crate::model::Id;
use bytes::Bytes;
use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use parking_lot::Mutex;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tokio::io::AsyncReadExt;
use tokio::sync::Semaphore;

/// Marks a request as being for a kept file.
pub const PATH: &str = "/downloadQueue";
/// Per account: queues, and files waiting or kept across them.
const MOST_QUEUES: usize = 8;
const MOST_ITEMS: usize = 500;
/// What a client is told to wait before asking again for a file that is not ready.
const RETRY_SECONDS: &str = "10";

/// Downloads are converted one at a time so they do not starve playback.
static WORKER: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(1));

#[derive(Debug, Clone, Copy, PartialEq)]
enum Status {
    Waiting,
    Processing,
    Available,
    Error,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Waiting => "waiting",
            Status::Processing => "processing",
            Status::Available => "available",
            Status::Error => "error",
        }
    }
}

/// What the client asked for, kept so the same decision can be made again.
#[derive(Clone)]
struct Order {
    query: Vec<(String, String)>,
    headers: HeaderMap,
    user: User,
    peer: IpAddr,
}

impl Order {
    fn request(&self, id: u32, wants_json: bool) -> Req {
        let mut query = self.query.clone();
        query.push(("protocol".into(), "http".into()));
        query.push(("session".into(), format!("download-{id}")));
        Req {
            method: Method::GET,
            path: PATH.into(),
            segments: Vec::new(),
            query,
            headers: self.headers.clone(),
            body: Bytes::new(),
            peer: self.peer,
            user: self.user.clone(),
            wants_json,
            shows_files: false,
        }
    }
}

struct Entry {
    id: u32,
    key: String,
    order: Order,
    status: Status,
    error: Option<&'static str>,
    file: Option<PathBuf>,
    /// Raised on every restart so that an overtaken conversion cannot report over the new one.
    attempt: u32,
}

struct Queue {
    id: u32,
    account: Id,
    client: String,
    entries: Vec<Entry>,
}

impl Queue {
    fn status(&self) -> &'static str {
        let any = |s: Status| self.entries.iter().any(|e| e.status == s);
        if any(Status::Processing) {
            "processing"
        } else if any(Status::Waiting) {
            "waiting"
        } else if any(Status::Error) {
            "error"
        } else {
            "done"
        }
    }
}

#[derive(Default)]
struct Inner {
    queues: Vec<Queue>,
    last_queue: u32,
    last_item: u32,
}

#[derive(Default)]
pub struct Downloads(Mutex<Inner>);

impl Inner {
    fn queue(&mut self, req: &Req, id: u32) -> Result<&mut Queue, Fail> {
        self.queues.iter_mut().find(|q| q.id == id && (q.account == req.user.id || req.user.admin)).ok_or(Fail::MISSING)
    }
}

fn folder(app: &Shared) -> PathBuf {
    app.dirs.cache.join("Downloads")
}

/// Queues live in memory, so files from an earlier run belong to nobody.
pub fn clear(app: &Shared) {
    let _ = std::fs::remove_dir_all(folder(app));
}

fn queue_reply(req: &Req, queue: &Queue) -> R {
    let el = El::new("DownloadQueue").a("id", i64::from(queue.id)).a("status", queue.status()).a("itemCount", queue.entries.len());
    req.list(El::container(), "DownloadQueue", vec![el])
}

pub fn create(app: &Shared, req: &Req) -> R {
    let client = req.client();
    let mut inner = app.play.downloads.0.lock();
    let Inner { queues, last_queue, .. } = &mut *inner;
    let found = queues.iter().position(|q| q.account == req.user.id && q.client == client);
    let index = match found {
        Some(index) => index,
        None => {
            let own = queues.iter().filter(|q| q.account == req.user.id).count();
            if let Some(oldest) = queues.iter().position(|q| q.account == req.user.id).filter(|_| own >= MOST_QUEUES) {
                for path in queues.remove(oldest).entries.into_iter().filter_map(|e| e.file) {
                    discard(app, &path);
                }
            }
            *last_queue += 1;
            queues.push(Queue { id: *last_queue, account: req.user.id, client, entries: Vec::new() });
            queues.len() - 1
        }
    };
    queue_reply(req, &queues[index])
}

pub fn show(app: &Shared, req: &Req, queue: u32) -> R {
    queue_reply(req, app.play.downloads.0.lock().queue(req, queue)?)
}

/// Decides what an entry needs and either marks it ready or starts converting it.
fn begin(app: &Shared, queue: u32, id: u32) {
    let Some((order, attempt)) = with_entry(app, queue, id, |e| (e.order.clone(), e.attempt)) else { return };
    let req = order.request(id, true);
    let asked = match ask::ask(app, &req, Protocol::Http, false) {
        Ok(asked) => asked,
        Err(_) => return settle(app, queue, id, attempt, Err("this item cannot be found")),
    };
    if asked.decision.direct_refusal.is_none() {
        let path = app.real_path(&asked.source.part.file);
        let ready = if path.is_file() { Ok(path) } else { Err("the file is not on disk") };
        return settle(app, queue, id, attempt, ready);
    }
    if asked.decision.conversion.is_none() {
        return settle(app, queue, id, attempt, Err("this item cannot be converted for this player"));
    }
    let app = app.clone();
    tokio::spawn(async move {
        let Ok(_turn) = WORKER.acquire().await else { return };
        if with_entry(&app, queue, id, |e| e.attempt == attempt).is_none_or(|current| !current) {
            return;
        }
        with_entry(&app, queue, id, |e| e.status = Status::Processing);
        let made = convert(&app, &req, &asked, queue, id, attempt).await;
        settle(&app, queue, id, attempt, made.map_err(|_| "the conversion failed"));
    });
}

fn with_entry<T>(app: &Shared, queue: u32, id: u32, f: impl FnOnce(&mut Entry) -> T) -> Option<T> {
    let mut inner = app.play.downloads.0.lock();
    inner.queues.iter_mut().find(|q| q.id == queue)?.entries.iter_mut().find(|e| e.id == id).map(f)
}

fn settle(app: &Shared, queue: u32, id: u32, attempt: u32, made: Result<PathBuf, &'static str>) {
    let kept = with_entry(app, queue, id, |e| {
        if e.attempt != attempt {
            return false;
        }
        (e.status, e.file, e.error) = match &made {
            Ok(path) => (Status::Available, Some(path.clone()), None),
            Err(why) => (Status::Error, None, Some(*why)),
        };
        true
    });
    if kept != Some(true) {
        if let Ok(path) = made {
            discard(app, &path);
        }
    }
}

/// Removes a file this queue made. Direct plays point at the library itself and stay.
fn discard(app: &Shared, path: &Path) {
    if path.starts_with(folder(app)) {
        let _ = std::fs::remove_file(path);
    }
}

async fn convert(app: &Shared, req: &Req, asked: &ask::Asked, queue: u32, id: u32, attempt: u32) -> Result<PathBuf, Fail> {
    let spec = universal::spec(app, req, asked).await?;
    let dir = folder(app);
    let work = dir.join(format!("work-{id}-{attempt}"));
    tokio::fs::create_dir_all(&work).await?;
    let out = dir.join(format!("{id}-{attempt}.{}", spec.conversion.container));
    let burn = match &spec.burn {
        None => None,
        Some(BurnSource::Picture { file, index }) => Some(command::Burn::Picture { file: file.clone(), index: *index }),
        Some(BurnSource::Text(track)) => Some(command::Burn::Text { list: burn::write_list(track, &work, &work, 0.0)? }),
    };
    let job = command::Job {
        input: &spec.input,
        video_start: spec.video_start,
        keyframes: spec.keyframes.as_deref(),
        conversion: &spec.conversion,
        burn: burn.as_ref(),
        encoding: &spec.encoding,
    };
    if spec.conversion.video.as_ref().is_some_and(|v| v.tone_map) {
        tokio::fs::write(work.join("tonemap.cube"), tonemap::cube(spec.hlg)).await?;
    }
    let mut child = engine::spawn(&command::download(&job, &out), &work)?;
    let mut errors = child.stderr.take();
    let mut closing = app.play.closing.subscribe();
    let mut log = Vec::new();
    let finished = async {
        if let Some(errors) = &mut errors {
            let mut chunk = [0; 4096];
            while let Ok(n @ 1..) = errors.read(&mut chunk).await {
                log.extend_from_slice(&chunk[..n]);
                let extra = log.len().saturating_sub(4096);
                log.drain(..extra);
            }
        }
        child.wait().await
    };
    let overtaken = async {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            if with_entry(app, queue, id, |e| e.attempt != attempt).unwrap_or(true) {
                break;
            }
        }
    };
    let status = tokio::select! {
        status = finished => status.ok(),
        _ = overtaken => None,
        _ = async { let _ = closing.wait_for(|c| *c).await; } => None,
    };
    let _ = child.start_kill();
    let _ = tokio::fs::remove_dir_all(&work).await;
    if status.is_some_and(|s| s.success()) {
        return Ok(out);
    }
    tracing::warn!("download conversion failed: {}", String::from_utf8_lossy(&log).trim());
    let _ = tokio::fs::remove_file(&out).await;
    Err(Fail::BROKEN)
}

fn key_of(text: &str) -> Option<String> {
    let text = text.trim();
    (ask::item_id(text).is_some() && text.starts_with("/library/metadata/")).then(|| text.to_owned())
}

pub fn add(app: &Shared, req: &Req, queue: u32) -> R {
    let keys: Vec<String> = req.all("keys").flat_map(|v| v.split(',')).filter(|k| !k.is_empty()).map(|k| key_of(k).ok_or(Fail::BAD)).collect::<Result<_, _>>()?;
    if keys.is_empty() {
        return Err(Fail::BAD);
    }
    {
        let lib = app.store.lib.read();
        for key in &keys {
            let item = ask::item_id(key).and_then(|id| lib.items.get(&id));
            item.filter(|i| crate::edit::may_see(&lib, i, &req.user) && !i.media.is_empty()).ok_or(Fail::MISSING)?;
        }
    }
    let mut added = Vec::new();
    {
        let mut inner = app.play.downloads.0.lock();
        let mut next = inner.last_item;
        let held: usize = inner.queues.iter().filter(|q| q.account == req.user.id).map(|q| q.entries.len()).sum();
        let found = inner.queue(req, queue)?;
        if held + keys.len() > MOST_ITEMS {
            return Err(Fail::BAD);
        }
        for key in keys {
            if let Some(known) = found.entries.iter().find(|e| e.key == key && e.status != Status::Error) {
                added.push((key, known.id, false));
                continue;
            }
            next += 1;
            let mut query: Vec<(String, String)> = req.query.iter().filter(|(k, _)| k != "keys" && k != "path" && k != "X-Plex-Token").cloned().collect();
            query.push(("path".into(), key.clone()));
            let order = Order { query, headers: req.headers.clone(), user: req.user.clone(), peer: req.peer };
            found.entries.push(Entry { id: next, key: key.clone(), order, status: Status::Waiting, error: None, file: None, attempt: 0 });
            added.push((key, next, true));
        }
        inner.last_item = next;
    }
    for (_, id, new) in &added {
        if *new {
            begin(app, queue, *id);
        }
    }
    let list = added.into_iter().map(|(key, id, _)| El::new("AddedQueueItems").a("key", key).a("id", i64::from(id))).collect();
    req.list(El::container(), "AddedQueueItems", list)
}

fn numbers(text: &str) -> Result<Vec<u32>, Fail> {
    text.split(',').map(|n| n.parse().map_err(|_| Fail::MISSING)).collect()
}

pub fn items(app: &Shared, req: &Req, queue: u32, wanted: Option<&str>) -> R {
    let wanted = wanted.map(numbers).transpose()?;
    let mut inner = app.play.downloads.0.lock();
    let found = inner.queue(req, queue)?;
    let list: Vec<El> = found
        .entries
        .iter()
        .filter(|e| wanted.as_ref().is_none_or(|w| w.contains(&e.id)))
        .map(|e| {
            let el = El::new("DownloadQueueItem").a("id", i64::from(e.id)).a("queueId", i64::from(queue)).a("key", e.key.clone());
            el.a("status", e.status.name()).opt("error", e.error)
        })
        .collect();
    if wanted.is_some() && list.is_empty() {
        return Err(Fail::MISSING);
    }
    req.list(El::container(), "DownloadQueueItem", list)
}

pub fn remove(app: &Shared, req: &Req, queue: u32, wanted: &str) -> R {
    let wanted = numbers(wanted)?;
    let mut inner = app.play.downloads.0.lock();
    let found = inner.queue(req, queue)?;
    found.entries.retain(|e| {
        let keep = !wanted.contains(&e.id);
        if let (false, Some(path)) = (keep, &e.file) {
            discard(app, path);
        }
        keep
    });
    crate::http::empty()
}

pub fn restart(app: &Shared, req: &Req, queue: u32, wanted: &str) -> R {
    let wanted = numbers(wanted)?;
    let restarted: Vec<u32> = {
        let mut inner = app.play.downloads.0.lock();
        let found = inner.queue(req, queue)?;
        let entries = found.entries.iter_mut().filter(|e| wanted.contains(&e.id));
        entries
            .map(|e| {
                if let Some(path) = e.file.take() {
                    discard(app, &path);
                }
                (e.status, e.error, e.attempt) = (Status::Waiting, None, e.attempt + 1);
                e.id
            })
            .collect()
    };
    if restarted.is_empty() {
        return Err(Fail::MISSING);
    }
    for id in restarted {
        begin(app, queue, id);
    }
    crate::http::empty()
}

fn entry_of<T>(app: &Shared, req: &Req, queue: u32, id: &str, f: impl FnOnce(&Entry) -> T) -> Result<T, Fail> {
    let id: u32 = id.parse().map_err(|_| Fail::MISSING)?;
    let mut inner = app.play.downloads.0.lock();
    let found = inner.queue(req, queue)?;
    found.entries.iter().find(|e| e.id == id).map(f).ok_or(Fail::MISSING)
}

pub fn decision(app: &Shared, req: &Req, queue: u32, id: &str) -> R {
    let (order, number) = entry_of(app, req, queue, id, |e| (e.order.clone(), e.id))?;
    let order_request = order.request(number, req.wants_json);
    let asked = ask::ask(app, &order_request, Protocol::Http, false).map_err(|_| Fail::BAD)?;
    reply::decision(app, &order_request, &asked)
}

pub async fn media(app: &Shared, req: &Req, queue: u32, id: &str) -> R {
    let (status, file, key) = entry_of(app, req, queue, id, |e| (e.status, e.file.clone(), e.key.clone()))?;
    let Some(path) = file else {
        if status == Status::Error {
            return Err(Fail::MISSING);
        }
        let mut response = req.reply_status(StatusCode::SERVICE_UNAVAILABLE, El::container())?;
        response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static(RETRY_SECONDS));
        return Ok(response);
    };
    let title = {
        let lib = app.store.lib.read();
        ask::item_id(&key).and_then(|i| lib.items.get(&i)).map(|i| i.title.to_string()).unwrap_or_default()
    };
    let extension = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    files::send(req, &path, files::content_type(&path), Some(&format!("{title}.{extension}"))).await
}
