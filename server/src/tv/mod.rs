//! Live TV and recording: tuners, the programme guide, watching and the recorder.

mod api_dvrs;
mod api_grabbers;
mod api_guide;
mod api_subscriptions;
mod api_watch;
mod config;
mod fetch;
mod guide;
mod live;
mod mapping;
mod naming;
mod record;
mod schedule;
mod stream;
mod tuner;
mod xmltv;

use crate::app::{Activity, Shared};
use crate::el::El;
use crate::http::{Fail, R, Req};
use crate::util;
use config::Config;
use guide::Guide;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::OnceCell;

const GUIDE_AGE: i64 = 12 * 3600;
const GUIDE_CHECK: Duration = Duration::from_secs(600);
const GUIDE_LIMIT: u64 = 512 << 20;
const GUIDE_DOWNLOAD: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct State {
    config: RwLock<Config>,
    loaded: OnceCell<()>,
    guide: OnceLock<Guide>,
    feeds: stream::Feeds,
    lives: live::Lives,
    recorder: record::Recorder,
    /// Guides being read now, by lineup, each with its stop switch.
    loads: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl State {
    fn guide(&self, app: &Shared) -> &Guide {
        self.guide.get_or_init(|| {
            let folder = app.dirs.data.join("Plug-in Support/Databases");
            let _ = std::fs::create_dir_all(&folder);
            Guide::new(folder.join("symplex-epg.db"))
        })
    }
}

/// Reads the saved setup once; every way in waits for it.
async fn ready(app: &Shared) {
    app.tv.loaded.get_or_init(|| async { *app.tv.config.write() = config::load(app).await }).await;
}

/// Whether an address belongs to a guide or tuner the owner added. Those serve logos and stills, often from the home network.
pub async fn is_guide_server(app: &Shared, url: &reqwest::Url) -> bool {
    ready(app).await;
    let config = app.tv.config.read();
    let guides = config.dvrs.iter().flat_map(|d| &d.lineups).filter_map(|l| Some(config::lineup_parts(l)?.0));
    guides.chain(config.devices.iter().map(|d| d.uri.clone())).filter_map(|known| reqwest::Url::parse(&known).ok()).any(|known| is_same_server(&known, url))
}

fn is_same_server(a: &reqwest::Url, b: &reqwest::Url) -> bool {
    matches!(b.scheme(), "http" | "https") && a.origin() == b.origin()
}

/// Everyone watching a channel, as entries of `/status/sessions`.
pub fn watching(app: &Shared) -> Vec<El> {
    api_watch::watching(app)
}

/// Ends one person's live playback. False when the session is not one of these.
pub fn stop_watching(app: &Shared, session: &str, reason: &str) -> bool {
    live::dismiss(app, session, reason)
}

/// Runs the recorder and keeps the guide fresh.
pub fn start(app: &Shared) {
    let app = app.clone();
    tokio::spawn(async move {
        ready(&app).await;
        let mut checked: Option<Instant> = None;
        let mut second = tokio::time::interval(Duration::from_secs(1));
        second.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            second.tick().await;
            if checked.is_none_or(|at| at.elapsed() > GUIDE_CHECK) {
                checked = Some(Instant::now());
                refresh_guides(&app);
            }
            record::tick(&app);
        }
    });
}

fn refresh_guides(app: &Shared) {
    let scheduled = app.prefs.flag("ButlerTaskRefreshEpgGuides");
    let lineups = app.tv.config.read().lineups();
    for lineup in lineups {
        let stale = match app.tv.guide(app).loaded_at(&lineup) {
            None => true,
            Some(at) => {
                let changed = config::lineup_parts(&lineup).filter(|p| !fetch::is_web(&p.0));
                let written = changed.and_then(|p| std::fs::metadata(p.0).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok());
                scheduled && (util::now() - at > GUIDE_AGE || written.is_some_and(|w| w.as_secs() as i64 > at))
            }
        };
        if stale {
            load_guide(app, &lineup);
        }
    }
}

/// The entry under `/activities` while a guide is read.
struct Loading {
    app: Shared,
    lineup: String,
    uuid: String,
}

impl Drop for Loading {
    fn drop(&mut self) {
        self.app.tv.loads.lock().remove(&self.lineup);
        self.app.activities.lock().retain(|a| a.uuid != self.uuid);
    }
}

