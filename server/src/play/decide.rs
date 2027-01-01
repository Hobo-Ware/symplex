//! What to do with one file for one client: send it as it is, copy its streams into another container, or convert.

use super::library::Source;
use super::profile::{Codecs, Media, Profile, Scope};
use crate::model::{Stream, kind};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Protocol {
    Hls,
    Dash,
    Http,
}

impl Protocol {
    pub fn name(self) -> &'static str {
        match self {
            Protocol::Hls => "hls",
            Protocol::Dash => "dash",
            Protocol::Http => "http",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SubtitleMode {
    Auto,
    Burn,
    Embedded,
    Segmented,
    Sidecar,
    None,
}

/// What the request asks for.
#[derive(Debug, Clone)]
pub struct Wish {
    pub protocol: Protocol,
    pub direct_play: bool,
    pub direct_stream: bool,
    pub direct_stream_audio: bool,
    pub subtitles: SubtitleMode,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// Limit for the whole stream, in kbps.
    pub bitrate: Option<i64>,
    /// Lower limit the server sets for clients away from home, in kbps.
    pub remote_limit: Option<i64>,
    pub remote: bool,
    pub channels: Option<i64>,
    pub audio_bitrate: Option<i64>,
    pub audio_boost: i64,
    pub subtitle_size: i64,
    pub hevc_allowed: bool,
    pub tone_mapping: bool,
    pub remux_only: bool,
    /// For a file the client keeps, which it describes with its `static` targets.
    pub offline: bool,
}

impl Default for Wish {
    fn default() -> Wish {
        Wish {
            protocol: Protocol::Hls,
            direct_play: true,
            direct_stream: true,
            direct_stream_audio: true,
            subtitles: SubtitleMode::Auto,
            width: None,
            height: None,
            bitrate: None,
            remote_limit: None,
            remote: false,
            channels: None,
            audio_bitrate: None,
            audio_boost: 100,
            subtitle_size: 100,
            hevc_allowed: false,
            tone_mapping: true,
            remux_only: false,
            offline: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Copy,
    Encode,
}

impl Action {
    pub fn name(&self) -> &'static str {
        match self {
            Action::Copy => "copy",
            Action::Encode => "transcode",
        }
    }
}

#[derive(Debug, Clone)]
pub struct VideoPlan {
    pub stream: u32,
    pub index: i32,
    pub source_codec: String,
    pub codec: String,
    pub action: Action,
    pub width: i64,
    pub height: i64,
    pub kbps: i64,
    pub fps: f64,
    pub tone_map: bool,
    pub deinterlace: bool,
    /// Level as in the codec string, for example 41 for level 4.1.
    pub level: i64,
    pub profile: String,
}

#[derive(Debug, Clone)]
pub struct AudioPlan {
    pub stream: u32,
    pub index: i32,
    pub source_codec: String,
    pub codec: String,
    pub action: Action,
    pub channels: i64,
    pub kbps: i64,
    pub boost: i64,
    pub rate: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SubtitleAction {
    Burn,
    /// Sent along as a separate WebVTT rendition.
    Segmented,
    /// Carried inside the output container.
    Embed,
    Ignore,
    /// The client has to fetch it on its own.
    Sidecar,
}

#[derive(Debug, Clone)]
pub struct SubtitlePlan {
    pub stream: u32,
    /// Position in the video file; `None` for a subtitle file beside it.
    pub index: Option<i32>,
    pub action: SubtitleAction,
}

#[derive(Debug, Clone)]
pub struct Conversion {
    pub protocol: Protocol,
    pub container: String,
    pub video: Option<VideoPlan>,
    pub audio: Option<AudioPlan>,
    pub subtitle: Option<SubtitlePlan>,
}

#[derive(Debug, Clone)]
pub struct Decision {
    /// Why the file cannot be sent as it is. `None` means it can.
    pub direct_refusal: Option<String>,
    pub conversion: Option<Conversion>,
    pub conversion_refusal: Option<String>,
}

pub struct Facts<'a> {
    pub source: &'a Source,
    pub video: Option<&'a Stream>,
    pub audio: Option<&'a Stream>,
    pub subtitle: Option<&'a Stream>,
}

fn attr<'a>(stream: &'a Stream, name: &str) -> Option<&'a str> {
    stream.extra.get(name)
}

fn number(stream: &Stream, name: &str) -> Option<i64> {
    attr(stream, name).and_then(|v| v.parse().ok())
}

pub fn is_hdr(video: &Stream) -> bool {
    matches!(attr(video, "ma:colorTrc"), Some("smpte2084" | "arib-std-b67"))
}

pub fn container_name(container: &str) -> &str {
    match container {
        "matroska" => "mkv",
        "quicktime" => "mov",
        c => c,
    }
}

fn holds(container: &str, codec: &str) -> bool {
    match container {
        "mpegts" => matches!(codec, "h264" | "hevc" | "mpeg2video" | "mpeg4" | "aac" | "mp3" | "mp2" | "ac3" | "eac3" | "opus"),
        "mp4" => matches!(codec, "h264" | "hevc" | "av1" | "vp9" | "mpeg4" | "aac" | "mp3" | "ac3" | "eac3" | "opus" | "flac" | "alac"),
        "mp3" => codec == "mp3",
        "aac" | "adts" => codec == "aac",
        "flac" => codec == "flac",
        "ogg" => matches!(codec, "opus" | "vorbis" | "flac"),
        _ => true,
    }
}

fn contains(list: &[String], value: &str) -> bool {
    list.iter().any(|c| c == "*" || c.eq_ignore_ascii_case(value))
}

impl Facts<'_> {
    fn music(&self) -> bool {
        self.source.kind == kind::TRACK
    }

