use super::{library, search};
use crate::app::{API_VERSION, App, LIBRARY_ID, Shared, hostname};
use crate::el::El;
use crate::http::{Fail, R, Req, empty};
use crate::model::*;
use crate::prefs;
use crate::query::Ctx;
use crate::util;
use base64::Engine;
use http::Method;
use std::sync::LazyLock;

static SETTINGS: LazyLock<Vec<serde_json::Value>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../data/settings.json")).expect("settings.json is valid"));

const ROOT: &[(&str, i64)] = &[
    ("actions", 1),
    ("activities", 1),
    ("butler", 1),
    ("channels", 1),
    ("clients", 1),
    ("devices", 1),
    ("diagnostics", 1),
    ("downloadQueue", 1),
    ("hubs", 1),
    ("library", 3),
    ("livetv", 3),
    ("media", 3),
    ("neighborhood", 1),
    ("playQueues", 1),
    ("playlists", 1),
    ("resources", 1),
    ("search", 1),
    ("server", 1),
    ("servers", 1),
    ("service", 1),
    ("statistics", 1),
    ("system", 1),
    ("transcode", 1),
    ("updater", 1),
    ("user", 1),
];

pub struct Agent {
    pub id: i64,
    pub group: i64,
    pub identifier: &'static str,
    pub title: &'static str,
    pub kinds: &'static [u8],
}

pub const AGENTS: &[Agent] = &[
    Agent { id: 1, group: 1, identifier: "tv.plex.agents.movie", title: "Plex Movie", kinds: &[1] },
    Agent { id: 2, group: 2, identifier: "tv.plex.agents.series", title: "Plex Series", kinds: &[2, 3, 4] },
    Agent { id: 3, group: 3, identifier: "tv.plex.agents.music", title: "Plex Music", kinds: &[8, 9, 10] },
    Agent { id: 5, group: 4, identifier: "tv.plex.agents.none", title: "Plex Personal Media", kinds: &[1, 2, 3, 4, 8, 9, 10, 13, 14, 20, 21, 22] },
];
const LOCAL_AGENT: Agent =
    Agent { id: 6, group: 0, identifier: "tv.plex.agents.localmedia", title: "Plex Local Media", kinds: &[1, 2, 3, 4, 8, 9, 10, 13, 14, 20, 21, 22] };

pub fn capabilities(app: &App) -> El {
    El::container()
        .a("allowCameraUpload", false)
        .a("allowChannelAccess", true)
        .opt("allowMediaDeletion", app.prefs.flag("allowMediaDeletion").then_some(true))
        .a("allowSharing", true)
        .a("allowSync", false)
        .a("allowTuners", true)
        .a("apiVersion", "1.2.5")
        .a("backgroundProcessing", true)
        .a("companionProxy", true)
        .a("countryCode", "")
        .a("diagnostics", "logs,databases,streaminglogs")
        .a("eventStream", true)
        .a("friendlyName", app.friendly_name())
        .a("livetv", 7)
        .a("machineIdentifier", app.machine_id.clone())
        .a("myPlex", true)
        .a("myPlexMappingState", "unknown")
        .a("myPlexSigninState", "none")
        .a("myPlexSubscription", false)
        .a("ownerFeatures", "adaptive_bitrate,collections")
        .a("platform", platform())
        .a("platformVersion", platform_version())
        .a("pluginHost", true)
        .a("pushNotifications", false)
        .a("readOnlyLibraries", false)
        .a("streamingBrainABRVersion", 3)
        .a("streamingBrainVersion", 2)
        .a("sync", true)
        .a("transcoderActiveVideoSessions", 0)
        .a("transcoderAudio", true)
        .a("transcoderLyrics", true)
        .a("transcoderSubtitles", true)
        .a("transcoderVideo", true)
        .a("transcoderVideoBitrates", "64,96,208,320,720,1500,2000,3000,4000,8000,10000,12000,20000")
        .a("transcoderVideoQualities", "0,1,2,3,4,5,6,7,8,9,10,11,12")
        .a("transcoderVideoResolutions", "128,128,160,240,320,480,768,720,720,1080,1080,1080,1080")
        .a("updatedAt", app.started_at)
        .a("updater", true)
        .a("version", API_VERSION)
        .a("voiceSearch", true)
}

