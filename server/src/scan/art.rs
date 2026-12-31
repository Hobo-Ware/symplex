//! Pictures made or kept on this computer.

use super::tools;
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

/// One JPEG frame, `at` seconds into a video, no wider than `width`.
pub async fn frame(path: &Path, at: f64, width: u32) -> Option<Vec<u8>> {
    let args: [OsString; 14] = [
        "-ss".into(),
        format!("{at:.3}").into(),
        "-i".into(),
        tools::input(path),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        format!("scale='min({width},iw)':-2").into(),
        "-q:v".into(),
        "4".into(),
        "-f".into(),
        "image2pipe".into(),
        "-vcodec".into(),
        "mjpeg".into(),
    ];
    let mut args = args.to_vec();
    args.push("pipe:1".into());
    tools::ffmpeg(&args, Duration::from_secs(60)).await.filter(|b| b.starts_with(&[0xff, 0xd8]))
}
