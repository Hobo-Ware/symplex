//! What the server tells listening clients about conversions.

use super::decide::Action;
use super::engine::Session;
use crate::app::App;
use crate::el::El;

pub fn describe(session: &Session) -> El {
    let spec = &session.spec;
    let c = &spec.conversion;
    let now = session.progress();
    let duration = spec.layout.end();
    let percent = (now.reached / duration * 1000.0).round().clamp(0.0, 1000.0) / 10.0;
    let remaining = if now.speed > 0.0 { ((duration - now.reached).max(0.0) / now.speed) as i64 } else { i64::from(i32::MAX) };
    let decision = |a: &Action| a.name();
    let mut el = El::new("TranscodeSession")
        .a("key", format!("/transcode/sessions/{}", spec.key))
        .a("throttled", now.throttled)
        .a("complete", now.complete)
        .a("progress", percent)
        .a("size", -1)
        .a("speed", (now.speed * 10.0).round() / 10.0)
        .a("error", now.failed)
        .a("duration", (duration * 1000.0) as i64)
        .a("remaining", remaining)
        .a("context", "streaming");
    if let Some(v) = &c.video {
        el = el.a("sourceVideoCodec", v.source_codec.clone());
    }
    if let Some(a) = &c.audio {
        el = el.a("sourceAudioCodec", a.source_codec.clone());
    }
    if let Some(v) = &c.video {
        el = el.a("videoDecision", decision(&v.action));
    }
    if let Some(a) = &c.audio {
        el = el.a("audioDecision", decision(&a.action));
    }
    el = el.a("protocol", c.protocol.name()).a("container", c.container.clone());
    if let Some(v) = &c.video {
        el = el.a("videoCodec", v.codec.clone());
    }
    if let Some(a) = &c.audio {
        el = el.a("audioCodec", a.codec.clone()).a("audioChannels", a.channels);
    }
    if let Some(v) = &c.video {
        el = el.a("width", v.width).a("height", v.height);
    }
    el.a("transcodeHwRequested", now.hardware)
        .a("transcodeHwFullPipeline", false)
        .a("timeStamp", crate::util::now() as f64)
        .a("maxOffsetAvailable", now.reached)
        .a("minOffsetAvailable", 0.0)
}

pub fn transcode(app: &App, kind: &'static str, session: &Session) {
    if app.events.receiver_count() == 0 {
        return;
    }
    let Ok(mut parsed) = serde_json::from_str::<serde_json::Value>(&describe(session).to_json()) else { return };
    let session = parsed["TranscodeSession"].take();
    app.emit(kind, serde_json::json!({ "NotificationContainer": { "type": kind, "size": 1, "TranscodeSession": [session] } }));
}
