//! `/media/grabbers/...`: tuners and what is being recorded from them.

use super::config::{self, Device, Grab, Status};
use super::{api_subscriptions, bracketed, number, plain_values, record, stream, tuner};
use crate::app::Shared;
use crate::el::El;
use crate::http::{Fail, R, Req, empty};
use crate::util;
use http::Method;

const LONGEST_SCAN: std::time::Duration = std::time::Duration::from_secs(600);

const BUILT_IN: [(&str, &str, &str); 4] =
    [("HDHomerun", "hdhomerun", "livetv"), ("Stream", "stream", "stream"), ("Download", "download", "download"), ("Remote", "tunerservice", "livetv")];

pub fn mappings(device: &Device) -> Vec<El> {
    device
        .channels
        .iter()
        .filter_map(|c| {
            let station = device.mapping.get(&c.identifier)?;
            let enabled = if device.disabled.contains(&c.identifier) { "0" } else { "1" };
            Some(
                El::new("ChannelMapping")
                    .a("channelKey", station.clone())
                    .a("deviceIdentifier", c.identifier.clone())
                    .a("enabled", enabled)
                    .a("lineupIdentifier", station.clone()),
            )
        })
        .collect()
}

/// Tuner addresses often carry a provider's password, so only the administrator sees them.
pub fn device_el(app: &Shared, device: &Device, admin: bool) -> El {
    let busy = stream::busy(app, device.id);
    let mut el = El::new("Device")
        .a("key", device.id.to_string())
        .a("lastSeenAt", device.last_seen)
        .a("make", device.make.clone())
        .a("model", device.model.clone())
        .a("modelNumber", device.model_number.clone())
        .a("protocol", "livetv")
        .non_empty("sources", &device.sources)
        .a("state", if device.enabled { "1" } else { "0" })
        .a("status", if busy > 0 { "2" } else { "1" })
        .a("title", if device.title.is_empty() { device.model.clone() } else { device.title.clone() })
        .a("tuners", device.tuner_count().to_string())
        .a("uuid", device.uuid.clone());
    if admin {
        el = el.a("uri", device.uri.clone());
    }
    el.add_list("ChannelMapping", mappings(device));
    el
}

fn one(app: &Shared, req: &Req, id: u32) -> R {
    let config = app.tv.config.read();
    let device = config.device(id).ok_or(Fail::MISSING)?;
    req.list(El::container(), "Device", vec![device_el(app, device, req.user.admin)])
}

fn change(app: &Shared, id: u32, f: impl FnOnce(&mut Device)) -> Result<(), Fail> {
    let mut config = app.tv.config.write();
    let device = config.devices.iter_mut().find(|d| d.id == id).ok_or(Fail::MISSING)?;
    f(device);
    config::save_device(app, device);
    drop(config);
    record::changed(app);
    Ok(())
}

fn keep(device: &mut Device, found: tuner::Found) {
    device.grabber = found.grabber.into();
    device.uri = found.uri;
    device.uuid = format!("device://{}/{}", found.grabber, found.id);
    device.key = found.id;
    device.make = found.make;
    device.model = found.model;
    device.model_number = found.model_number;
    device.tuners = found.tuners;
    device.sources = found.sources;
    // A tuner in the middle of a scan or a playlist served half way answers with nothing.
    if !found.channels.is_empty() {
        device.channels = found.channels;
    }
    device.last_seen = util::now();
}

/// Adds the tuner at an address, or updates what is known about it.
async fn add(app: &Shared, req: &Req) -> R {
    let uri = req.get("uri").filter(|u| !u.trim().is_empty()).ok_or(Fail::BAD)?;
    let found = tuner::identify(uri).await.map_err(|why| {
        tracing::warn!("no tuner found: {why}");
        Fail::MISSING
    })?;
    let id = {
        let mut config = app.tv.config.write();
        let uuid = format!("device://{}/{}", found.grabber, found.id);
        match config.devices.iter_mut().find(|d| d.uuid == uuid) {
            Some(known) => {
                keep(known, found);
                config::save_device(app, known);
                known.id
            }
            None => {
                let mut device = Device { enabled: true, ..Default::default() };
                keep(&mut device, found);
                let device = config.add_device(device);
                config::save_device(app, &device);
                device.id
            }
        }
    };
    super::map_channels(app);
    record::changed(app);
    one(app, req, id)
}

/// Reads an added tuner's channel list again.
async fn refresh(app: &Shared, id: u32) -> Result<(), Fail> {
    let uri = app.tv.config.read().device(id).map(|d| d.uri.clone()).ok_or(Fail::MISSING)?;
    match tuner::identify(&uri).await {
        Ok(found) => change(app, id, |d| keep(d, found))?,
        Err(why) => tracing::warn!("a tuner did not answer: {why}"),
    }
    super::map_channels(app);
    Ok(())
}

