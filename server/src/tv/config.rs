//! What the owner set up: tuners, DVRs, recording rules and recordings. Rows live in Plex's own tables.

use super::guide::{Airing, Guide, Station};
use super::tuner::Channel;
use crate::app::Shared;
use crate::util;
use rusqlite::{Transaction, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The `type` column of `media_provider_resources`.
const DVR_ROW: i64 = 1;
const DEVICE_ROW: i64 = 2;
/// Finished and cancelled recordings remembered so the same episode is not recorded twice.
const MOST_HISTORY: usize = 2000;

pub const XMLTV: &str = "tv.plex.providers.epg.xmltv";
const LINEUP_PREFIX: &str = "lineup://tv.plex.providers.epg.xmltv/";

pub type Map = BTreeMap<String, String>;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Device {
    pub id: u32,
    /// The DVR it belongs to; 0 while it has none.
    pub dvr: u32,
    pub grabber: String,
    pub uri: String,
    pub uuid: String,
    pub key: String,
    pub make: String,
    pub model: String,
    pub model_number: String,
    pub tuners: u32,
    pub sources: String,
    pub title: String,
    pub enabled: bool,
    pub last_seen: i64,
    pub channels: Vec<Channel>,
    /// Device channel to guide channel, for those the owner or the automatic match assigned.
    pub mapping: Map,
    pub disabled: BTreeSet<String>,
    pub prefs: Map,
}

impl Device {
    pub fn tuner_count(&self) -> u32 {
        self.prefs.get("tuners").and_then(|t| t.parse().ok()).filter(|t| (1..=64).contains(t)).unwrap_or(self.tuners.max(1))
    }

    pub fn channel(&self, identifier: &str) -> Option<&Channel> {
        self.channels.iter().find(|c| c.identifier == identifier)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Dvr {
    pub id: u32,
    pub uuid: String,
    pub language: String,
    pub lineups: Vec<String>,
    pub prefs: Map,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Subscription {
    pub id: u32,
    /// Smaller comes first and wins a clash.
    pub order: f64,
    /// Plex's type number: 1 film, 2 show, 3 season, 4 episode.
    pub kind: u8,
    pub section: u32,
    pub location: u32,
    pub created_at: i64,
    pub title: String,
    pub hints: Map,
    pub params: Map,
    pub prefs: Map,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    InProgress,
    Complete,
    Cancelled,
    Error,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Grab {
    pub id: u32,
    pub uuid: String,
    pub subscription: u32,
    pub status: Status,
    pub error: String,
    pub airing: Airing,
    pub device: u32,
    pub channel: String,
    pub channel_name: String,
    /// The planned recording window, padding included.
    pub begin: i64,
    pub end: i64,
    pub section: u32,
    pub location: u32,
    /// The file being written, or the finished one, as the library writes paths.
    pub file: String,
    pub size: u64,
    pub partial: bool,
    pub created_at: i64,
    /// Set once nothing more will be written; true when the owner cancelled it.
    pub ended: Option<bool>,
}

#[derive(Default)]
pub struct Config {
    pub dvrs: Vec<Dvr>,
    pub devices: Vec<Device>,
    pub subscriptions: Vec<Subscription>,
    pub grabs: Vec<Grab>,
    last_resource: u32,
    last_subscription: u32,
    last_grab: u32,
}

/// A channel a DVR offers: where it is tuned and what the guide calls it.
#[derive(Clone, Debug)]
pub struct Listed {
    pub device: u32,
    pub channel: Channel,
    pub lineup: String,
    pub station: Option<Station>,
}

impl Listed {
    /// The identifier clients tune and ask the guide for.
    pub fn key(&self) -> String {
        self.station.as_ref().map_or_else(|| format!("device-{}-{}", self.device, self.channel.identifier), |s| s.id.clone())
    }

    pub fn title(&self) -> String {
        if !self.channel.name.is_empty() {
            return self.channel.name.clone();
        }
        self.station.as_ref().and_then(|s| s.names.first().cloned()).unwrap_or_else(|| self.channel.identifier.clone())
    }

    pub fn logo(&self) -> Option<String> {
        let guide = self.station.as_ref().map(|s| s.icon.clone()).filter(|i| !i.is_empty());
        guide.or_else(|| (!self.channel.logo.is_empty()).then(|| self.channel.logo.clone()))
    }
}

impl Config {
    pub fn dvr(&self, id: u32) -> Option<&Dvr> {
        self.dvrs.iter().find(|d| d.id == id)
    }

    pub fn device(&self, id: u32) -> Option<&Device> {
        self.devices.iter().find(|d| d.id == id)
    }

    pub fn lineups(&self) -> Vec<String> {
        let mut all: Vec<String> = self.dvrs.iter().flat_map(|d| d.lineups.iter().cloned()).collect();
        all.sort();
        all.dedup();
        all
    }

    /// Every enabled channel of a DVR, or of all of them, in device order.
    pub fn listed(&self, guide: &Guide, dvr: Option<u32>) -> Vec<Listed> {
        let mut out = Vec::new();
        for d in self.dvrs.iter().filter(|d| dvr.is_none_or(|id| id == d.id)) {
            let stations: Vec<(String, Station)> = d.lineups.iter().flat_map(|l| guide.stations(l).into_iter().map(move |s| (l.clone(), s))).collect();
            let by_id: std::collections::HashMap<&str, &(String, Station)> = stations.iter().rev().map(|s| (s.1.id.as_str(), s)).collect();
            for device in self.devices.iter().filter(|x| x.dvr == d.id && x.enabled) {
                for channel in device.channels.iter().filter(|c| !device.disabled.contains(&c.identifier) && !c.drm) {
                    let station = device.mapping.get(&channel.identifier).and_then(|id| by_id.get(id.as_str()));
                    out.push(Listed {
                        device: device.id,
                        channel: channel.clone(),
                        lineup: station.map_or_else(String::new, |s| s.0.clone()),
                        station: station.map(|s| s.1.clone()),
                    });
                }
            }
        }
        out
    }

    pub fn add_device(&mut self, mut device: Device) -> Device {
        self.last_resource += 1;
        device.id = self.last_resource;
        self.devices.push(device.clone());
        device
    }

    pub fn add_dvr(&mut self, mut dvr: Dvr) -> Dvr {
        self.last_resource += 1;
        dvr.id = self.last_resource;
        self.dvrs.push(dvr.clone());
        dvr
    }

    pub fn add_subscription(&mut self, mut s: Subscription) -> Subscription {
        self.last_subscription += 1;
        s.id = self.last_subscription;
        s.order = self.subscriptions.iter().map(|x| x.order).fold(0.0, f64::max) + 1000.0;
        self.subscriptions.push(s.clone());
        s
    }

    pub fn add_grab(&mut self, mut g: Grab) -> Grab {
        self.last_grab += 1;
        g.id = self.last_grab;
        self.grabs.push(g.clone());
        g
    }

    /// Recording rules from the most to the least important.
    pub fn ranked(&self) -> Vec<&Subscription> {
        let mut all: Vec<&Subscription> = self.subscriptions.iter().collect();
        all.sort_by(|a, b| a.order.total_cmp(&b.order).then(a.id.cmp(&b.id)));
        all
    }
}

/// `lineup://tv.plex.providers.epg.xmltv/<address>#<title>`, or the bare address of a guide.
pub fn lineup_parts(lineup: &str) -> Option<(String, String)> {
    let rest = lineup.strip_prefix(LINEUP_PREFIX).unwrap_or(lineup);
    let decoded = if rest.contains("://") || rest.starts_with('/') { rest.to_owned() } else { util::url_decode(rest) };
    let (source, title) = match decoded.rsplit_once('#') {
        Some((s, t)) => (s.to_owned(), t.to_owned()),
        None => (decoded, "XMLTV Guide".to_owned()),
    };
    (super::fetch::is_web(&source) || source.starts_with('/')).then_some((source, title))
}

#[cfg(test)]
fn lineup_uri(source: &str, title: &str) -> String {
    format!("{LINEUP_PREFIX}{}#{title}", util::url_encode(source))
}

fn pack<T: Serialize>(value: &T) -> String {
    serde_json::json!({ "symplex": value }).to_string()
}

/// Rows that another program wrote have no `symplex` entry and are left alone.
fn unpack<T: DeserializeOwned>(text: Option<String>) -> Option<T> {
    let mut whole: serde_json::Value = serde_json::from_str(&text?).ok()?;
    serde_json::from_value(whole.get_mut("symplex")?.take()).ok()
}

fn highest(t: &Transaction, table: &str) -> rusqlite::Result<u32> {
    t.query_row(&format!("SELECT ifnull(max(id), 0) FROM {table}"), [], |r| r.get(0))
}

fn rows<T: DeserializeOwned>(t: &Transaction, sql: &str) -> rusqlite::Result<Vec<T>> {
    let mut q = t.prepare(sql)?;
    let found = q.query_map([], |r| r.get::<_, Option<String>>(0))?;
    Ok(found.filter_map(|r| r.ok().and_then(unpack)).collect())
}

fn read(t: &Transaction) -> rusqlite::Result<Config> {
    Ok(Config {
        dvrs: rows(t, &format!("SELECT extra_data FROM media_provider_resources WHERE type={DVR_ROW} ORDER BY id"))?,
        devices: rows(t, &format!("SELECT extra_data FROM media_provider_resources WHERE type={DEVICE_ROW} ORDER BY id"))?,
        subscriptions: rows(t, "SELECT extra_data FROM media_subscriptions ORDER BY id")?,
        grabs: rows(t, "SELECT extra_data FROM media_grabs ORDER BY id")?,
        last_resource: highest(t, "media_provider_resources")?,
        last_subscription: highest(t, "media_subscriptions")?,
        last_grab: highest(t, "media_grabs")?,
    })
}

pub async fn load(app: &Shared) -> Config {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.store.db.run(move |t| {
        let _ = tx.send(read(t)?);
        Ok(())
    });
    rx.await.unwrap_or_default()
}

pub fn save_dvr(app: &Shared, d: &Dvr) {
    let (id, uri, uuid, data) = (d.id, d.lineups.first().cloned().unwrap_or_default(), d.uuid.clone(), pack(d));
    app.store.db.run(move |t| {
        t.execute(
            "INSERT OR REPLACE INTO media_provider_resources (id, parent_id, type, identifier, protocol, uri, uuid, extra_data, created_at, updated_at)
             VALUES (?1, NULL, ?2, ?3, 'livetv', ?4, ?5, ?6, ifnull((SELECT created_at FROM media_provider_resources WHERE id=?1), ?7), ?7)",
            params![id, DVR_ROW, XMLTV, uri, uuid, data, util::now()],
        )
        .map(|_| ())
    });
}

pub fn save_device(app: &Shared, d: &Device) {
    let (id, parent, grabber, uri, uuid, seen, data) = (d.id, d.dvr, d.grabber.clone(), d.uri.clone(), d.uuid.clone(), d.last_seen, pack(d));
    app.store.db.run(move |t| {
        t.execute(
            "INSERT OR REPLACE INTO media_provider_resources (id, parent_id, type, identifier, protocol, uri, uuid, extra_data, last_seen_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'livetv', ?5, ?6, ?7, ?8, ifnull((SELECT created_at FROM media_provider_resources WHERE id=?1), ?9), ?9)",
            params![id, parent, DEVICE_ROW, grabber, uri, uuid, data, seen, util::now()],
        )
        .map(|_| ())
    });
}

pub fn delete_resource(app: &Shared, id: u32) {
    app.store.db.run(move |t| t.execute("DELETE FROM media_provider_resources WHERE id=?1", [id]).map(|_| ()));
}

pub fn save_subscription(app: &Shared, s: &Subscription) {
    let (id, order, kind, section, location, created, data) = (s.id, s.order, s.kind, s.section, s.location, s.created_at, pack(s));
    app.store.db.run(move |t| {
        t.execute(
            "INSERT OR REPLACE INTO media_subscriptions (id, \"order\", metadata_type, target_library_section_id, target_section_location_id, extra_data,
             created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, order, kind, section, location, data, created, util::now()],
        )
        .map(|_| ())
    });
}

pub fn delete_subscription(app: &Shared, id: u32) {
    app.store.db.run(move |t| t.execute("DELETE FROM media_subscriptions WHERE id=?1", [id]).map(|_| ()));
}

pub fn save_grab(app: &Shared, g: &Grab) {
    let (id, uuid, status, sub, created, data) = (g.id, g.uuid.clone(), g.status as i64, g.subscription, g.created_at, pack(g));
    app.store.db.run(move |t| {
        t.execute(
            "INSERT OR REPLACE INTO media_grabs (id, uuid, status, error, media_subscription_id, extra_data, created_at, updated_at)
             VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, ?7)",
            params![id, uuid, status, sub, data, created, util::now()],
        )
        .map(|_| ())
    });
}

/// Drops the oldest finished recordings from memory and the database; the files stay.
pub fn trim_history(app: &Shared, config: &mut Config) {
    let finished = config.grabs.iter().filter(|g| g.status != Status::InProgress).count();
    let mut excess = finished.saturating_sub(MOST_HISTORY);
    let mut gone = Vec::new();
    config.grabs.retain(|g| {
        let drop = excess > 0 && g.status != Status::InProgress;
        if drop {
            excess -= 1;
            gone.push(g.id);
        }
        !drop
    });
    for id in gone {
        app.store.db.run(move |t| t.execute("DELETE FROM media_grabs WHERE id=?1", [id]).map(|_| ()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lineup_addresses_in_both_forms() {
        let want = Some(("http://h/g.xml?a=1+2".to_owned(), "My Guide".to_owned()));
        assert_eq!(lineup_parts(&lineup_uri("http://h/g.xml?a=1+2", "My Guide")), want);
        assert_eq!(lineup_parts("lineup://tv.plex.providers.epg.xmltv/http://h/g.xml?a=1+2#My Guide"), want);
        assert_eq!(lineup_parts("/srv/g.xml.gz"), Some(("/srv/g.xml.gz".into(), "XMLTV Guide".into())));
        assert_eq!(lineup_parts("lineup://tv.plex.providers.epg.onconnect/USA-X"), None);
        assert_eq!(lineup_parts("ftp://h/g.xml"), None);
    }

    #[test]
    fn foreign_rows_are_skipped() {
        assert!(unpack::<Dvr>(Some("{\"at:x\":\"1\"}".into())).is_none());
        assert_eq!(unpack::<Dvr>(Some(pack(&Dvr { id: 3, ..Default::default() }))).unwrap().id, 3);
    }
}
