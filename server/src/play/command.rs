//! The ffmpeg command for one conversion run.

use super::decide::{Action, AudioPlan, Conversion, Protocol, SubtitleAction, VideoPlan};
use super::hardware::Accel;
use super::layout::{LEAD, Layout, PREROLL, SEGMENT};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// What gets drawn into the picture.
#[derive(Debug, Clone)]
pub enum Burn {
    /// Picture subtitles from the file itself or from a file beside it.
    Picture { file: Option<PathBuf>, index: i32 },
    /// Text subtitles already rendered to images, listed for the concat demuxer.
    Text { list: PathBuf },
}

#[derive(Debug, Clone)]
pub struct Encoding {
    pub accel: Accel,
    pub preset: String,
    pub crf: u8,
}

pub struct Job<'a> {
    pub input: &'a Path,
    /// Time of the first video frame, counted from the start of the file.
    pub video_start: f64,
    /// Keyframe times: for copied video, and for decoders that cannot start between them.
    pub keyframes: Option<&'a [f64]>,
    pub conversion: &'a Conversion,
    pub burn: Option<&'a Burn>,
    pub encoding: &'a Encoding,
}

#[derive(Default)]
struct Args(Vec<OsString>);

impl Args {
    fn add<const N: usize>(&mut self, items: [&str; N]) -> &mut Args {
        self.0.extend(items.iter().map(OsString::from));
        self
    }

    fn pair(&mut self, name: &str, value: impl Into<OsString>) -> &mut Args {
        self.0.push(name.into());
        self.0.push(value.into());
        self
    }
}

fn seconds(t: f64) -> String {
    format!("{t:.6}")
}

fn copies_video(c: &Conversion) -> bool {
    c.video.as_ref().is_some_and(|v| v.action == Action::Copy)
}

/// Where the run that has to deliver `first` really begins: the number of the first segment it writes and the time it seeks to.
///
/// One piece of extra material goes ahead of the wanted segment and is thrown away: a short preroll when encoding, the whole
/// previous segment when copying, so that the wanted segment starts exactly as it would in an uninterrupted run.
pub fn origin(conversion: &Conversion, layout: &Layout, first: usize) -> (usize, f64) {
    match first.checked_sub(1) {
        None => (0, 0.0),
        Some(stub) if copies_video(conversion) => (stub, layout.start(stub)),
        Some(stub) => (stub, (layout.start(first) - PREROLL).max(0.0)),
    }
}

/// Film and television rates are fractions; the rounded figure in the library drifts by frames over a long film.
fn exact_rate(fps: f64) -> f64 {
    let ntsc = (fps * 1.001).round() * 1000.0 / 1001.0;
    if (fps - ntsc).abs() < 0.005 && (fps - fps.round()).abs() > 0.005 { ntsc } else { fps.clamp(1.0, 240.0) }
}

/// The time of the first frame a run seeking to `seek` decodes.
fn first_frame(video_start: f64, fps: f64, seek: f64) -> f64 {
    let rate = exact_rate(fps);
    video_start + (((seek - video_start) * rate - 1e-3).ceil() / rate).max(0.0)
}

/// A seek target that lands on the keyframe at `keyframe`. ffmpeg picks by decode time, which runs behind the shown time,
/// so aiming at the keyframe itself can land one earlier.
fn past_keyframe(keyframes: Option<&[f64]>, keyframe: f64) -> f64 {
    let next = keyframes.and_then(|k| k.iter().copied().find(|t| *t > keyframe + 0.001));
    keyframe + next.map_or(0.5, |next| ((next - keyframe) / 2.0).min(0.5))
}

/// The nearest point at or before `time` on the audio frame grid.
fn on_audio_grid(time: f64) -> f64 {
    let frame = 1024.0 / 48000.0;
    (time / frame + 1e-6).floor() * frame
}

