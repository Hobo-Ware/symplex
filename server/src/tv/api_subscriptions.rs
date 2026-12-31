//! `/media/subscriptions/...`: the recording rules and what they are about to record.

use super::api_guide::{programme, provider_name};
use super::config::{self, Listed, Grab, Map, Status, Subscription};
use super::guide::{self, Airing};
use super::record::{self, Scheduled};
use super::{api_dvrs, bracketed, number, tuner};
use crate::app::Shared;
use crate::el::El;
use crate::http::{Fail, R, Req, empty};
use crate::model::{Id, kind};
use crate::util;
use http::{Method, StatusCode};
use std::collections::HashMap;

const OUR_GUID: &str = "tv.plex.xmltv://";

/// Plex refuses a server with no account. SymPlex lets one in once its owner has set a DVR up, which Plex could not.
fn gate(app: &Shared) -> Result<(), Fail> {
    if app.is_claimed() || !app.tv.config.read().dvrs.is_empty() { Ok(()) } else { Err(Fail::DENIED) }
}

pub fn showing_id(s: &Scheduled) -> String {
    util::sha1_hex(format!("{}|{}|{}", s.subscription, s.airing.guid, s.airing.start))
}

/// The channels and tuners as they are now, read once per answer however many recordings it lists.
struct Known {
    listed: Vec<Listed>,
    /// DVR and grabber of each device.
    devices: HashMap<u32, (u32, String)>,
}

impl Known {
    fn of(app: &Shared) -> Known {
        let config = app.tv.config.read();
        Known { listed: config.listed(app.tv.guide(app), None), devices: config.devices.iter().map(|d| (d.id, (d.dvr, d.grabber.clone()))).collect() }
    }
}

struct Operation<'a> {
    subscription: u32,
    id: String,
    status: &'static str,
    airing: &'a Airing,
    tuner: Option<(u32, &'a str)>,
    percent: f64,
    size: u64,
    message: &'a str,
}

fn operation(known: &Known, o: Operation, now: i64) -> El {
    let (device, channel) = o.tuner.unwrap_or((0, ""));
    let (dvr, grabber) = known.devices.get(&device).map_or((0, tuner::HDHOMERUN), |d| (d.0, d.1.as_str()));
    let found = known.listed.iter().enumerate().find(|(_, l)| l.device == device && l.channel.identifier == channel);
    El::new("MediaGrabOperation")
        .a("mediaSubscriptionID", o.subscription)
        .a("id", o.id.clone())
        .a("key", format!("/media/grabbers/operations/{}", o.id))
        .a("grabberIdentifier", grabber.to_owned())
        .a("grabberProtocol", "livetv")
        .a("status", o.status)
        .a("percent", o.percent)
        .a("currentSize", o.size)
        .non_empty("message", o.message)
        .json_object("Metadata", programme(&provider_name(dvr), o.airing, found, now))
}

fn of_grab(known: &Known, g: &Grab, now: i64) -> El {
    let status = match g.status {
        Status::InProgress => "inprogress",
        Status::Complete => "complete",
        Status::Cancelled => "cancelled",
        Status::Error => "error",
    };
    let percent = match g.status {
        Status::InProgress => ((now - g.begin) * 100 / (g.end - g.begin).max(1)).clamp(0, 100) as f64,
        Status::Complete => 100.0,
        _ => 0.0,
    };
    let o = Operation {
        subscription: g.subscription,
        id: g.uuid.clone(),
        status,
        airing: &g.airing,
        tuner: Some((g.device, &g.channel)),
        percent,
        size: g.size,
        message: if g.partial && g.status != Status::InProgress && g.error.is_empty() { "Part of the programme is missing." } else { &g.error },
    };
    operation(known, o, now)
}

fn of_showing(known: &Known, s: &Scheduled, now: i64) -> El {
    let o = Operation {
        subscription: s.subscription,
        id: showing_id(s),
        status: if s.tuner.is_some() { "scheduled" } else { "inactive" },
        airing: &s.airing,
        tuner: s.tuner.as_ref().map(|t| (t.0, t.1.as_str())),
        percent: 0.0,
        size: 0,
        message: if s.tuner.is_some() { "" } else { "Every tuner is taken by a recording with a higher priority." },
    };
    operation(known, o, now)
}

/// Recordings under way and to come, of one rule or of all, with past ones when `history` is asked for.
fn operations(app: &Shared, known: &Known, rule: Option<u32>, history: bool) -> Vec<El> {
    let now = util::now();
    let plan = record::scheduled(app);
    let grabs: Vec<Grab> = app
        .tv
        .config
        .read()
        .grabs
        .iter()
        .filter(|g| rule.is_none_or(|r| g.subscription == r) && (history || g.status == Status::InProgress))
        .cloned()
        .collect();
    let mut out: Vec<El> = grabs.iter().map(|g| of_grab(known, g, now)).collect();
    out.extend(plan.iter().filter(|s| !s.active && rule.is_none_or(|r| s.subscription == r)).map(|s| of_showing(known, s, now)));
    out
}

