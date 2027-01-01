//! What is inside one media file, in the shape Plex stores it.

use super::{container, hash, names, tools};
use crate::lang;
use crate::model::Stream;
use serde_json::{Value, json};
use std::ffi::OsString;
use std::path::Path;

#[derive(Default, Debug)]
pub struct Probe {
    pub container: String,
    pub duration: Option<i64>,
    pub bitrate: Option<i64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub aspect: Option<f64>,
    pub fps: Option<f64>,
    pub channels: Option<i32>,
    pub video_codec: String,
    pub audio_codec: String,
    pub interlaced: bool,
    pub color_trc: String,
    pub optimized: bool,
    pub media_extra: Vec<(&'static str, String)>,
    pub streams: Vec<Stream>,
    pub chapters: String,
    pub hash: String,
    pub subtitle_hash: String,
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn number(v: &Value, key: &str) -> Option<i64> {
    v[key].as_i64().or_else(|| v[key].as_str()?.parse().ok())
}

fn tag<'a>(v: &'a Value, name: &str) -> &'a str {
    let tags = v["tags"].as_object();
    tags.and_then(|t| t.iter().find(|(k, _)| k.eq_ignore_ascii_case(name))).and_then(|(_, v)| v.as_str()).unwrap_or("")
}

fn ratio(text: &str) -> Option<f64> {
    let (a, b) = text.split_once(['/', ':'])?;
    let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
    (a > 0.0 && b > 0.0).then_some(a / b)
}

fn codec_name(codec: &str) -> &str {
    match codec {
        "subrip" => "srt",
        "hdmv_pgs_subtitle" => "pgs",
        "dvd_subtitle" => "vobsub",
        "webvtt" => "vtt",
        "dts" => "dca",
        c if c.starts_with("pcm_") => "pcm",
        c => c,
    }
}

fn profile_name(codec: &str, profile: &str) -> String {
    let lower = profile.to_ascii_lowercase();
    match (codec, lower.as_str()) {
        ("dts", "dts-hd ma") => "ma".into(),
        ("dts", "dts-hd hra") => "hra".into(),
        ("dts", "dts") => "dts".into(),
        _ if lower == "unknown" || lower.chars().all(|c| c.is_ascii_digit() || c == '-') => String::new(),
        _ => lower,
    }
}

pub fn language_code(tag: &str) -> String {
    let tag = tag.trim();
    if matches!(tag.to_ascii_lowercase().as_str(), "" | "und" | "unk" | "zxx" | "mis" | "mul") {
        return String::new();
    }
    lang::find(tag).map_or_else(String::new, |l| if l.two.is_empty() { l.three.to_owned() } else { l.two.to_owned() })
}

fn container_name(format: &str, ext: &str) -> String {
    match format.split(',').next().unwrap_or("") {
        "mov" if ext == "mov" => "mov".into(),
        "mov" => "mp4".into(),
        "matroska" => "mkv".into(),
        "" => ext.into(),
        f => f.into(),
    }
}

fn extradata(stream: &Value) -> Vec<u8> {
    let dump = text(stream, "extradata");
    let words = dump.lines().filter_map(|l| l.split_once(": ")).flat_map(|(_, rest)| rest.split("  ").next().unwrap_or("").split(' '));
    words.flat_map(|w| hex::decode(w).unwrap_or_default()).collect()
}

fn set(s: &mut Stream, key: &str, value: impl Into<String>) {
    let value = value.into();
    if !value.is_empty() {
        s.extra.set(key, value);
    }
}

