//! `/livetv/dvrs/...`: a DVR joins tuners to a guide.

use super::api_grabbers::device_el;
use super::config::{self, Dvr};
use super::{load_guide, map_channels, number, plain_values, record};
use crate::app::Shared;
use crate::el::El;
use crate::http::{Fail, R, Req, empty};
use http::Method;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Setup waits this long for a guide, so a small one is there when the answer is.
const WAIT_FOR_GUIDE: Duration = Duration::from_secs(20);

/// Name, type, default, label, summary and choices of each DVR preference.
pub const SETTINGS: [(&str, &str, &str, &str, &str, &str); 5] = [
    ("minVideoQuality", "int", "0", "Resolution", "Lowest resolution a channel needs for new recordings.", "0:Prefer HD|720:HD only"),
    ("recordPartials", "bool", "true", "Keep partial recordings", "Keep a recording that lacks part of the programme.", ""),
    ("startOffsetMinutes", "int", "0", "Start early", "Minutes to record before the programme.", ""),
    ("endOffsetMinutes", "int", "0", "End late", "Minutes to record after the programme.", ""),
    ("onlyNewAirings", "int", "0", "Airings", "Whether repeats are recorded.", "0:New and Repeat Airings|1:New Airings Only"),
];

fn title_of(dvr: &Dvr) -> String {
    dvr.lineups.first().and_then(|l| config::lineup_parts(l)).map(|p| p.1).unwrap_or_default()
}

fn settings(dvr: &Dvr) -> Vec<El> {
    SETTINGS
        .iter()
        .map(|(id, kind, default, label, summary, choices)| {
            let value = dvr.prefs.get(*id).map_or(*default, String::as_str).to_owned();
            El::new("Setting")
                .a("id", *id)
                .a("label", *label)
                .a("summary", *summary)
                .a("type", *kind)
                .a("default", *default)
                .a("value", value)
                .a("hidden", false)
                .a("advanced", false)
                .a("group", "")
                .non_empty("enumValues", choices)
        })
        .collect()
}

fn dvr_el(app: &Shared, dvr: &Dvr, admin: bool) -> El {
    let config = app.tv.config.read();
    let mut el = El::new("Dvr")
        .a("key", dvr.id.to_string())
        .a("uuid", dvr.uuid.clone())
        .a("language", dvr.language.clone())
        .a("lineupTitle", title_of(dvr))
        .a("epgIdentifier", format!("{}:{}", config::XMLTV, dvr.id));
    if admin {
        el = el.opt("lineup", dvr.lineups.first().cloned());
    }
    if let Some(at) = dvr.lineups.first().and_then(|l| app.tv.guide(app).loaded_at(l)) {
        el = el.a("refreshedAt", at);
    }
    el.add_list("Device", config.devices.iter().filter(|d| d.dvr == dvr.id).map(|d| device_el(app, d, admin)).collect());
    if admin {
        el.add_list("Lineup", dvr.lineups.iter().map(|l| El::new("Lineup").a("id", l.clone())).collect());
        el.add_list("Setting", settings(dvr));
    }
    el
}

fn answer(app: &Shared, req: &Req, id: u32) -> R {
    let dvr = app.tv.config.read().dvr(id).cloned().ok_or(Fail::MISSING)?;
    req.list(El::container(), "Dvr", vec![dvr_el(app, &dvr, req.user.admin)])
}

fn refused(req: &Req, why: &'static str) -> R {
    req.reply(El::container().a("size", 0).a("message", why).a("status", -1))
}

/// A tuner named by its `device://` address or its number.
fn device_id(app: &Shared, name: &str) -> Option<u32> {
    app.tv.config.read().devices.iter().find(|d| d.uuid == name || d.id.to_string() == name || d.key == name).map(|d| d.id)
}

async fn load(app: &Shared, lineup: &str) {
    if let Some(loading) = load_guide(app, lineup) {
        let _ = tokio::time::timeout(WAIT_FOR_GUIDE, loading).await;
    }
}

async fn create(app: &Shared, req: &Req) -> R {
    let lineups: Vec<String> = req.all("lineup").filter(|l| !l.is_empty()).map(str::to_owned).collect();
    let devices: Vec<&str> = req.all("device").chain(req.all("device[]")).filter(|d| !d.is_empty()).collect();
    if lineups.is_empty() || devices.is_empty() {
        return Err(Fail::BAD);
    }
    let Some(devices) = devices.iter().map(|d| device_id(app, d)).collect::<Option<Vec<u32>>>() else {
        return refused(req, "The device does not exist");
    };
    if lineups.iter().any(|l| config::lineup_parts(l).is_none()) {
        return refused(req, "The lineup is not an XMLTV guide");
    }
    let id = {
        let mut config = app.tv.config.write();
        let dvr = config.add_dvr(Dvr {
            uuid: uuid::Uuid::new_v4().to_string(),
            language: req.get("language").filter(|l| !l.is_empty()).unwrap_or("eng").to_owned(),
            lineups: lineups.clone(),
            ..Default::default()
        });
        config::save_dvr(app, &dvr);
        for d in config.devices.iter_mut().filter(|d| devices.contains(&d.id)) {
            d.dvr = dvr.id;
            config::save_device(app, d);
        }
        dvr.id
    };
    for lineup in &lineups {
        load(app, lineup).await;
    }
    map_channels(app);
    record::changed(app);
    answer(app, req, id)
}