fn video_chain(v: &VideoPlan, accel: Accel, align: Align) -> Vec<String> {
    let mut chain = Vec::new();
    // `trim` and `setpts` round to the time base they are given, which after `fps` is a whole frame.
    if align.keep_from.is_some() || align.lag != 0.0 {
        if align.keep_from.is_some() {
            // These sources drop repeated frames. A full frame grid from the keyframe makes every run see the same frames.
            chain.push(format!("fps={:.6}", exact_rate(v.fps)));
        }
        chain.push("settb=1/90000".into());
    }
    if let Some(cut) = align.keep_from {
        if cut > 0.0 {
            chain.push(format!("trim=start={}", seconds(cut)));
        }
    }
    if align.lag != 0.0 {
        chain.push(format!("setpts=PTS-({})/TB", seconds(align.lag)));
    }
    if v.deinterlace {
        chain.push("yadif".into());
    }
    sized(v, &mut chain);
    if accel == Accel::Vaapi {
        chain.push("format=nv12,hwupload".into());
    }
    chain
}

/// Scales to the planned size in eight bits, mapping HDR tones down when asked. That needs `tonemap.cube` in the working folder.
fn sized(v: &VideoPlan, chain: &mut Vec<String>) {
    if v.tone_map {
        chain.push(format!("scale={}:{}:in_color_matrix=bt2020nc:in_range=tv:out_range=pc", v.width, v.height));
        chain.push("format=gbrp10le,lut3d=file=tonemap.cube".into());
        chain.push("scale=out_color_matrix=bt709:out_range=tv".into());
        chain.push("format=yuv420p,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709".into());
    } else {
        chain.push(format!("scale={}:{}", v.width, v.height));
        chain.push("format=yuv420p".into());
    }
}

/// The `-filter_complex` graph producing `[v]`, with the subtitles drawn over the scaled picture.
fn burn_graph(v: &VideoPlan, burn: &Burn, subtitle_input: usize, accel: Accel, align: Align) -> String {
    let mut chain = video_chain(v, Accel::Software, align);
    let base = chain.join(",");
    chain.clear();
    if accel == Accel::Vaapi {
        chain.push("format=nv12,hwupload".into());
    }
    let after = chain.iter().map(|f| format!(",{f}")).collect::<String>();
    let video = format!("[0:{}]{base}[base]", v.index);
    match burn {
        Burn::Picture { index, .. } => {
            format!("{video};[{subtitle_input}:{index}]scale={}:-2[subs];[base][subs]overlay=x=(W-w)/2:y=H-h:eof_action=pass,format=yuv420p{after}[v]", v.width)
        }
        Burn::Text { .. } => format!("{video};[base][{subtitle_input}:v:0]overlay=x=0:y=H-h:eof_action=pass,format=yuv420p{after}[v]"),
    }
}

fn level_name(level: i64) -> String {
    format!("{}.{}", level / 10, level % 10)
}

fn video_codec(args: &mut Args, v: &VideoPlan, encoding: &Encoding) {
    let hevc = v.codec == "hevc";
    let rate = format!("{}k", v.kbps);
    let buffer = format!("{}k", v.kbps * 2);
    match encoding.accel {
        Accel::Software => {
            args.pair("-c:v", if hevc { "libx265" } else { "libx264" }).pair("-preset", &encoding.preset);
            args.pair("-crf", (encoding.crf + if hevc { 4 } else { 0 }).to_string()).pair("-maxrate", &rate).pair("-bufsize", &buffer);
            if hevc {
                args.pair("-x265-params", "log-level=error:scenecut=0");
            } else {
                args.pair("-profile:v", "high").pair("-level:v", level_name(v.level)).pair("-sc_threshold", "0");
            }
        }
        accel => {
            args.pair("-c:v", accel.encoder(hevc)).pair("-b:v", &rate).pair("-maxrate", &buffer).pair("-bufsize", &buffer);
            args.pair("-profile:v", if hevc { "main" } else { "high" });
            match accel {
                Accel::VideoToolbox => args.pair("-realtime", "0"),
                Accel::Nvenc => args.pair("-preset", "p4").pair("-forced-idr", "1"),
                Accel::Qsv => args.pair("-forced_idr", "1"),
                _ => args,
            };
        }
    }
}

