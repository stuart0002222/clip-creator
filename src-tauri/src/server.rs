//! The local web server the window talks to: plumbing, static files, video/audio streaming.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::app::*;
use tiny_http::{Header, Request, Response, Server, StatusCode};

/// The interface (everything in the ui folder), built into the exe.
/// A new file in ui/ needs a line here and a tag in ui/index.html.
pub const UI_FILES: &[(&str, &str)] = &[
    ("/", include_str!("../../ui/index.html")),
    ("/css/app.css", include_str!("../../ui/css/app.css")),
    ("/js/core.js", include_str!("../../ui/js/core.js")),
    ("/js/toasts.js", include_str!("../../ui/js/toasts.js")),
    ("/js/timeline.js", include_str!("../../ui/js/timeline.js")),
    ("/js/keys.js", include_str!("../../ui/js/keys.js")),
    ("/js/suggest.js", include_str!("../../ui/js/suggest.js")),
    ("/js/screens.js", include_str!("../../ui/js/screens.js")),
    ("/js/library.js", include_str!("../../ui/js/library.js")),
    ("/js/select.js", include_str!("../../ui/js/select.js")),
    ("/js/editor.js", include_str!("../../ui/js/editor.js")),
    ("/js/export.js", include_str!("../../ui/js/export.js")),
    ("/js/queue.js", include_str!("../../ui/js/queue.js")),
    ("/js/immich.js", include_str!("../../ui/js/immich.js")),
    ("/js/transcripts.js", include_str!("../../ui/js/transcripts.js")),
    ("/js/miniplayer.js", include_str!("../../ui/js/miniplayer.js")),
    ("/js/checker.js", include_str!("../../ui/js/checker.js")),
    ("/js/said.js", include_str!("../../ui/js/said.js")),
    ("/js/edwords.js", include_str!("../../ui/js/edwords.js")),
    ("/js/checkstep.js", include_str!("../../ui/js/checkstep.js")),
    ("/js/quickfire.js", include_str!("../../ui/js/quickfire.js")),
    ("/js/voices.js", include_str!("../../ui/js/voices.js")),
    ("/js/settings.js", include_str!("../../ui/js/settings.js")),
    ("/js/hdrfix.js", include_str!("../../ui/js/hdrfix.js")),
    ("/js/player.js", include_str!("../../ui/js/player.js")),
    ("/js/menus.js", include_str!("../../ui/js/menus.js")),
    ("/js/find.js", include_str!("../../ui/js/find.js")),
    ("/js/clipper.js", include_str!("../../ui/js/clipper.js")),
    ("/js/assistant.js", include_str!("../../ui/js/assistant.js")),
    ("/js/main.js", include_str!("../../ui/js/main.js")),
];

/// One of the interface's files, with its type.
pub fn ui_file(path: &str) -> Option<(&'static str, &'static str)> {
    let (_, text) = UI_FILES.iter().find(|(p, _)| *p == path)?;
    let mime = if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".js") {
        "text/javascript; charset=utf-8"
    } else {
        "text/html; charset=utf-8"
    };
    Some((text, mime))
}

pub const ICON_PNG: &[u8] = include_bytes!("../icons/128x128.png");

pub const ICON_ICO: &[u8] = include_bytes!("../icons/icon.ico");

/// Where the window's page comes from. Only that page may read the video's pixels (for the
/// corrected HDR preview), not other sites open in a browser.
pub static WINDOW_ORIGIN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Secret made fresh for this run. Every request except the page and its static files must
/// carry it (X-CC-Token header, or ?token= for <video>/<img> URLs), so other sites open in a
/// browser cannot reach the app's local servers.
pub static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

static MAIN_PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
static MEDIA_PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();

pub struct Ports {
    pub main: u16,
}

/// The address the window (or `--server` output) should open: it carries this run's token so
/// the index page can hand the token to the scripts.
pub fn open_url(port: u16) -> String {
    let token = TOKEN.get().map(|s| s.as_str()).unwrap_or("");
    format!("http://127.0.0.1:{port}/?token={token}")
}

