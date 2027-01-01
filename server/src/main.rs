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
mod play;
mod prefs;
mod query;
mod render;
mod scan;
mod seed;
mod store;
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
}

fn default_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("PLEX_MEDIA_SERVER_APPLICATION_SUPPORT_DIR") {
        return PathBuf::from(dir).join("Plex Media Server");
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| ".".into()));
    if cfg!(target_os = "macos") { home.join("Library/Application Support/SymPlex") } else { home.join(".local/share/symplex") }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let data = args.data_dir.unwrap_or_else(default_data_dir);
    logs::start(&data);
    let app = app::App::open(&data, args.transcode_dir, &args.path_map)?;
    app.obey_settings();
    let address = SocketAddr::new(args.bind, args.port);
    let listener = tokio::net::TcpListener::bind(address).await?;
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
    axum::serve(listen::Doors::new(listener, app.clone()), service).with_graceful_shutdown(stop).await?;
    app.store.db.flush().await;
    if let Err(e) = db::empty_journal(&data.join("symplex.db")) {
        tracing::warn!("the database journal was not emptied: {e}");
    }
    Ok(())
}

async fn stop_signal() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("listen for SIGTERM");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