/// A new picture size for a simple conversion, and whether its HDR tones are mapped down.
pub(crate) struct Resize {
    pub width: i64,
    pub height: i64,
    pub tone_map: bool,
}

/// The video half of a command that converts to H.264 outside a playback session (live TV, DLNA): input options,
/// filters and encoder.
pub(crate) fn live_video(accel: Accel, kbps: i64, deinterlace: bool, resize: Option<Resize>) -> (Vec<OsString>, Vec<OsString>) {
    let (mut before, mut after) = (Args::default(), Args::default());
    let mut plan = VideoPlan {
        stream: 0,
        index: 0,
        source_codec: String::new(),
        codec: "h264".into(),
        action: Action::Encode,
        width: 0,
        height: 0,
        kbps,
        fps: 0.0,
        tone_map: false,
        deinterlace,
        level: 42,
        profile: "high".into(),
    };
    let mut chain: Vec<String> = if deinterlace { vec!["yadif".into()] } else { Vec::new() };
    match resize {
        Some(r) => {
            (plan.width, plan.height, plan.tone_map) = (r.width, r.height, r.tone_map);
            sized(&plan, &mut chain);
        }
        None => chain.push("format=yuv420p".into()),
    }
    if accel == Accel::Vaapi {
        before.pair("-vaapi_device", "/dev/dri/renderD128");
        chain.push("format=nv12,hwupload".into());
    }
    after.pair("-vf", chain.join(","));
    video_codec(&mut after, &plan, &Encoding { accel, preset: "veryfast".into(), crf: 21 });
    (before.0, after.0)
}

fn audio_encoder(codec: &str) -> &str {
    match codec {
        "mp3" => "libmp3lame",
        "opus" => "libopus",
        c => c,
    }
}

/// `from` is the time of the first output sample, counted in output samples.
fn audio_codec(args: &mut Args, a: &AudioPlan, from: i64) {
    if a.action == Action::Copy {
        args.pair("-c:a", "copy");
        return;
    }
    args.pair("-c:a", audio_encoder(&a.codec)).pair("-ac", a.channels.to_string()).pair("-ar", a.rate.to_string());
    if a.codec != "flac" {
        args.pair("-b:a", format!("{}k", a.kbps));
    }
    // Containers that store milliseconds jitter the audio times. Pinning the first sample and filling by sample count puts
    // every run on the same frame grid. `first_pts` is read in the filter's input rate, hence the resample ahead of it.
    let volume = if a.boost != 100 { format!(",volume={:.2}", a.boost as f64 / 100.0) } else { String::new() };
    args.pair("-af", format!("aresample={rate},aresample=async=1:first_pts={from}{volume}", rate = a.rate));
}

/// How the video input has to be shifted and cut to line up with the seek point.
#[derive(Default, Clone, Copy)]
struct Align {
    /// Seconds the video input's time zero lies before the seek point; negative when it lies after it.
    lag: f64,
    /// Set for sources that need a keyframe start: frames before this input time are dropped.
    keep_from: Option<f64>,
}

/// Where the parts of the command come from, as input numbers.
struct Inputs {
    audio: usize,
    subtitle: usize,
    align: Align,
}

