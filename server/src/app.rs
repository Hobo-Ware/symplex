use crate::el::El;
use crate::model::Id;
use crate::prefs::Prefs;
use crate::store::Store;
use crate::util;
use parking_lot::{Mutex, RwLock};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::broadcast;

pub const API_VERSION: &str = "1.43.6.10100-symplex";
pub const PRODUCT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const LIBRARY_ID: &str = "com.plexapp.plugins.library";

pub struct Dirs {
    pub data: PathBuf,
    pub cache: PathBuf,
    pub transcode: PathBuf,
}

impl Dirs {
    pub fn bundle(&self, kind: u8, guid: &str) -> PathBuf {
        use crate::model::kind;
        let group = match kind {
            kind::MOVIE => "Movies",
            kind::SHOW | kind::SEASON | kind::EPISODE => "TV Shows",
            kind::ARTIST => "Artists",
            kind::ALBUM | kind::TRACK => "Albums",
            kind::COLLECTION => "Collections",
            kind::PLAYLIST => "Playlists",
            _ => "Other",
        };
        let hash = util::sha1_hex(guid);
        self.data.join("Metadata").join(group).join(&hash[..1]).join(format!("{}.bundle", &hash[1..]))
    }

    pub fn media_bundle(&self, part_hash: &str) -> PathBuf {
        let (a, b) = part_hash.split_at(1.min(part_hash.len()));
        self.data.join("Media/localhost").join(a).join(format!("{b}.bundle"))
    }
}

#[derive(Clone, Debug)]
pub struct Event {
    pub name: &'static str,
    pub json: Arc<str>,
}

#[derive(Clone, Debug)]
pub struct Activity {
    pub uuid: String,
    pub kind: &'static str,
    pub title: String,
    pub subtitle: String,
    pub progress: i32,
    pub cancellable: bool,
    pub section: Option<Id>,
    pub cancelled: Arc<std::sync::atomic::AtomicBool>,
}

impl Activity {
    pub fn el(&self) -> El {
        let mut el = El::new("Activity")
            .a("uuid", self.uuid.clone())
            .a("type", self.kind)
            .a("cancellable", self.cancellable)
            .a("userID", 1)
            .a("title", self.title.clone())
            .a("subtitle", self.subtitle.clone())
            .a("progress", self.progress);
        if let Some(s) = self.section {
            el = el.json_object("Context", El::new("Context").a("librarySectionID", s.to_string()));
        }
        el
    }
}

pub struct App {
    pub store: Store,
    pub prefs: Prefs,
    pub dirs: Dirs,
    pub machine_id: String,
    pub started_at: i64,
    pub events: broadcast::Sender<Event>,
    pub activities: Mutex<Vec<Activity>>,
    pub tokens: RwLock<crate::auth::Tokens>,
    pub refreshing: Mutex<rustc_hash::FxHashMap<Id, Arc<std::sync::atomic::AtomicBool>>>,
    pub http: reqwest::Client,
    pub path_map: Vec<(String, String)>,
    pub play: crate::play::State,
    pub scan: crate::scan::State,
    pub edit: crate::edit::State,
    pub link: crate::link::State,
    pub tv: crate::tv::State,
    pub dlna: crate::dlna::State,
    pub relay: crate::relay::State,
    pub answers: crate::api::saved::Answers,
}

pub type Shared = Arc<App>;