    fn media_kind(&self) -> Media {
        match self.source.kind {
            kind::TRACK => Media::Music,
            kind::PHOTO => Media::Photo,
            _ => Media::Video,
        }
    }

    fn kbps(&self) -> i64 {
        let media = &self.source.media;
        let estimate = || media.duration.filter(|d| *d > 0).map(|d| self.source.part.size * 8 / d);
        media.bitrate.map(|b| b / 1000).filter(|b| *b > 0).or_else(estimate).unwrap_or(0)
    }

    fn size(&self) -> (i64, i64) {
        let from_stream = |name| self.video.and_then(|v| number(v, name));
        let width = from_stream("ma:width").or(self.source.media.width.map(Into::into));
        let height = from_stream("ma:height").or(self.source.media.height.map(Into::into));
        (width.unwrap_or(0), height.unwrap_or(0))
    }

    fn video_value(&self, name: &str) -> Option<String> {
        let video = self.video?;
        match name {
            "video.width" => Some(self.size().0.to_string()),
            "video.height" => Some(self.size().1.to_string()),
            "video.bitrate" => Some(video.bitrate.map_or(self.kbps(), |b| b / 1000).to_string()),
            "video.bitDepth" => Some(attr(video, "ma:bitDepth").unwrap_or("8").to_owned()),
            "video.level" => attr(video, "ma:level").map(str::to_owned),
            "video.profile" => attr(video, "ma:profile").map(str::to_owned),
            "video.refFrames" => attr(video, "ma:refFrames").map(str::to_owned),
            "video.frameRate" => attr(video, "ma:frameRate").map(str::to_owned).or_else(|| self.source.media.fps.map(|f| f.to_string())),
            "video.scanType" => attr(video, "ma:scanType").map(str::to_owned),
            "video.colorTrc" => attr(video, "ma:colorTrc").map(str::to_owned),
            "video.anamorphic" => Some(attr(video, "ma:anamorphic").unwrap_or("0").to_owned()),
            _ => None,
        }
    }

    fn audio_value(&self, name: &str) -> Option<String> {
        let audio = self.audio?;
        match name {
            "audio.channels" => audio.channels.map(|c| c.to_string()),
            "audio.bitrate" => audio.bitrate.map(|b| (b / 1000).to_string()),
            "audio.samplingRate" => attr(audio, "ma:samplingRate").map(str::to_owned),
            "audio.bitDepth" => attr(audio, "ma:bitDepth").map(str::to_owned),
            "audio.profile" => attr(audio, "ma:profile").map(str::to_owned),
            _ => None,
        }
    }