/// Where to open the video input of an encoding run that wants frames from `seek` on.
///
/// Containers that keep milliseconds round a frame's time to either side of the true one, so the input is cut half a
/// frame ahead of the first wanted frame, never right beside one.
fn video_window(job: &Job, v: &VideoPlan, seek: f64) -> (f64, Align) {
    if seek <= 0.0 {
        let keep_from = job.keyframes.map(|_| 0.0);
        return (0.0, Align { lag: 0.0, keep_from });
    }
    let rate = exact_rate(v.fps);
    let half = 0.5 / rate;
    let cut = (first_frame(job.video_start, v.fps, seek) - half).max(0.0);
    let open_at = job.keyframes.map_or(cut, |k| k.iter().copied().take_while(|t| *t <= cut).last().unwrap_or(0.0));
    // The full frame grid starts at the keyframe, so its times follow from where that frame belongs, not where the file rounded it to.
    let anchor = job.keyframes.map_or(open_at, |_| job.video_start + ((open_at - job.video_start) * rate).round() / rate);
    (open_at, Align { lag: seek - anchor, keep_from: job.keyframes.map(|_| cut - anchor) })
}

fn inputs(args: &mut Args, job: &Job, seek: f64, audio_seek: Option<f64>, copy_times: bool) -> Inputs {
    let mut count = 0;
    let mut open = |args: &mut Args, at: f64, file: &Path, before: &[&str]| {
        args.0.extend(before.iter().map(OsString::from));
        if at > 0.0 {
            args.pair("-ss", seconds(at));
        }
        args.pair("-i", file);
        count += 1;
        count - 1
    };
    let encoded = job.conversion.video.as_ref().filter(|v| v.action == Action::Encode);
    let decode: &[&str] = match (job.encoding.accel, encoded) {
        (Accel::VideoToolbox, Some(_)) => &["-hwaccel", "videotoolbox"],
        _ => &[],
    };
    if copy_times {
        args.add(["-copyts", "-start_at_zero"]);
    }
    if job.encoding.accel == Accel::Vaapi {
        args.pair("-vaapi_device", "/dev/dri/renderD128");
    }
    let (video_at, align) = encoded.map_or((seek, Align::default()), |v| video_window(job, v, seek));
    open(args, video_at, job.input, decode);
    let audio = match audio_seek.or((align.lag != 0.0).then_some(seek)) {
        Some(at) => open(args, at, job.input, &[]),
        None => 0,
    };
    let subtitle = match job.burn {
        Some(Burn::Picture { file: Some(file), .. }) => open(args, seek, file, &[]),
        Some(Burn::Picture { file: None, .. }) => audio,
        Some(Burn::Text { list }) => open(args, 0.0, list, &["-f", "concat", "-safe", "0"]),
        None => 0,
    };
    Inputs { audio, subtitle, align }
}

fn map_video(args: &mut Args, job: &Job, from: &Inputs) {
    let Some(v) = &job.conversion.video else { return };
    if v.action == Action::Copy {
        args.pair("-map", format!("0:{}", v.index)).pair("-c:v", "copy");
        match (v.codec.as_str(), job.conversion.container.as_str()) {
            // Left to the muxer, one damaged packet ends the whole run; as a named filter it only drops the packet.
            (codec @ ("h264" | "hevc"), "mpegts") => {
                args.pair("-bsf:v", format!("{codec}_mp4toannexb"));
            }
            ("hevc", "mp4") => {
                args.pair("-tag:v", "hvc1");
            }
            _ => {}
        }
        return;
    }
    match job.burn {
        Some(burn) => {
            args.pair("-filter_complex", burn_graph(v, burn, from.subtitle, job.encoding.accel, from.align)).pair("-map", "[v]");
        }
        None => {
            args.pair("-map", format!("0:{}", v.index)).pair("-vf", video_chain(v, job.encoding.accel, from.align).join(","));
        }
    }
    video_codec(args, v, job.encoding);
    if v.codec == "hevc" {
        args.pair("-tag:v", "hvc1");
    }
}

/// One `-f segment` output holding some of the streams.
struct Output<'a> {
    /// Distinguishes the files of the outputs of one run.
    prefix: &'a str,
    video: bool,
    audio: bool,
}