/// Starts both servers on free ports chosen by Windows.
pub fn start() -> Result<Ports, String> {
    let main = Arc::new(Server::http("127.0.0.1:0").map_err(|e| e.to_string())?);
    let media = Arc::new(Server::http("127.0.0.1:0").map_err(|e| e.to_string())?);
    let pm = main.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);
    let pv = media.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);
    let _ = TOKEN.set(crate::platform::random_token());
    let _ = MAIN_PORT.set(pm);
    let _ = MEDIA_PORT.set(pv);
    *lock(&st().media_base) = format!("http://127.0.0.1:{pv}");
    let _ = WINDOW_ORIGIN.set(format!("http://127.0.0.1:{pm}"));
    for srv in [main, media] {
        std::thread::spawn(move || {
            for req in srv.incoming_requests() {
                std::thread::spawn(move || {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        crate::api::handle(req)
                    }));
                    if let Err(e) = r {
                        let msg = e
                            .downcast_ref::<&str>()
                            .map(|s| s.to_string())
                            .or_else(|| e.downcast_ref::<String>().cloned())
                            .unwrap_or_else(|| "unknown panic".to_string());
                        crate::util::log_error(&format!("request handler panicked: {msg}"));
                    }
                });
            }
        });
    }
    Ok(Ports { main: pm })
}

pub fn header(k: &str, v: &str) -> Header {
    Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap()
}

pub fn header_value(req: &Request, name: &'static str) -> Option<String> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str().to_string())
}

/// Only requests addressed to 127.0.0.1 on one of our two ports are answered. This stops a
/// web page using DNS rebinding (a hostname of its own pointing at 127.0.0.1) from reaching us.
pub fn host_ok(req: &Request) -> bool {
    let host = header_value(req, "Host").unwrap_or_default().to_ascii_lowercase();
    let ours = |p: Option<&u16>| p.map(|p| host == format!("127.0.0.1:{p}")).unwrap_or(false);
    ours(MAIN_PORT.get()) || ours(MEDIA_PORT.get())
}

/// A browser sends Origin on cross-origin requests; only our own page's origin is accepted.
pub fn origin_ok(req: &Request) -> bool {
    match header_value(req, "Origin") {
        None => true,
        Some(o) => WINDOW_ORIGIN
            .get()
            .map(|w| o.eq_ignore_ascii_case(w))
            .unwrap_or(false),
    }
}

