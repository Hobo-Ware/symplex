mod api;
mod app;
mod auth;
mod db;
mod dlna;
mod edit;
mod el;
mod http;
mod lang;
mod link;
mod listen;
mod logs;
mod model;
mod names;
mod owners;
mod packed;
mod play;
mod prefs;
mod query;
mod relay;
mod render;
mod scan;
mod seed;
mod shelf;
mod small;
mod store;
mod tags;
mod tls;
mod tv;
mod util;

#[global_allocator]
static MEMORY: mimalloc::MiMalloc = mimalloc::MiMalloc;

use clap::Parser;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "symplex", version, about = "An open source media server that speaks the Plex Media Server API")]
struct Args {
    #[arg(long, env = "SYMPLEX_DATA_DIR", help = "Folder with Preferences.xml and the library. An existing Plex folder works")]
    data_dir: Option<PathBuf>,
    #[arg(long, env = "SYMPLEX_PORT", default_value_t = 32400)]
    port: u16,
    #[arg(long, env = "SYMPLEX_BIND", default_value = "::")]
    bind: IpAddr,
    #[arg(long, env = "SYMPLEX_TRANSCODE_DIR", help = "Folder for temporary playback files")]
    transcode_dir: Option<PathBuf>,
    #[arg(long, env = "SYMPLEX_PATH_MAP", value_delimiter = ',', help = "Where media folders live on this computer, as OLD=NEW pairs")]
    path_map: Vec<String>,
    #[arg(long, env = "SYMPLEX_DLNA_PORT", default_value_t = 32469, help = "Port of the DLNA server, used while it is switched on")]
    dlna_port: u16,
    #[arg(long, env = "SYMPLEX_RELAY_CA", help = "Extra certificate authorities to trust for your relay and certificate service, as a PEM file")]
    relay_ca: Option<PathBuf>,
}

fn default_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("PLEX_MEDIA_SERVER_APPLICATION_SUPPORT_DIR") {
        return PathBuf::from(dir).join("Plex Media Server");
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into()));
    if cfg!(target_os = "macos") { home.join("Library/Application Support/SymPlex") } else { home.join(".local/share/symplex") }
}

fn give_back_memory() {
    // SAFETY: it only returns free pages of the calling thread to the system.
    unsafe { libmimalloc_sys::mi_collect(true) }
}

/// Linux backs memory with pages of 2 MB and keeps a whole one when only part of it is given back.
/// This is not a setting of the process, because ffmpeg would take that over.
#[cfg(target_os = "linux")]
fn use_small_pages() {
    let ours = Box::new(0u8);
    let here = std::ptr::from_ref(std::hint::black_box(&*ours)) as usize;
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let ranges = maps.lines().filter_map(|line| line.split_once(' ')?.0.split_once('-'));
    let mut ranges = ranges.filter_map(|(from, to)| Some((usize::from_str_radix(from, 16).ok()?, usize::from_str_radix(to, 16).ok()?)));
    if let Some((from, to)) = ranges.find(|(from, to)| (*from..*to).contains(&here)) {
        // SAFETY: the range is memory of this process, and the advice does not change what it holds.
        unsafe { libc::madvise(from as *mut libc::c_void, to - from, libc::MADV_NOHUGEPAGE) };
    }
}

/// `mi_option_purge_delay` in mimalloc.h, which the bindings leave out.
const MILLISECONDS_BEFORE_GIVING_BACK: libmimalloc_sys::mi_option_t = 15;

fn give_back_at_once() {
    // SAFETY: it only changes a number that the allocator reads.
    unsafe { libmimalloc_sys::mi_option_set(MILLISECONDS_BEFORE_GIVING_BACK, 0) }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    give_back_at_once();
    #[cfg(target_os = "linux")]
    use_small_pages();
    tokio::runtime::Builder::new_multi_thread().enable_all().on_thread_park(give_back_memory).build()?.block_on(serve())
}

async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let data = args.data_dir.unwrap_or_else(default_data_dir);
    logs::start(&data);
    std::fs::create_dir_all(&data)?;
    shelf::start(&data);
    let app = app::App::open(&data, args.transcode_dir, &args.path_map)?;
    app.obey_settings();
    give_back_memory();
    let address = SocketAddr::new(args.bind, args.port);
    let listener = tokio::net::TcpListener::bind(address).await.map_err(|e| cannot_listen(&e, address))?;
    tracing::info!("SymPlex {} is ready on http://localhost:{}", app::PRODUCT_VERSION, args.port);
    edit::announce_setup(&app);
    play::start(&app);
    scan::start(&app);
    link::start(&app, args.port);
    tv::start(&app);
    dlna::start(&app, args.bind, args.dlna_port, args.port);
    let service = api::service(app.clone()).into_make_service_with_connect_info::<listen::Peer>();
    let stopping = app.clone();
    let stop = async move {
        stop_signal().await;
        play::shutdown(&stopping);
        dlna::shutdown(&stopping);
    };
    let doors = listen::Doors::new(listener, app.clone());
    relay::start(&app, doors.entrance(), args.relay_ca);
    axum::serve(doors, service).with_graceful_shutdown(stop).await?;
    app.store.db.flush().await;
    if let Err(e) = db::empty_journal(&data.join("symplex.db")) {
        tracing::warn!("the database journal was not emptied: {e}");
    }
    Ok(())
}

fn cannot_listen(e: &std::io::Error, address: SocketAddr) -> String {
    let port = address.port();
    match e.kind() {
        std::io::ErrorKind::AddrInUse => format!("port {port} is in use, most likely by Plex. Stop Plex, or choose another port with --port"),
        _ => format!("cannot listen on {address}: {e}"),
    }
}

async fn stop_signal() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("listen for SIGTERM");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
