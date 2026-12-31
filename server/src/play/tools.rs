use std::path::PathBuf;
use std::sync::LazyLock;

fn locate(name: &str, chosen: Option<std::ffi::OsString>) -> PathBuf {
    if let Some(path) = chosen.filter(|p| !p.is_empty()) {
        return path.into();
    }
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(name)));
    beside.filter(|p| p.is_file()).unwrap_or_else(|| name.into())
}

pub static FFMPEG: LazyLock<PathBuf> = LazyLock::new(|| locate("ffmpeg", std::env::var_os("SYMPLEX_FFMPEG")));

/// ffprobe is looked for beside a chosen ffmpeg first, so both come from the same build.
pub static FFPROBE: LazyLock<PathBuf> = LazyLock::new(|| {
    let sibling = std::env::var_os("SYMPLEX_FFMPEG").map(|p| PathBuf::from(p).with_file_name("ffprobe")).filter(|p| p.is_file());
    locate("ffprobe", std::env::var_os("SYMPLEX_FFPROBE").or(sibling.map(Into::into)))
});