    /// The first limit the source breaks, described for the decision text.
    fn broken_limit(&self, profile: &Profile, scope: Scope, codec: &str) -> Option<String> {
        let value = |name: &str| match scope {
            Scope::VideoCodec => self.video_value(name),
            _ => self.audio_value(name),
        };
        profile.limits.iter().find(|l| l.covers(scope, codec) && !l.allows(value(&l.name).as_deref())).map(|l| l.name.clone())
    }
}

fn audio_scope(facts: &Facts) -> Scope {
    if facts.music() { Scope::AudioCodec } else { Scope::VideoAudioCodec }
}

fn burn_needed(facts: &Facts, wish: &Wish) -> bool {
    facts.video.is_some() && facts.subtitle.is_some() && wish.subtitles == SubtitleMode::Burn
}

fn over_limit(facts: &Facts, wish: &Wish) -> Option<String> {
    let kbps = facts.kbps();
    if let Some(limit) = wish.remote_limit.filter(|l| kbps > *l) {
        return Some(format!("it needs {kbps} kbps and remote playback is limited to {limit} kbps"));
    }
    if !wish.remote {
        return None;
    }
    if let Some(limit) = wish.bitrate.filter(|l| kbps > *l) {
        return Some(format!("it needs {kbps} kbps and the client allows {limit} kbps"));
    }
    let (width, height) = facts.size();
    let too_wide = wish.width.is_some_and(|w| width > w);
    let too_tall = wish.height.is_some_and(|h| height > h);
    (too_wide || too_tall).then(|| format!("its picture is {width}x{height}, larger than the client asked for"))
}

fn direct_refusal(facts: &Facts, wish: &Wish, profile: &Profile) -> Option<String> {
    if !wish.direct_play {
        return Some("direct play is turned off".into());
    }
    if burn_needed(facts, wish) {
        return Some("the subtitles have to be drawn into the picture".into());
    }
    if let Some(why) = over_limit(facts, wish) {
        return Some(why);
    }
    let container = container_name(&facts.source.media.container).to_ascii_lowercase();
    let video = facts.video.map(|v| v.codec.to_ascii_lowercase());
    let audio = facts.audio.map(|a| a.codec.to_ascii_lowercase());
    let rules: Vec<_> = profile.direct.iter().filter(|d| d.media == facts.media_kind() && !profile.plays_anything).collect();
    if !rules.is_empty() {
        let fits = |codecs: &Codecs| {
            video.as_deref().is_none_or(|v| codecs.video.is_empty() || contains(&codecs.video, v))
                && audio.as_deref().is_none_or(|a| codecs.audio.is_empty() || contains(&codecs.audio, a))
        };
        if !rules.iter().any(|d| (d.containers.is_empty() || contains(&d.containers, &container)) && fits(&d.codecs)) {
            let parts: Vec<&str> = [Some(container.as_str()), video.as_deref(), audio.as_deref()].into_iter().flatten().collect();
            return Some(format!("the client does not play {}", parts.join(" + ")));
        }
    }
    if let Some(name) = video.as_deref().and_then(|v| facts.broken_limit(profile, Scope::VideoCodec, v)) {
        return Some(format!("the video is outside the client limit on {name}"));
    }
    if let Some(name) = audio.as_deref().and_then(|a| facts.broken_limit(profile, audio_scope(facts), a)) {
        return Some(format!("the audio is outside the client limit on {name}"));
    }
    None
}

/// Height and width a given bitrate is worth, following the steps Plex uses for its quality settings.
fn size_for_bitrate(kbps: i64) -> (i64, i64) {
    match kbps {
        ..=320 => (426, 240),
        ..=720 => (640, 360),
        ..=2000 => (720, 480),
        ..=4000 => (1280, 720),
        ..=20000 => (1920, 1080),
        _ => (i64::MAX, i64::MAX),
    }
}

/// Shrinks to fit inside the box without stretching. Both sides come out even, never larger than the source.
pub fn fit(width: i64, height: i64, max_width: i64, max_height: i64) -> (i64, i64) {
    if width <= 0 || height <= 0 {
        return (0, 0);
    }
    let scale = f64::min(1.0, f64::min(max_width.max(2) as f64 / width as f64, max_height.max(2) as f64 / height as f64));
    let even = |v: i64| (((v as f64 * scale) / 2.0).round() as i64 * 2).max(2);
    (even(width), even(height))
}