/// The command writing segments `first..` into `dir`, one set of files per output.
pub fn segmented(job: &Job, layout: &Layout, first: usize, dir: &Path) -> Vec<OsString> {
    let c = job.conversion;
    let fragmented = c.container == "mp4";
    let copy = copies_video(c);
    let (number, seek) = origin(c, layout, first);
    let audio_at = (copy && c.audio.as_ref().is_some_and(|a| a.action == Action::Encode)).then(|| on_audio_grid(seek));
    let mut args = Args::default();
    args.add(["-nostdin", "-hide_banner", "-loglevel", "error", "-progress", "pipe:1", "-stats_period", "0.5", "-y"]);
    let video_seek = if copy && seek > 0.0 { past_keyframe(job.keyframes, seek) } else { seek };
    let from_inputs = inputs(&mut args, job, video_seek, audio_at, copy);

    let base = if copy { layout.start(number) } else { seek };
    let cuts: Vec<String> = (number + 1..layout.len()).map(|n| seconds(layout.start(n) - base)).collect();
    let offset = if copy { LEAD } else { seek + LEAD };

    let split = c.protocol == Protocol::Dash;
    let outputs = if split {
        vec![Output { prefix: "v", video: c.video.is_some(), audio: false }, Output { prefix: "a", video: false, audio: c.audio.is_some() }]
    } else {
        vec![Output { prefix: "", video: c.video.is_some(), audio: c.audio.is_some() }]
    };
    for out in outputs.iter().filter(|o| o.video || o.audio) {
        args.add(["-map_metadata", "-1", "-map_chapters", "-1", "-sn", "-dn"]);
        if out.video {
            map_video(&mut args, job, &from_inputs);
            if let Some(v) = c.video.as_ref().filter(|v| v.action == Action::Encode) {
                args.add(["-fps_mode", "passthrough", "-enc_time_base:v", "1/90000"]);
                // ffmpeg counts `t` from the first frame it encodes, not from the seek point.
                let wanted = if number < first { layout.start(first) } else { 0.0 };
                let from = wanted - first_frame(job.video_start, v.fps, seek) - 0.5 / exact_rate(v.fps);
                let grid = format!("expr:gte(t,{}+n_forced*{})", seconds(from), seconds(SEGMENT));
                args.pair("-force_key_frames", grid).pair("-g", "1000");
            }
        }
        if let Some(a) = c.audio.as_ref().filter(|_| out.audio) {
            args.pair("-map", format!("{}:{}", from_inputs.audio, a.index));
            let from = audio_at.map_or(0, |t| (t * a.rate as f64).round() as i64);
            audio_codec(&mut args, a, from);
            if a.action == Action::Encode && matches!(a.codec.as_str(), "aac" | "ac3" | "eac3") {
                args.pair("-bsf:a", format!("noise=drop=lt(pts\\,{from})"));
            }
        }
        args.add(["-max_muxing_queue_size", "2048", "-muxdelay", "0", "-muxpreload", "0"]);
        args.pair("-output_ts_offset", seconds(offset));
        args.add(["-f", "segment", "-segment_list_type", "csv"]);
        args.pair("-segment_format", if fragmented { "mp4" } else { "mpegts" });
        if fragmented {
            args.pair("-segment_format_options", "movflags=+frag_discont+empty_moov+default_base_moof+negative_cts_offsets");
        }
        // Cut times count from the first packet of an output. Re-encoded sound beside copied video starts on its own grid.
        let cuts: Vec<String> = match audio_at.filter(|_| !out.video) {
            Some(from) => (number + 1..layout.len()).map(|n| seconds(layout.start(n) - from)).collect(),
            None => cuts.clone(),
        };
        if cuts.is_empty() {
            args.pair("-segment_time", "1000000");
        } else {
            args.pair("-segment_times", cuts.join(","));
        }
        // Encoded video only has keyframes where they were forced, so a wide tolerance cannot cut at a wrong one.
        let delta = match (out.video, copy) {
            (false, _) => 0.001,
            (true, true) => 0.05,
            (true, false) => 0.25,
        };
        args.pair("-segment_time_delta", seconds(delta));
        args.pair("-segment_start_number", number.to_string());
        args.pair("-segment_list", dir.join(format!("{}list.csv", out.prefix)));
        args.0.push(dir.join(format!("{}%05d.{}", out.prefix, if fragmented { "mp4" } else { "ts" })).into());
    }
    args.0
}