fn same_secret(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// True if the request carries this run's token, in the X-CC-Token header (used by api() in
/// the page's scripts) or in the ?token= query (used by <video>, <audio> and <img> URLs).
pub fn token_ok(req: &Request, url: &str) -> bool {
    let Some(want) = TOKEN.get() else {
        return false;
    };
    if let Some(got) = header_value(req, "X-CC-Token") {
        if same_secret(got.as_bytes(), want.as_bytes()) {
            return true;
        }
    }
    query(url, "token")
        .map(|got| same_secret(got.as_bytes(), want.as_bytes()))
        .unwrap_or(false)
}

pub fn denied(req: Request, json: bool) {
    let data = if json {
        br#"{"error":"Forbidden: missing or wrong token"}"#.to_vec()
    } else {
        Vec::new()
    };
    let r = Response::from_data(data)
        .with_status_code(StatusCode(403))
        .with_header(header("Content-Type", "application/json; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"));
    let _ = req.respond(r);
}

/// The page itself: the token placeholder is filled in, and a strict CSP is sent so that
/// injected text can never run as script in a window that can call the app's API.
pub fn serve_index(req: Request) {
    let token = TOKEN.get().map(|s| s.as_str()).unwrap_or("");
    let Some((html, _)) = ui_file("/") else {
        return denied(req, false);
    };
    let html = html.replace("__CC_TOKEN__", token);
    let media_port = MEDIA_PORT.get().copied().unwrap_or(0);
    let csp = format!(
        "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
         img-src 'self' data:; media-src 'self' blob: http://127.0.0.1:{media_port}; \
         connect-src 'self'; font-src 'self'; object-src 'none'; frame-ancestors 'none'; \
         base-uri 'none'; form-action 'none'"
    );
    let r = Response::from_data(html.into_bytes())
        .with_status_code(StatusCode(200))
        .with_header(header("Content-Type", "text/html; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("Content-Security-Policy", &csp))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("Referrer-Policy", "no-referrer"))
        .with_header(header("X-Frame-Options", "DENY"));
    let _ = req.respond(r);
}

pub fn send_bytes(req: Request, data: Vec<u8>, ctype: &str, code: u16, cache: &str) {
    let r = Response::from_data(data)
        .with_status_code(StatusCode(code))
        .with_header(header("Content-Type", ctype))
        .with_header(header("Cache-Control", cache))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("Referrer-Policy", "no-referrer"));
    let _ = req.respond(r);
}

pub fn send_json(req: Request, v: Value, code: u16) {
    send_bytes(
        req,
        v.to_string().into_bytes(),
        "application/json; charset=utf-8",
        code,
        "no-store",
    );
}

pub fn ok(req: Request) {
    send_json(req, json!({ "ok": true }), 200);
}

pub fn fail(req: Request, msg: impl Into<String>, code: u16) {
    send_json(req, json!({ "error": msg.into() }), code);
}

pub fn body(req: &mut Request) -> Value {
    // A request body is JSON from the window, never a video: cap it so a bad or hostile
    // request can't make the server allocate without limit.
    const MAX_BODY: u64 = 16 * 1024 * 1024;
    let mut s = String::new();
    let mut r = req.as_reader().take(MAX_BODY + 1);
    if r.read_to_string(&mut s).is_err() || s.len() as u64 > MAX_BODY {
        return Value::Null;
    }
    serde_json::from_str(&s).unwrap_or(Value::Null)
}

pub fn query(url: &str, key: &str) -> Option<String> {
    let q = url.split_once('?')?.1;
    for part in q.split('&') {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        if k == key {
            return Some(url_decode(v));
        }
    }
    None
}

pub fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16)
                {
                    Ok(x) => {
                        out.push(x);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn is_hex_id(s: &str) -> bool {
    s.len() == 20 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// File dialogs open on top of the app window.
pub fn with_parent(d: rfd::FileDialog) -> rfd::FileDialog {
    match crate::main_window() {
        Some(w) => d.set_parent(&w),
        None => d,
    }
}

/// Serves part of a file (video or audio), as much as the player asks for.
pub fn send_range(req: Request, path: Option<String>) {
    let Some(path) = path.filter(|p| Path::new(p).is_file()) else {
        let _ = req.respond(Response::empty(404));
        return;
    };
    let Ok(mut f) = std::fs::File::open(&path) else {
        let _ = req.respond(Response::empty(404));
        return;
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let (mut from, mut to) = (0u64, len.saturating_sub(1));
    let range = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Range"))
        .map(|h| h.value.as_str().to_string());
    if let Some(r) = range.as_deref().and_then(|r| r.strip_prefix("bytes=")) {
        let (a, b) = r.split_once('-').unwrap_or((r, ""));
        if !a.is_empty() {
            from = a.trim().parse().unwrap_or(0);
            if !b.trim().is_empty() {
                to = b.trim().parse().unwrap_or(to);
            }
        } else if let Ok(n) = b.trim().parse::<u64>() {
            from = len.saturating_sub(n);
        }
    }
    if from >= len {
        let r =
            Response::empty(416).with_header(header("Content-Range", &format!("bytes */{len}")));
        let _ = req.respond(r);
        return;
    }
    to = to.min(len - 1);
    // at most 4 MB per answer, so the browser asks again as it needs more
    to = to.min(from + 4 * 1024 * 1024 - 1);
    let count = to - from + 1;
    if f.seek(SeekFrom::Start(from)).is_err() {
        let _ = req.respond(Response::empty(500));
        return;
    }
    let lower = path.to_lowercase();
    let ctype = if lower.ends_with(".mkv") {
        "video/x-matroska"
    } else if lower.ends_with(".m4a") {
        "audio/mp4"
    } else {
        "video/mp4"
    };
    let r = Response::new(
        StatusCode(206),
        vec![
            header("Content-Type", ctype),
            header("Accept-Ranges", "bytes"),
            header("Content-Range", &format!("bytes {from}-{to}/{len}")),
            header("Cache-Control", "no-store"),
            header("X-Content-Type-Options", "nosniff"),
            header("Referrer-Policy", "no-referrer"),
            header(
                "Access-Control-Allow-Origin",
                WINDOW_ORIGIN.get().map(|s| s.as_str()).unwrap_or("null"),
            ),
        ],
        f.take(count),
        Some(count as usize),
        None,
    );
    let _ = req.respond(r);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_compare_in_full() {
        assert!(same_secret(b"abc123", b"abc123"));
        assert!(!same_secret(b"abc123", b"abc124"));
        assert!(!same_secret(b"abc", b"abcd"));
        assert!(!same_secret(b"", b"a"));
    }

    #[test]
    fn index_has_token_placeholder_and_no_inline_handlers() {
        let (_, html) = UI_FILES.iter().find(|(p, _)| *p == "/").unwrap();
        assert!(html.contains("__CC_TOKEN__"));
        // The page is served under a CSP with script-src 'self', which blocks inline event
        // handler attributes; make sure none are used in the scripts' generated HTML.
        for (path, text) in UI_FILES {
            if path.ends_with(".js") {
                for attr in ["onerror=\"", "onclick=\"", "onload=\"", "oninput=\""] {
                    assert!(!text.contains(attr), "{path} uses inline handler {attr}");
                }
            }
        }
    }
}
