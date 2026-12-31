use crate::http::{Fail, R, Req, bytes_reply};
use http::{HeaderValue, StatusCode, header};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "$CARGO_MANIFEST_DIR/../web/dist"]
#[allow_missing = true]
struct Files;

const NOT_BUILT: &str = "<!doctype html><title>SymPlex</title><p>The web app is not part of this build. Run <code>bun run build</code> in <code>web/</code>, then build the server again.</p>";
const SECURITY: &str = "default-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; worker-src 'self' blob:; connect-src 'self'; frame-ancestors 'self'; base-uri 'self'; form-action 'self'";

pub fn is_page_request(req: &Req) -> bool {
    req.path == "/" && !req.wants_json && req.headers.get(header::ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("text/html"))
}

pub fn to_app() -> R {
    let mut r = bytes_reply(StatusCode::FOUND, "text/html", "");
    r.headers_mut().insert(header::LOCATION, HeaderValue::from_static("/web/"));
    Ok(r)
}

pub fn file(req: &Req) -> R {
    if req.path == "/web" {
        return to_app();
    }
    let name = req.path.trim_start_matches("/web/");
    let asset = name.starts_with("assets/");
    let found = Files::get(name).filter(|_| !name.is_empty());
    if found.is_none() && (asset || name.rsplit('/').next().is_some_and(|last| last.contains('.') && last != "index.html")) {
        return Err(Fail::MISSING);
    }
    let is_page = found.is_none();
    let Some(file) = found.or_else(|| Files::get("index.html")) else {
        return Ok(bytes_reply(StatusCode::OK, "text/html; charset=utf-8", NOT_BUILT));
    };
    let etag = format!("\"{}\"", hex(&file.metadata.sha256_hash()[..12]));
    if req.headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains(&etag)) {
        return Ok(bytes_reply(StatusCode::NOT_MODIFIED, "text/plain", ""));
    }
    let mut r = bytes_reply(StatusCode::OK, kind_of(if is_page { "index.html" } else { name }), file.data.into_owned());
    let h = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&etag) {
        h.insert(header::ETAG, v);
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(if asset { "public, max-age=31536000, immutable" } else { "no-cache" }));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("same-origin"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(SECURITY));
    Ok(r)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn kind_of(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "woff2" => "font/woff2",
        "webmanifest" => "application/manifest+json",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}