fn level_for(width: i64, height: i64, fps: f64) -> i64 {
    let blocks = (width + 15) / 16 * ((height + 15) / 16);
    let per_second = blocks as f64 * fps.max(24.0);
    match (blocks, per_second) {
        (b, r) if b <= 1620 && r <= 40_500.0 => 30,
        (b, r) if b <= 3600 && r <= 108_000.0 => 31,
        (b, r) if b <= 8192 && r <= 245_760.0 => 41,
        (b, r) if b <= 8704 && r <= 522_240.0 => 42,
        (b, r) if b <= 22_080 && r <= 589_824.0 => 50,
        (b, r) if b <= 36_864 && r <= 983_040.0 => 51,
        _ => 52,
    }
}

fn video_plan(facts: &Facts, wish: &Wish, profile: &Profile, codecs: &Codecs, container: &str, audio_kbps: i64) -> Option<VideoPlan> {
    let video = facts.video?;
    let source_codec = video.codec.to_ascii_lowercase();
    let (width, height) = facts.size();
    let fps = attr(video, "ma:frameRate").and_then(|v| v.parse().ok()).or(facts.source.media.fps).filter(|f| *f > 0.0).unwrap_or(24.0);
    let interlaced = attr(video, "ma:scanType") == Some("interlaced") || facts.source.media.interlaced;
    let total = facts.kbps();
    let limit = [wish.bitrate, wish.remote_limit].into_iter().flatten().min();
    let burn = burn_needed(facts, wish);
    let fits_wish = wish.width.is_none_or(|w| width <= w) && wish.height.is_none_or(|h| height <= h);
    let copy = wish.direct_stream
        && !burn
        && !interlaced
        && fits_wish
        && limit.is_none_or(|l| total <= l)
        && contains(&codecs.video, &source_codec)
        && holds(container, &source_codec)
        && facts.broken_limit(profile, Scope::VideoCodec, &source_codec).is_none();
    let base = VideoPlan {
        stream: video.id,
        index: video.index.unwrap_or(0),
        source_codec: source_codec.clone(),
        codec: source_codec.clone(),
        action: Action::Copy,
        width,
        height,
        kbps: video.bitrate.map_or((total - audio_kbps).max(0), |b| b / 1000),
        fps,
        tone_map: false,
        deinterlace: false,
        level: number(video, "ma:level").unwrap_or(41),
        profile: attr(video, "ma:profile").unwrap_or("high").to_owned(),
    };
    if copy {
        return Some(base);
    }
    let codec = if contains(&codecs.video, "h264") || !(wish.hevc_allowed && codecs.video.iter().any(|c| c == "hevc")) { "h264" } else { "hevc" };
    let mut max_width = wish.width.unwrap_or(i64::MAX);
    let mut max_height = wish.height.unwrap_or(i64::MAX);
    for (name, max) in [("video.width", &mut max_width), ("video.height", &mut max_height)] {
        if let Some(v) = profile.smallest(Scope::VideoCodec, codec, name) {
            *max = (*max).min(v);
        }
    }
    let limit = [limit, profile.smallest(Scope::VideoCodec, codec, "video.bitrate")].into_iter().flatten().min();
    if let Some(limit) = limit.filter(|l| *l < total) {
        let (w, h) = size_for_bitrate(limit);
        max_width = max_width.min(w);
        max_height = max_height.min(h);
    }
    let (out_width, out_height) = fit(width, height, max_width, max_height);
    let efficient = matches!(source_codec.as_str(), "hevc" | "av1" | "vp9");
    let source_kbps = if efficient && codec == "h264" { total * 2 } else { total * 3 / 2 };
    let wanted = source_kbps.max(2000);
    let kbps = limit.map_or(wanted, |l| l.saturating_sub(audio_kbps).min(wanted));
    let level = level_for(out_width, out_height, fps);
    Some(VideoPlan {
        codec: codec.into(),
        action: Action::Encode,
        width: out_width,
        height: out_height,
        kbps: kbps.max(64),
        tone_map: wish.tone_mapping && is_hdr(video),
        deinterlace: interlaced,
        level,
        profile: if codec == "hevc" { "main".into() } else { "high".into() },
        ..base
    })
}

