use clap::Parser;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};
use symplex_relay::protocol;
use symplex_relay::serve::{Access, Limits, Relay, TlsSource, serve};
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::ring;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};

#[derive(Parser)]
#[command(name = "symplex-relay", version, about = "Lets people reach SymPlex servers that have no open port. It never reads what viewers send.")]
struct Args {
    #[arg(long, env = "SYMPLEX_RELAY_DOMAIN", help = "This relay's name. Every server gets a name under it, so *.DOMAIN must point here too")]
    domain: String,
    #[arg(long, env = "SYMPLEX_RELAY_CERT", help = "Certificate chain for DOMAIN, as a PEM file. A renewed file is picked up by itself")]
    cert: PathBuf,
    #[arg(long, env = "SYMPLEX_RELAY_KEY", help = "The certificate's private key, as a PEM file")]
    key: PathBuf,
    #[arg(long, env = "SYMPLEX_RELAY_LISTEN", default_value = "[::]:443")]
    listen: SocketAddr,
    #[arg(long, env = "SYMPLEX_RELAY_INVITE", hide_env_values = true, help = "Word a server must give to use this relay")]
    invite: Option<String>,
    #[arg(long = "allow-key", env = "SYMPLEX_RELAY_ALLOW_KEYS", value_delimiter = ',', help = "Public key of a server that may use this relay")]
    allow_keys: Vec<String>,
    #[arg(long, help = "Let any server use this relay")]
    open: bool,
    #[arg(long, env = "SYMPLEX_RELAY_LIMIT_MBIT", help = "Most megabits a second for each server. No limit unless given")]
    limit_mbit: Option<u64>,
    #[arg(long, default_value_t = 4096, help = "Most connections at once")]
    connections: usize,
    #[arg(long, default_value_t = 64, help = "Most connections at once from one address")]
    per_address: u32,
    #[arg(long, default_value_t = 128, help = "Most viewer connections at once for one server, up to 128")]
    per_server: u32,
    #[arg(long, default_value_t = 1000, help = "Most servers at once")]
    servers: usize,
    #[arg(long, default_value_t = 10, help = "Seconds a new connection has to say which server it wants")]
    greeting_seconds: u64,
    #[arg(long, default_value_t = 600, help = "Seconds a viewer connection may be silent")]
    idle_seconds: u64,
}

type Loaded = Option<((Option<SystemTime>, Option<SystemTime>), Arc<ServerConfig>)>;

#[expect(deprecated, reason = "the newer provider needs a C toolchain with CMake in every build")]
fn open(cert: &Path, key: &Path) -> Result<Arc<ServerConfig>, Box<dyn std::error::Error>> {
    let chain = CertificateDer::pem_file_iter(cert)?.collect::<Result<Vec<_>, _>>()?;
    let mut config = ServerConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(chain, PrivateKeyDer::from_pem_file(key)?)?;
    config.alpn_protocols = vec![protocol::ALPN.to_vec()];
    Ok(Arc::new(config))
}

/// The certificate as it is on disk now. One that cannot be read leaves the last good one in use.
fn reloading(cert: PathBuf, key: PathBuf) -> Result<TlsSource, Box<dyn std::error::Error>> {
    let changed = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let first = open(&cert, &key).map_err(|e| format!("cannot use the certificate {}: {e}", cert.display()))?;
    let loaded: Mutex<Loaded> = Mutex::new(Some(((changed(&cert), changed(&key)), first)));
    Ok(Box::new(move || {
        let now = (changed(&cert), changed(&key));
        let mut loaded = loaded.lock().unwrap_or_else(PoisonError::into_inner);
        if loaded.as_ref().is_none_or(|(from, _)| *from != now) {
            match open(&cert, &key) {
                Ok(config) => *loaded = Some((now, config)),
                Err(e) => tracing::warn!("cannot use the new certificate {}: {e}", cert.display()),
            }
        }
        loaded.as_ref().map(|(_, config)| config.clone())
    }))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let levels = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt().with_env_filter(levels).init();
    let invite = args.invite.filter(|word| !word.is_empty());
    let keys: Vec<String> = args.allow_keys.into_iter().filter(|k| !k.is_empty()).collect();
    if invite.is_none() && keys.is_empty() && !args.open {
        return Err("say who may use this relay: --invite WORD, --allow-key KEY, or --open for anyone".into());
    }
    let limits = Limits {
        connections: args.connections,
        per_address: args.per_address,
        per_server: args.per_server,
        servers: args.servers,
        greeting: Duration::from_secs(args.greeting_seconds.max(1)),
        idle: Duration::from_secs(args.idle_seconds.max(1)),
        speed: args.limit_mbit.filter(|m| *m > 0).map(|m| m.saturating_mul(125_000)),
    };
    let relay = Relay::new(&args.domain, reloading(args.cert, args.key)?, Access { open: args.open, invite, keys }, limits);
    let listener = tokio::net::TcpListener::bind(args.listen).await.map_err(|e| format!("cannot listen on {}: {e}", args.listen))?;
    tracing::info!("relay for *.{} on {}", args.domain, args.listen);
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        () = serve(listener, relay) => {}
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    Ok(())
}