fn hints_el(rule: &Subscription) -> El {
    let tag = if matches!(rule.kind, 2 | 3) { "Directory" } else { "Video" };
    let mut el = El::new(tag).a("type", kind::name(rule.kind));
    for (name, value) in &rule.hints {
        if name != "type" {
            el.push(name.clone(), value.clone());
        }
    }
    el
}

fn settings(rule: &Subscription) -> Vec<El> {
    let extra = [
        ("lineupChannel", "text", "", "Channel to record from", "Record from this channel only.", ""),
        ("startTimeslot", "int", "-1", "Time of day", "Record only the showing at this time of day.", ""),
    ];
    api_dvrs::SETTINGS
        .iter()
        .chain(&extra)
        .map(|(id, kind, default, label, summary, choices)| {
            El::new("Setting")
                .a("id", *id)
                .a("label", *label)
                .a("summary", *summary)
                .a("type", *kind)
                .a("default", *default)
                .a("value", rule.prefs.get(*id).map_or(*default, String::as_str).to_owned())
                .a("hidden", false)
                .a("advanced", false)
                .a("group", "")
                .non_empty("enumValues", choices)
        })
        .collect()
}

fn rule_el(app: &Shared, rule: &Subscription, known: Option<&Known>) -> El {
    let (section, path) = {
        let lib = app.store.lib.read();
        let section = lib.section(rule.section);
        let location = section.and_then(|s| s.locations.iter().find(|l| l.id == rule.location).or_else(|| s.locations.first()));
        (section.map_or_else(String::new, |s| s.name.to_string()), location.map_or_else(String::new, |l| l.path.to_string()))
    };
    let (mut size, mut duration) = (0, 0);
    for g in app.tv.config.read().grabs.iter().filter(|g| g.subscription == rule.id && g.status == Status::Complete) {
        size += g.size;
        duration += (g.airing.stop - g.airing.start) * 1000;
    }
    let repeats = if record::switch(&rule.prefs, "onlyNewAirings", false) { "New Airings Only" } else { "New and Repeat Airings" };
    let mut el = El::new("MediaSubscription")
        .a("key", rule.id.to_string())
        .a("type", rule.kind)
        .a("targetLibrarySectionID", rule.section)
        .a("targetSectionLocationID", rule.location)
        .a("createdAt", rule.created_at)
        .a("title", rule.title.clone())
        .a("airingsType", repeats)
        .a("librarySectionTitle", section)
        .a("locationPath", path)
        .a("storageTotal", size)
        .a("durationTotal", duration);
    let hints = hints_el(rule);
    el.add_list(if hints.tag == "Video" { "Video" } else { "Directory" }, vec![hints]);
    el.add_list("Setting", settings(rule));
    if let Some(known) = known {
        el.add_list("MediaGrabOperation", operations(app, known, Some(rule.id), true));
    }
    el
}

fn found(app: &Shared, id: u32) -> Result<Subscription, Fail> {
    app.tv.config.read().subscriptions.iter().find(|r| r.id == id).cloned().ok_or(Fail::MISSING)
}

fn answer(app: &Shared, req: &Req, id: u32, grabs: bool) -> R {
    let rule = found(app, id)?;
    req.list(El::container(), "MediaSubscription", vec![rule_el(app, &rule, grabs.then(|| Known::of(app)).as_ref())])
}

/// The library and folder recordings of this kind go to.
fn target(app: &Shared, req: &Req, rule_kind: u8) -> Result<(Id, Id), Fail> {
    let wanted = if rule_kind == 1 { kind::MOVIE } else { kind::SHOW };
    let lib = app.store.lib.read();
    let section = match req.num::<Id>("targetLibrarySectionID") {
        Some(id) => lib.section(id).filter(|s| s.kind == wanted),
        None => lib.sections.iter().find(|s| s.kind == wanted && !s.locations.is_empty()),
    }
    .filter(|s| req.user.can_see(s.id))
    .ok_or(Fail::BAD)?;
    let location = match req.num::<Id>("targetSectionLocationID") {
        Some(id) => section.locations.iter().find(|l| l.id == id),
        None => section.locations.first(),
    };
    Ok((section.id, location.ok_or(Fail::BAD)?.id))
}