/// Fetches and stores one lineup's guide, unless that is already happening.
fn load_guide(app: &Shared, lineup: &str) -> Option<tokio::task::JoinHandle<()>> {
    let (source, title) = config::lineup_parts(lineup)?;
    let cancelled = {
        let mut loads = app.tv.loads.lock();
        if loads.contains_key(lineup) {
            return None;
        }
        loads.entry(lineup.to_owned()).or_default().clone()
    };
    let loading = Loading { app: app.clone(), lineup: lineup.to_owned(), uuid: uuid::Uuid::new_v4().to_string() };
    app.activities.lock().push(Activity {
        uuid: loading.uuid.clone(),
        kind: "provider.epg.load",
        title: format!("Reading the guide {title}"),
        subtitle: String::new(),
        progress: 0,
        cancellable: true,
        section: None,
        cancelled: cancelled.clone(),
    });
    let (app, lineup) = (app.clone(), lineup.to_owned());
    Some(tokio::spawn(async move {
        let _loading = loading;
        let file = app.dirs.cache.join(format!("guide-{}.xmltv", util::random_token(12)));
        let started = Instant::now();
        let outcome = match fetch::to_file(&source, &file, GUIDE_LIMIT, GUIDE_DOWNLOAD).await {
            Ok(_) => {
                let (app, lineup, file) = (app.clone(), lineup.clone(), file.clone());
                let parse = move || app.tv.guide(&app).load(&lineup, &file, &|| cancelled.load(Ordering::Relaxed));
                tokio::task::spawn_blocking(parse).await.unwrap_or_else(|e| Err(e.to_string()))
            }
            Err(why) => Err(why),
        };
        let _ = tokio::fs::remove_file(&file).await;
        match outcome {
            Ok((channels, programmes)) => {
                tracing::info!("guide read: {channels} channels, {programmes} programmes in {:?}", started.elapsed());
                map_channels(&app);
                record::follow(&app);
                record::changed(&app);
            }
            Err(why) => tracing::warn!("the guide from {} could not be read: {why}", fetch::redacted(&source)),
        }
    }))
}

/// Assigns guide channels to tuner channels, except where the owner has done so.
fn map_channels(app: &Shared) {
    let guide = app.tv.guide(app);
    let mut config = app.tv.config.write();
    let config = &mut *config;
    for dvr in &config.dvrs {
        let stations: Vec<guide::Station> = dvr.lineups.iter().flat_map(|l| guide.stations(l)).collect();
        if stations.is_empty() {
            continue;
        }
        for device in config.devices.iter_mut().filter(|d| d.dvr == dvr.id && !d.prefs.contains_key("mappedByOwner")) {
            let mapping = mapping::automatic(&device.channels, &stations);
            if mapping != device.mapping {
                device.mapping = mapping;
                config::save_device(app, device);
            }
        }
    }
}

/// Guide providers listed under `/media/providers`, one per DVR.
pub fn providers(app: &Shared) -> Vec<El> {
    api_guide::providers(app)
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> Option<R> {
    Some(match path {
        ["livetv", "epg", "languages"] => return None,
        ["livetv", rest @ ..] => {
            ready(app).await;
            match rest {
                ["epg", rest @ ..] => api_guide::epg(app, req, rest).await,
                ["dvrs", dvr, "channels", channel, "tune"] if req.method == http::Method::POST => api_watch::tune(app, req, dvr, channel).await,
                ["dvrs", rest @ ..] => api_dvrs::route(app, req, rest).await,
                ["sessions", rest @ ..] => api_watch::sessions(app, req, rest).await,
                _ => Err(Fail::MISSING),
            }
        }
        ["media", "grabbers", rest @ ..] => {
            ready(app).await;
            api_grabbers::route(app, req, rest).await
        }
        ["media", "subscriptions", rest @ ..] => {
            ready(app).await;
            api_subscriptions::route(app, req, rest)
        }
        [provider, rest @ ..] if provider.starts_with(api_guide::PROVIDER) => {
            ready(app).await;
            api_guide::provider(app, req, provider, rest)
        }
        ["video" | "music", ":", "transcode", "universal", rest @ ..] => return api_watch::universal(app, req, rest).await,
        [":", "timeline"] => return api_watch::timeline(app, req),
        _ => return None,
    })
}

/// The number in a path segment that names something of Live TV.
fn number(text: &str) -> Result<u32, Fail> {
    text.parse().map_err(|_| Fail::MISSING)
}

/// Query values given as `name[key]=value`.
fn bracketed(req: &Req, name: &str) -> config::Map {
    let prefix = format!("{name}[");
    req.query.iter().filter_map(|(k, v)| Some((k.strip_prefix(&prefix)?.strip_suffix(']')?.to_owned(), v.clone()))).collect()
}

/// Every query value that is not addressed to the server itself.
fn plain_values(req: &Req) -> config::Map {
    req.query.iter().filter(|(k, _)| !k.starts_with("X-Plex-") && k != "Accept").cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_guides_own_server_counts() {
        let same = |a: &str, b: &str| is_same_server(&a.parse().unwrap(), &b.parse().unwrap());
        assert!(same("http://10.0.0.5:8080/guide.xml", "http://10.0.0.5:8080/logos/1.png"));
        assert!(!same("http://10.0.0.5:8080/guide.xml", "http://10.0.0.5/admin"));
        assert!(!same("http://10.0.0.5:8080/guide.xml", "http://10.0.0.6:8080/a.png"));
        assert!(!same("file:///guide.xml", "file:///etc/passwd"));
    }
}
