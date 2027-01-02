//! The certificate for the name the relay gives this server, fetched from an ACME service such as
//! Let's Encrypt. Its TLS-ALPN-01 check arrives through the relay like any viewer.

use super::write_private;
use crate::app::Shared;
use crate::util;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, BodyWrapper, BytesResponse, ChallengeType, Error, HttpClient, Identifier, NewAccount, NewOrder, Order, OrderStatus,
    RetryPolicy,
};
use parking_lot::{Mutex, RwLock};
use rcgen::{CertificateParams, CustomExtension, KeyPair};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::sleep;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::ring;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::rustls::server::{ClientHello, ResolvesServerCert};
use tokio_rustls::rustls::sign::CertifiedKey;

/// The ALPN name a certificate service asks for when it checks a name (RFC 8737).
pub const PROOF_ALPN: &[u8] = b"acme-tls/1";
/// Let's Encrypt allows five failed checks of a name in an hour. Waits that start at two minutes and
/// double stay within that.
const RETRY_FIRST: Duration = Duration::from_secs(120);
const RETRY_LONGEST: Duration = Duration::from_secs(6 * 3600);
const AT_LEAST_BETWEEN: Duration = Duration::from_secs(30);
const LOOK_AGAIN: i64 = 3600;
const CHECKED_WITHIN: Duration = Duration::from_secs(90);

type Broken = Box<dyn std::error::Error + Send + Sync>;

struct Current {
    config: Arc<ServerConfig>,
    from: i64,
    until: i64,
}

pub struct Certificates {
    folder: PathBuf,
    host: String,
    directory: String,
    current: RwLock<Option<Current>>,
    proof: Mutex<Option<Arc<ServerConfig>>>,
}

impl Certificates {
    pub fn open(folder: PathBuf, host: String, directory: String) -> Certificates {
        let certificates = Certificates { folder, host, directory, current: RwLock::new(None), proof: Mutex::new(None) };
        *certificates.current.write() = std::fs::read(certificates.file()).ok().and_then(|pem| read(&pem).ok());
        certificates
    }

    fn tag(&self) -> String {
        util::sha1_hex(&self.directory)[..10].to_owned()
    }