pub fn platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "MacOSX",
        "windows" => "Windows",
        _ => "Linux",
    }
}

fn platform_version() -> String {
    std::fs::read_to_string("/proc/sys/kernel/osrelease").map(|s| s.trim().to_owned()).unwrap_or_else(|_| std::env::consts::ARCH.to_owned())
}

fn plugins() -> El {
    El::container().a("size", 0).a("content", "plugins")
}

fn nothing(req: &Req) -> R {
    req.reply(El::container().a("size", 0))
}

pub async fn route(app: &Shared, req: &Req, path: &[&str]) -> R {
    let is_get = req.method == Method::GET;
    match path {
        [] if is_get => {
            let el = capabilities(app).a("hubSearch", true).a("itemClusters", true).a("mediaProviders", true).a("multiuser", true).a("transcoderPhoto", true);
            req.list(el, "Directory", ROOT.iter().map(|(k, n)| El::new("Directory").a("count", *n).a("key", *k).a("title", *k)).collect())
        }
        ["identity"] => req.reply(
            El::container()
                .a("size", 0)
                .a("apiVersion", "1.2.5")
                .a("claimed", app.is_claimed())
                .a("machineIdentifier", app.machine_id.clone())
                .a("version", API_VERSION),
        ),
        [":", "prefs", rest @ ..] => preferences(app, req, rest),
        [":", "settings"] if is_get => {
            req.admin()?;
            req.list(El::container(), "Setting", SETTINGS.iter().map(|d| modern_setting(app, d)).collect())
        }
        ["search"] if is_get => {
            let lib = app.store.lib.read();
            search::everything(app, req, &Ctx { lib: &lib, account: req.user.id, now: util::now() })
        }
        ["activities"] if is_get => {
            let list = app.activities.lock().iter().map(|a| a.el()).collect();
            req.list(El::container(), "Activity", list)
        }
        ["activities", id] if req.method == Method::DELETE => {
            req.admin()?;
            let activities = app.activities.lock();
            let a = activities.iter().find(|a| a.uuid == *id).ok_or(Fail::MISSING)?;
            if !a.cancellable {
                return Err(Fail::BAD);
            }
            a.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
            empty()
        }
        ["accounts"] if is_get => accounts(app, req, None),
        ["accounts", id] if is_get => accounts(app, req, Some(id.parse().map_err(|_| Fail::BAD)?)),
        ["devices", rest @ ..] if is_get => {
            req.admin()?;
            let lib = app.store.lib.read();
            let wanted: Option<Id> = rest.first().and_then(|r| r.parse().ok());
            let list = lib
                .devices
                .iter()
                .filter(|d| wanted.is_none_or(|w| w == d.id))
                .map(|d| {
                    El::new("Device")
                        .a("id", d.id)
                        .a("name", d.name.to_string())
                        .a("platform", d.platform.to_string())
                        .a("clientIdentifier", d.identifier.to_string())
                        .a("createdAt", d.created_at)
                })
                .collect();
            req.list(El::container().a("identifier", "com.plexapp.system.devices"), "Device", list)
        }
        ["servers"] => {
            let address = local_address();
            let server = El::new("Server")
                .a("name", app.friendly_name())
                .a("host", address.clone())
                .a("address", address)
                .a("port", 32400)
                .a("machineIdentifier", app.machine_id.clone())
                .a("version", API_VERSION);
            req.list(El::container(), "Server", vec![server])
        }
        ["media", "providers"] if is_get => req.list(capabilities(app), "MediaProvider", vec![library_provider(app, req)]),
        ["media", "providers", "metadata"] if is_get => req.list(El::container(), "MetadataAgentProvider", builtin_providers()),
        ["media", "providers", "metadata", "group"] if is_get => req.list(El::container(), "MetadataAgentProviderGroup", builtin_groups()),
        ["media", "subscriptions", ..] if is_get && !app.is_claimed() => Err(Fail::DENIED),
        ["media", "grabbers"] if is_get => {
            let list = [("HDHomerun", "hdhomerun", "livetv"), ("Stream", "stream", "stream"), ("Download", "download", "download"), ("Remote", "tunerservice", "livetv")]
                .map(|(t, id, p)| El::new("MediaGrabber").a("title", t).a("identifier", format!("tv.plex.grabbers.{id}")).a("protocol", p));
            req.list(El::container(), "MediaGrabber", list.into())
        }
        ["livetv", "epg", "languages"] if is_get => {
            let list = include_str!("../../data/epg_languages.tsv")
                .lines()
                .filter_map(|l| l.split_once('\t'))
                .map(|(code, title)| El::new("Language").a("code", code).a("title", title))
                .collect();
            req.list(El::container(), "Language", list)
        }
        ["system", "agents", ..] if is_get => {
            let kind = req.get("mediaType").and_then(kind::parse);
            let list = AGENTS
                .iter()
                .enumerate()
                .filter(|(_, a)| kind.is_none_or(|k| a.kinds.contains(&k)))
                .map(|(n, a)| {
                    El::new("Agent")
                        .a("identifier", a.identifier)
                        .a("name", a.title)
                        .a("hasPrefs", false)
                        .a("id", n + 1)
                        .json_object("Language", El::new("Language").a("code", "ja-JP").a("title", "日本語"))
                })
                .collect();
            req.list(El::container(), "Agent", list)
        }
        ["system", "scanners", kind] if is_get => {
            let names: &[&'static str] = match *kind {
                "1" => &["Plex Movie", "Plex Video Files"],
                "2" => &["Plex TV Series"],
                "8" => &["Plex Music"],
                "13" => &["Plex Photo Scanner"],
                _ => &[],
            };
            req.reply(El::container().list("Scanner", names.iter().map(|n| El::new("Scanner").a("name", *n)).collect()))
        }
        ["myplex", "account"] if is_get => req.reply(
            El::new("MyPlex")
                .a("username", "")
                .a("mappingState", "unknown")
                .a("mappingError", "")
                .a("reachabilityPending", false)
                .a("signInState", "none")
                .a("subscriptionFeatures", "")
                .a("subscriptionActive", false)
                .a("subscriptionState", ""),
        ),
        ["security", "token"] => {
            if req.get("type") != Some("delegation") || req.get("scope") != Some("all") || !app.is_claimed() {
                return Err(Fail::BAD);
            }
            let token = app.issue_token(req.user.id, &req.client(), "delegation");
            req.reply(El::container().a("size", 0).a("token", token))
        }
        ["player", "timeline", "poll"] | ["photo", ":", "transcode"] => Err(Fail::BAD),
        ["updater", "status"] if is_get => {
            req.reply(El::container().a("size", 0).a("canInstall", false).a("checkedAt", -1).a("status", 0))
        }
        ["updater", "check" | "apply"] => empty(),
        ["services", "browse", rest @ ..] if is_get => {
            req.admin()?;
            browse(app, req, rest.first().copied())
        }
        ["butler", rest @ ..] => butler(app, req, rest),
        ["playlists"] | ["playlists", "all"] if is_get => {
            let lib = app.store.lib.read();
            let ctx = Ctx { lib: &lib, account: req.user.id, now: util::now() };
            let mut ids = library::select(&lib, req, 0, kind::PLAYLIST);
            crate::query::sort(&ctx, &mut ids, req.get("sort").unwrap_or("titleSort"));
            library::paged(req, El::container(), ids, &super::hubs::full_view(&ctx))
        }
        ["media", "grabbers", "devices"] | ["livetv", "dvrs" | "sessions"] | ["security", "resources"] | ["status", "sessions"] => nothing(req),
        ["status", "sessions", "background"] | ["clients"] | ["transcode", "sessions"] | ["resources"] | ["services", "ultrablur", "colors"] => nothing(req),
        ["status", "sessions", "history", "all"] | ["livetv", "epg", "countries"] => nothing(req),
        ["library" | "hubs" | "video" | "music" | "photo" | "player" | "statistics" | "livetv" | "media" | "status" | "services" | "system" | "photos", ..] => Err(Fail::MISSING),
        [_] if is_get => req.reply(plugins()),
        ["channels", "all"] if is_get => req.reply(plugins()),
        _ => Err(Fail::MISSING),
    }
}

