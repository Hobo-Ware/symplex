//! Finding and running ffmpeg and ffprobe.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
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

static GENTLE: AtomicBool = AtomicBool::new(false);

/// Whether scanning gives way to playback and other programs.
pub fn be_gentle(on: bool) {
    GENTLE.store(on, Ordering::Relaxed);
}

static FFMPEG: LazyLock<PathBuf> = LazyLock::new(|| locate("ffmpeg"));
static FFPROBE: LazyLock<PathBuf> = LazyLock::new(|| locate("ffprobe"));

async fn run(mut command: Command, args: &[OsString], limit: Duration) -> Option<Vec<u8>> {
    let child = command.args(args).stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).output();
    match tokio::time::timeout(limit, child).await {
        Ok(Ok(out)) if out.status.success() => Some(out.stdout),
        Ok(Err(e)) => {
            tracing::warn!("cannot run a media tool: {e}");
            None
        }
        _ => None,
    }
}

fn quiet(args: &[OsString]) -> Vec<OsString> {
    let mut all: Vec<OsString> = ["-v", "error", "-nostdin", "-y"].map(Into::into).into();
    all.extend_from_slice(args);
    all
}

pub async fn ffmpeg(args: &[OsString], limit: Duration) -> Option<Vec<u8>> {
    run(scan_command(&FFMPEG), &quiet(args), limit).await
}

/// Like `ffmpeg`, at a lower priority than whatever is playing.
pub async fn ffmpeg_in_background(args: &[OsString], limit: Duration) -> Option<Vec<u8>> {
    run(at_low_priority(Command::new(&*FFMPEG)), &quiet(args), limit).await
}

fn scan_command(program: &Path) -> Command {
    let command = Command::new(program);
    if GENTLE.load(Ordering::Relaxed) { at_low_priority(command) } else { command }
}

fn at_low_priority(mut command: Command) -> Command {
    // SAFETY: nice() is async-signal-safe, which is all that may run between fork and exec.
    unsafe {
        command.pre_exec(|| {
            libc::nice(10);
            Ok(())
        });
    }
    command
}

pub async fn ffprobe(args: &[OsString]) -> Option<Vec<u8>> {
    run(scan_command(&FFPROBE), args, Duration::from_secs(90)).await
}

pub async fn ffprobe_works() -> bool {
    let answer = run(scan_command(&FFPROBE), &["-version".into()], Duration::from_secs(10)).await;
    answer.is_some_and(|out| out.starts_with(b"ffprobe"))
}

/// A path as an ffmpeg input, so a file name can never be read as an option or a protocol.
pub fn input(path: &Path) -> OsString {
    let mut out = OsString::from("file:");
    out.push(path);
    out
}