    fn file(&self) -> PathBuf {
        self.folder.join(format!("{}-{}.pem", self.host, self.tag()))
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn held(&self) -> bool {
        self.current.read().is_some()
    }

    /// What to answer a viewer with, or the certificate service while it checks the name.
    pub fn config(&self, proving: bool) -> Option<Arc<ServerConfig>> {
        if proving { self.proof.lock().clone() } else { self.current.read().as_ref().map(|c| c.config.clone()) }
    }

    fn ran_out(&self) -> bool {
        self.current.read().as_ref().is_some_and(|c| c.until <= util::now())
    }

    /// When to fetch the next one: once a third of its life is left.
    fn renew_at(&self) -> Option<i64> {
        self.current.read().as_ref().map(|c| c.until - (c.until - c.from) / 3)
    }

    /// Fetches the certificate and renews it. One that cannot be renewed stays in use.
    pub async fn keep(&self, app: &Shared, web: reqwest::Client, mut linked: watch::Receiver<bool>) {
        let mut wait = RETRY_FIRST;
        loop {
            if let Some(left) = self.renew_at().map(|due| due - util::now()).filter(|left| *left > 0) {
                sleep(Duration::from_secs(left.min(LOOK_AGAIN) as u64)).await;
                continue;
            }
            if linked.wait_for(|up| *up).await.is_err() {
                return;
            }
            let mut ordered = self.order(&web).await;
            if ordered.as_ref().is_err_and(|e| stale_nonce(e.as_ref())) {
                ordered = self.order(&web).await;
            }
            match ordered {
                Ok(()) => {
                    tracing::info!("watching from outside: certificate for {} fetched", self.host);
                    app.relay.certified();
                    if self.renew_at().is_some_and(|due| due <= util::now()) {
                        tracing::warn!("watching from outside: the new certificate is due already, so check this server's clock");
                        sleep(wait).await;
                        wait = (wait * 2).min(RETRY_LONGEST);
                    } else {
                        wait = RETRY_FIRST;
                        sleep(AT_LEAST_BETWEEN).await;
                    }
                }
                Err(e) => {
                    let what = match (self.held(), self.ran_out()) {
                        (false, _) => "No certificate yet",
                        (true, false) => "The certificate could not be renewed, so the current one stays in use",
                        (true, true) => "The certificate has run out and could not be renewed",
                    };
                    let why = format!("{what}: {}.", described(e.as_ref()));
                    tracing::warn!("watching from outside: {why}");
                    app.relay.certificate_failed(why, self.held() && !self.ran_out());
                    sleep(wait).await;
                    wait = (wait * 2).min(RETRY_LONGEST);
                }
            }
        }
    }

    async fn account(&self, web: &reqwest::Client) -> Result<Account, Broken> {
        let file = self.folder.join(format!("account-{}.json", self.tag()));
        let builder = Account::builder_with_http(Box::new(Web(web.clone())));
        if let Ok(stored) = std::fs::read(&file) {
            let credentials: AccountCredentials = serde_json::from_slice(&stored)?;
            return Ok(builder.from_credentials(credentials).await?);
        }
        let new = NewAccount { contact: &[], terms_of_service_agreed: true, only_return_existing: false };
        let (account, credentials) = builder.create(&new, self.directory.clone(), None).await?;
        write_private(&file, &serde_json::to_vec(&credentials)?)?;
        Ok(account)
    }

    async fn order(&self, web: &reqwest::Client) -> Result<(), Broken> {
        let account = self.account(web).await?;
        let names = [Identifier::Dns(self.host.clone())];
        let mut order = match account.new_order(&NewOrder::new(&names)).await {
            Ok(order) => order,
            Err(e) => {
                if matches!(&e, Error::Api(p) if p.r#type.as_deref().is_some_and(|t| t.ends_with("accountDoesNotExist"))) {
                    let _ = std::fs::remove_file(self.folder.join(format!("account-{}.json", self.tag())));
                }
                return Err(e.into());
            }
        };
        let checked = self.prove(&mut order).await;
        *self.proof.lock() = None;
        checked?;
        let key = order.finalize().await?;
        let chain = order.poll_certificate(&RetryPolicy::new().timeout(CHECKED_WITHIN)).await?;
        let pem = format!("{key}\n{chain}");
        let next = read(pem.as_bytes())?;
        write_private(&self.file(), pem.as_bytes())?;
        *self.current.write() = Some(next);
        Ok(())
    }

    async fn prove(&self, order: &mut Order) -> Result<(), Broken> {
        let mut authorizations = order.authorizations();
        while let Some(next) = authorizations.next().await {
            let mut authorization = next?;
            match authorization.status {
                AuthorizationStatus::Valid => continue,
                AuthorizationStatus::Pending => {}
                other => return Err(format!("the name's check is {other:?}").into()),
            }
            let mut challenge = authorization.challenge(ChallengeType::TlsAlpn01).ok_or("the service does not offer the TLS-ALPN-01 check")?;
            let answer = challenge.key_authorization();
            *self.proof.lock() = Some(proof(&self.host, answer.digest().as_ref())?);
            challenge.set_ready().await?;
        }
        match order.poll_ready(&RetryPolicy::new().timeout(CHECKED_WITHIN)).await? {
            OrderStatus::Ready => Ok(()),
            _ => Err("the certificate service could not reach this name through the relay".into()),
        }
    }
}

/// The service turns down some requests only for their one-time number, and a fresh try is welcome.
fn stale_nonce(e: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    matches!(e.downcast_ref::<Error>(), Some(Error::Api(p)) if p.r#type.as_deref().is_some_and(|t| t.ends_with(":badNonce")))
}

/// An error with its causes, which say what really went wrong.
fn described(e: &(dyn std::error::Error + Send + Sync)) -> String {
    let mut out = e.to_string();
    let mut cause = e.source();
    while let Some(next) = cause {
        let text = next.to_string();
        if !out.contains(&text) {
            out = format!("{out}: {text}");
        }
        cause = next.source();
    }
    out.trim_end_matches('.').to_owned()
}

/// A certificate handed out as it is. The usual check of it against its key would refuse the critical
/// extension that the proof of a name must carry.
#[derive(Debug)]
struct Given(Arc<CertifiedKey>);

impl ResolvesServerCert for Given {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }
}

#[expect(deprecated, reason = "the newer provider needs a C toolchain with CMake in every build")]
fn answering(chain: Vec<CertificateDer<'static>>, key: PrivateKeyDer<'static>, protocol: &[u8]) -> Result<Arc<ServerConfig>, Broken> {
    let certified = CertifiedKey::new(chain, ring::sign::any_supported_type(&key)?);
    let builder = ServerConfig::builder_with_provider(Arc::new(ring::default_provider())).with_safe_default_protocol_versions()?;
    let mut config = builder.with_no_client_auth().with_cert_resolver(Arc::new(Given(Arc::new(certified))));
    config.alpn_protocols = vec![protocol.to_vec()];
    Ok(Arc::new(config))
}

/// The throwaway certificate that shows the service this server holds the name.
fn proof(host: &str, digest: &[u8]) -> Result<Arc<ServerConfig>, Broken> {
    let mut params = CertificateParams::new(vec![host.to_owned()])?;
    params.custom_extensions = vec![CustomExtension::new_acme_identifier(digest)];
    let key = KeyPair::generate()?;
    let certificate = params.self_signed(&key)?;
    answering(vec![certificate.der().clone()], PrivateKeyDer::Pkcs8(key.serialize_der().into()), PROOF_ALPN)
}

/// A private key and its chain in one PEM text, so that the two can never be out of step.
fn read(pem: &[u8]) -> Result<Current, Broken> {
    let chain = CertificateDer::pem_slice_iter(pem).collect::<Result<Vec<_>, _>>()?;
    let (from, until) = chain.first().and_then(|leaf| validity(leaf)).ok_or("the certificate holds no dates")?;
    let key = PrivateKeyDer::from_pem_slice(pem)?;
    CertifiedKey::new(chain.clone(), ring::sign::any_supported_type(&key)?).keys_match()?;
    Ok(Current { config: answering(chain, key, b"http/1.1")?, from, until })
}

/// One DER element: its tag, what is in it and what follows it.
fn element(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = input.split_first()?;
    let (&first, mut rest) = rest.split_first()?;
    let mut length = usize::from(first);
    if first & 0x80 != 0 {
        let count = usize::from(first & 0x7f);
        if count == 0 || count > 4 || count > rest.len() {
            return None;
        }
        length = rest[..count].iter().fold(0, |sum, b| sum << 8 | usize::from(*b));
        rest = &rest[count..];
    }
    (length <= rest.len()).then(|| (tag, &rest[..length], &rest[length..]))
}

fn moment((tag, text): (u8, &[u8])) -> Option<i64> {
    let format = match tag {
        0x17 => "%y%m%d%H%M%SZ",
        0x18 => "%Y%m%d%H%M%SZ",
        _ => return None,
    };
    let civil = jiff::civil::DateTime::strptime(format, std::str::from_utf8(text).ok()?).ok()?;
    Some(civil.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp().as_second())
}

/// From when to when a certificate holds, in seconds since 1970.
fn validity(certificate: &[u8]) -> Option<(i64, i64)> {
    let mut inside = element(element(certificate)?.1)?.1;
    let (tag, _, after) = element(inside)?;
    if tag == 0xa0 {
        inside = after;
    }
    for _ in 0..3 {
        inside = element(inside)?.2;
    }
    let (from, until_and_rest) = element(element(inside)?.1).map(|(tag, text, rest)| ((tag, text), rest))?;
    let (tag, text, _) = element(until_and_rest)?;
    Some((moment(from)?, moment((tag, text))?))
}

/// The ACME client's requests, sent with the HTTP library the server already has.
struct Web(reqwest::Client);

impl HttpClient for Web {
    fn request(&self, request: http::Request<BodyWrapper<Bytes>>) -> Pin<Box<dyn Future<Output = Result<BytesResponse, Error>> + Send>> {
        let web = self.0.clone();
        Box::pin(async move {
            let failed = |e: reqwest::Error| Error::Other(Box::new(e));
            let (parts, body) = request.into_parts();
            let Ok(body) = body.collect().await;
            let body = body.to_bytes();
            let reply = web.request(parts.method, parts.uri.to_string()).headers(parts.headers).body(body).send().await.map_err(failed)?;
            let (status, headers) = (reply.status(), reply.headers().clone());
            let mut out = http::Response::new(Full::new(reply.bytes().await.map_err(failed)?));
            *out.status_mut() = status;
            *out.headers_mut() = headers;
            Ok(BytesResponse::from(out))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(from: i32, until: i32) -> (String, String) {
        let mut params = CertificateParams::new(vec!["a.relay.test".to_owned()]).unwrap();
        params.not_before = rcgen::date_time_ymd(from, 1, 2);
        params.not_after = rcgen::date_time_ymd(until, 3, 4);
        let key = KeyPair::generate().unwrap();
        (key.serialize_pem(), params.self_signed(&key).unwrap().pem())
    }

    #[test]
    fn the_dates_of_a_certificate_are_read() {
        let (key, certificate) = made(2025, 2027);
        let current = read(format!("{key}\n{certificate}").as_bytes()).unwrap();
        assert_eq!((current.from, current.until), (1_735_776_000, 1_804_118_400));
        let (key, certificate) = made(2049, 2051);
        let late = read(format!("{key}\n{certificate}").as_bytes()).unwrap();
        assert!(late.until - late.from > 700 * 86_400, "a date past 2049 is written another way");
    }

    #[test]
    fn a_certificate_is_renewed_with_a_third_of_its_life_left_and_kept_on_disk() {
        let folder = tempfile::tempdir().unwrap();
        let first = Certificates::open(folder.path().into(), "a.relay.test".into(), "https://ca.test/dir".into());
        assert!(!first.held() && first.renew_at().is_none() && first.config(false).is_none() && first.config(true).is_none());
        let (key, certificate) = made(2025, 2027);
        std::fs::write(first.file(), format!("{key}\n{certificate}")).unwrap();
        let again = Certificates::open(folder.path().into(), "a.relay.test".into(), "https://ca.test/dir".into());
        let due = again.renew_at().unwrap();
        assert!(again.held() && due > 1_781_000_000 && due < 1_782_000_000, "{due}");
        assert!(!Certificates::open(folder.path().into(), "a.relay.test".into(), "https://other.test/dir".into()).held());
        std::fs::write(again.file(), format!("{}\n{certificate}", KeyPair::generate().unwrap().serialize_pem())).unwrap();
        assert!(!Certificates::open(folder.path().into(), "a.relay.test".into(), "https://ca.test/dir".into()).held(), "another key");
        std::fs::write(again.file(), b"-----BEGIN CERTIFICATE-----\nQUJD\n-----END CERTIFICATE-----\n").unwrap();
        assert!(!Certificates::open(folder.path().into(), "a.relay.test".into(), "https://ca.test/dir".into()).held());
    }

    #[test]
    fn damaged_certificates_never_panic() {
        let (key, certificate) = made(2025, 2027);
        let pem = format!("{key}\n{certificate}");
        for data in util::mangled(pem.as_bytes(), 500) {
            let _ = read(&data);
        }
        let der = CertificateDer::pem_slice_iter(pem.as_bytes()).next().unwrap().unwrap();
        for data in util::mangled(&der, 3000) {
            let _ = validity(&data);
        }
    }

    #[test]
    fn the_proof_certificate_can_be_made() {
        assert!(proof("a.relay.test", &[7; 32]).is_ok_and(|c| c.alpn_protocols == [PROOF_ALPN.to_vec()]));
    }
}