/// The command writing one continuous stream to standard output.
/// The same conversion written to a finished file, with its index at the front so it can be played anywhere.
pub fn download(job: &Job, out: &Path) -> Vec<OsString> {
    let mut args = progressive(job, 0.0);
    args.pop();
    let fragmented = args.iter().position(|a| a == "-movflags");
    if let Some(at) = fragmented {
        args[at + 1] = "+faststart".into();
    }
    args.push(out.into());
    args
}

pub fn progressive(job: &Job, offset: f64) -> Vec<OsString> {
    let c = job.conversion;
    let mut args = Args::default();
    args.add(["-nostdin", "-hide_banner", "-loglevel", "error"]);
    let from = inputs(&mut args, job, offset, None, false);
    args.add(["-map_metadata", "-1", "-dn"]);
    map_video(&mut args, job, &from);
    if let Some(a) = &c.audio {
        args.pair("-map", format!("{}:{}", from.audio, a.index));
        audio_codec(&mut args, a, 0);
    }
    let embedded = c.subtitle.as_ref().filter(|s| s.action == SubtitleAction::Embed).and_then(|s| s.index);
    match embedded {
        Some(index) => {
            args.pair("-map", format!("0:{index}")).pair("-c:s", if c.container == "mkv" { "copy" } else { "mov_text" });
        }
        None => {
            args.add(["-sn"]);
        }
    }
    let format = match c.container.as_str() {
        "mkv" => "matroska",
        "aac" => "adts",
        "ts" => "mpegts",
        "mp4" | "mov" => "mp4",
        "mp3" | "flac" | "ogg" | "mpegts" | "webm" => c.container.as_str(),
        _ => "matroska",
    };
    args.pair("-f", format);
    if format == "mp4" {
        let dolby = c.audio.as_ref().is_some_and(|a| matches!(a.codec.as_str(), "ac3" | "eac3"));
        args.pair("-movflags", if dolby { "frag_keyframe+empty_moov+default_base_moof+delay_moov" } else { "frag_keyframe+empty_moov+default_base_moof" });
    }
    args.add(["pipe:1"]);
    args.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversion(video: Action, audio: Action, protocol: Protocol) -> Conversion {
        Conversion {
            protocol,
            container: if protocol == Protocol::Dash { "mp4" } else { "mpegts" }.into(),
            video: Some(VideoPlan {
                stream: 1,
                index: 0,
                source_codec: "h264".into(),
                codec: "h264".into(),
                action: video,
                width: 1280,
                height: 720,
                kbps: 2000,
                fps: 24.0,
                tone_map: false,
                deinterlace: false,
                level: 31,
                profile: "high".into(),
            }),
            audio: Some(AudioPlan { stream: 2, index: 1, source_codec: "ac3".into(), codec: "aac".into(), action: audio, channels: 2, kbps: 160, boost: 100, rate: 48000 }),
            subtitle: None,
        }
    }

    fn text(c: &Conversion, layout: &Layout, first: usize) -> String {
        let encoding = Encoding { accel: Accel::Software, preset: "veryfast".into(), crf: 23 };
        let job = Job { input: Path::new("/m/a b.mkv"), video_start: 0.0, keyframes: None, conversion: c, burn: None, encoding: &encoding };
        segmented(&job, layout, first, Path::new("/t")).iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_restart_runs_up_to_the_wanted_segment() {
        let c = conversion(Action::Encode, Action::Encode, Protocol::Hls);
        let layout = Layout::even(60.0);
        let cmd = text(&c, &layout, 5);
        let seek = 5.0 * SEGMENT - PREROLL;
        let cut = first_frame(0.0, 24.0, seek) - 0.5 / 24.0;
        assert!(cmd.contains(&format!("-ss {cut:.6} -i /m/a b.mkv -ss {seek:.6} -i /m/a b.mkv")), "{cmd}");
        assert!(cmd.contains("-segment_start_number 4") && cmd.contains("-segment_times 1.024000,4.032000"), "{cmd}");
        assert!(cmd.contains(&format!("-output_ts_offset {:.6}", 5.0 * SEGMENT - PREROLL + LEAD)));
        assert!(text(&c, &layout, 0).contains("-segment_start_number 0"));
    }

    #[test]
    fn keyframes_are_counted_from_the_first_frame() {
        assert!((first_frame(0.0, 24.0, 26.048) - 626.0 / 24.0).abs() < 1e-9);
        assert!((first_frame(0.0, 24.0, 2.0) - 2.0).abs() < 1e-9 && first_frame(0.5, 24.0, 0.0) == 0.5);
        assert!((exact_rate(23.976) - 24000.0 / 1001.0).abs() < 1e-9 && exact_rate(25.0) == 25.0 && exact_rate(29.97) < 29.971);
    }

    #[test]
    fn copied_video_keeps_source_times_and_realigns_audio() {
        let c = conversion(Action::Copy, Action::Encode, Protocol::Hls);
        let layout = Layout::keyframes(&[0.0, 10.0, 20.0, 30.0], 40.0);
        let cmd = text(&c, &layout, 2);
        assert!(cmd.contains("-copyts") && cmd.contains("-ss 10.500000 -i") && cmd.contains("-ss 9.984000 -i"), "{cmd}");
        assert!(cmd.contains("-map 1:1") && cmd.contains("lt(pts\\,479232)") && cmd.contains("-segment_times 10.000000,20.000000"), "{cmd}");
        assert!(cmd.contains("-c:v copy -bsf:v h264_mp4toannexb"), "{cmd}");
    }

    #[test]
    fn a_decoder_that_needs_keyframes_starts_on_one() {
        let c = conversion(Action::Encode, Action::Encode, Protocol::Hls);
        let encoding = Encoding { accel: Accel::Software, preset: "veryfast".into(), crf: 23 };
        let job = Job { input: Path::new("/m.mkv"), video_start: 0.0, keyframes: Some(&[0.0, 12.0, 30.0]), conversion: &c, burn: None, encoding: &encoding };
        let cmd = segmented(&job, &Layout::even(60.0), 5, Path::new("/t")).iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
        assert!(cmd.contains("-ss 12.000000 -i /m.mkv -ss 14.016000 -i /m.mkv"), "{cmd}");
        assert!(cmd.contains("fps=24.000000,settb=1/90000,trim=start=2.020833,setpts=PTS-(2.016000)/TB") && cmd.contains("-map 1:1"), "{cmd}");
        let rounded = Job { keyframes: Some(&[0.0, 12.001, 30.0]), ..job };
        let cmd = segmented(&rounded, &Layout::even(60.0), 5, Path::new("/t")).iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
        assert!(cmd.contains("-ss 12.001000 -i /m.mkv") && cmd.contains("trim=start=2.020833,setpts=PTS-(2.016000)/TB"), "{cmd}");
    }

    #[test]
    fn dash_writes_picture_and_sound_apart() {
        let cmd = text(&conversion(Action::Encode, Action::Copy, Protocol::Dash), &Layout::even(9.0), 0);
        assert!(cmd.contains("/t/v%05d.mp4") && cmd.contains("/t/a%05d.mp4") && cmd.contains("/t/vlist.csv"), "{cmd}");
    }

    #[test]
    fn a_single_segment_file_has_no_cut_list() {
        let cmd = text(&conversion(Action::Encode, Action::Copy, Protocol::Hls), &Layout::even(2.0), 0);
        assert!(cmd.contains("-segment_time 1000000") && !cmd.contains("-segment_times "));
    }
}