pub fn builtin_providers() -> Vec<El> {
    AGENTS.iter().chain([&LOCAL_AGENT]).map(provider).collect()
}

pub fn agent_id(identifier: &str) -> Option<i64> {
    AGENTS.iter().chain([&LOCAL_AGENT]).find(|a| a.identifier == identifier).map(|a| a.id)
}

pub fn builtin_groups() -> Vec<El> {
    AGENTS
        .iter()
        .map(|a| {
            let item = El::new("MetadataAgentProviderGroupItem")
                .a("id", a.group)
                .a("metadataAgentProviderGroupId", a.group)
                .a("metadataAgentProviderId", a.id)
                .a("order", 1000.0);
            El::new("MetadataAgentProviderGroup")
                .a("id", a.group)
                .a("title", a.title)
                .a("primaryIdentifier", a.identifier)
                .a("builtIn", true)
                .list("MetadataAgentProviderGroupItem", vec![item])
        })
        .collect()
}

fn provider(a: &Agent) -> El {
    let builtin = a.identifier != LOCAL_AGENT.identifier;
    let uri = if a.id <= 3 { "provider://tv.plex.provider.metadata" } else { "" };
    El::new("MetadataAgentProvider")
        .a("id", a.id)
        .a("identifier", a.identifier)
        .a("title", a.title)
        .a("uri", uri)
        .a("agentType", if builtin { "primary" } else { "contributor" })
        .a("online", builtin)
        .list("MetadataType", a.kinds.iter().map(|k| El::new("MetadataType").a("type", *k)).collect())
}