/// Drops the guides no DVR refers to any more.
fn forget_unused(app: &Shared, lineups: &[String]) {
    let used = app.tv.config.read().lineups();
    for lineup in lineups.iter().filter(|l| !used.contains(l)) {
        if let Some(cancelled) = app.tv.loads.lock().get(lineup) {
            cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let (app, lineup) = (app.clone(), lineup.clone());
        tokio::task::spawn_blocking(move || app.tv.guide(&app).forget(&lineup));
    }
}

fn delete(app: &Shared, id: u32) -> R {
    let lineups = {
        let mut config = app.tv.config.write();
        let lineups = config.dvr(id).ok_or(Fail::MISSING)?.lineups.clone();
        config.dvrs.retain(|d| d.id != id);
        config::delete_resource(app, id);
        for d in config.devices.iter_mut().filter(|d| d.dvr == id) {
            d.dvr = 0;
            config::save_device(app, d);
        }
        lineups
    };
    forget_unused(app, &lineups);
    record::changed(app);
    empty()
}

fn change(app: &Shared, id: u32, f: impl FnOnce(&mut Dvr)) -> Result<(), Fail> {
    let mut config = app.tv.config.write();
    let dvr = config.dvrs.iter_mut().find(|d| d.id == id).ok_or(Fail::MISSING)?;
    f(dvr);
    config::save_dvr(app, dvr);
    Ok(())
}

fn attach(app: &Shared, req: &Req, id: u32, device: &str, joined: bool) -> R {
    app.tv.config.read().dvr(id).ok_or(Fail::MISSING)?;
    let device = device_id(app, device).ok_or(Fail::MISSING)?;
    {
        let mut config = app.tv.config.write();
        for d in config.devices.iter_mut().filter(|d| d.id == device) {
            d.dvr = if joined { id } else { 0 };
            config::save_device(app, d);
        }
    }
    map_channels(app);
    record::changed(app);
    answer(app, req, id)
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> R {
    let get = req.method == Method::GET;
    let post = req.method == Method::POST;
    let put = req.method == Method::PUT;
    let remove = req.method == Method::DELETE;
    match path {
        [] if get => {
            let dvrs = app.tv.config.read().dvrs.clone();
            if dvrs.is_empty() {
                return req.reply(El::container().a("size", 0));
            }
            req.list(El::container(), "Dvr", dvrs.iter().map(|d| dvr_el(app, d, req.user.admin)).collect())
        }
        [id] if get => answer(app, req, number(id)?),
        _ => {
            req.admin()?;
            match path {
                [] if post => create(app, req).await,
                [id] if remove => delete(app, number(id)?),
                [id, "devices", device] if put => attach(app, req, number(id)?, device, true),
                [id, "devices", device] if remove => attach(app, req, number(id)?, device, false),
                [id, "lineups"] if put => {
                    let lineup = req.need("lineup")?.to_owned();
                    if config::lineup_parts(&lineup).is_none() {
                        return refused(req, "The lineup is not an XMLTV guide");
                    }
                    let id = number(id)?;
                    change(app, id, |d| {
                        if !d.lineups.contains(&lineup) {
                            d.lineups.push(lineup.clone());
                        }
                    })?;
                    load(app, &lineup).await;
                    map_channels(app);
                    record::changed(app);
                    answer(app, req, id)
                }
                [id, "lineups"] if remove => {
                    let lineup = req.need("lineup")?.to_owned();
                    let id = number(id)?;
                    change(app, id, |d| d.lineups.retain(|l| *l != lineup))?;
                    forget_unused(app, std::slice::from_ref(&lineup));
                    record::changed(app);
                    answer(app, req, id)
                }
                [id, "prefs"] if put => {
                    let values = plain_values(req);
                    let id = number(id)?;
                    change(app, id, |d| d.prefs.extend(values))?;
                    answer(app, req, id)
                }
                [id, "reloadGuide"] if post => {
                    let dvr = app.tv.config.read().dvr(number(id)?).cloned().ok_or(Fail::MISSING)?;
                    for lineup in &dvr.lineups {
                        load_guide(app, lineup);
                    }
                    empty()
                }
                [id, "reloadGuide"] if remove => {
                    let dvr = app.tv.config.read().dvr(number(id)?).cloned().ok_or(Fail::MISSING)?;
                    let loads = app.tv.loads.lock();
                    for stop in dvr.lineups.iter().filter_map(|l| loads.get(l)) {
                        stop.store(true, Ordering::Relaxed);
                    }
                    empty()
                }
                _ => Err(Fail::MISSING),
            }
        }
    }
}