/// The guide's name for what the hints describe.
fn guid_of(app: &Shared, rule_kind: u8, hints: &Map) -> Option<String> {
    let given = ["guid", "ratingKey"].iter().filter_map(|k| hints.get(*k)).map(|v| util::path_decode(v)).find(|v| v.starts_with(OUR_GUID));
    if matches!(rule_kind, 2 | 3) {
        return match given {
            Some(g) if g.starts_with("tv.plex.xmltv://show/") => Some(g),
            // An episode stands for its show.
            Some(g) => app.tv.guide(app).find(&g).map(|a| a.show_guid).filter(|g| !g.is_empty()),
            None => hints.get("grandparentTitle").or_else(|| hints.get("title")).filter(|t| !t.is_empty()).map(|t| guide::show_guid(t)),
        };
    }
    given.filter(|g| !g.starts_with("tv.plex.xmltv://show/"))
}

fn create(app: &Shared, req: &Req) -> R {
    let hints = bracketed(req, "hints");
    let rule_kind = req.num::<u8>("type").filter(|k| matches!(k, 1..=4)).ok_or(Fail::BAD)?;
    let guid = guid_of(app, rule_kind, &hints).ok_or(Fail::BAD)?;
    req.admin()?;
    gate(app)?;
    let (section, location) = target(app, req, rule_kind)?;
    let airing = app.tv.guide(app).find(&guid);
    let named = if matches!(rule_kind, 2 | 3) { "grandparentTitle" } else { "title" };
    let title = airing
        .map(|a| if matches!(rule_kind, 2 | 3) { a.show } else { a.title })
        .or_else(|| hints.get(named).or_else(|| hints.get("title")).cloned())
        .unwrap_or_default();
    let id = {
        let mut config = app.tv.config.write();
        let same = |r: &Subscription| r.kind == rule_kind && r.hints.get("guid") == Some(&guid) && (rule_kind != 3 || r.hints.get("parentIndex") == hints.get("parentIndex"));
        if config.subscriptions.iter().any(same) {
            return Err(Fail(StatusCode::CONFLICT));
        }
        let mut hints = hints;
        hints.insert("guid".into(), guid);
        hints.entry(named.to_owned()).or_insert_with(|| title.clone());
        // Paddings and the like set on the DVR apply to new rules.
        let mut prefs = config.dvrs.first().map(|d| d.prefs.clone()).unwrap_or_default();
        prefs.extend(bracketed(req, "prefs"));
        let rule = config.add_subscription(Subscription {
            kind: rule_kind,
            section,
            location,
            created_at: util::now(),
            title,
            hints,
            params: bracketed(req, "params"),
            prefs,
            ..Default::default()
        });
        config::save_subscription(app, &rule);
        rule.id
    };
    record::changed(app);
    record::tick(app);
    answer(app, req, id, true)
}

fn pairs(name: &str, values: &[(&str, String)]) -> impl Iterator<Item = String> {
    values.iter().filter(|v| !v.1.is_empty()).map(move |(k, v)| format!("{name}%5B{k}%5D={}", util::url_encode(v)))
}

fn offer(app: &Shared, req: &Req, airing: &Airing, rule_kind: u8, selected: bool) -> Option<El> {
    let (section, location) = target(app, req, rule_kind).ok()?;
    let show = rule_kind == 2;
    let title = match rule_kind {
        1 => "This Movie",
        2 => "All Episodes",
        _ => "This Episode",
    };
    let season = airing.season.map_or_else(String::new, |s| s.to_string());
    let episode = airing.episode.map_or_else(String::new, |s| s.to_string());
    let hints = if show {
        vec![("guid", airing.show_guid.clone()), ("ratingKey", util::url_encode(&airing.show_guid)), ("title", airing.show.clone()), ("thumb", airing.icon.clone())]
    } else {
        vec![
            ("guid", airing.guid.clone()),
            ("ratingKey", util::url_encode(&airing.guid)),
            ("title", airing.title.clone()),
            ("grandparentTitle", airing.show.clone()),
            ("grandparentGuid", airing.show_guid.clone()),
            ("parentIndex", season),
            ("index", episode),
            ("year", airing.year.map_or_else(String::new, |y| y.to_string())),
            ("thumb", airing.icon.clone()),
        ]
    };
    let library = if rule_kind == 1 { "1" } else { "2" };
    let params = [("libraryType", library.to_owned())];
    let parameters: Vec<String> = pairs("hints", &hints).chain(pairs("params", &params)).collect();
    let draft = Subscription {
        kind: rule_kind,
        hints: hints.iter().filter(|h| !h.1.is_empty()).map(|(k, v)| ((*k).to_owned(), v.clone())).collect(),
        prefs: app.tv.config.read().dvrs.first().map(|d| d.prefs.clone()).unwrap_or_default(),
        ..Default::default()
    };
    let item = hints_el(&draft);
    let mut el = El::new("MediaSubscription")
        .a("parameters", parameters.join("&"))
        .a("selected", selected)
        .a("type", rule_kind)
        .a("targetLibrarySectionID", section)
        .a("targetSectionLocationID", location)
        .a("title", title)
        .a("airingsType", "New and Repeat Airings");
    el.add_list(if item.tag == "Video" { "Video" } else { "Directory" }, vec![item]);
    el.add_list("Setting", settings(&draft));
    Some(el)
}