fn local_address() -> String {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("192.0.2.1:9")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".into())
}

fn accounts(app: &App, req: &Req, only: Option<Id>) -> R {
    let lib = app.store.lib.read();
    let list: Vec<El> = lib
        .accounts
        .iter()
        .filter(|a| a.id != 0 && only.is_none_or(|o| o == a.id))
        .filter(|a| req.user.admin || a.id == req.user.id)
        .map(|a| {
            El::new("Account")
                .a("id", a.id)
                .a("key", format!("/accounts/{}", a.id))
                .a("name", a.name.to_string())
                .a("defaultAudioLanguage", a.audio_language.to_string())
                .a("autoSelectAudio", a.auto_audio && a.audio_language.len() > 1 && !a.audio_language.starts_with('C'))
                .a("defaultSubtitleLanguage", a.subtitle_language.to_string())
                .a("subtitleMode", 0)
                .a("thumb", "")
        })
        .collect();
    if list.is_empty() {
        return Err(Fail::MISSING);
    }
    req.list(El::container().a("identifier", "com.plexapp.system.accounts"), "Account", list)
}

fn setting_el(app: &App, d: &prefs::Definition) -> El {
    let el = El::new("Setting")
        .a("id", d.id.clone())
        .a("label", d.label.clone())
        .a("summary", d.summary.clone())
        .a("type", d.kind.clone());
    let value = app.prefs.get(&d.id);
    let secret = d.id.starts_with("SymPlex") && prefs::is_secret(&d.id);
    let el = typed(el, "default", &d.kind, &prefs::plain(&d.default));
    let el = if secret { el.a("value", "").a("saved", !value.trim().is_empty()) } else { typed(el, "value", &d.kind, &value) };
    let el = el.a("hidden", d.hidden).a("advanced", d.advanced).a("group", d.group.clone());
    match &d.choices {
        Some(e) => el.a("enumValues", e.clone()),
        None => el,
    }
}

fn typed(el: El, key: &'static str, kind: &str, value: &str) -> El {
    match kind {
        "bool" => el.a(key, matches!(value, "1" | "true")),
        "int" => match value.parse::<i64>() {
            Ok(n) => el.a(key, n),
            Err(_) => el.a(key, value.to_owned()),
        },
        "double" => match value.parse::<f64>() {
            Ok(n) => el.a(key, n),
            Err(_) => el.a(key, value.to_owned()),
        },
        _ => el.a(key, value.to_owned()),
    }
}

