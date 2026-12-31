//! Finding and running ffmpeg and ffprobe.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::process::Command;

fn locate(name: &str) -> PathBuf {
    let given = std::env::var_os(format!("SYMPLEX_{}", name.to_ascii_uppercase()));
    if let Some(path) = given.map(PathBuf::from) {
        return path;
    }
    let sibling = |dir: Option<PathBuf>| dir.map(|d| d.join(name)).filter(|p| p.is_file());
    let beside_ffmpeg = std::env::var_os("SYMPLEX_FFMPEG").and_then(|f| Path::new(&f).parent().map(Path::to_owned));
    let beside_server = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_owned));
    sibling(beside_ffmpeg).or_else(|| sibling(beside_server)).unwrap_or_else(|| name.into())
}

static FFMPEG: LazyLock<PathBuf> = LazyLock::new(|| locate("ffmpeg"));
static FFPROBE: LazyLock<PathBuf> = LazyLock::new(|| locate("ffprobe"));

async fn run(program: &Path, args: &[OsString], limit: Duration) -> Option<Vec<u8>> {
    let child = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).output();
    match tokio::time::timeout(limit, child).await {
        Ok(Ok(out)) if out.status.success() => Some(out.stdout),
        Ok(Err(e)) => {
            tracing::warn!("cannot run {}: {e}", program.display());
            None
        }
        _ => None,
    }
}

pub async fn ffmpeg(args: &[OsString], limit: Duration) -> Option<Vec<u8>> {
    let mut all: Vec<OsString> = ["-v", "error", "-nostdin", "-y"].map(Into::into).into();
    all.extend_from_slice(args);
    run(&FFMPEG, &all, limit).await
}

pub async fn ffprobe(args: &[OsString]) -> Option<Vec<u8>> {
    run(&FFPROBE, args, Duration::from_secs(90)).await
}

/// A path as an ffmpeg input, so a file name can never be read as an option or a protocol.
pub fn input(path: &Path) -> OsString {
    let mut out = OsString::from("file:");
    out.push(path);
    out
}
