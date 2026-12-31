//! One connection to a tuner per channel, shared by everyone watching or recording it.

use super::config::Device;
use super::{fetch, tuner};
use crate::app::Shared;
use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;
use parking_lot::Mutex;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::sync::broadcast;
use tokio::task::AbortHandle;

/// MPEG transport stream packets are this long and start with this byte.
const PACKET: usize = 188;
const SYNC: u8 = 0x47;
/// A source silent for this long is connected to again.
const SILENCE: Duration = Duration::from_secs(10);
const RECONNECT_AFTER: Duration = Duration::from_secs(2);
/// Chunks a slow reader may fall behind by before it loses some.
const BACKLOG: usize = 2048;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Purpose {
    Viewing,
    Recording,
}

/// One way to receive a wanted channel.
#[derive(Clone)]
pub struct Source {
    pub device: u32,
    pub tuners: u32,
    pub channel: String,
    pub url: String,
}

impl Source {
    pub fn of(device: &Device, channel: &str) -> Option<Source> {
        let found = device.channel(channel).filter(|_| device.enabled)?;
        Some(Source { device: device.id, tuners: device.tuner_count(), channel: found.identifier.clone(), url: found.url.clone() })
    }
}

pub struct Feed {
    pub device: u32,
    pub channel: String,
    sender: broadcast::Sender<Bytes>,
    holders: Mutex<Vec<(u64, Purpose)>>,
    task: Mutex<Option<AbortHandle>>,
    /// Set when a recording took this tuner from its viewers.
    pub preempted: AtomicBool,
    problem: Mutex<String>,
}

impl Feed {
    pub fn problem(&self) -> String {
        self.problem.lock().clone()
    }

    fn close(&self) {
        if let Some(task) = self.task.lock().take() {
            task.abort();
        }
    }
}

#[derive(Default)]
pub struct Feeds {
    all: Mutex<Vec<Arc<Feed>>>,
    next: AtomicU64,
}

/// A share of a feed. The tuner is free again when the last one is dropped.
pub struct Lease {
    app: Shared,
    pub feed: Arc<Feed>,
    id: u64,
}

impl Lease {
    pub fn listen(&self) -> broadcast::Receiver<Bytes> {
        self.feed.sender.subscribe()
    }

    pub fn lost(&self) -> bool {
        self.feed.preempted.load(Ordering::Relaxed)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut all = self.app.tv.feeds.all.lock();
        let unused = {
            let mut holders = self.feed.holders.lock();
            holders.retain(|h| h.0 != self.id);
            holders.is_empty()
        };
        if unused {
            all.retain(|f| !Arc::ptr_eq(f, &self.feed));
            self.feed.close();
        }
    }
}

/// Tuners of one device now in use.
pub fn busy(app: &Shared, device: u32) -> usize {
    app.tv.feeds.all.lock().iter().filter(|f| f.device == device).count()
}

fn join(app: &Shared, feed: &Arc<Feed>, purpose: Purpose) -> Lease {
    let id = app.tv.feeds.next.fetch_add(1, Ordering::Relaxed);
    feed.holders.lock().push((id, purpose));
    Lease { app: app.clone(), feed: feed.clone(), id }
}

/// A share of a running feed for one of the sources, or a new feed on a free tuner. A recording may take a tuner that only has viewers.
pub fn acquire(app: &Shared, sources: &[Source], purpose: Purpose) -> Option<Lease> {
    let mut all = app.tv.feeds.all.lock();
    for s in sources {
        if let Some(feed) = all.iter().find(|f| f.device == s.device && f.channel == s.channel) {
            return Some(join(app, feed, purpose));
        }
    }
    let free = sources.iter().find(|s| all.iter().filter(|f| f.device == s.device).count() < s.tuners as usize);
    let chosen = free.or_else(|| {
        if purpose != Purpose::Recording {
            return None;
        }
        sources.iter().find(|s| {
            let watched = |f: &Arc<Feed>| f.device == s.device && f.holders.lock().iter().all(|h| h.1 == Purpose::Viewing);
            let Some(at) = all.iter().position(watched) else { return false };
            let victim = all.remove(at);
            victim.preempted.store(true, Ordering::Relaxed);
            victim.close();
            true
        })
    })?;
    let feed = Arc::new(Feed {
        device: chosen.device,
        channel: chosen.channel.clone(),
        sender: broadcast::channel(BACKLOG).0,
        holders: Mutex::default(),
        task: Mutex::default(),
        preempted: AtomicBool::new(false),
        problem: Mutex::default(),
    });
    let lease = join(app, &feed, purpose);
    let running = tokio::spawn(keep_reading(feed.clone(), chosen.url.clone()));
    *feed.task.lock() = Some(running.abort_handle());
    all.push(feed);
    Some(lease)
}

