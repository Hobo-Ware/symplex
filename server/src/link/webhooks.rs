use super::{Player, Playing, Signal};
use crate::app::{App, Shared};
use crate::model::*;
use crate::render::View;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

const TRIES: u32 = 3;

pub async fn run(app: Shared) {
    let mut signals = app.link.signals.subscribe();
    loop {
        let signal = match signals.recv().await {
            Ok(s) => s,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        let addresses = addresses(&app);
        if addresses.is_empty() {
            continue;
        }
        let Some((payload, picture)) = describe(&app, &signal) else { continue };
        for address in addresses {
            tokio::spawn(deliver(app.clone(), address, payload.to_string(), picture.clone()));
        }
    }
}

fn addresses(app: &App) -> Vec<String> {
    if !app.prefs.flag("WebHooksEnabled") {
        return Vec::new();
    }
    app.prefs.get("SymPlexWebhooks").split([',', ' ', '\n']).filter(|a| a.starts_with("http://") || a.starts_with("https://")).map(str::to_owned).collect()
}

fn name_of(signal: &Signal) -> Option<(&'static str, Id, Id, Player)> {
    Some(match signal {
        Signal::Playback { what, account, item, player, .. } => {
            let name = match what {
                Playing::Started => "media.play",
                Playing::Resumed => "media.resume",
                Playing::Paused => "media.pause",
                Playing::Stopped => "media.stop",
                Playing::Watched => "media.scrobble",
            };
            (name, *account, *item, player.clone())
        }
        Signal::Rated { account, item, .. } => ("media.rate", *account, *item, Player::default()),
        Signal::Added { item } => ("library.new", 1, *item, Player::default()),
        Signal::Marked { .. } => return None,
    })
}

fn describe(app: &App, signal: &Signal) -> Option<(Value, Option<std::path::PathBuf>)> {
    let (event, account, item, player) = name_of(signal)?;
    let lib = app.store.lib.read();
    let i = lib.items.get(&item)?;
    let mut metadata: Value = serde_json::from_str(&View::detail(&lib, account).item(i).to_json()).ok()?;
    if let Some(m) = metadata.as_object_mut() {
        ["Media", "Extras", "Related", "Chapter", "Marker"].iter().for_each(|k| {
            m.remove(*k);
        });
        m.insert("librarySectionType".into(), lib.section(i.section).map(|s| kind::name(s.kind)).into());
    }
    let mut payload = json!({
        "event": event,
        "user": true,
        "owner": account == 1,
        "Account": { "id": account, "thumb": "", "title": lib.accounts.iter().find(|a| a.id == account).map(|a| a.name.to_string()).unwrap_or_default() },
        "Server": { "title": app.friendly_name(), "uuid": app.machine_id },
        "Player": { "local": player.local, "publicAddress": player.address, "title": player.title, "uuid": player.id },
        "Metadata": metadata,
    });
    if let Signal::Rated { rating, .. } = signal {
        payload["rating"] = json!(rating.unwrap_or(-1.0).to_string());
    }
    let top = lib.grandparent(i).unwrap_or(i);
    let thumb = top.full().thumb;
    let picture = (!thumb.is_empty()).then(|| crate::api::image_path(app, top, &thumb)).flatten();
    Some((payload, picture))
}

fn form(boundary: &str, payload: &str, picture: Option<&[u8]>) -> Vec<u8> {
    let mut out = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"payload\"\r\nContent-Type: application/json\r\n\r\n{payload}\r\n").into_bytes();
    if let Some(bytes) = picture {
        out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"thumb\"; filename=\"thumb.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n").as_bytes());
        out.extend_from_slice(bytes);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

fn small_jpeg(path: &std::path::Path) -> Option<Vec<u8>> {
    let picture = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let mut out = std::io::Cursor::new(Vec::new());
    picture.thumbnail(300, 450).to_rgb8().write_to(&mut out, image::ImageFormat::Jpeg).ok()?;
    Some(out.into_inner())
}

async fn deliver(app: Shared, address: String, payload: String, picture: Option<std::path::PathBuf>) {
    let bytes = match picture {
        Some(path) => tokio::task::spawn_blocking(move || small_jpeg(&path)).await.ok().flatten(),
        None => None,
    };
    let boundary = format!("symplex-{}", crate::util::random_token(16));
    let body = form(&boundary, &payload, bytes.as_deref());
    for attempt in 0..TRIES {
        let sent = app.http.post(&address).header("Content-Type", format!("multipart/form-data; boundary={boundary}")).body(body.clone()).send().await;
        match sent {
            Ok(r) if r.status().is_server_error() => {}
            Ok(r) if r.status().is_client_error() => {
                tracing::warn!("a webhook was refused with {}", r.status());
                return;
            }
            Ok(_) => return,
            Err(_) => {}
        }
        tokio::time::sleep(Duration::from_secs(2 << attempt)).await;
    }
    tracing::warn!("a webhook could not be delivered after {TRIES} tries");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_has_both_parts() {
        let text = String::from_utf8(form("b", "{}", Some(b"jpeg"))).unwrap();
        assert!(text.starts_with("--b\r\nContent-Disposition: form-data; name=\"payload\"\r\nContent-Type: application/json\r\n\r\n{}\r\n--b\r\n"));
        assert!(text.ends_with("\r\n\r\njpeg\r\n--b--\r\n"));
    }
}