fn video_extras(s: &mut Stream, v: &Value) {
    let pixels = text(v, "pix_fmt");
    let depth = number(v, "bits_per_raw_sample").unwrap_or_else(|| {
        if pixels.contains("p12") {
            12
        } else if pixels.contains("p10") {
            10
        } else {
            8
        }
    });
    set(s, "ma:bitDepth", depth.to_string());
    set(s, "ma:chromaLocation", text(v, "chroma_location").replace("unspecified", ""));
    let chroma = [("420", "4:2:0"), ("422", "4:2:2"), ("444", "4:4:4")].iter().find(|(k, _)| pixels.contains(k)).map_or("", |(_, v)| v);
    set(s, "ma:chromaSubsampling", chroma);
    for (key, from) in [("ma:codedHeight", "coded_height"), ("ma:codedWidth", "coded_width"), ("ma:height", "height"), ("ma:width", "width")] {
        set(s, key, number(v, from).map(|n| n.to_string()).unwrap_or_default());
    }
    for (key, from) in [("ma:colorPrimaries", "color_primaries"), ("ma:colorRange", "color_range"), ("ma:colorSpace", "color_space"), ("ma:colorTrc", "color_transfer")] {
        set(s, key, text(v, from).replace("unknown", ""));
    }
    if let Some(rate) = ratio(text(v, "avg_frame_rate")) {
        set(s, "ma:frameRate", format!("{:.3}", rate as f32));
    }
    if let Some(level) = number(v, "level").filter(|l| *l > 0) {
        set(s, "ma:level", level.to_string());
    }
    let order = text(v, "field_order");
    set(s, "ma:scanType", if matches!(order, "" | "unknown" | "progressive") { "progressive" } else { "interlaced" });
    if let Some(sps) = (text(v, "codec_name") == "h264").then(|| container::h264(&extradata(v))).flatten() {
        set(s, "ma:refFrames", sps.ref_frames.to_string());
        set(s, "ma:hasScalingMatrix", if sps.scaling_matrix { "1" } else { "0" });
        set(s, "ma:codedWidth", sps.coded_width.to_string());
        set(s, "ma:codedHeight", sps.coded_height.to_string());
    }
    if ratio(text(v, "sample_aspect_ratio")).is_some_and(|r| (r - 1.0).abs() > 0.001) {
        set(s, "ma:anamorphic", "1");
        set(s, "ma:pixelAspectRatio", text(v, "sample_aspect_ratio"));
    }
    for side in v["side_data_list"].as_array().into_iter().flatten() {
        if text(side, "side_data_type") != "DOVI configuration record" {
            continue;
        }
        let n = |k: &str| number(side, k).unwrap_or(0).to_string();
        set(s, "ma:DOVIPresent", "1");
        set(s, "ma:DOVIProfile", n("dv_profile"));
        set(s, "ma:DOVILevel", n("dv_level"));
        set(s, "ma:DOVIRPUPresent", n("rpu_present_flag"));
        set(s, "ma:DOVIELPresent", n("el_present_flag"));
        set(s, "ma:DOVIBLPresent", n("bl_present_flag"));
        set(s, "ma:DOVIBLCompatID", n("dv_bl_signal_compatibility_id"));
        set(s, "ma:DOVIVersion", format!("{}.{}", n("dv_version_major"), n("dv_version_minor")));
    }
}

fn stream_of(v: &Value, mp4: bool) -> Option<Stream> {
    let kind = match text(v, "codec_type") {
        "video" if v["disposition"]["attached_pic"] != 1 => 1,
        "audio" => 2,
        "subtitle" => 3,
        _ => return None,
    };
    let codec = text(v, "codec_name");
    let flag = |k: &str| v["disposition"][k] == 1;
    let index = number(v, "index")? as i32;
    let mut s = Stream {
        kind,
        codec: codec_name(codec).into(),
        language: language_code(tag(v, "language")).into(),
        index: Some(index),
        bitrate: number(v, "bit_rate").or_else(|| tag(v, "BPS").parse().ok()),
        default: flag("default"),
        forced: flag("forced"),
        ..Default::default()
    };
    if mp4 {
        set(&mut s, "ma:streamIdentifier", (index + 1).to_string());
    }
    set(&mut s, "ma:title", tag(v, "title"));
    set(&mut s, "ma:profile", profile_name(codec, text(v, "profile")));
    for (key, disposition) in [("ma:hearingImpaired", "hearing_impaired"), ("ma:visualImpaired", "visual_impaired"), ("ma:original", "original"), ("ma:dub", "dub")] {
        if flag(disposition) {
            set(&mut s, key, "1");
        }
    }
    match kind {
        1 => video_extras(&mut s, v),
        2 => {
            s.channels = number(v, "channels").map(|n| n as i32);
            set(&mut s, "ma:audioChannelLayout", text(v, "channel_layout"));
            set(&mut s, "ma:samplingRate", text(v, "sample_rate"));
            let lossless = matches!(codec, "flac" | "alac" | "truehd") || codec.starts_with("pcm_");
            if lossless {
                let depth = number(v, "bits_per_raw_sample").or_else(|| number(v, "bits_per_sample")).filter(|d| *d > 0);
                set(&mut s, "ma:bitDepth", depth.map(|d| d.to_string()).unwrap_or_default());
            }
        }
        _ => {}
    }
    Some(s)
}

fn chapters(data: &Value) -> String {
    let list: Vec<Value> = data["chapters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let at = |k: &str| c[k].as_str()?.parse::<f64>().ok();
            Some(json!({ "name": tag(c, "title"), "start": at("start_time")?, "end": at("end_time")? }))
        })
        .collect();
    let body = if list.is_empty() { json!({}) } else { json!({ "Chapter": list }) };
    json!({ "Chapters": body }).to_string()
}