async fn scan(app: &Shared, req: &Req, id: u32) -> R {
    let (uri, hdhomerun) = app.tv.config.read().device(id).map(|d| (d.uri.clone(), d.grabber == tuner::HDHOMERUN)).ok_or(Fail::MISSING)?;
    let start = req.method == Method::POST;
    if hdhomerun {
        if let Err(why) = tuner::scan(&uri, start, req.get("source")).await {
            return req.reply(El::container().a("size", 0).a("message", why).a("status", -1));
        }
    }
    if start {
        if hdhomerun && tuner::scanning(&uri).await {
            let app = app.clone();
            // The channel list is only complete once the tuner has finished looking.
            tokio::spawn(async move {
                let began = std::time::Instant::now();
                while tuner::scanning(&uri).await && began.elapsed() < LONGEST_SCAN {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
                let _ = refresh(&app, id).await;
            });
        } else {
            refresh(app, id).await?;
        }
    }
    req.reply(El::container().a("message", "").a("size", 0).a("status", 0))
}

/// `channelMapping[device]=station` and `channelsEnabled=a,b`.
fn channelmap(app: &Shared, req: &Req, id: u32) -> R {
    let mut mapping = bracketed(req, "channelMapping");
    mapping.extend(bracketed(req, "channelMappingByKey"));
    let enabled: Option<Vec<&str>> = req.get("channelsEnabled").map(|_| req.all("channelsEnabled").flat_map(|v| v.split(',')).map(str::trim).collect());
    change(app, id, |d| {
        if !mapping.is_empty() {
            d.prefs.insert("mappedByOwner".into(), "1".into());
            for (channel, station) in mapping {
                if station.is_empty() {
                    d.mapping.remove(&channel);
                } else if d.channel(&channel).is_some() {
                    d.mapping.insert(channel, station);
                }
            }
        }
        if let Some(enabled) = enabled {
            d.disabled = d.channels.iter().map(|c| c.identifier.clone()).filter(|c| !enabled.contains(&c.as_str())).collect();
        }
    })?;
    one(app, req, id)
}

fn channels(app: &Shared, req: &Req, id: u32) -> R {
    let config = app.tv.config.read();
    let device = config.device(id).ok_or(Fail::MISSING)?;
    let list = device
        .channels
        .iter()
        .map(|c| El::new("DeviceChannel").a("drm", c.drm).a("hd", c.hd).a("identifier", c.identifier.clone()).a("key", c.identifier.clone()).a("name", c.name.clone()))
        .collect();
    req.list(El::container(), "DeviceChannel", list)
}

/// Stops a recording, or keeps a coming showing from being recorded.
fn cancel(app: &Shared, id: &str) -> R {
    let running = app.tv.config.read().grabs.iter().find(|g| g.uuid == id).map(|g| (g.id, g.status));
    if let Some((grab, status)) = running {
        if status == Status::InProgress {
            record::cancel(app, grab);
        }
        return empty();
    }
    let showing = record::scheduled(app).iter().find(|s| !s.active && api_subscriptions::showing_id(s) == id).cloned().ok_or(Fail::MISSING)?;
    let grab = Grab {
        uuid: id.to_owned(),
        subscription: showing.subscription,
        status: Status::Cancelled,
        airing: showing.airing,
        begin: showing.begin,
        end: showing.end,
        created_at: util::now(),
        ..Default::default()
    };
    let mut config = app.tv.config.write();
    let grab = config.add_grab(grab);
    config::save_grab(app, &grab);
    drop(config);
    record::changed(app);
    empty()
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> R {
    let get = req.method == Method::GET;
    let post = req.method == Method::POST;
    let put = req.method == Method::PUT;
    let delete = req.method == Method::DELETE;
    if path.is_empty() && get {
        let protocol = req.get("protocol").filter(|p| !p.is_empty());
        let list = BUILT_IN
            .iter()
            .filter(|g| protocol.is_none_or(|p| p == g.2))
            .map(|(t, id, p)| El::new("MediaGrabber").a("title", *t).a("identifier", format!("tv.plex.grabbers.{id}")).a("protocol", *p));
        return req.list(El::container(), "MediaGrabber", list.collect());
    }
    // Apps ask for the tuners at start-up whoever is signed in, and one without rights gets an empty list.
    if path == ["devices"] && get && !req.user.admin {
        return req.reply(El::container().a("size", 0));
    }
    req.admin()?;
    match path {
        ["devices"] if get => {
            let list = app.tv.config.read().devices.iter().map(|d| device_el(app, d, true)).collect::<Vec<_>>();
            req.list(El::container(), "Device", list)
        }
        ["devices"] if post => add(app, req).await,
        // Tuners are added by address, so there is nothing to search the network for; the known ones are asked again.
        ["devices", "discover"] if post => {
            let known: Vec<u32> = app.tv.config.read().devices.iter().map(|d| d.id).collect();
            for id in known {
                refresh(app, id).await?;
            }
            let list = app.tv.config.read().devices.iter().map(|d| device_el(app, d, true)).collect::<Vec<_>>();
            req.list(El::container(), "Device", list)
        }
        ["devices", id] if get => one(app, req, number(id)?),
        ["devices", id] if put => {
            let enabled = req.get("enabled").map(|v| matches!(v, "1" | "true"));
            let title = req.get("title").map(str::to_owned);
            change(app, number(id)?, |d| {
                d.enabled = enabled.unwrap_or(d.enabled);
                d.title = title.unwrap_or_else(|| d.title.clone());
            })?;
            one(app, req, number(id)?)
        }
        ["devices", id] if delete => {
            let id = number(id)?;
            {
                let mut config = app.tv.config.write();
                config.device(id).ok_or(Fail::MISSING)?;
                config.devices.retain(|d| d.id != id);
                config::delete_resource(app, id);
            }
            record::changed(app);
            req.reply(El::container().a("message", "").a("size", 0).a("status", 0))
        }
        ["devices", id, "channelmap"] if put => channelmap(app, req, number(id)?),
        ["devices", id, "channels"] if get => channels(app, req, number(id)?),
        ["devices", id, "prefs"] if put => {
            let values = plain_values(req);
            change(app, number(id)?, |d| d.prefs.extend(values))?;
            empty()
        }
        ["devices", id, "scan"] if post || delete => scan(app, req, number(id)?).await,
        ["operations", id] if delete => cancel(app, id),
        _ => Err(Fail::MISSING),
    }
}