pub fn preferences(app: &Shared, req: &Req, rest: &[&str]) -> R {
    req.admin()?;
    match (&req.method, rest) {
        (&Method::GET, []) => req.list(El::container(), "Setting", prefs::DEFINITIONS.iter().map(|d| setting_el(app, d)).collect()),
        (&Method::GET, ["get"]) => {
            let d = prefs::definition(req.need("id")?).ok_or(Fail::MISSING)?;
            req.list(El::container(), "Setting", vec![setting_el(app, d)])
        }
        (&Method::PUT | &Method::POST, []) => {
            let mut changes = Vec::new();
            for (k, v) in req.query.iter().filter(|(k, _)| !k.starts_with("X-Plex-")) {
                let modern = SETTINGS.iter().any(|s| s["id"].as_str() == Some(k));
                let known = prefs::definition(k);
                if known.is_none() && !modern {
                    return Err(Fail::BAD);
                }
                if let Some(d) = known {
                    let valid = match d.kind.as_str() {
                        "bool" => matches!(v.as_str(), "0" | "1" | "true" | "false"),
                        "int" => v.parse::<i64>().is_ok(),
                        "double" => v.parse::<f64>().is_ok(),
                        _ => true,
                    };
                    if !valid {
                        return Err(Fail::BAD);
                    }
                }
                changes.push((k.clone(), v.clone()));
            }
            app.prefs.set(&changes)?;
            let list: Vec<serde_json::Value> = changes.iter().map(|(k, v)| serde_json::json!({"id": k, "value": if prefs::is_secret(k) { "" } else { v }})).collect();
            app.emit("preference", serde_json::json!({"NotificationContainer": {"type": "preference", "size": list.len(), "Setting": list}}));
            empty()
        }
        _ => Err(Fail::MISSING),
    }
}

fn modern_setting(app: &App, d: &serde_json::Value) -> El {
    json_el("Setting", d, Some(app))
}

fn json_el(tag: &'static str, v: &serde_json::Value, app: Option<&App>) -> El {
    let mut el = El::new(tag);
    let Some(map) = v.as_object() else { return el };
    for (k, v) in map {
        match v {
            serde_json::Value::String(s) => el.push(k.clone(), s.clone()),
            serde_json::Value::Bool(b) => el.push(k.clone(), *b),
            serde_json::Value::Number(n) if n.is_i64() => el.push(k.clone(), n.as_i64().unwrap_or(0)),
            serde_json::Value::Number(n) => el.push(k.clone(), n.as_f64().unwrap_or(0.0)),
            serde_json::Value::Object(_) if k == "Flags" => el = el.json_object("Flags", json_el("Flags", v, None)),
            serde_json::Value::Array(a) => {
                let name = match k.as_str() {
                    "Enum" => "Enum",
                    "DependsOn" => "DependsOn",
                    "Limitation" => "Limitation",
                    _ => continue,
                };
                el.add_list(name, a.iter().map(|x| json_el(name, x, None)).collect());
            }
            _ => {}
        }
    }
    if let (Some(app), Some(id)) = (app, map.get("id").and_then(|i| i.as_str())) {
        if let Some(value) = app.prefs.raw(id) {
            let kind = map.get("type").and_then(|t| t.as_str()).unwrap_or("text").to_owned();
            el = typed(el, "value", &kind, &value);
        }
    }
    el
}

