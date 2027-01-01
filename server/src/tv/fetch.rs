//! Reads the addresses an administrator typed for tuners and guides, with limits on size, time and redirects.

use futures_util::StreamExt;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const REDIRECTS: usize = 3;

pub static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .user_agent(concat!("SymPlex/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::limited(REDIRECTS))
        .connect_timeout(Duration::from_secs(5))
        .build()
        .unwrap_or_default()
});

pub fn is_web(source: &str) -> bool {
    let lower = source.get(..8).unwrap_or(source).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// An address as it may appear in a log: without the user name, password or query, which often hold keys.
pub fn redacted(source: &str) -> String {
    match reqwest::Url::parse(source) {
        Ok(url) if url.has_host() => format!("{}://{}/…", url.scheme(), url.host_str().unwrap_or("?")),
        _ => "a local file".into(),
    }
}

/// Copies a web address or a local file into `out`, refusing anything over `limit` bytes.
pub async fn to_file(source: &str, out: &Path, limit: u64, timeout: Duration) -> Result<u64, String> {
    let copy = async {
        let mut file = tokio::fs::File::create(out).await.map_err(|e| e.to_string())?;
        let mut size = 0u64;
        if is_web(source) {
            let reply = CLIENT.get(source).send().await.map_err(|e| e.without_url().to_string())?;
            let reply = reply.error_for_status().map_err(|e| e.without_url().to_string())?;
            let mut chunks = reply.bytes_stream();
            while let Some(chunk) = chunks.next().await {
                let chunk = chunk.map_err(|e| e.without_url().to_string())?;
                size += chunk.len() as u64;
                if size > limit {
                    return Err(format!("it is larger than {} MB", limit >> 20));
                }
                file.write_all(&chunk).await.map_err(|e| e.to_string())?;
            }
        } else {
            let path = Path::new(source.strip_prefix("file://").unwrap_or(source));
            let meta = tokio::fs::metadata(path).await.map_err(|e| e.to_string())?;
            if !path.is_absolute() || !meta.is_file() {
                return Err("it is not a file".into());
            }
            if meta.len() > limit {
                return Err(format!("it is larger than {} MB", limit >> 20));
            }
            let input = tokio::fs::File::open(path).await.map_err(|e| e.to_string())?;
            size = tokio::io::copy(&mut input.take(limit), &mut file).await.map_err(|e| e.to_string())?;
        }
        file.flush().await.map_err(|e| e.to_string())?;
        Ok(size)
    };
    tokio::time::timeout(timeout, copy).await.unwrap_or_else(|_| Err("it took too long".into()))
}

pub async fn bytes(source: &str, limit: usize, timeout: Duration) -> Result<Vec<u8>, String> {
    let read = async {
        if !is_web(source) {
            let path = Path::new(source.strip_prefix("file://").unwrap_or(source));
            let meta = tokio::fs::metadata(path).await.map_err(|e| e.to_string())?;
            if !path.is_absolute() || !meta.is_file() || meta.len() > limit as u64 {
                return Err("it is not a readable file".to_owned());
            }
            return tokio::fs::read(path).await.map_err(|e| e.to_string());
        }
        let reply = CLIENT.get(source).send().await.map_err(|e| e.without_url().to_string())?;
        let reply = reply.error_for_status().map_err(|e| e.without_url().to_string())?;
        let mut chunks = reply.bytes_stream();
        let mut out = Vec::new();
        while let Some(chunk) = chunks.next().await {
            out.extend_from_slice(&chunk.map_err(|e| e.without_url().to_string())?);
            if out.len() > limit {
                return Err("the answer is too large".into());
            }
        }
        Ok(out)
    };
    tokio::time::timeout(timeout, read).await.unwrap_or_else(|_| Err("it took too long".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_logged_address_names_the_host_and_nothing_secret() {
        assert_eq!(redacted("http://me:pass@tv.example/list?key=1"), "http://tv.example/…");
        assert_eq!(redacted("rtsp://me:pass@10.0.0.2:554/one"), "rtsp://10.0.0.2/…");
        assert_eq!(redacted("udp://239.0.0.1:1234"), "udp://239.0.0.1/…");
        assert_eq!(redacted("/media/guide.xml"), "a local file");
        assert_eq!(redacted("file:///media/guide.xml"), "a local file");
    }
}
