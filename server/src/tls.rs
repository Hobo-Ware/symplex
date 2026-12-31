//! The owner's own certificate, which lets the server answer HTTPS.

use crate::app::Shared;
use p12_keystore::{KeyStore, Pkcs12ImportPolicy};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::crypto::ring;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use tokio_rustls::rustls::ServerConfig;

type Source = (PathBuf, String, Option<SystemTime>);

pub struct Certificate {
    app: Shared,
    loaded: Mutex<Option<(Source, Option<TlsAcceptor>)>>,
}

impl Certificate {
    pub fn new(app: Shared) -> Certificate {
        Certificate { app, loaded: Mutex::new(None) }
    }

    /// The certificate as it is on disk now, so a renewed one is used without a restart.
    pub fn current(&self) -> Option<TlsAcceptor> {
        let given = self.app.prefs.get("customCertificatePath");
        if given.is_empty() {
            return None;
        }
        let path = self.app.real_path(&given);
        let changed = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let source = (path, self.app.prefs.get("customCertificateKey"), changed);
        let mut loaded = self.loaded.lock();
        if let Some((_, acceptor)) = loaded.as_ref().filter(|(from, _)| *from == source) {
            return acceptor.clone();
        }
        let earlier = loaded.take().filter(|(from, _)| from.0 == source.0).and_then(|(_, acceptor)| acceptor);
        let acceptor = match open(&source.0, &source.1) {
            Ok(acceptor) => {
                tracing::info!("answering HTTPS with your certificate");
                Some(acceptor)
            }
            Err(e) => {
                tracing::warn!("cannot use the certificate {}: {e}", source.0.display());
                earlier
            }
        };
        *loaded = Some((source, acceptor.clone()));
        acceptor
    }
}

#[expect(deprecated, reason = "the newer provider needs a C toolchain with CMake in every build")]
fn open(path: &Path, password: &str) -> Result<TlsAcceptor, Box<dyn std::error::Error>> {
    let store = KeyStore::from_pkcs12(&std::fs::read(path)?, password, Pkcs12ImportPolicy::Strict)?;
    let (_, chain) = store.private_key_chain().ok_or("it holds no private key with a certificate")?;
    let certificates = chain.certs().iter().map(|c| CertificateDer::from(c.as_der().to_vec())).collect();
    let key = PrivatePkcs8KeyDer::from(chain.key().as_der().to_vec());
    let mut config = ServerConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certificates, key.into())?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(config)))
}