fn library_provider(app: &App, req: &Req) -> El {
    let lib = app.store.lib.read();
    let mut sections: Vec<&Section> = lib.sections.iter().filter(|s| req.user.can_see(s.id)).collect();
    sections.sort_by_key(|s| (library::kind_order(s.kind), util::fold(&s.name)));
    let pivot = |id: &'static str, key: String, kind: &'static str, title: &'static str, context: &'static str, symbol: &'static str| {
        El::new("Pivot").a("id", id).a("key", key).a("type", kind).a("title", title).a("context", context).a("symbol", symbol)
    };
    let mut dirs = vec![El::new("Directory").a("hubKey", "/hubs").a("title", "Home")];
    dirs.extend(sections.into_iter().map(|s| {
        let mut pivots = vec![pivot("recommended", format!("/hubs/sections/{}", s.id), "hub", "Recommended", "content.discover", "star")];
        let photo = s.kind == kind::PHOTO;
        if photo {
            pivots.push(pivot("timeline", "view://photo/timeline".into(), "view", "Timeline", "content.discover", "timeline"));
        }
        let all = if photo { format!("/library/sections/{}/all", s.id) } else { format!("/library/sections/{}/all?type={}", s.id, s.kind) };
        pivots.push(pivot("library", all, "list", "Library", "content.library", "library"));
        if !lib.of_kind(s.id, kind::COLLECTION).is_empty() {
            pivots.push(pivot("collections", format!("/library/sections/{}/collections", s.id), "list", "Collections", "content.collections", "stack"));
        }
        let mut dir = El::new("Directory");
        if req.flag("includeStorage") {
            let media = lib.items.values().filter(|i| i.section == s.id).flat_map(|i| &i.media);
            let (mut duration, mut size) = (0, 0);
            for m in media {
                duration += m.duration.unwrap_or(0);
                size += m.parts.iter().map(|p| p.size).sum::<i64>();
            }
            dir = dir.a("durationTotal", duration).a("storageTotal", size);
        }
        dir.a("agent", s.agent.to_string())
            .a("language", s.language.to_string())
            .a("refreshing", app.refreshing.lock().contains_key(&s.id))
            .a("scanner", s.scanner.to_string())
            .a("uuid", s.uuid.to_string())
            .a("id", s.id.to_string())
            .a("key", format!("/library/sections/{}", s.id))
            .a("hubKey", format!("/hubs/sections/{}", s.id))
            .a("type", kind::name(s.kind))
            .a("title", s.name.to_string())
            .a("updatedAt", s.updated_at)
            .a("scannedAt", s.scanned_at)
            .list("Pivot", pivots)
    }));
    let f = |key: &'static str, kind: &'static str| El::new("Feature").a("key", key).a("type", kind);
    let remove = El::new("Action").a("id", "removeFromContinueWatching").a("key", "/actions/removeFromContinueWatching");
    let features = vec![
        f("/library/sections", "content").list("Directory", dirs),
        f("/hubs/search", "search"),
        f("/library/matches", "match"),
        f("/library/metadata", "metadata"),
        f("/:/rate", "rate"),
        f("/photo/:/transcode", "imagetranscoder"),
        f("/hubs/promoted", "promoted"),
        f("/hubs/continueWatching", "continuewatching"),
        f("/:/settings", "serversettings"),
        f("/actions", "actions").list("Action", vec![remove]),
        f("/playlists", "playlist").a("flavor", "universal"),
        f("/playQueues", "playqueue").a("flavor", "universal"),
        f("/:/timeline", "timeline").a("scrobbleKey", "/:/scrobble").a("unscrobbleKey", "/:/unscrobble"),
        El::new("Feature").a("type", "manage"),
        El::new("Feature").a("type", "queryParser"),
    ];
    El::new("MediaProvider")
        .a("identifier", LIBRARY_ID)
        .a("title", "Library")
        .a("types", "video,audio,photo")
        .a("protocols", "stream,download")
        .list("Feature", features)
}

fn browse(app: &App, req: &Req, at: Option<&str>) -> R {
    let engine = base64::engine::general_purpose::STANDARD;
    let key = |p: &str| format!("/services/browse/{}", engine.encode(p));
    let decoded = match at.or(req.get("path")) {
        None => None,
        Some(k) => Some(match engine.decode(k).ok().and_then(|b| String::from_utf8(b).ok()) {
            Some(p) => p,
            None => k.to_owned(),
        }),
    };
    let entry = |p: &std::path::Path, title: String| {
        let path = app.stored_path(&p.to_string_lossy());
        El::new("Path").a("key", key(&path)).a("title", title).a("path", path)
    };
    let mut list = Vec::new();
    match &decoded {
        None => {
            list.push(entry(std::path::Path::new("/"), "/".into()));
            let mut roots: Vec<std::path::PathBuf> = ["HOME"].iter().filter_map(|v| std::env::var_os(v)).map(Into::into).collect();
            for parent in ["/Volumes", "/mnt", "/media"] {
                roots.extend(std::fs::read_dir(parent).into_iter().flatten().flatten().map(|e| e.path()));
            }
            roots.extend(["/data", "/config"].iter().map(Into::into).filter(|p: &std::path::PathBuf| p.is_dir()));
            roots.retain(|p| !app.path_map.iter().any(|(from, _)| p == std::path::Path::new(from)));
            roots.extend(app.path_map.iter().map(|(from, _)| app.real_path(from)).filter(|p| p.is_dir()));
            list.extend(roots.iter().map(|p| {
                let shown = app.stored_path(&p.to_string_lossy());
                let title = std::path::Path::new(&shown).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                entry(p, title)
            }));
        }
        Some(dir) => {
            let mut found: Vec<std::path::PathBuf> = std::fs::read_dir(app.real_path(dir))?.flatten().map(|e| e.path()).collect();
            found.sort_by_cached_key(|p| util::fold(&p.to_string_lossy()));
            for p in found {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if name.starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    list.push(entry(&p, name));
                } else if req.flag("includeFiles") {
                    let path = app.stored_path(&p.to_string_lossy());
                    list.push(El::new("File").a("key", key(&path)).a("title", name).a("path", path));
                }
            }
        }
    }
    req.list(El::container(), "Path", list)
}