/// What can be recorded for one programme of the guide.
fn template(app: &Shared, req: &Req) -> R {
    let guid = util::path_decode(req.get("guid").unwrap_or(""));
    let airing = app.tv.guide(app).find(&guid);
    let offers: Vec<El> = airing.map_or_else(Vec::new, |a| {
        let kinds: &[u8] = if a.movie { &[1] } else if guid == a.show_guid { &[2] } else { &[4, 2] };
        kinds.iter().enumerate().filter_map(|(n, k)| offer(app, req, &a, *k, n == 0)).collect()
    });
    if offers.is_empty() {
        return req.reply(El::container().a("size", 0));
    }
    let mut holder = El::new("SubscriptionTemplate");
    holder.add_list("MediaSubscription", offers);
    req.list(El::container(), "SubscriptionTemplate", vec![holder])
}

fn delete(app: &Shared, id: u32) -> R {
    let recording: Vec<u32> = app.tv.config.read().grabs.iter().filter(|g| g.subscription == id && g.status == Status::InProgress).map(|g| g.id).collect();
    for grab in recording {
        record::cancel(app, grab);
    }
    app.tv.config.write().subscriptions.retain(|r| r.id != id);
    config::delete_subscription(app, id);
    record::changed(app);
    empty()
}

/// Puts a rule right behind `after`, or first.
fn reorder(app: &Shared, id: u32, after: Option<u32>) -> Result<(), Fail> {
    let mut config = app.tv.config.write();
    let mut order: Vec<u32> = config.ranked().iter().map(|r| r.id).filter(|r| *r != id).collect();
    let at = match after {
        Some(after) => order.iter().position(|r| *r == after).ok_or(Fail::MISSING)? + 1,
        None => 0,
    };
    order.insert(at, id);
    for (n, id) in order.iter().enumerate() {
        if let Some(rule) = config.subscriptions.iter_mut().find(|r| r.id == *id) {
            rule.order = (n + 1) as f64 * 1000.0;
            config::save_subscription(app, rule);
        }
    }
    Ok(())
}

fn edit(app: &Shared, req: &Req, id: u32) -> R {
    let rule = {
        let mut config = app.tv.config.write();
        let rule = config.subscriptions.iter_mut().find(|r| r.id == id).ok_or(Fail::MISSING)?;
        rule.prefs.extend(bracketed(req, "prefs"));
        config::save_subscription(app, rule);
        rule.clone()
    };
    record::repad(app, &rule);
    record::changed(app);
    answer(app, req, id, false)
}

pub fn route(app: &Shared, req: &Req, path: &[&str]) -> R {
    let get = req.method == Method::GET;
    let post = req.method == Method::POST;
    let put = req.method == Method::PUT;
    let remove = req.method == Method::DELETE;
    let allowed = || gate(app).and_then(|()| req.admin());
    match path {
        [] if post => create(app, req),
        [] if get => {
            allowed()?;
            let rules: Vec<Subscription> = app.tv.config.read().ranked().into_iter().cloned().collect();
            if rules.is_empty() {
                return req.reply(El::container().a("size", 0));
            }
            let known = req.flag("includeGrabs").then(|| Known::of(app));
            req.list(El::container(), "MediaSubscription", rules.iter().map(|r| rule_el(app, r, known.as_ref())).collect())
        }
        ["scheduled"] if get => {
            allowed()?;
            let list = operations(app, &Known::of(app), None, false);
            if list.is_empty() {
                return req.reply(El::container().a("size", 0));
            }
            req.list(El::container(), "MediaGrabOperation", list)
        }
        ["template"] if get => {
            allowed()?;
            template(app, req)
        }
        ["process"] if post => {
            allowed()?;
            record::changed(app);
            record::tick(app);
            empty()
        }
        [id] if get => {
            allowed()?;
            answer(app, req, number(id)?, req.flag("includeGrabs"))
        }
        [id] if put => {
            allowed()?;
            edit(app, req, number(id)?)
        }
        [id] if remove => {
            let id = found(app, number(id)?)?.id;
            allowed()?;
            delete(app, id)
        }
        [id, "move"] if put => {
            let id = found(app, number(id)?)?.id;
            allowed()?;
            reorder(app, id, req.num("after"))?;
            record::changed(app);
            answer(app, req, id, false)
        }
        _ => Err(Fail::MISSING),
    }
}