const ENCODERS: &[(&str, i64, i64)] = &[("aac", 6, 80), ("ac3", 6, 96), ("eac3", 6, 80), ("mp3", 2, 96), ("opus", 6, 64), ("flac", 8, 500)];

/// AAC in a transport stream carries its setup in every packet. Other containers need it up front, and ffmpeg ends a copy at the first damaged packet.
pub fn survives_copying(container: &str, codec: &str) -> bool {
    !(codec == "aac" && container == "mpegts")
}

/// ffmpeg writes the header of an MP4 piece before any sound, and Dolby tracks can only be described after their first packet.
fn holds_in_pieces(container: &str, codec: &str) -> bool {
    holds(container, codec) && !(container == "mp4" && matches!(codec, "ac3" | "eac3"))
}

fn audio_plan(facts: &Facts, wish: &Wish, profile: &Profile, codecs: &Codecs, container: &str) -> Option<AudioPlan> {
    let audio = facts.audio?;
    let scope = audio_scope(facts);
    let source_codec = audio.codec.to_ascii_lowercase();
    let holds = if wish.protocol == Protocol::Http { holds } else { holds_in_pieces };
    let channels = i64::from(audio.channels.unwrap_or(2).max(1));
    let asked = wish.channels.into_iter().chain(profile.smallest(scope, "*", "audio.channels")).min();
    let rate = number(audio, "ma:samplingRate").unwrap_or(48000);
    let kbps = audio.bitrate.map(|b| b / 1000).unwrap_or(channels * 80);
    let base = AudioPlan {
        stream: audio.id,
        index: audio.index.unwrap_or(0),
        source_codec: source_codec.clone(),
        codec: source_codec.clone(),
        action: Action::Copy,
        channels,
        kbps,
        boost: 100,
        rate,
    };
    let fits = |limit: Option<i64>| limit.is_none_or(|l| channels <= l);
    let crowded = wish.bitrate.into_iter().chain(wish.remote_limit).min().is_some_and(|limit| kbps * 8 > limit);
    if wish.direct_stream_audio
        && !crowded
        && contains(&codecs.audio, &source_codec)
        && holds(container, &source_codec)
        && survives_copying(&facts.source.media.container, &source_codec)
        && fits(wish.channels)
        && fits(profile.smallest(scope, &source_codec, "audio.channels"))
        && facts.broken_limit(profile, scope, &source_codec).is_none()
    {
        return Some(base);
    }
    let (codec, most, per_channel) =
        codecs.audio.iter().find_map(|wanted| ENCODERS.iter().find(|(name, ..)| name == wanted && holds(container, name))).copied().unwrap_or(ENCODERS[0]);
    let limit = [asked, profile.smallest(scope, codec, "audio.channels")].into_iter().flatten().min().unwrap_or(most);
    let out = channels.min(most).min(limit.max(1));
    let default = if facts.music() { 320 } else { (out * per_channel).min(640) };
    let cap = [wish.audio_bitrate, profile.smallest(scope, codec, "audio.bitrate")].into_iter().flatten().min();
    let total = wish.bitrate.into_iter().chain(wish.remote_limit).min();
    let cap = cap.into_iter().chain(total.map(|t| t / 8)).min();
    let kbps = cap.map_or(default, |c| c.min(default)).max(32);
    let boost = if out <= 2 && channels > 2 { wish.audio_boost.clamp(100, 400) } else { 100 };
    Some(AudioPlan { codec: codec.into(), action: Action::Encode, channels: out, kbps, boost, rate: if codec == "mp3" { 44100 } else { 48000 }, ..base })
}