pub struct Task {
    pub name: &'static str,
    pub every_days: i64,
    pub randomized: bool,
    pub setting: Option<&'static str>,
    pub on: bool,
}

const fn task(name: &'static str, every_days: i64, randomized: bool, setting: Option<&'static str>, on: bool) -> Task {
    Task { name, every_days, randomized, setting, on }
}

pub const TASKS: &[Task] = &[
    task("AutomaticUpdates", 1, false, None, false),
    task("BackupDatabase", 3, false, Some("ButlerTaskBackupDatabase"), true),
    task("ButlerTaskCleanSupplementalLogFiles", 1, false, None, false),
    task("ButlerTaskGenerateAdMarkers", 1, false, None, false),
    task("ButlerTaskGenerateCreditsMarkers", 1, true, None, true),
    task("ButlerTaskGenerateIntroMarkers", 1, false, None, true),
    task("ButlerTaskGenerateVoiceActivity", 1, true, None, false),
    task("CleanOldBundles", 7, false, Some("ButlerTaskCleanOldBundles"), true),
    task("CleanOldCacheFiles", 7, false, Some("ButlerTaskCleanOldCacheFiles"), true),
    task("CleanOldTempFiles", 1, false, None, true),
    task("DeepMediaAnalysis", 1, false, Some("ButlerTaskDeepMediaAnalysis"), true),
    task("GarbageCollectBlobs", 7, false, None, true),
    task("GarbageCollectLibraryMedia", 1, false, None, true),
    task("GenerateChapterThumbs", 1, false, None, false),
    task("GenerateMediaIndexFiles", 1, false, None, false),
    task("LoudnessAnalysis", 1, false, None, false),
    task("OptimizeDatabase", 7, false, Some("ButlerTaskOptimizeDatabase"), true),
    task("ProcessAssets", 1, false, None, true),
    task("RefreshEpgGuides", 1, true, Some("ButlerTaskRefreshEpgGuides"), true),
    task("RefreshLibraries", 1, false, Some("ButlerTaskRefreshLibraries"), false),
    task("RefreshLocalMedia", 3, false, Some("ButlerTaskRefreshLocalMedia"), true),
    task("RefreshPeriodicMetadata", 1, true, Some("ButlerTaskRefreshPeriodicMetadata"), true),
    task("UpgradeMediaAnalysis", 1, false, Some("ButlerTaskUpgradeMediaAnalysis"), true),
];

fn butler(app: &Shared, req: &Req, rest: &[&str]) -> R {
    req.admin()?;
    match (&req.method, rest) {
        (&Method::GET, []) => {
            let list = TASKS
                .iter()
                .map(|t| {
                    let on = t.setting.filter(|s| prefs::definition(s).is_some()).map_or(t.on, |s| app.prefs.flag(s));
                    let el = El::new("ButlerTask")
                        .a("name", t.name)
                        .a("interval", t.every_days)
                        .a("scheduleRandomized", t.randomized)
                        .a("enabled", on);
                    if t.name == "BackupDatabase" {
                        el.a("title", "Backup Database").a("description", "Save a copy of the library database in the backup folder")
                    } else {
                        el
                    }
                })
                .collect();
            req.reply(El::new("ButlerTasks").list("ButlerTask", list))
        }
        (_, [name]) if TASKS.iter().any(|t| t.name == *name) => empty(),
        (&Method::POST | &Method::DELETE, []) => empty(),
        _ => Err(Fail::MISSING),
    }
}

pub fn default_name() -> String {
    hostname()
}
