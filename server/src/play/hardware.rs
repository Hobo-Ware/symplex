//! Which video encoder chips work on this machine, found by trying them once.

use super::tools::FFMPEG;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::OnceCell;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Accel {
    Software,
    VideoToolbox,
    Vaapi,
    Nvenc,
    Qsv,
}

impl Accel {
    pub fn encoder(self, hevc: bool) -> &'static str {
        match (self, hevc) {
            (Accel::Software, false) => "libx264",
            (Accel::Software, true) => "libx265",
            (Accel::VideoToolbox, false) => "h264_videotoolbox",
            (Accel::VideoToolbox, true) => "hevc_videotoolbox",
            (Accel::Vaapi, false) => "h264_vaapi",
            (Accel::Vaapi, true) => "hevc_vaapi",
            (Accel::Nvenc, false) => "h264_nvenc",
            (Accel::Nvenc, true) => "hevc_nvenc",
            (Accel::Qsv, false) => "h264_qsv",
            (Accel::Qsv, true) => "hevc_qsv",
        }
    }
}

/// None when the trial never ended, which says nothing about the chip.
async fn works(accel: Accel, hevc: bool) -> Option<bool> {
    let mut command = tokio::process::Command::new(&*FFMPEG);
    command.args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
    if accel == Accel::Vaapi {
        command.args(["-vaapi_device", "/dev/dri/renderD128"]);
    }
    command.args(["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=24", "-frames:v", "8"]);
    if accel == Accel::Vaapi {
        command.args(["-vf", "format=nv12,hwupload"]);
    }
    command.args(["-c:v", accel.encoder(hevc), "-b:v", "2000k", "-f", "null", "-"]);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    let ended = tokio::time::timeout(Duration::from_secs(15), command.status()).await.ok()?;
    Some(ended.is_ok_and(|status| status.success()))
}

async fn first_working(hevc: bool) -> Result<Accel, ()> {
    for accel in [Accel::VideoToolbox, Accel::Nvenc, Accel::Qsv, Accel::Vaapi] {
        match works(accel, hevc).await {
            Some(true) => {
                tracing::info!("using {} for video conversion", accel.encoder(hevc));
                return Ok(accel);
            }
            Some(false) => {}
            // One more chance for a slow first start, then no more waiting on it.
            None => return if HUNG.swap(true, Ordering::Relaxed) { Ok(Accel::Software) } else { Err(()) },
        }
    }
    Ok(Accel::Software)
}

static HUNG: AtomicBool = AtomicBool::new(false);
static H264: OnceCell<Accel> = OnceCell::const_new();
static HEVC: OnceCell<Accel> = OnceCell::const_new();

pub fn is_working() -> bool {
    [&H264, &HEVC].iter().any(|c| c.get().is_some_and(|a| *a != Accel::Software))
}

pub async fn detect(hevc: bool) -> Accel {
    let cell = if hevc { &HEVC } else { &H264 };
    cell.get_or_try_init(|| first_working(hevc)).await.copied().unwrap_or(Accel::Software)
}