fn subtitle_plan(facts: &Facts, wish: &Wish, container: &str, codecs: &Codecs) -> Option<SubtitlePlan> {
    let subtitle = facts.subtitle?;
    let codec = subtitle.codec.to_ascii_lowercase();
    let text = super::subs::is_text_codec(&codec);
    let client_takes_vtt = contains(&codecs.subtitle, "webvtt") || contains(&codecs.subtitle, "vtt");
    let embeddable = match container {
        "mkv" => true,
        "mp4" => text,
        _ => false,
    };
    let action = match wish.subtitles {
        SubtitleMode::None => SubtitleAction::Ignore,
        SubtitleMode::Burn => SubtitleAction::Burn,
        SubtitleMode::Sidecar => SubtitleAction::Sidecar,
        SubtitleMode::Segmented if text && wish.protocol != Protocol::Http && client_takes_vtt => SubtitleAction::Segmented,
        SubtitleMode::Embedded if embeddable && (contains(&codecs.subtitle, &codec) || contains(&codecs.subtitle, "*")) => SubtitleAction::Embed,
        SubtitleMode::Segmented | SubtitleMode::Embedded => SubtitleAction::Sidecar,
        SubtitleMode::Auto if text && wish.protocol != Protocol::Http && client_takes_vtt => SubtitleAction::Segmented,
        SubtitleMode::Auto if embeddable && contains(&codecs.subtitle, &codec) => SubtitleAction::Embed,
        SubtitleMode::Auto => SubtitleAction::Burn,
    };
    Some(SubtitlePlan { stream: subtitle.id, index: subtitle.index, action })
}

fn conversion(facts: &Facts, wish: &Wish, profile: &Profile) -> Result<Conversion, String> {
    let media = facts.media_kind();
    let target = profile
        .target(media, wish.protocol.name(), if wish.offline { "static" } else { "streaming" })
        .ok_or_else(|| format!("the client listed no target for the {} protocol", wish.protocol.name()))?;
    let container = match target.container.as_str() {
        "" if wish.protocol == Protocol::Dash => "mp4",
        "" => "mpegts",
        c => c,
    };
    let container = match (wish.protocol, container) {
        (Protocol::Dash, _) => "mp4",
        (Protocol::Hls, "mp4") => "mp4",
        (Protocol::Hls, _) => "mpegts",
        (Protocol::Http, c) => c,
    }
    .to_owned();
    let subtitle = subtitle_plan(facts, wish, &container, &target.codecs);
    let burn = subtitle.as_ref().is_some_and(|s| s.action == SubtitleAction::Burn) && facts.video.is_some();
    let wish = Wish { subtitles: if burn { SubtitleMode::Burn } else { SubtitleMode::None }, ..wish.clone() };
    let audio = audio_plan(facts, &wish, profile, &target.codecs, &container);
    let audio_kbps = audio.as_ref().map_or(0, |a| a.kbps);
    let video = if facts.music() { None } else { video_plan(facts, &wish, profile, &target.codecs, &container, audio_kbps) };
    if wish.remux_only && video.as_ref().is_some_and(|v| v.action == Action::Encode) {
        return Err("this server is set to copy video only".into());
    }
    if video.is_none() && audio.is_none() {
        return Err("it has no video or audio stream".into());
    }
    Ok(Conversion { protocol: wish.protocol, container, video, audio, subtitle })
}