impl App {
    pub fn open(data: &Path, transcode: Option<PathBuf>, path_map: &[String]) -> Result<Shared, Box<dyn std::error::Error>> {
        std::fs::create_dir_all(data)?;
        let prefs = Prefs::load(&data.join("Preferences.xml"))?;
        first_run_choices(&prefs)?;
        let machine_id = machine_identifier(&prefs)?;
        let mut conn = crate::db::open(&data.join("symplex.db"))?;
        let imported: bool = conn.query_row("SELECT count(*) FROM symplex_meta WHERE key='imported_at'", [], |r| r.get::<_, i64>(0))? > 0;
        let plex_db = data.join("Plug-in Support/Databases/com.plexapp.plugins.library.db");
        let fresh: bool = conn.query_row("SELECT count(*) FROM library_sections", [], |r| r.get::<_, i64>(0))? == 0;
        if plex_db.exists() && !imported && fresh {
            let started = std::time::Instant::now();
            let rows = crate::db::import_plex(&mut conn, &plex_db)?;
            tracing::info!("imported {rows} rows from the Plex library in {:?}", started.elapsed());
        }
        let tokens = crate::auth::Tokens::load(&conn)?;
        let link = crate::link::State::load(&conn)?;
        let store = Store::new(conn)?;
        let configured = prefs.get("TranscoderTempDirectory");
        let transcode = (!configured.is_empty())
            .then(|| PathBuf::from(configured))
            .filter(|p| std::fs::create_dir_all(p).is_ok())
            .or(transcode)
            .filter(|p| std::fs::create_dir_all(p).is_ok())
            .unwrap_or_else(|| data.join("Cache/Transcode"));
        let dirs = Dirs { data: data.to_owned(), cache: data.join("Cache"), transcode: transcode.join("SymPlex") };
        std::fs::create_dir_all(&dirs.cache)?;
        std::fs::create_dir_all(&dirs.transcode)?;
        crate::seed::defaults(&store);
        Ok(Arc::new(App {
            store,
            prefs,
            dirs,
            machine_id,
            started_at: util::now(),
            events: broadcast::channel(1024).0,
            activities: Mutex::new(Vec::new()),
            tokens: RwLock::new(tokens),
            refreshing: Mutex::default(),
            http: reqwest::Client::builder()
                .user_agent(concat!("SymPlex/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(std::time::Duration::from_secs(5))
                .timeout(std::time::Duration::from_secs(20))
                .build()?,
            path_map: path_map.iter().filter_map(|p| p.split_once('=')).map(|(a, b)| (a.to_owned(), b.to_owned())).collect(),
            play: Default::default(),
            scan: Default::default(),
            edit: Default::default(),
            answers: Default::default(),
            tv: Default::default(),
            dlna: Default::default(),
            relay: Default::default(),
            link,
        }))
    }

    pub fn friendly_name(&self) -> String {
        let name = self.prefs.get("FriendlyName");
        if name.is_empty() { hostname() } else { name }
    }

    /// Passes on the settings that are kept outside the settings file.
    pub fn obey_settings(&self) {
        crate::logs::set_detail(self.prefs.flag("logDebug"), self.prefs.flag("LogVerbose"));
        crate::scan::be_gentle(self.prefs.flag("ScannerLowPriority"));
        self.relay.look_again();
    }

    pub fn real_path(&self, stored: &str) -> PathBuf {
        for (from, to) in &self.path_map {
            if let Some(rest) = stored.strip_prefix(from.as_str()).filter(|r| r.is_empty() || r.starts_with('/')) {
                return PathBuf::from(format!("{to}{rest}"));
            }
        }
        PathBuf::from(stored)
    }

    /// The reverse of `real_path`: how the library would write a path of this computer.
    pub fn stored_path(&self, real: &str) -> String {
        for (from, to) in &self.path_map {
            if let Some(rest) = real.strip_prefix(to.as_str()).filter(|r| r.is_empty() || r.starts_with('/')) {
                return format!("{from}{rest}");
            }
        }
        real.to_owned()
    }

    pub fn emit(&self, name: &'static str, payload: serde_json::Value) {
        let _ = self.events.send(Event { name, json: payload.to_string().into() });
    }
}

/// The settings that Plex's Docker image takes from the environment on its first run.
fn first_run_choices(prefs: &Prefs) -> std::io::Result<()> {
    let choices = [("ADVERTISE_IP", "customConnections"), ("ALLOWED_NETWORKS", "allowedNetworks")];
    let new: Vec<(String, String)> =
        choices.iter().filter(|(_, id)| prefs.raw(id).is_none()).filter_map(|(name, id)| Some(((*id).to_owned(), std::env::var(name).ok().filter(|v| !v.is_empty())?))).collect();
    if new.is_empty() { Ok(()) } else { prefs.set(&new) }
}

fn machine_identifier(prefs: &Prefs) -> std::io::Result<String> {
    if let Some(id) = prefs.raw("ProcessedMachineIdentifier").filter(|s| !s.is_empty()) {
        return Ok(id);
    }
    let raw = match prefs.raw("MachineIdentifier").filter(|s| !s.is_empty()) {
        Some(id) => id,
        None => uuid::Uuid::new_v4().to_string(),
    };
    let processed = util::sha1_hex(&raw);
    prefs.set(&[("MachineIdentifier".into(), raw), ("ProcessedMachineIdentifier".into(), processed.clone())])?;
    Ok(processed)
}

pub fn hostname() -> String {
    let mut buf = [0u8; 256];
    let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    if ok && end > 0 { String::from_utf8_lossy(&buf[..end]).trim_end_matches(".local").to_owned() } else { "SymPlex".into() }
}
