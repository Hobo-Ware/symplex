//! Polite access to the outside services: paced per host, cached on disk, quiet when the network is down.

use crate::app::App;
use crate::util;
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use serde_json::Value;
use std::time::{Duration, Instant, SystemTime};

/// Services identify clients by this name. It carries no contact address on purpose.
const AGENT: &str = "SymPlex/0.1";
pub const CACHE_LIFE: Duration = Duration::from_secs(30 * 24 * 3600);
const FORCED_CACHE_LIFE: Duration = Duration::from_secs(3600);
const RETRY_DOWN_HOST: Duration = Duration::from_secs(60);
const ATTEMPTS: u32 = 5;
const PICTURE_LIMIT: usize = 20 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub struct Offline;

#[derive(Default)]
pub struct Pace {
    next: Mutex<FxHashMap<String, Instant>>,
    down: Mutex<FxHashMap<String, Instant>>,
}

/// Every Wikimedia site counts against the same limit.
fn group(host: &str) -> &str {
    if ["wikipedia.org", "wikidata.org", "wikimedia.org"].iter().any(|s| host.ends_with(s)) { "wikimedia" } else { host }
}

/// The published or observed limits of each service.
fn interval(host: &str) -> Duration {
    Duration::from_millis(match host {
        h if h.ends_with("wikidata.org") || h.ends_with("wikipedia.org") || h.ends_with("wikimedia.org") => 1500,
        "api.tvmaze.com" => 550,
        "api.trakt.tv" => 610,
        "musicbrainz.org" => 1100,
        "coverartarchive.org" => 500,
        _ => 100,
    })
}

impl Pace {
    /// Holds every request to a service that asked for a pause.
    fn delay(&self, host: &str, wait: Duration) {
        self.next.lock().insert(group(host).to_owned(), Instant::now() + wait);
    }

    fn is_down(&self, host: &str) -> bool {
        self.down.lock().get(host).is_some_and(|t| t.elapsed() < RETRY_DOWN_HOST)
    }

    async fn turn(&self, host: &str) {
        let group = group(host);
        let at = {
            let mut next = self.next.lock();
            let at = next.get(group).copied().unwrap_or_else(Instant::now).max(Instant::now());
            next.insert(group.to_owned(), at + interval(host));
            at
        };
        tokio::time::sleep_until(at.into()).await;
    }
}

pub struct Get<'a> {
    pub url: &'a str,
    pub bearer: Option<&'a str>,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: Option<&'a Value>,
    pub fresh: bool,
}

impl<'a> Get<'a> {
    pub fn url(url: &'a str) -> Get<'a> {
        Get { url, bearer: None, headers: &[], body: None, fresh: false }
    }
}

/// One request at a time per address, so that the second one finds the answer of the first. Addresses share these by their hash.
static ASKING: [tokio::sync::Mutex<()>; 256] = [const { tokio::sync::Mutex::const_new(()) }; 256];

fn kept(file: &std::path::Path, life: Duration) -> Option<Vec<u8>> {
    let age = std::fs::metadata(file).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
    age.filter(|a| *a < life).and_then(|_| std::fs::read(file).ok())
}

/// `Ok(None)` means the service answered that there is no such thing.
pub async fn bytes(app: &App, get: Get<'_>) -> Result<Option<Vec<u8>>, Offline> {
    let body = get.body.map(Value::to_string).unwrap_or_default();
    let key = util::sha1_hex(format!("{}\n{body}", without_key(get.url)));
    let cached = app.dirs.cache.join("Metadata/Http").join(&key);
    let life = if get.fresh { FORCED_CACHE_LIFE } else { CACHE_LIFE };
    if let Some(found) = kept(&cached, life) {
        return Ok((!found.is_empty()).then_some(found));
    }
    let _turn = ASKING[usize::from_str_radix(&key[..2], 16).unwrap_or(0)].lock().await;
    if let Some(found) = kept(&cached, life) {
        return Ok((!found.is_empty()).then_some(found));
    }
    let url = reqwest::Url::parse(get.url).map_err(|_| Offline)?;
    let host = url.host_str().ok_or(Offline)?.to_owned();
    tracing::debug!("fetching {}", without_key(get.url));
    for attempt in 0..ATTEMPTS {
        if app.scan.pace.is_down(&host) {
            return Err(Offline);
        }
        app.scan.pace.turn(&host).await;
        if app.scan.pace.is_down(&host) {
            return Err(Offline);
        }
        let mut request = match get.body {
            Some(b) => app.http.post(url.clone()).json(b),
            None => app.http.get(url.clone()),
        };
        request = request.header(http::header::USER_AGENT, AGENT).header(http::header::ACCEPT, "application/json, image/*");
        if let Some(token) = get.bearer {
            request = request.bearer_auth(token);
        }
        for (name, value) in get.headers {
            request = request.header(*name, *value);
        }
        let Ok(mut reply) = request.send().await else {
            tracing::warn!("cannot reach {host}");
            app.scan.pace.down.lock().insert(host.clone(), Instant::now());
            return Err(Offline);
        };
        let status = reply.status().as_u16();
        if status == 429 || status == 503 {
            let asked = reply.headers().get(http::header::RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
            app.scan.pace.delay(&host, pause(asked, attempt));
            continue;
        }
        if status == 404 || status == 400 {
            write_cache(&cached, &[]);
            return Ok(None);
        }
        let has_key = get.bearer.is_some() || !get.headers.is_empty() || get.url.contains("api_key=");
        if has_key && matches!(status, 401 | 403) {
            tracing::warn!("{host} does not accept the key in Settings, asking the next service");
            return Ok(None);
        }
        if !reply.status().is_success() {
            tracing::warn!("{host} answered {status}");
            return Err(Offline);
        }
        let mut found = Vec::new();
        while let Some(chunk) = reply.chunk().await.map_err(|_| Offline)? {
            if found.len() + chunk.len() > PICTURE_LIMIT {
                return Ok(None);
            }
            found.extend_from_slice(&chunk);
        }
        write_cache(&cached, &found);
        return Ok(Some(found));
    }
    tracing::warn!("{host} stayed too busy to answer");
    app.scan.pace.down.lock().insert(host, Instant::now());
    Err(Offline)
}

/// Some services ask for no pause at all while they still refuse, so each try waits longer.
fn pause(asked: Option<u64>, attempt: u32) -> Duration {
    Duration::from_secs(asked.unwrap_or(5).max(2 << attempt).min(60))
}

fn write_cache(path: &std::path::Path, data: &[u8]) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, data);
}

/// Keeps a user's own key out of the cache file names.
fn without_key(url: &str) -> String {
    url.split('&').filter(|p| !p.starts_with("api_key=")).collect::<Vec<_>>().join("&")
}

pub async fn json(app: &App, get: Get<'_>) -> Result<Option<Value>, Offline> {
    Ok(bytes(app, get).await?.and_then(|b| serde_json::from_slice(&b).ok()))
}

pub fn url(base: &str, pairs: &[(&str, &str)]) -> String {
    let query: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={}", util::url_encode(v))).collect();
    format!("{base}?{}", query.join("&"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_service_gets_more_time_each_try() {
        assert_eq!([0, 1, 2, 3].map(|attempt| pause(Some(0), attempt).as_secs()), [2, 4, 8, 16]);
        assert_eq!((pause(Some(30), 0).as_secs(), pause(Some(900), 0).as_secs(), pause(None, 0).as_secs()), (30, 60, 5));
    }
}
