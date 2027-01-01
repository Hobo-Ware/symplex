//! The answer to `universal/decision`, shaped like Plex's.

use super::ask::Asked;
use super::decide::{Action, Conversion, Protocol, SubtitleAction};
use crate::app::{App, LIBRARY_ID};
use crate::el::{El, V};
use crate::http::{Fail, R, Req};
use crate::model::*;
use crate::query::resolution_of;
use crate::render::View;

const DIRECT_OK: i64 = 1000;
const CONVERT_OK: i64 = 1001;
const NOTHING: i64 = 2000;
const DIRECT_REFUSED: i64 = 3000;
const NO_CONVERSION: i64 = 4005;

fn resolution_label(height: i64, width: i64) -> String {
    match resolution_of(height as i32, width as i32) {
        "sd" => "SD".into(),
        "4k" => "4k".into(),
        r => format!("{r}p"),
    }
}

fn container_attrs(app: &App, req: &Req, section: Id) -> El {
    let lib = app.store.lib.read();
    let mut el = El::container().a("size", 1).a("allowSync", true).a("identifier", LIBRARY_ID);
    if let Some(s) = lib.section(section) {
        el = el.a("librarySectionID", s.id).a("librarySectionTitle", s.name.to_string()).a("librarySectionUUID", s.uuid.to_string());
    }
    let session = req.plex("Session-Identifier").unwrap_or_else(|| req.client());
    el.non_empty("resourceSession", &session)
}

fn copy_attr(from: &El, to: &mut El, name: &'static str) {
    if let Some(v) = from.get(name) {
        to.push(name, v.clone());
    }
}

fn converted_stream(original: &El, action: &str, location: &str) -> El {
    let mut s = original.clone();
    for name in ["index", "key"] {
        s.remove(name);
    }
    s.set("decision", action.to_owned());
    s.set("location", location.to_owned());
    s
}

/// The `Media` element of a converted file, describing what the client is going to receive.
pub fn converted_media(original: &El, c: &Conversion, part: Id) -> El {
    let Some(first) = original.children("Part").iter().find(|p| matches!(p.get("id"), Some(V::I(i)) if *i == i64::from(part))) else {
        return original.clone();
    };
    let streams = first.children("Stream");
    let stream = |id: Id| streams.iter().find(|s| matches!(s.get("id"), Some(V::I(i)) if *i == i64::from(id)));
    let location = match c.protocol {
        Protocol::Http => "direct",
        _ => "segments-av",
    };
    let kbps = c.video.as_ref().map_or(0, |v| v.kbps) + c.audio.as_ref().map_or(0, |a| a.kbps);
    let mut media = El::new("Media");
    let mut out_part = El::new("Part");
    let shared = |el: &mut El| {
        copy_attr(original, el, "audioProfile");
        el.push("id", original.get("id").cloned().unwrap_or(V::I(0)));
        copy_attr(original, el, "videoProfile");
    };
    shared(&mut media);
    shared(&mut out_part);
    out_part.set("id", i64::from(part));
    if let Some(a) = &c.audio {
        media.push("audioChannels", a.channels);
        media.push("audioCodec", a.codec.clone());
    }
    media.push("bitrate", kbps);
    out_part.push("bitrate", kbps);
    for el in [&mut media, &mut out_part] {
        el.push("container", c.container.clone());
        copy_attr(original, el, "duration");
    }
    if let Some(v) = &c.video {
        for el in [&mut media, &mut out_part] {
            el.push("height", v.height);
            el.set("videoProfile", v.profile.clone());
        }
    }
    if c.protocol != Protocol::Http {
        media.push("protocol", c.protocol.name());
        out_part.push("protocol", c.protocol.name());
    }
    if let Some(v) = &c.video {
        media.push("videoCodec", v.codec.clone());
        copy_attr(original, &mut media, "videoFrameRate");
        media.push("videoResolution", resolution_label(v.height, v.width));
        media.push("width", v.width);
        out_part.push("width", v.width);
    }
    media.push("selected", true);
    out_part.push("decision", "transcode");
    out_part.push("selected", true);
    let mut out = Vec::new();
    if let Some(v) = &c.video {
        if let Some(found) = stream(v.stream) {
            let mut s = converted_stream(found, v.action.name(), location);
            s.set("codec", v.codec.clone());
            s.set("bitrate", v.kbps);
            s.set("width", v.width);
            s.set("height", v.height);
            out.push(s);
        }
    }
    if let Some(a) = &c.audio {
        if let Some(found) = stream(a.stream) {
            let mut s = converted_stream(found, a.action.name(), location);
            s.set("codec", a.codec.clone());
            s.set("bitrate", a.kbps);
            s.set("channels", a.channels);
            if a.action == Action::Encode {
                s.remove("audioChannelLayout");
                s.remove("samplingRate");
                s.remove("profile");
            }
            s.set("selected", true);
            out.push(s);
        }
    }
    if let Some(sub) = &c.subtitle {
        if let Some(found) = stream(sub.stream) {
            let (decision, place) = match sub.action {
                SubtitleAction::Burn => ("burn", "segments-av"),
                SubtitleAction::Segmented => ("transcode", "segments-subs"),
                SubtitleAction::Embed => ("copy", location),
                SubtitleAction::Ignore => ("ignore", "sidecar-subs"),
                SubtitleAction::Sidecar => ("unavailable", "sidecar-subs"),
            };
            let mut s = found.clone();
            s.set("selected", true);
            if sub.action == SubtitleAction::Burn {
                s.set("burn", "1");
            }
            s.set("decision", decision);
            s.set("location", place);
            out.push(s);
        }
    }
    out_part.add_list("Stream", out);
    media.add_list("Part", vec![out_part]);
    media
}