/// Everything ffprobe's answer says, before the file itself is looked at.
pub fn parse(data: &Value, ext: &str) -> Probe {
    let format = &data["format"];
    let container = container_name(text(format, "format_name"), ext);
    let mp4 = matches!(container.as_str(), "mp4" | "mov");
    let raw: Vec<&Value> = data["streams"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let mut out = Probe {
        duration: text(format, "duration").parse::<f64>().ok().map(|d| (d * 1000.0) as i64),
        bitrate: number(format, "bit_rate"),
        streams: raw.iter().filter_map(|v| stream_of(v, mp4)).collect(),
        chapters: chapters(data),
        container,
        ..Default::default()
    };
    let video = raw.iter().find(|v| text(v, "codec_type") == "video" && v["disposition"]["attached_pic"] != 1);
    if let Some(v) = video {
        out.width = number(v, "width").map(|n| n as i32);
        out.height = number(v, "height").map(|n| n as i32);
        let shape = ratio(text(v, "sample_aspect_ratio")).unwrap_or(1.0);
        out.aspect = out.width.zip(out.height).filter(|(_, h)| *h > 0).map(|(w, h)| f64::from((f64::from(w) * shape / f64::from(h)) as f32));
        out.fps = ratio(text(v, "avg_frame_rate")).map(|r| f64::from(r as f32));
        out.video_codec = codec_name(text(v, "codec_name")).into();
        out.color_trc = text(v, "color_transfer").replace("unknown", "");
    }
    let audio = out.streams.iter().filter(|s| s.kind == 2);
    let main = audio.clone().find(|s| s.default).or_else(|| audio.clone().next());
    if let Some(a) = main {
        out.audio_codec = a.codec.to_string();
        out.channels = a.channels;
        if let Some(p) = a.extra.get("ma:profile") {
            out.media_extra.push(("ma:audioProfile", p.to_owned()));
        }
        if video.is_none() {
            out.bitrate = a.bitrate.or(out.bitrate);
        }
    }
    let overall = out.bitrate;
    if let Some(v) = out.streams.iter_mut().find(|s| s.kind == 1 && s.language.is_empty()).filter(|_| out.container == "mkv") {
        let tagged = raw.iter().any(|r| number(r, "index") == v.index.map(i64::from) && !tag(r, "language").is_empty());
        if !tagged {
            // The Matroska specification reads a missing language as English.
            v.language = "en".into();
        }
    }
    if let Some(v) = out.streams.iter_mut().find(|s| s.kind == 1) {
        v.bitrate = v.bitrate.or(overall);
        out.interlaced = v.extra.get("ma:scanType") == Some("interlaced");
        if let Some(p) = v.extra.get("ma:profile") {
            out.media_extra.push(("ma:videoProfile", p.to_owned()));
        }
    }
    out
}

/// Language and flags from the words between the film's name and the extension.
pub fn sidecar(video_stem: &str, file_name: &str) -> Stream {
    let (stem, ext) = names::split_ext(file_name);
    let words: Vec<String> = stem.strip_prefix(video_stem).unwrap_or("").split(['.', '_', '-', ' ']).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    let mut s = Stream { kind: 3, codec: ext.as_str().into(), ..Default::default() };
    let mut impaired = words.iter().any(|w| w == "sdh" || w == "cc");
    s.forced = words.iter().any(|w| w == "forced");
    s.default = words.iter().any(|w| w == "default");
    for w in words.iter().filter(|w| !matches!(w.as_str(), "sdh" | "cc" | "forced" | "default")) {
        if w == "hi" && !s.language.is_empty() {
            impaired = true;
        } else if s.language.is_empty() {
            let named = lang::by_english_name(w).map_or(w.as_str(), |l| l.three);
            s.language = language_code(named).into();
        }
    }
    if impaired {
        set(&mut s, "ma:hearingImpaired", "1");
    }
    s
}

fn sidecars(path: &Path, stored: &str) -> Vec<Stream> {
    let Some(video) = path.file_name().and_then(|n| n.to_str()) else { return Vec::new() };
    let video_stem = names::split_ext(video).0;
    let parent = stored.rsplit_once('/').map_or("", |(p, _)| p);
    let mut out = Vec::new();
    for sub in ["", "Subs", "Subtitles"] {
        let Some(dir) = path.parent().map(|p| p.join(sub)) else { continue };
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        let files = entries.flatten().filter(|e| e.path().is_file());
        let mut found: Vec<String> = files.filter_map(|e| e.file_name().into_string().ok()).filter(|n| names::is_sidecar(video_stem, n)).collect();
        found.sort();
        out.extend(found.into_iter().map(|name| {
            let mut s = sidecar(video_stem, &name);
            s.url = format!("file://{}", super::walk::join(&super::walk::join(parent, sub), &name)).into();
            s
        }));
    }
    out
}

/// `path` is the file on this computer, `stored` the path the library knows it by.
pub async fn file(path: &Path, stored: &str) -> Option<Probe> {
    let mut args: Vec<OsString> = ["-print_format", "json", "-v", "error", "-show_format", "-show_streams", "-show_chapters", "-show_data"].map(Into::into).into();
    args.push(tools::input(path));
    let answer = tools::ffprobe(&args).await?;
    let mut data: Value = serde_json::from_slice(&answer).ok()?;
    let timed = data["streams"].as_array().is_some_and(|s| s.iter().any(|s| matches!(text(s, "codec_type"), "video" | "audio")));
    if timed {
        let measured = match text(&data["format"], "duration").parse::<f64>() {
            Err(_) => crate::play::probe_duration(path).await,
            Ok(claimed) if text(&data["format"], "format_name") == "mpegts" => crate::play::duration_despite_clock(path, claimed).await,
            Ok(_) => None,
        };
        if let Some(measured) = measured {
            data["format"]["duration"] = measured.to_string().into();
            let bytes = number(&data["format"], "size").unwrap_or(0);
            data["format"]["bit_rate"] = ((bytes as f64 * 8.0 / measured) as i64).into();
        }
    }
    let (path, stored) = (path.to_owned(), stored.to_owned());
    let read = tokio::task::spawn_blocking(move || {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let mut probe = parse(&data, &ext);
        if probe.streams.is_empty() {
            return None;
        }
        if let Some(boxes) = matches!(probe.container.as_str(), "mp4" | "mov").then(|| container::mp4(&path)).flatten() {
            probe.optimized = boxes.moov_first && !probe.video_codec.is_empty();
            if !probe.video_codec.is_empty() {
                probe.media_extra.push(("ma:has64bitOffsets", if boxes.wide_offsets { "1" } else { "0" }.to_owned()));
            }
        }
        if !probe.video_codec.is_empty() {
            probe.streams.extend(sidecars(&path, &stored));
        }
        let hashes = hash::media(&path).ok()?;
        (probe.hash, probe.subtitle_hash) = (hashes.part, hashes.open_subtitles);
        Some(probe)
    });
    read.await.ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_streams_like_plex() {
        let data = json!({
            "format": { "format_name": "matroska,webm", "duration": "120.023000", "bit_rate": "1460431" },
            "streams": [
                { "index": 0, "codec_type": "video", "codec_name": "h264", "width": 1920, "height": 1080, "avg_frame_rate": "24/1", "profile": "High", "pix_fmt": "yuv420p", "level": 40 },
                { "index": 1, "codec_type": "audio", "codec_name": "dts", "profile": "DTS-HD MA", "channels": 6, "tags": { "language": "fra" } },
                { "index": 2, "codec_type": "subtitle", "codec_name": "subrip", "tags": { "language": "eng" } },
                { "index": 3, "codec_type": "video", "codec_name": "mjpeg", "disposition": { "attached_pic": 1 } },
            ],
        });
        let p = parse(&data, "mkv");
        assert_eq!((p.container.as_str(), p.duration, p.bitrate, p.streams.len()), ("mkv", Some(120023), Some(1460431), 3));
        assert_eq!((p.video_codec.as_str(), p.audio_codec.as_str(), p.channels), ("h264", "dca", Some(6)));
        assert_eq!(p.streams[0].bitrate, Some(1460431));
        assert_eq!((&*p.streams[1].language, p.streams[1].extra.get("ma:profile")), ("fr", Some("ma")));
        assert_eq!((&*p.streams[2].codec, &*p.streams[2].language), ("srt", "en"));
    }

    #[test]
    fn subtitle_names_carry_language_and_flags() {
        let s = sidecar("Film", "Film.en.forced.srt");
        assert_eq!((&*s.language, s.forced, &*s.codec), ("en", true, "srt"));
        let s = sidecar("Film", "Film.French.sdh.ass");
        assert_eq!((&*s.language, s.extra.get("ma:hearingImpaired")), ("fr", Some("1")));
        assert_eq!(&*sidecar("Film", "Film.hi.srt").language, "hi");
        assert_eq!(&*sidecar("Film", "Film.srt").language, "");
    }
}