pub fn decide(facts: &Facts, wish: &Wish, profile: &Profile) -> Decision {
    let direct_refusal = direct_refusal(facts, wish, profile);
    if direct_refusal.is_none() {
        return Decision { direct_refusal, conversion: None, conversion_refusal: None };
    }
    let (conversion, conversion_refusal) = match conversion(facts, wish, profile) {
        Ok(c) => (Some(c), None),
        Err(why) => (None, Some(why)),
    };
    Decision { direct_refusal, conversion, conversion_refusal }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Media as ModelMedia, Part};

    fn stream(id: u32, kind: u8, codec: &str, extra: &[(&str, &str)]) -> Stream {
        let extra = extra.iter().map(|(k, v)| (Box::from(*k), Box::from(*v))).collect();
        Stream { id, kind, codec: codec.into(), index: Some(id as i32), channels: (kind == 2).then_some(6), extra, ..Stream::default() }
    }

    fn film() -> (Source, Stream, Stream, Stream) {
        let media = ModelMedia { container: "mkv".into(), width: Some(1920), height: Some(1080), bitrate: Some(8_000_000), duration: Some(60_000), ..ModelMedia::default() };
        let source = Source { item: 1, kind: kind::MOVIE, guid: "g".into(), media, part: Part::default(), media_index: 0 };
        let video = stream(0, 1, "h264", &[("ma:width", "1920"), ("ma:height", "1080"), ("ma:bitDepth", "8")]);
        (source, video, stream(1, 2, "ac3", &[]), stream(2, 3, "srt", &[]))
    }

    const HLS: &str = "add-transcode-target(type=videoProfile&protocol=hls&container=mpegts&videoCodec=h264&audioCodec=aac)";

    fn run(wish: Wish, extra: &str, subtitle: bool) -> Decision {
        let (source, video, audio, sub) = film();
        let facts = Facts { source: &source, video: Some(&video), audio: Some(&audio), subtitle: subtitle.then_some(&sub) };
        decide(&facts, &wish, &Profile::parse(extra))
    }

    #[test]
    fn unknown_clients_direct_play() {
        assert!(run(Wish::default(), "", false).direct_refusal.is_none());
    }

    #[test]
    fn a_listed_profile_that_misses_converts_only_the_audio() {
        let d = run(Wish::default(), &format!("{HLS}+add-direct-play-profile(type=videoProfile&container=mp4&videoCodec=h264&audioCodec=aac)"), false);
        let c = d.conversion.unwrap();
        assert_eq!(c.video.unwrap().action, Action::Copy);
        let audio = c.audio.unwrap();
        assert_eq!((audio.action, audio.codec.as_str(), audio.channels), (Action::Encode, "aac", 6));
    }

    #[test]
    fn dolby_goes_into_transport_pieces_and_not_into_mp4_ones() {
        let sound = |container: &str| {
            let target = format!(
                "add-transcode-target(type=videoProfile&protocol=hls&container={container}&videoCodec=h264&audioCodec=aac,ac3)+add-direct-play-profile(type=videoProfile&container=mp4&videoCodec=h264&audioCodec=aac)"
            );
            let audio = run(Wish::default(), &target, false).conversion.unwrap().audio.unwrap();
            (audio.action, audio.codec, audio.channels)
        };
        assert_eq!(sound("mpegts"), (Action::Copy, "ac3".into(), 6));
        assert_eq!(sound("mp4"), (Action::Encode, "aac".into(), 6));
    }

    #[test]
    fn bitrate_limit_shrinks_the_picture() {
        let d = run(Wish { direct_play: false, bitrate: Some(2000), ..Wish::default() }, HLS, false);
        let v = d.conversion.unwrap().video.unwrap();
        assert_eq!((v.action, v.width, v.height, v.kbps), (Action::Encode, 720, 406, 1750));
    }

    #[test]
    fn burning_subtitles_forces_video_conversion() {
        let d = run(Wish { direct_play: false, ..Wish::default() }, HLS, true);
        let c = d.conversion.unwrap();
        assert_eq!(c.subtitle.unwrap().action, SubtitleAction::Burn);
        assert_eq!(c.video.unwrap().action, Action::Encode);
        let off = run(Wish { direct_play: false, subtitles: SubtitleMode::None, ..Wish::default() }, HLS, true);
        assert_eq!(off.conversion.unwrap().video.unwrap().action, Action::Copy);
    }

    #[test]
    fn no_target_no_conversion() {
        let d = run(Wish { direct_play: false, ..Wish::default() }, "", false);
        assert!(d.conversion.is_none() && d.conversion_refusal.unwrap().contains("hls"));
    }

    #[test]
    fn remote_clients_get_their_limit_and_local_ones_do_not() {
        let wish = Wish { bitrate: Some(1000), ..Wish::default() };
        assert!(run(wish.clone(), HLS, false).direct_refusal.is_none());
        assert!(run(Wish { remote: true, ..wish }, HLS, false).direct_refusal.is_some());
    }

    #[test]
    fn fitting_keeps_shape_and_even_sides() {
        assert_eq!(fit(1920, 818, 1280, 720), (1280, 546));
        assert_eq!(fit(640, 480, 1920, 1080), (640, 480));
        assert_eq!(fit(0, 0, 100, 100), (0, 0));
    }
}