/// Plex writes these numbers as strings in this answer.
fn as_strings(el: &mut El) {
    for name in ["id", "librarySectionID", "value", "aspectRatio"] {
        let text = match el.get(name) {
            Some(V::I(i)) => i.to_string(),
            Some(V::F(f)) if f.fract() == 0.0 => format!("{f:.1}"),
            Some(V::F(f)) => f.to_string(),
            _ => continue,
        };
        el.set(name, text);
    }
    for list in ["Metadata", "Media", "Part", "Stream", "Genre", "Country", "Rating", "Director", "Writer", "Producer", "Role", "CommonSenseMedia", "Collection"] {
        el.children_mut(list).into_iter().flatten().for_each(as_strings);
    }
}

fn trim_item(video: &mut El) {
    for list in ["Image", "Guid", "Field", "Marker"] {
        video.remove_list(list);
    }
    let colors = video.children("UltraBlurColors").to_vec();
    video.remove_list("UltraBlurColors");
    video.add_list("UltraBlurColors", colors);
    video.children_mut("CommonSenseMedia").into_iter().flatten().for_each(|c| c.remove_list("AgeRating"));
}

fn keep_selected_streams(media: &mut El) {
    for part in media.children_mut("Part").into_iter().flatten() {
        if let Some(streams) = part.children_mut("Stream") {
            streams.retain(|s| matches!(s.get("streamType"), Some(V::I(1))) || s.get("selected").is_some());
        }
    }
}

fn mark_direct(media: &mut El, part: Id) {
    keep_selected_streams(media);
    media.set("selected", true);
    let Some(parts) = media.children_mut("Part") else { return };
    for p in parts.iter_mut().filter(|p| matches!(p.get("id"), Some(V::I(i)) if *i == i64::from(part))) {
        p.set("decision", "directplay");
        p.set("selected", true);
        for s in p.children_mut("Stream").into_iter().flatten() {
            s.set("location", "direct");
        }
    }
}

/// The item with only the chosen version, described the way it will be delivered.
pub fn item(app: &App, req: &Req, asked: &Asked) -> Result<El, Fail> {
    let lib = app.store.lib.read();
    let i = lib.items.get(&asked.source.item).ok_or(Fail::MISSING)?;
    let view = View {
        lib: &lib,
        account: req.user.id,
        detail: true,
        guids: false,
        section_info: true,
        leaf_counts: false,
        senses: true,
        rich: true,
        unwatched_links: false,
        photo_backdrop: true,
        recent: Default::default(),
    };
    let mut video = view.item(i);
    let conversion = asked.decision.conversion.as_ref();
    if let Some(medias) = video.children_mut("Media") {
        let chosen = medias.get(asked.source.media_index).cloned().ok_or(Fail::MISSING)?;
        let chosen = match conversion {
            Some(c) => converted_media(&chosen, c, asked.source.part.id),
            None => {
                let mut m = chosen;
                mark_direct(&mut m, asked.source.part.id);
                m
            }
        };
        *medias = vec![chosen];
    }
    trim_item(&mut video);
    Ok(video)
}

pub fn codes(mut el: El, asked: &Asked) -> El {
    let d = &asked.decision;
    let Some(why) = &d.direct_refusal else {
        el.set("mdeDecisionCode", DIRECT_OK);
        el.set("mdeDecisionText", "This file can be played as it is.");
        return el;
    };
    el.set("directPlayDecisionCode", DIRECT_REFUSED);
    el.set("directPlayDecisionText", format!("This file cannot be played as it is: {why}."));
    let (general, general_text, convert, convert_text) = match &d.conversion_refusal {
        None => {
            let text = "Playing the file as it is will not work, converting it will.".to_owned();
            (CONVERT_OK, text.clone(), CONVERT_OK, text)
        }
        Some(why) => {
            let text = "This file can neither be played as it is nor converted.".to_owned();
            (NOTHING, text, NO_CONVERSION, format!("This file cannot be converted: {why}."))
        }
    };
    el.set("generalDecisionCode", general);
    el.set("generalDecisionText", general_text);
    el.set("transcodeDecisionCode", convert);
    el.set("transcodeDecisionText", convert_text);
    el
}

pub fn decision(app: &App, req: &Req, asked: &Asked) -> R {
    let section = app.store.lib.read().items.get(&asked.source.item).map_or(0, |i| i.section);
    let mut el = codes(container_attrs(app, req, section), asked);
    if asked.decision.conversion_refusal.is_some() {
        el.set("size", 0);
        return req.reply(el);
    }
    el.add_list("Metadata", vec![item(app, req, asked)?]);
    el.set("allowSync", "1");
    as_strings(&mut el);
    req.reply(el)
}