async fn keep_reading(feed: Arc<Feed>, url: String) {
    let mut converted = !fetch::is_web(&url);
    loop {
        let outcome = if converted { through_ffmpeg(&feed, &url).await } else { direct(&feed, &url).await };
        match outcome {
            Err(Problem::NotTransport) if !converted => {
                converted = true;
                continue;
            }
            Err(Problem::Failed(why)) => {
                tracing::warn!("tuner stream of channel {} from {}: {why}", feed.channel, fetch::redacted(&url));
                *feed.problem.lock() = why;
            }
            _ => {}
        }
        tokio::time::sleep(RECONNECT_AFTER).await;
    }
}

enum Problem {
    /// An HLS playlist or another container, which has to be rewrapped first.
    NotTransport,
    Failed(String),
}

/// Cuts a byte stream into whole packets, finding the first packet boundary.
#[derive(Default)]
struct Packets {
    held: BytesMut,
    aligned: bool,
}

impl Packets {
    fn push(&mut self, chunk: &[u8]) -> Option<Bytes> {
        self.held.extend_from_slice(chunk);
        if !self.aligned {
            let start = (0..self.held.len().saturating_sub(PACKET * 2)).find(|&i| [0, PACKET, PACKET * 2].iter().all(|o| self.held[i + o] == SYNC));
            match start {
                Some(at) => {
                    let _ = self.held.split_to(at);
                    self.aligned = true;
                }
                None => {
                    let keep = self.held.len().min(PACKET * 3);
                    let _ = self.held.split_to(self.held.len() - keep);
                    return None;
                }
            }
        }
        let whole = self.held.len() / PACKET * PACKET;
        (whole > 0).then(|| self.held.split_to(whole).freeze())
    }
}

async fn direct(feed: &Feed, url: &str) -> Result<(), Problem> {
    let failed = |e: reqwest::Error| Problem::Failed(e.without_url().to_string());
    let reply = tokio::time::timeout(SILENCE, fetch::CLIENT.get(url).send()).await.map_err(|_| Problem::Failed("no answer".into()))?.map_err(failed)?;
    let reply = reply.error_for_status().map_err(failed)?;
    let kind = reply.headers().get(http::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    if kind.contains("mpegurl") || kind.contains("dash+xml") {
        return Err(Problem::NotTransport);
    }
    let mut body = reply.bytes_stream();
    let mut packets = Packets::default();
    let (mut first, mut unmatched) = (true, 0usize);
    loop {
        let chunk = match tokio::time::timeout(SILENCE, body.next()).await {
            Err(_) => return Err(Problem::Failed("the stream went silent".into())),
            Ok(None) => return Err(Problem::Failed("the stream ended".into())),
            Ok(Some(chunk)) => chunk.map_err(failed)?,
        };
        if std::mem::take(&mut first) && chunk.starts_with(b"#EXTM3U") {
            return Err(Problem::NotTransport);
        }
        match packets.push(&chunk) {
            Some(whole) => {
                feed.problem.lock().clear();
                let _ = feed.sender.send(whole);
            }
            None if !packets.aligned => {
                unmatched += chunk.len();
                if unmatched > 1 << 20 {
                    return Err(Problem::NotTransport);
                }
            }
            None => {}
        }
    }
}

async fn through_ffmpeg(feed: &Feed, url: &str) -> Result<(), Problem> {
    if !tuner::may_stream(url) {
        return Err(Problem::Failed("this kind of address is not allowed".into()));
    }
    // The list keeps a playlist from naming files or other local inputs.
    let protocols = "http,https,tcp,tls,crypto,udp,rtp,rtsp,hls,httpproxy";
    // RTSP is not a plain protocol to ffmpeg and takes its own name for the same limit.
    let timeout = if url.starts_with("rtsp:") { "-timeout" } else { "-rw_timeout" };
    let mut child = tokio::process::Command::new(&*crate::play::FFMPEG)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-protocol_whitelist", protocols, timeout, "10000000", "-i"])
        .arg(url)
        .args(["-map", "0:v?", "-map", "0:a?", "-c", "copy", "-f", "mpegts", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| Problem::Failed(e.to_string()))?;
    let mut out = child.stdout.take().ok_or_else(|| Problem::Failed("no output".into()))?;
    let mut packets = Packets::default();
    let mut chunk = vec![0; 64 * 1024];
    loop {
        match tokio::time::timeout(SILENCE * 2, out.read(&mut chunk)).await {
            Ok(Ok(n @ 1..)) => {
                if let Some(whole) = packets.push(&chunk[..n]) {
                    feed.problem.lock().clear();
                    let _ = feed.sender.send(whole);
                }
            }
            _ => return Err(Problem::Failed("the stream could not be read".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_are_found_and_kept_whole() {
        let mut stream = vec![SYNC, 1, 2];
        for _ in 0..4 {
            let mut p = vec![0u8; PACKET];
            p[0] = SYNC;
            stream.extend(p);
        }
        let mut packets = Packets::default();
        assert_eq!(packets.push(&stream[..100]), None);
        let out = packets.push(&stream[100..600]).unwrap();
        assert_eq!((out.len(), out[0]), (PACKET * 3, SYNC));
        assert_eq!(packets.push(&stream[600..]).unwrap().len(), PACKET);
    }
}
