//! Which video encoder chips work on this machine, found by trying them once.

use super::tools::FFMPEG;
use std::process::Stdio;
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

async fn works(accel: Accel, hevc: bool) -> bool {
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
    matches!(tokio::time::timeout(Duration::from_secs(15), command.status()).await, Ok(Ok(status)) if status.success())
}

async fn first_working(hevc: bool) -> Accel {
    for accel in [Accel::VideoToolbox, Accel::Nvenc, Accel::Qsv, Accel::Vaapi] {
        if works(accel, hevc).await {
            tracing::info!("using {} for video conversion", accel.encoder(hevc));
            return accel;
        }
    }
    Accel::Software
}

static H264: OnceCell<Accel> = OnceCell::const_new();
static HEVC: OnceCell<Accel> = OnceCell::const_new();

pub fn is_working() -> bool {
    [&H264, &HEVC].iter().any(|c| c.get().is_some_and(|a| *a != Accel::Software))
}

pub async fn detect(hevc: bool) -> Accel {
    let cell = if hevc { &HEVC } else { &H264 };
    *cell.get_or_init(|| first_working(hevc)).await
}
