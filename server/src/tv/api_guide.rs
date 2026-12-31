//! `/livetv/epg/...` for setting a guide up, and the guide provider that TV apps browse.

use super::config::{self, Listed};
use super::guide::{Airing, Window};
use super::{load_guide, mapping, number};
use crate::app::Shared;
use crate::el::El;
use crate::http::{Fail, R, Req};
use crate::util;
use http::Method;
use std::collections::HashMap;
use std::time::Duration;

pub const PROVIDER: &str = "tv.plex.providers.epg.";
const DAY: i64 = 24 * 3600;
const WAIT_FOR_GUIDE: Duration = Duration::from_secs(60);
const MOST_PER_PAGE: usize = 5000;

pub fn provider_name(dvr: u32) -> String {
    format!("{}:{dvr}", config::XMLTV)
}

/// The guide of a lineup that may not belong to a DVR yet; read now if it never was.
async fn known(app: &Shared, lineup: &str) -> Result<(), Fail> {
    config::lineup_parts(lineup).ok_or(Fail::MISSING)?;
    if app.tv.guide(app).loaded_at(lineup).is_none() {
        if let Some(loading) = load_guide(app, lineup) {
            let _ = tokio::time::timeout(WAIT_FOR_GUIDE, loading).await;
        }
        // Another request may already be reading it.
        let waited = std::time::Instant::now();
        while app.tv.loads.lock().contains_key(lineup) && waited.elapsed() < WAIT_FOR_GUIDE {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
    app.tv.guide(app).loaded_at(lineup).map(|_| ()).ok_or(Fail::MISSING)
}

fn station_channels(app: &Shared, lineup: &str) -> Vec<El> {
    app.tv
        .guide(app)
        .stations(lineup)
        .into_iter()
        .map(|s| {
            let title = s.names.first().cloned().unwrap_or_else(|| s.id.clone());
            El::new("Channel")
                .a("key", s.id.clone())
                .a("identifier", s.id.clone())
                .a("channelVcn", if s.number.is_empty() { s.id.clone() } else { s.number.clone() })
                .a("title", title.clone())
                .a("callSign", title)
                .non_empty("thumb", &s.icon)
        })
        .collect()
}

pub async fn epg(app: &Shared, req: &Req, path: &[&str]) -> R {
    if req.method != Method::GET {
        return Err(Fail::MISSING);
    }
    let none = |uuid: String| req.reply(El::container().a("size", 0).a("uuid", uuid));
    match path {
        // Plex lists the countries of its own cloud guide here, which SymPlex has no part in.
        ["countries"] => req.reply(El::container().a("size", 0)),
        ["countries", country, provider, "lineups"] => none(format!("lineup-group://{provider}/{country}/")),
        ["countries", _, _, "regions"] => req.reply(El::container().a("size", 0)),
        ["countries", country, provider, "regions", region, "lineups"] => none(format!("lineup-group://{provider}/{country}/{region}")),
        // The rest fetch the address they are given, so only the administrator may name one.
        ["channelmap"] => {
            let (device, lineup) = (req.need("device")?, req.need("lineup")?);
            req.admin()?;
            let channels = {
                let config = app.tv.config.read();
                config.devices.iter().find(|d| d.uuid == device || d.id.to_string() == device).map(|d| d.channels.clone()).ok_or(Fail::MISSING)?
            };
            known(app, lineup).await?;
            let found = mapping::automatic(&channels, &app.tv.guide(app).stations(lineup));
            let list = channels
                .iter()
                .filter_map(|c| {
                    let station = found.get(&c.identifier)?;
                    Some(El::new("ChannelMapping").a("channelKey", station.clone()).a("deviceIdentifier", c.identifier.clone()).a("lineupIdentifier", station.clone()))
                })
                .collect();
            req.list(El::container(), "ChannelMapping", list)
        }
        ["channels"] => {
            let lineup = req.need("lineup")?;
            req.admin()?;
            known(app, lineup).await?;
            req.list(El::container(), "Channel", station_channels(app, lineup))
        }
        // Lineup groups are how a cloud guide offers choices; an XMLTV guide is one lineup.
        ["lineup"] => {
            req.need("device")?;
            req.need("lineupGroup")?;
            Err(Fail::MISSING)
        }
        ["lineupchannels"] => {
            let lineups: Vec<&str> = req.all("lineup").filter(|l| !l.is_empty()).collect();
            if lineups.is_empty() {
                return Err(Fail::BAD);
            }
            req.admin()?;
            let mut list = Vec::new();
            for lineup in lineups {
                known(app, lineup).await?;
                let mut el = El::new("Lineup").a("uuid", lineup.to_owned()).a("type", "lineup").a("lineupType", -1);
                el.add_list("Channel", station_channels(app, lineup));
                list.push(el);
            }
            req.list(El::container(), "Lineup", list)
        }
        _ => Err(Fail::MISSING),
    }
}

/// The channels of one DVR, ready to label programmes with.
struct Channels {
    listed: Vec<Listed>,
    at: HashMap<(String, String), usize>,
}

impl Channels {
    fn of(app: &Shared, dvr: u32) -> Channels {
        let listed = app.tv.config.read().listed(app.tv.guide(app), Some(dvr));
        let mut at = HashMap::new();
        for (n, l) in listed.iter().enumerate() {
            if let Some(s) = &l.station {
                at.entry((l.lineup.clone(), s.id.clone())).or_insert(n);
            }
        }
        Channels { listed, at }
    }

    fn of_airing(&self, a: &Airing) -> Option<(usize, &Listed)> {
        let n = *self.at.get(&(a.lineup.clone(), a.channel.clone()))?;
        Some((n, &self.listed[n]))
    }

    /// Stations that reach a tuner, for queries.
    fn stations(&self) -> Vec<String> {
        self.at.keys().map(|k| k.1.clone()).collect()
    }
}

fn channel_el(number: usize, l: &Listed) -> El {
    let title = l.title();
    El::new("Channel")
        .a("id", l.key())
        .a("gridKey", l.key())
        .a("key", l.key())
        .a("identifier", l.key())
        .a("vcn", l.channel.identifier.clone())
        .a("isHd", if l.channel.hd { "1" } else { "0" })
        .opt("thumb", l.logo())
        .a("title", title.clone())
        .a("callSign", title)
        .a("language", "")
        .a("channelID", number + 1)
}

fn rating_key(guid: &str) -> String {
    util::url_encode(guid)
}

/// One programme as a library item, with its showing as the media.
pub fn programme(provider: &str, a: &Airing, channel: Option<(usize, &Listed)>, now: i64) -> El {
    let key = |guid: &str| format!("/{provider}/metadata/{}", rating_key(guid));
    let on_air = a.start <= now && now < a.stop;
    let length = (a.stop - a.start) * 1000;
    let mut el = El::new("Video")
        .a("ratingKey", rating_key(&a.guid))
        .a("key", key(&a.guid))
        .a("guid", a.guid.clone())
        .a("type", if a.movie { "movie" } else { "episode" })
        .a("title", a.title.clone());
    if !a.movie {
        el = el
            .a("grandparentTitle", a.show.clone())
            .a("grandparentGuid", a.show_guid.clone())
            .a("grandparentRatingKey", rating_key(&a.show_guid))
            .a("grandparentKey", key(&a.show_guid))
            .opt("parentIndex", a.season)
            .opt("parentTitle", a.season.map(|s| format!("Season {s}")))
            .opt("index", a.episode);
    }
    el = el
        .non_empty("summary", &a.summary)
        .opt("year", a.year)
        .non_empty("originallyAvailableAt", &a.aired)
        .non_empty("contentRating", &a.rating)
        .non_empty("thumb", &a.icon)
        .a("duration", length)
        .a("addedAt", a.start)
        .a("onAir", on_air);
    el.add_list("Genre", a.genres.iter().map(|g| El::new("Genre").a("tag", g.clone())).collect());
    let mut media = El::new("Media")
        .a("id", a.id)
        .a("beginsAt", a.start)
        .a("endsAt", a.stop)
        .a("duration", length)
        .a("protocol", "livetv")
        .a("onAir", on_air)
        .a("premiere", false);
    if let Some((number, l)) = channel {
        let title = l.title();
        media = media
            .a("channelID", number + 1)
            .a("channelIdentifier", l.key())
            .a("gridKey", l.key())
            .a("channelVcn", l.channel.identifier.clone())
            .a("channelTitle", format!("{} {title}", l.channel.identifier))
            .a("channelCallSign", title)
            .opt("channelThumb", l.logo())
            .a("videoResolution", if l.channel.hd { "1080" } else { "480" });
    }
    media.add_list("Part", vec![El::new("Part").a("id", a.id).a("key", key(&a.guid))]);
    el.add_list("Media", vec![media]);
    el
}

/// `beginsAt<=now`, `endsAt>=+1s` and plain numbers.
fn moment(req: &Req, name: &str, now: i64) -> Option<i64> {
    let value = req.query.iter().find(|(k, _)| k.strip_prefix(name).is_some_and(|rest| matches!(rest, "" | "<" | ">" | "<<" | ">>")))?.1.trim();
    if value == "now" {
        return Some(now);
    }
    // A plus sign arrives as a space.
    let relative = value.strip_prefix('+').or_else(|| value.strip_suffix('s').filter(|_| value.len() < 8));
    match relative {
        Some(seconds) => seconds.trim_end_matches('s').parse::<i64>().ok().map(|s| now + s),
        None => value.parse().ok(),
    }
}

/// The start of a day given as `2026-12-31`, in the server's own time zone.
fn day(text: &str) -> Option<i64> {
    let date: jiff::civil::Date = text.parse().ok()?;
    date.to_zoned(jiff::tz::TimeZone::system()).ok().map(|z| z.timestamp().as_second())
}

fn window_of(req: &Req, now: i64) -> (i64, i64) {
    if let Some(start) = req.get("date").and_then(day) {
        return (start, start + DAY);
    }
    let from = moment(req, "endsAt", now);
    let to = moment(req, "beginsAt", now).map(|t| t + 1);
    let from = from.unwrap_or_else(|| to.map_or(now, |t| (t - DAY).min(now)));
    (from, to.unwrap_or(from.max(now) + DAY))
}

fn programmes(app: &Shared, req: &Req, dvr: u32, name: &str, movie: Option<bool>, span: (i64, i64)) -> R {
    let now = util::now();
    let channels = Channels::of(app, dvr);
    let wanted = match req.get("channelGridKey").filter(|k| !k.is_empty()) {
        Some(key) => channels.listed.iter().filter(|l| l.key() == key).filter_map(|l| l.station.as_ref().map(|s| s.id.clone())).collect(),
        None => channels.stations(),
    };
    let lineups = app.tv.config.read().dvr(dvr).ok_or(Fail::MISSING)?.lineups.clone();
    let window = Window { lineups, channels: Some(wanted), from: span.0, to: span.1, movie };
    let (start, size) = req.page().unwrap_or((0, MOST_PER_PAGE));
    let (total, list) = app.tv.guide(app).window(&window, start, size.min(MOST_PER_PAGE));
    let items: Vec<El> = list.iter().map(|a| programme(name, a, channels.of_airing(a), now)).collect();
    let el = El::container().a("totalSize", total).a("offset", start).a("identifier", name.to_owned());
    req.list(el, "Metadata", items)
}

fn hub(name: &str, title: &'static str, kind: &'static str, path: &str) -> El {
    El::new("Type").a("active", false).a("key", format!("/{name}/{path}")).a("title", title).a("type", kind)
}

fn description(name: &str, title: &str, dvr: u32) -> El {
    let section = |id: &'static str, title: &'static str, key: String| El::new("Directory").a("id", id).a("title", title).a("key", key);
    let feature = |kind: &'static str, key: String| El::new("Feature").a("type", kind).a("key", key);
    let mut content = El::new("Feature").a("type", "content").a("key", format!("/{name}/sections"));
    content.add_list("Directory", vec![section("watchnow", "What's On", format!("/{name}/watchnow")), section("grid", "Guide", format!("/{name}/grid"))]);
    let mut el = El::new("MediaProvider")
        .a("identifier", name.to_owned())
        .a("title", title.to_owned())
        .a("types", "video")
        .a("protocols", "livetv")
        .a("epgSource", "XMLTV")
        .a("parentID", dvr);
    el.add_list("Feature", vec![content, feature("grid", format!("/{name}/grid")), feature("metadata", format!("/{name}/metadata"))]);
    el
}

pub fn providers(app: &Shared) -> Vec<El> {
    let dvrs = app.tv.config.read().dvrs.clone();
    dvrs.iter()
        .map(|d| {
            let title = d.lineups.first().and_then(|l| config::lineup_parts(l)).map_or_else(|| "Live TV".to_owned(), |p| p.1);
            description(&provider_name(d.id), &title, d.id)
        })
        .collect()
}

pub fn provider(app: &Shared, req: &Req, name: &str, path: &[&str]) -> R {
    if req.method != Method::GET {
        return Err(Fail::MISSING);
    }
    let dvr = number(name.rsplit_once(':').ok_or(Fail::MISSING)?.1)?;
    let lineups = app.tv.config.read().dvr(dvr).ok_or(Fail::MISSING)?.lineups.clone();
    let now = util::now();
    let movie = match req.get("type") {
        Some("1") => Some(true),
        Some("4") => Some(false),
        _ => None,
    };
    match path {
        [] => {
            let found = providers(app).into_iter().filter(|p| matches!(p.get("identifier"), Some(crate::el::V::S(s)) if s == name)).collect();
            req.list(El::container(), "MediaProvider", found)
        }
        ["lineups", "dvr", "channels"] => {
            let channels = Channels::of(app, dvr);
            let list = channels.listed.iter().enumerate().map(|(n, l)| channel_el(n, l)).collect();
            req.list(El::container(), "Channel", list)
        }
        ["grid"] => programmes(app, req, dvr, name, movie, window_of(req, now)),
        ["sections"] => {
            let list = [("1", "Movies", "movie"), ("2", "Shows", "show")]
                .map(|(id, title, kind)| El::new("Directory").a("key", format!("/{name}/sections/{id}/all")).a("title", title).a("type", kind));
            req.list(El::container(), "Directory", list.into())
        }
        ["sections", section, "all"] => {
            let movie = match *section {
                "1" => true,
                "2" => false,
                _ => return Err(Fail::MISSING),
            };
            programmes(app, req, dvr, name, Some(movie), window_of(req, now))
        }
        ["watchnow"] => {
            let hubs = vec![
                hub(name, "All Channels", "mixed", "watchnow/all"),
                hub(name, "Movies on Now", "movie", "sections/1/all?type=1&beginsAt<=now&endsAt>=%2B1s"),
                hub(name, "Shows on Now", "episode", "sections/2/all?type=4&beginsAt<=now&endsAt>=%2B1s"),
            ];
            req.list(El::container(), "Type", hubs)
        }
        ["watchnow", "all"] => programmes(app, req, dvr, name, movie, (now, now + 1)),
        ["metadata", key] => {
            let guid = util::path_decode(key);
            let airing = app.tv.guide(app).find(&guid).filter(|a| lineups.contains(&a.lineup)).ok_or(Fail::MISSING)?;
            let channels = Channels::of(app, dvr);
            req.list(El::container().a("identifier", name.to_owned()), "Metadata", vec![programme(name, &airing, channels.of_airing(&airing), now)])
        }
        _ => Err(Fail::MISSING),
    }
}
