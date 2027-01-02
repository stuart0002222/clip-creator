//! The window's requests (/api/...): one place that says what each one does.

use std::path::Path;

use crate::{app, editor, extras, library, naming, queue, settings};
use serde_json::{json, Value};

use crate::app::*;
use crate::server::*;
use crate::tools::*;
use crate::util::*;
use tiny_http::Request;

pub fn handle(mut req: Request) {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("").to_string();

    // Local-server security:
    // - only requests addressed to 127.0.0.1 on our own ports are answered (no DNS rebinding)
    // - a browser Origin, if present, must be the app's own page
    // - the page itself needs the per-launch token; its static files are public code; every
    //   API, media, thumbnail and Immich request needs the token (header or ?token=)
    if !host_ok(&req) || !origin_ok(&req) {
        return denied(req, path.starts_with("/api/"));
    }
    if path == "/" {
        if !token_ok(&req, &url) {
            return denied(req, false);
        }
        return serve_index(req);
    }
    let public = ui_file(&path).is_some() || path == "/icon.png" || path == "/favicon.ico";
    if !public && !token_ok(&req, &url) {
        return denied(req, path.starts_with("/api/"));
    }

    if let Some(rest) = path.strip_prefix("/thumb/") {
        let id = rest.trim_end_matches(".jpg");
        if is_hex_id(id) {
            if let Ok(b) = std::fs::read(thumb_file(&format!("{id}.jpg"))) {
                return send_bytes(req, b, "image/jpeg", 200, "max-age=31536000, immutable");
            }
        }
        return fail(req, "not ready", 404);
    }
    if let Some(rest) = path.strip_prefix("/strip/") {
        if let Some((id, k)) = rest.split_once('/') {
            let k = k.trim_end_matches(".jpg");
            if is_hex_id(id) && !k.is_empty() && k.bytes().all(|c| c.is_ascii_digit()) {
                if let Ok(b) = std::fs::read(thumb_file(&format!("{id}.strip{k}.jpg"))) {
                    return send_bytes(req, b, "image/jpeg", 200, "max-age=31536000, immutable");
                }
            }
        }
        return fail(req, "not ready", 404);
    }

    if let Some(id) = path.strip_prefix("/immich/thumb/") {
        return immich_media(req, id, crate::immich::Media::Thumb);
    }
    if let Some(id) = path.strip_prefix("/immich/video/") {
        return immich_media(req, id, crate::immich::Media::Video);
    }

    if let Some((text, mime)) = ui_file(&path) {
        return send_bytes(req, text.as_bytes().to_vec(), mime, 200, "no-store");
    }

    match path.as_str() {
        "/icon.png" => send_bytes(req, ICON_PNG.to_vec(), "image/png", 200, "max-age=86400"),
        "/favicon.ico" => send_bytes(req, ICON_ICO.to_vec(), "image/x-icon", 200, "max-age=86400"),
        "/media/preview" => {
            let path = lock(&st().ed).preview_path.clone();
            send_range(req, path)
        }
        "/media/track" => {
            let n: usize = query(&url, "n").and_then(|v| v.parse().ok()).unwrap_or(0);
            let path = {
                let x = lock(&st().extra);
                x.tracks
                    .iter()
                    .find(|t| t.index == n && t.state == "done")
                    .map(|t| t.path.clone())
            };
            send_range(req, path)
        }

        // a clip or recording whose transcript is showing, or only its voices
        "/media/said" => {
            let out = query(&url, "out").unwrap_or_default();
            send_range(req, crate::said::video(&out))
        }
        "/media/said-voices" => {
            let out = query(&url, "out").unwrap_or_default();
            send_range(req, crate::said::voices_made(&out))
        }

        "/media/listen" => {
            let n = query(&url, "track").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            let f = paths().work_dir.join(format!("listen-{n}.m4a"));
            send_range(req, Some(f.display().to_string()))
        }

        // a saved sample of a voice, or the line that was last made ready with /api/voices/hear
        "/media/voice" => {
            let f = match query(&url, "id") {
                Some(id) => crate::voices::sample_file(&id),
                None => crate::voices::line_file(),
            };
            match std::fs::read(f) {
                Ok(b) => send_bytes(req, b, "audio/wav", 200, "no-store"),
                Err(_) => fail(req, "not found", 404),
            }
        }

        "/api/state" => {
            let mut s = settings::get_state();
            s["openPath"] = match lock(&st().pending_open).take() {
                Some(p) => json!(p),
                None => Value::Null,
            };
            s["mediaBase"] = json!(lock(&st().media_base).clone());
            send_json(req, s, 200)
        }
        "/api/status" => send_json(req, editor::get_status(), 200),
        "/api/heartbeat" | "/api/quit" => ok(req),
        "/api/queue" => send_json(req, queue::view(), 200),
        "/api/storage" => send_json(req, storage_info(), 200),
        "/api/storage/clear-temp" => {
            let busy_editor = {
                let e = lock(&st().ed);
                e.busy || e.source_path.is_some()
            };
            let busy_queue = queue::view()["jobs"].as_array().is_some_and(|a| {
                a.iter().any(|j| {
                    matches!(j["state"].as_str(), Some("queued" | "working"))
                        || matches!(j["uploadState"].as_str(), Some("queued" | "uploading"))
                })
            });
            if busy_editor || busy_queue || crate::transcribe::using_work_dir() {
                fail(req, String::from("Close the editor and wait for the queue and transcribing to finish before clearing temporary files"), 409)
            } else {
                let dir = paths().work_dir.clone();
                let mut cleared = 0u64;
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for e in rd.flatten() {
                        let p = e.path();
                        let ok = if p.is_dir() {
                            std::fs::remove_dir_all(&p).is_ok()
                        } else {
                            std::fs::remove_file(&p).is_ok()
                        };
                        if ok {
                            cleared += 1;
                        }
                    }
                }
                send_json(req, json!({ "ok": true, "cleared": cleared }), 200)
            }
        }
        "/api/diag" => send_json(req, json!({ "text": diagnostics_text() }), 200),
        "/api/title" => {
            let b = body(&mut req);
            if let Some(w) = crate::main_window() {
                let t = b["title"].as_str().unwrap_or("Clip Creator");
                let _ = w.set_title(if t.trim().is_empty() { "Clip Creator" } else { t });
            }
            ok(req)
        }
        "/api/files" => {
            let folder = query(&url, "folder")
                .filter(|f| !f.is_empty())
                .unwrap_or_else(|| lock(&st().cfg).source_folder.clone());
            if !Path::new(&folder).is_dir() {
                return send_json(
                    req,
                    json!({ "folder": folder, "files": [], "error": "Folder not found" }),
                    200,
                );
            }
            send_json(req, library::file_list(&folder), 200)
        }
        "/api/exports" => send_json(req, library::exports(), 200),
        "/api/extras" => {
            let x = lock(&st().extra);
            // one per audio track, in order
            let mut waves = vec![json!({ "state": x.wave_state, "length": x.wave.len() })];
            waves.extend(x.tracks.iter().skip(1).map(|t| json!({ "state": t.wave_state, "length": t.wave.len() })));
            let v = json!({
                "id": x.id,
                "strip": { "state": x.strip_state, "n": x.strip_n, "per": x.strip_per },
                "tracks": x.tracks.iter().map(|t| json!({ "index": t.index, "title": t.title, "state": t.state })).collect::<Vec<_>>(),
                "waves": waves,
                "error": x.error,
            });
            drop(x);
            send_json(req, v, 200)
        }
        "/api/wave" => {
            use base64::Engine;
            let from: usize = query(&url, "from")
                .and_then(|f| f.parse().ok())
                .unwrap_or(0);
            let track: usize = query(&url, "track")
                .and_then(|t| t.parse().ok())
                .unwrap_or(0);
            let x = lock(&st().extra);
            let wave: &[u8] = match track {
                0 => &x.wave,
                n => x.tracks.iter().find(|t| t.index == n).map(|t| t.wave.as_slice()).unwrap_or(&[]),
            };
            let len = wave.len();
            let from = if from > len { len } else { from };
            let data = base64::engine::general_purpose::STANDARD.encode(&wave[from..]);
            let v = json!({ "id": x.id, "track": track, "rate": 20, "from": from, "total": len, "data": data });
            drop(x);
            send_json(req, v, 200)
        }
        "/api/suggestions" => send_json(req, extras::suggestions(), 200),
        "/api/marks" => {
            let b = body(&mut req);
            editor::marks_save(&b);
            ok(req)
        }
        "/api/queue/clip" => queue_clip(req),
        "/api/queue/whole" => queue_whole(req),
        "/api/names" => names(req),
        "/api/timezones" => {
            let zones: Vec<&str> = chrono_tz::TZ_VARIANTS.iter().map(|z| z.name()).collect();
            send_json(req, json!({ "zones": zones }), 200)
        }
        "/api/queue/action" => queue_action(req),
        "/api/queue/clear" => {
            for (j, _) in queue::snapshot() {
                let (a, b) = {
                    let g = lock(&j);
                    (
                        g.state == "done" || g.state == "canceled",
                        g.upload_state != "queued"
                            && g.upload_state != "uploading"
                            && g.upload_state != "failed"
                            // an Immich-only export still waiting for Immich isn't finished
                            && !(in_pending_dir(&g.output) && Path::new(&g.output).is_file()),
                    )
                };
                if a && b {
                    queue::remove(&j);
                }
            }
            ok(req)
        }
        "/api/reveal" => {
            let b = body(&mut req);
            crate::platform::reveal(b["path"].as_str().unwrap_or(""));
            ok(req)
        }
        "/api/shortcut" => {
            let b = body(&mut req);
            let dir = if b["where"].as_str() == Some("start") {
                dirs::data_dir().map(|d| d.join("Microsoft\\Windows\\Start Menu\\Programs"))
            } else {
                dirs::desktop_dir()
            };
            let Some(dir) = dir else {
                return fail(req, "Couldn't find that folder", 500);
            };
            match crate::platform::create_shortcut(&dir.join("Clip Creator.lnk")) {
                Ok(()) => send_json(
                    req,
                    json!({ "ok": true, "folder": dir.display().to_string() }),
                    200,
                ),
                Err(e) => fail(req, format!("Couldn't create the shortcut: {e}"), 500),
            }
        }
        "/api/pick-file" => {
            let start = lock(&st().cfg).source_folder.clone();
            let mut d = rfd::FileDialog::new()
                .add_filter("Videos", &["mkv", "mp4"])
                .add_filter("All files", &["*"]);
            if Path::new(&start).is_dir() {
                d = d.set_directory(&start);
            }
            let picked = with_parent(d)
                .pick_file()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            send_json(req, json!({ "path": picked }), 200)
        }
        "/api/pick-folder" => {
            let b = body(&mut req);
            let output = b["target"].as_str() == Some("output");
            let (cur, title) = {
                let c = lock(&st().cfg);
                if output {
                    (c.output_folder.clone(), "Where should exported videos go?")
                } else {
                    (c.source_folder.clone(), "Folder with your recordings")
                }
            };
            let mut d = rfd::FileDialog::new().set_title(title);
            if Path::new(&cur).is_dir() {
                d = d.set_directory(&cur);
            }
            let picked = with_parent(d)
                .pick_folder()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            if !picked.is_empty() {
                let mut c = lock(&st().cfg);
                if output {
                    c.output_folder = picked.clone();
                } else {
                    c.source_folder = picked.clone();
                }
                c.save();
            }
            send_json(req, json!({ "folder": picked }), 200)
        }
        "/api/save" => {
            let b = body(&mut req);
            let mut c = lock(&st().cfg);
            if let Some(x) = b["keepLocal"].as_bool() {
                c.keep_local = x;
            }
            if let Some(x) = b["replace"].as_bool() {
                c.replace = x;
            }
            if let Some(x) = b["upload"].as_bool() {
                c.upload = x;
            }
            if let Some(x) = b["remux"].as_bool() {
                c.remux = x;
            }
            if let Some(v) = b["view"].as_str().filter(|v| *v == "grid" || *v == "list") {
                c.view = v.into();
            }
            if let Some(x) = b["thumbSize"].as_f64() {
                c.thumb_size = (x as i64).clamp(140, 720);
            }
            if let Some(x) = b["markerBefore"].as_f64() {
                c.marker_before = x.clamp(0.0, 300.0);
            }
            if let Some(x) = b["volume"].as_f64() {
                c.volume = x.clamp(0.0, 1.0);
            }
            if let Some(x) = b["muted"].as_bool() {
                c.muted = x;
            }
            if let Some(x) = b["autoNext"].as_bool() {
                c.auto_next = x;
            }
            if let Some(x) = b["suggest"].as_str().filter(|x| ["off", "few", "normal", "many"].contains(x)) {
                c.suggest = x.into();
            }
            if let Some(x) = b["suggestBefore"].as_f64() {
                c.suggest_before = x.clamp(5.0, 10.0);
            }
            if let Some(x) = b["prepBg"].as_bool() {
                c.prep_bg = x;
                if !x {
                    crate::bgprep::interrupt();
                }
            }
            if let Some(x) = b["libSort"]
                .as_str()
                .filter(|v| ["new", "old", "big", "small", "long", "short", "name"].contains(v))
            {
                c.lib_sort = x.into();
            }
            if let Some(x) = b["libFilter"]
                .as_str()
                .filter(|v| crate::settings::LIB_FILTERS.contains(v))
            {
                c.lib_filter = x.into();
            }
            if let Some(x) = b["libScroll"].as_f64() {
                c.lib_scroll = x.max(0.0);
            }
            // a folder dropped onto the window becomes the library folder
            if let Some(x) = b["sourceFolder"].as_str().filter(|f| Path::new(f).is_dir()) {
                c.source_folder = x.into();
            }
            if let Some(x) = b["markerAfter"].as_f64() {
                c.marker_after = x.clamp(0.0, 300.0);
            }
            if b["dateOrder"].is_array() {
                let o: Vec<String> = arr(&b["dateOrder"])
                    .iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect();
                c.date_order = naming::clean_order(&o);
            }
            if let Some(x) = b["nameTemplate"].as_str() {
                c.name_template = if x.trim().is_empty() {
                    naming::DEFAULT_TEMPLATE.into()
                } else {
                    x.trim().to_string()
                };
            }
            if let Some(x) = b["timeZone"]
                .as_str()
                .filter(|x| x.parse::<chrono_tz::Tz>().is_ok())
            {
                c.time_zone = x.into();
            }
            if b["resetShortcuts"].as_bool() == Some(true) {
                c.shortcuts = Value::Null;
            } else if b["shortcuts"].is_object() {
                c.shortcuts = b["shortcuts"].clone();
            }
            c.save();
            drop(c);
            ok(req)
        }
        "/api/forget-game" => {
            let b = body(&mut req);
            let name = b["name"].as_str().unwrap_or("").to_string();
            let mut c = lock(&st().cfg);
            c.game_names.retain(|g| !g.is_empty() && *g != name);
            c.save();
            let names = c.game_names.clone();
            drop(c);
            send_json(req, json!({ "ok": true, "gameNames": names }), 200)
        }
        "/api/settings" => {
            let b = body(&mut req);
            let new_key = b["key"].as_str().unwrap_or("").trim().to_string();
            let encrypted = if b["clearKey"].as_bool() == Some(true) || new_key.is_empty() {
                None
            } else {
                match crate::platform::protect(&new_key) {
                    Ok(k) => Some(k),
                    Err(e) => {
                        return fail(req, format!("Couldn't save the API key: {e}"), 500);
                    }
                }
            };
            let (old_url, was_server, old_owner) = {
                let c = lock(&st().cfg);
                (c.immich_url.clone(), c.tr_server, c.tr_db_owner.clone())
            };
            let new_url = b["url"].as_str().unwrap_or("").trim().to_string();
            let key_changed = b["clearKey"].as_bool() == Some(true) || !new_key.is_empty();
            {
                let mut c = lock(&st().cfg);
                c.immich_url = new_url.clone();
                c.immich_album = b["album"].as_str().unwrap_or("").trim().to_string();
                if b["clearKey"].as_bool() == Some(true) {
                    c.immich_key.clear();
                } else if let Some(k) = encrypted {
                    c.immich_key = k;
                }
                c.save();
            }
            settings::update_creds();
            if was_server && (old_url != new_url || key_changed) {
                // Clip ownership comes from the Immich account. Switching accounts must not move
                // clips under the old owner or upload old local mirrors under the new one.
                let creds = lock(&st().creds).clone();
                let me = crate::immich::me(&creds.url, &creds.key);
                let same = matches!(&me, Ok((id, _)) if id == &old_owner);
                let mut c = lock(&st().cfg);
                if same {
                    if let Ok((_, name)) = me {
                        c.tr_db_owner_name = name;
                    }
                } else {
                    c.tr_server = false;
                    c.tr_db_owner.clear();
                    c.tr_db_owner_name.clear();
                }
                c.save();
            }
            send_json(req, settings::get_state(), 200)
        }
        "/api/immich/videos" => {
            let b = body(&mut req);
            let creds = lock(&st().creds).clone();
            let album_only = b["albumOnly"].as_bool().unwrap_or(true);
            match crate::immich::videos(&creds, album_only, &b["next"]) {
                Ok(v) => send_json(req, v, 200),
                Err(e) => fail(req, e, 502),
            }
        }
        "/api/immich/open" => {
            let b = body(&mut req);
            let creds = lock(&st().creds).clone();
            match crate::immich::web_url(&creds, b["id"].as_str().unwrap_or("")) {
                Some(u) => {
                    crate::platform::open_default(&u);
                    ok(req)
                }
                None => fail(req, "Immich is not set up", 400),
            }
        }
        "/api/immich/edit" => {
            let b = body(&mut req);
            match crate::immich::download_to_work(b["id"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")) {
                Ok(path) => send_json(req, json!({ "path": path.display().to_string() }), 200),
                Err(e) => fail(req, e, 400),
            }
        }
        "/api/immich/progress" => send_json(req, crate::immich::download_status(), 200),
        "/api/immich/cancel" => {
            let b = body(&mut req);
            crate::immich::download_cancel(b["id"].as_str().unwrap_or(""));
            ok(req)
        }
        "/api/downloads/list" => send_json(req, downloads_list(), 200),
        "/api/downloads/clear" => {
            let busy_editor = { let e = lock(&st().ed); e.busy || e.source_path.is_some() };
            let busy_queue = queue::view()["jobs"].as_array().is_some_and(|a| a.iter().any(|j| matches!(j["state"].as_str(), Some("queued" | "working")) || matches!(j["uploadState"].as_str(), Some("queued" | "uploading"))));
            let active_downloads = crate::immich::download_status()["downloads"].as_array().is_some_and(|a| !a.is_empty());
            if busy_editor || busy_queue || crate::transcribe::using_work_dir() || crate::transcribe::using_downloads() {
                fail(req, String::from("Close the editor and wait for the queue and transcribing to finish before clearing downloads"), 409)
            } else {
                match clear_downloads(&paths().downloads, active_downloads, &|p| crate::platform::recycle(p)) {
                    Ok((cleared, failed)) => send_json(req, json!({ "ok": true, "cleared": cleared, "failed": failed }), 200),
                    Err(e) => fail(req, e, 409),
                }
            }
        }
        "/api/downloads/delete" => {
            let b = body(&mut req);
            let p = b["path"].as_str().unwrap_or("").to_string();
            let original = Path::new(&p).to_path_buf();
            let root = paths().downloads.canonicalize().unwrap_or_else(|_| paths().downloads.clone());
            let target = original.canonicalize().unwrap_or_default();
            if p.is_empty() || !target.starts_with(&root) || !target.is_file() {
                fail(req, String::from("That file isn't in the Downloaded folder"), 400)
            } else {
                let target_s = target.display().to_string();
                let in_editor = {
                    let e = lock(&st().ed);
                    e.source_path.as_deref().is_some_and(|s| same_path(s, &target_s))
                        || e.preview_path.as_deref().is_some_and(|s| same_path(s, &target_s))
                };
                let in_queue = queue::queued_sources().iter().any(|s| same_path(s, &target_s));
                let in_tr = crate::transcribe::using_path(&target_s);
                if in_editor || in_queue || in_tr {
                    fail(req, String::from("That video is open in the editor, or waiting in the queue or transcription. Close it first."), 409)
                } else {
                    match crate::platform::recycle(&original) {
                        Ok(()) => {
                            if let Some(parent) = original.parent() {
                                if !parent.eq(&paths().downloads) {
                                    let _ = std::fs::remove_dir(parent);
                                }
                            }
                            send_json(req, json!({ "ok": true }), 200)
                        }
                        Err(e) => fail(req, format!("Couldn't remove it: {e}"), 500),
                    }
                }
            }
        }
        "/api/immich-test" => {
            let b = body(&mut req);
            let (saved_url, saved_album, saved_key) = {
                let c = lock(&st().cfg);
                (c.immich_url.clone(), c.immich_album.clone(), c.immich_key.clone())
            };
            let mut key = b["key"].as_str().unwrap_or("").trim().to_string();
            let mut url = b["url"].as_str().unwrap_or("").trim().to_string();
            let mut album = b["album"].as_str().unwrap_or("").trim().to_string();
            if key.is_empty() {
                if url.is_empty() {
                    url = saved_url.clone();
                }
                if album.is_empty() {
                    album = saved_album;
                }
                // The saved key only ever goes to its own saved server: a request must not be
                // able to make the app send it somewhere else by changing the address.
                let same_server = !saved_url.is_empty()
                    && url.trim_end_matches('/').eq_ignore_ascii_case(saved_url.trim_end_matches('/'));
                if !same_server {
                    return fail(req, "Enter the API key to test a different server", 400);
                }
                key = crate::platform::unprotect(&saved_key);
            }
            send_json(req, crate::immich::test(&url, &key, &album), 200)
        }
        "/api/window" => {
            let b = body(&mut req);
            if let (Some(on), Some(w)) = (b["fullscreen"].as_bool(), crate::main_window()) {
                let _ = w.set_fullscreen(on);
            }
            ok(req)
        }
        "/api/notify" => {
            // the queue finished while the window was minimised or in the background
            let b = body(&mut req);
            let title = b["title"].as_str().unwrap_or("Clip Creator").to_string();
            let text = b["body"].as_str().unwrap_or("").to_string();
            if let Some(w) = crate::main_window() {
                let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
            }
            std::thread::spawn(move || crate::platform::notify(&title, &text));
            ok(req)
        }
        p if p.starts_with("/api/voices/") => voices(req, &p["/api/voices/".len()..].to_string()),
        p if p.starts_with("/api/said/") => said(req, &p["/api/said/".len()..].to_string()),
        p if p.starts_with("/api/tr/") => transcripts(req, &p["/api/tr/".len()..].to_string()),
        "/api/open" => open(req),
        "/api/delete" => delete(req),
        "/api/rethumb" => {
            let b = body(&mut req);
            for p in arr(&b["paths"]).iter().filter_map(|x| x.as_str()) {
                if let Some(id) = file_id_of(p) {
                    library::remake_previews(&id);
                }
            }
            ok(req)
        }
        "/api/open-external" => {
            let b = body(&mut req);
            let p = b["path"].as_str().unwrap_or("").to_string();
            if !Path::new(&p).is_file() {
                return fail(req, "That file no longer exists", 404);
            }
            crate::platform::open_default(&p);
            ok(req)
        }
        "/api/close" => {
            let mut e = lock(&st().ed);
            if e.busy && e.kind == "open" {
                // still reading the recording: drop its working copy now, the rest when reading ends
                e.skip_prep = true;
                editor::stop_editor_prep(&mut e);
            } else {
                drop(e);
                extras::stop_extras();
                let mut e = lock(&st().ed);
                editor::stop_editor_prep(&mut e); // a copy taken over by a queued clip is left alone
                e.preview_path = None;
                e.source_path = None;
                if !e.busy {
                    editor::clear_previews();
                }
            }
            ok(req)
        }
        "/api/preview-work" => {
            let mut e = lock(&st().ed);
            let v = match e.prep.clone() {
                Some(p) => {
                    let g = lock(&p);
                    if g.state == "done"
                        && !g.work_path.is_empty()
                        && Some(&g.source) == e.source_path.as_ref()
                    {
                        let w = g.work_path.clone();
                        drop(g);
                        e.preview_path = Some(w);
                        json!({ "ready": true })
                    } else {
                        json!({ "ready": false, "state": g.state, "progress": g.progress, "error": g.error })
                    }
                }
                None => json!({ "ready": false, "state": "none", "progress": 0, "error": "" }),
            };
            drop(e);
            send_json(req, v, 200)
        }
        "/api/proxy" => {
            let (busy, src, dur) = {
                let e = lock(&st().ed);
                (e.busy, e.source_path.clone(), e.duration)
            };
            if busy {
                return fail(req, "Still working on something else", 409);
            }
            let Some(src) = src else {
                return fail(req, "Open a recording first", 400);
            };
            editor::start_work("proxy", move || editor::proxy_job(src, dur));
            ok(req)
        }
        _ => fail(req, "not found", 404),
    }
}

/// A thumbnail or video from Immich, passed through so the API key never reaches the window.
fn immich_media(req: Request, id: &str, what: crate::immich::Media) {
    use tiny_http::{Response, StatusCode};
    let is_video = matches!(what, crate::immich::Media::Video);
    let range = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Range"))
        .map(|h| h.value.as_str().to_string());
    let creds = lock(&st().creds).clone();
    let r = match crate::immich::fetch(&creds, id, what, range.as_deref()) {
        Ok(r) => r,
        Err(_) => {
            let _ = req.respond(Response::empty(502));
            return;
        }
    };
    let code = r.status().as_u16();
    if !(200..300).contains(&code) {
        let _ = req.respond(Response::empty(if code == 416 { 416 } else { 502 }));
        return;
    }
    let mut headers = vec![];
    for k in ["Content-Type", "Content-Range", "Accept-Ranges"] {
        if let Some(v) = r.headers().get(k).and_then(|v| v.to_str().ok()) {
            headers.push(header(k, v));
        }
    }
    headers.push(header(
        "Cache-Control",
        if is_video {
            "no-store"
        } else {
            "max-age=86400"
        },
    ));
    headers.push(header("X-Content-Type-Options", "nosniff"));
    headers.push(header("Referrer-Policy", "no-referrer"));
    let len = r.content_length().map(|n| n as usize);
    let resp = Response::new(StatusCode(code), headers, r, len, None);
    let _ = req.respond(resp);
}

pub fn open(mut req: Request) {
    let b = body(&mut req);
    let p = b["path"].as_str().unwrap_or("").to_string();
    let mut e = lock(&st().ed);
    if e.busy {
        drop(e);
        return fail(req, "Still working on something else", 409);
    }
    if !Path::new(&p).is_file() {
        drop(e);
        return fail(req, format!("File not found: {p}"), 404);
    }
    if queue::queued_sources().contains(&p.to_lowercase()) {
        drop(e);
        return fail(
            req,
            "This recording is waiting in the export queue. Open it once its export has finished.",
            409,
        );
    }
    crate::bgprep::interrupt();
    editor::stop_editor_prep(&mut e);
    e.skip_prep = false;
    e.preview_path = None;
    e.source_path = None;
    // claim "busy" before letting go of the lock so two opens can't overlap
    e.busy = true;
    e.kind = "open".into();
    // the working copy starts now, alongside reading the keyframes
    if ext_lower(&p) != ".mp4" && tools_ok() {
        editor::start_editor_prep(&mut e, &p);
    }
    drop(e);
    extras::stop_extras();
    editor::clear_previews();
    let id = file_id_of(&p).unwrap_or_default();
    editor::start_work("open", move || editor::open_job(p, id));
    ok(req)
}

/// Sends recordings to the Recycle Bin (never ones waiting in the queue).
pub fn delete(mut req: Request) {
    let b = body(&mut req);
    let paths: Vec<String> = arr(&b["paths"])
        .iter()
        .filter_map(|x| x.as_str().map(|s| s.to_string()))
        .collect();
    let in_queue = queue::queued_sources();
    let mut deleted = 0;
    let mut failed = vec![];
    for p in paths {
        if in_queue.contains(&p.to_lowercase()) {
            failed.push(json!({ "path": p, "error": "it's in the export queue" }));
            continue;
        }
        if !Path::new(&p).is_file() {
            failed.push(json!({ "path": p, "error": "file not found" }));
            continue;
        }
        let id = file_id_of(&p);
        // open in the editor: let go of it first (stops its working copy and previews)
        let (is_open, busy) = {
            let e = lock(&st().ed);
            (e.source_path.as_deref() == Some(p.as_str()), e.busy)
        };
        if is_open {
            if busy {
                failed.push(json!({ "path": p, "error": "it's still being opened" }));
                continue;
            }
            extras::stop_extras();
            let mut e = lock(&st().ed);
            editor::stop_editor_prep(&mut e);
            e.preview_path = None;
            e.source_path = None;
            drop(e);
            editor::clear_previews();
        }
        // a program that just let go of the file may need a moment
        let mut res = crate::platform::recycle(Path::new(&p));
        for _ in 0..4 {
            if res.is_ok() || !Path::new(&p).exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
            res = crate::platform::recycle(Path::new(&p));
        }
        match res {
            Ok(()) => {
                deleted += 1;
                crate::moments::recycle_with(&p);
                if let Some(id) = id {
                    library::forget_cache(&id);
                }
                add_history(app::map_of(&[
                    ("action", json!("delete")),
                    ("source", json!(p)),
                ]));
            }
            Err(e) => failed.push(json!({ "path": p, "error": e })),
        }
    }
    send_json(
        req,
        json!({ "ok": true, "deleted": deleted, "failed": failed }),
        200,
    )
}

pub struct ExportOpts {
    pub game: String,
    /// The output folder, or the app's waiting-for-Immich folder with Immich only.
    pub out: String,
    pub replace: bool,
    pub upload: bool,
    /// false = Immich only: nothing is saved in the output folder.
    pub local: bool,
    /// "Fix washed-out HDR" (see hdrfix), clips only.
    pub fix: &'static str,
}

pub fn export_common(b: &Value) -> Result<ExportOpts, String> {
    let game = clean_game_name(b["game"].as_str().unwrap_or(""));
    let local = b["local"].as_bool().unwrap_or(true);
    let mut upload = b["upload"].as_bool().unwrap_or(false);
    let mut replace = b["replace"].as_bool().unwrap_or(false);
    let fix = crate::hdrfix::clean_mode(b["fix"].as_str().unwrap_or(""));
    if fix == "sdr" {
        // the SDR version holds less than the original, so the original always stays
        replace = false;
    }
    if game.is_empty() {
        return Err("Enter a game name".into());
    }
    let creds = lock(&st().creds).clone();
    let immich_ok = !creds.url.is_empty() && !creds.key.is_empty();
    let out = if local {
        let out = b["outputFolder"].as_str().unwrap_or("").trim().to_string();
        if out.is_empty() {
            return Err("Choose an output folder".into());
        }
        if !Path::new(&out).is_dir() {
            std::fs::create_dir_all(&out)
                .map_err(|_| format!("Can't create the output folder: {out}"))?;
        }
        out
    } else {
        // Immich only: the upload is the whole point
        if !immich_ok {
            return Err("Immich only needs Immich set up. Open Settings and add the server and API key, or turn on saving to a folder.".into());
        }
        upload = true;
        paths().pending_dir.display().to_string()
    };
    if upload && !immich_ok {
        return Err(
            "Immich is not set up yet. Open Settings and add the server and API key.".into(),
        );
    }
    let mut c = lock(&st().cfg);
    c.remember_game(&game);
    if local {
        c.output_folder = out.clone();
        c.upload = upload;
    }
    c.keep_local = local;
    if fix.is_empty() {
        c.replace = replace;
    }
    if let Some(r) = b["remux"].as_bool() {
        c.remux = r;
    }
    c.save();
    Ok(ExportOpts {
        game,
        out,
        replace,
        upload,
        local,
        fix,
    })
}

pub fn queue_clip(mut req: Request) {
    let b = body(&mut req);
    let (src, codec, open_id) = {
        let e = lock(&st().ed);
        (e.source_path.clone(), e.codec.clone(), e.open_id.clone())
    };
    let Some(src) = src else {
        return fail(req, "Open a recording first", 400);
    };
    let o = match export_common(&b) {
        Ok(x) => x,
        Err(m) => return fail(req, m, 400),
    };
    let segs: Vec<(f64, f64)> = arr(&b["segments"])
        .iter()
        .filter(|x| x.is_object())
        .map(|x| {
            (
                x["start"].as_f64().unwrap_or(0.0),
                x["end"].as_f64().unwrap_or(0.0),
            )
        })
        .collect();
    if segs.is_empty() {
        return fail(req, "Mark at least one section", 400);
    }
    // the queued clip takes over the editor's working copy
    let prep = {
        let mut e = lock(&st().ed);
        let p = e.prep.take();
        p.filter(|p| {
            let mut g = lock(p);
            if g.source == src && g.state != "error" {
                g.claimed = true;
                true
            } else {
                false
            }
        })
    };
    let r = naming::rules();
    let rec = naming::stamp_or_manual(&src, b["date"].as_str(), &r);
    let len: f64 = segs.iter().map(|(a, b)| b - a).sum();
    let moments: Vec<f64> = arr(&b["markers"]).iter().filter_map(|x| x.as_f64()).collect();
    if b["markers"].is_array() {
        // the export clears the editor's own copy, so the file beside the recording must be right
        let duration = lock(&st().ed).duration;
        let _ = crate::moments::save(&src, duration, &moments);
    }
    let mut j = queue::new_job();
    j.kind = "clip".into();
    j.title = naming::render_name(&r.template, &o.game, &rec.date, &src, ".mp4");
    j.date = date_str(&rec.date);
    j.source = src.clone();
    j.source_name = file_name(&src);
    j.game = o.game;
    j.out_folder = o.out;
    j.replace = o.replace;
    j.upload = o.upload;
    j.local = o.local;
    j.sections = segs.len() as i64;
    j.segments = segs;
    j.moments = moments;
    j.codec = codec;
    j.fix = o.fix.into();
    j.brightness = crate::hdrfix::clean_brightness(b["brightness"].as_f64());
    j.file_id = open_id;
    j.length = len;
    j.prep = prep;
    let title = j.title.clone();
    let id = queue::add(j);
    send_json(req, json!({ "ok": true, "id": id, "title": title }), 200)
}

pub fn queue_whole(mut req: Request) {
    let b = body(&mut req);
    let o = match export_common(&b) {
        Ok(x) => x,
        Err(m) => return fail(req, m, 400),
    };
    let files: Vec<String> = arr(&b["files"])
        .iter()
        .filter_map(|x| x.as_str().map(|s| s.to_string()))
        .filter(|s| !s.is_empty())
        .collect();
    if files.is_empty() {
        return fail(req, "Select at least one recording", 400);
    }
    let remux = b["remux"].as_bool().unwrap_or(false);
    let in_queue = queue::queued_sources();
    let r = naming::rules();
    let mut added = 0;
    for f in files {
        if in_queue.contains(&f.to_lowercase()) {
            continue;
        }
        let is_open = lock(&st().ed).source_path.as_deref() == Some(f.as_str());
        if is_open {
            extras::stop_extras();
            let mut e = lock(&st().ed);
            editor::stop_editor_prep(&mut e);
            e.preview_path = None;
            e.source_path = None;
        }
        let ext = Path::new(&f)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let new_ext = if remux && ext.to_lowercase() == ".mkv" {
            ".mp4".to_string()
        } else {
            ext
        };
        let rec = naming::stamp_or_manual(&f, b["dates"][&f].as_str(), &r);
        let mut j = queue::new_job();
        j.kind = "whole".into();
        j.title = naming::render_name(&r.template, &o.game, &rec.date, &f, &new_ext);
        j.date = date_str(&rec.date);
        j.source = f.clone();
        j.source_name = file_name(&f);
        j.game = o.game.clone();
        j.out_folder = o.out.clone();
        j.replace = o.replace;
        j.upload = o.upload;
        j.local = o.local;
        j.remux = remux;
        j.moments = editor::markers_of(&f);
        queue::add(j);
        added += 1;
    }
    send_json(req, json!({ "ok": true, "added": added }), 200)
}

pub fn queue_action(mut req: Request) {
    use std::sync::atomic::Ordering;
    let b = body(&mut req);
    let Some((jr, fl)) = queue::find(b["id"].as_str().unwrap_or("")) else {
        return fail(req, "That item is no longer in the queue", 404);
    };
    match b["action"].as_str().unwrap_or("") {
        "cancel" => {
            let mut j = lock(&jr);
            if j.state == "queued" {
                if let Some(p) = j.prep.take() {
                    editor::stop_prep_object(&p);
                }
                j.state = "canceled".into();
            } else if j.state == "working" {
                fl.cancel.store(true, Ordering::SeqCst);
                if let Some(pid) = j.pid {
                    kill_pid(pid);
                }
            }
            if j.upload_state == "queued" {
                j.upload_state = "canceled".into();
            } else if j.upload_state == "uploading" {
                fl.upload_cancel.store(true, Ordering::SeqCst);
            }
        }
        "retry" => {
            let mut j = lock(&jr);
            if j.state == "failed" || j.state == "canceled" {
                j.state = "queued".into();
                j.error.clear();
                j.progress = 0.0;
                j.note.clear();
            }
        }
        "retryUpload" => {
            let mut j = lock(&jr);
            if j.state == "done"
                && matches!(j.upload_state.as_str(), "failed" | "canceled" | "none")
            {
                j.upload = true;
                j.upload_state = "queued".into();
                j.upload_error.clear();
            }
        }
        "remove" => {
            let busy = {
                let j = lock(&jr);
                j.state == "working" || j.upload_state == "uploading"
            };
            if busy {
                return fail(req, "Cancel it first", 409);
            }
            // an Immich-only export that never reached Immich is thrown away with it
            queue::drop_pending_file(&jr);
            queue::remove(&jr);
        }
        _ => {}
    }
    queue::mark_dirty();
    ok(req)
}

/// The names exports would get, with each file's date and where it came from. Settings not
/// saved yet (template, order, time zone) can be passed to preview them; "sample" previews
/// the template with an example recording.
pub fn names(mut req: Request) {
    let b = body(&mut req);
    let mut r = naming::rules();
    if let Some(x) = b["template"].as_str() {
        r.template = x.to_string();
    }
    if b["order"].is_array() {
        let o: Vec<String> = arr(&b["order"])
            .iter()
            .filter_map(|x| x.as_str().map(|s| s.to_string()))
            .collect();
        r.order = naming::clean_order(&o);
    }
    if let Some(x) = b["timeZone"].as_str() {
        r.tz = naming::parse_tz(x);
    }
    let game = {
        let g = clean_game_name(b["game"].as_str().unwrap_or(""));
        if g.is_empty() {
            "Game".to_string()
        } else {
            g
        }
    };
    if b["sample"].as_bool() == Some(true) {
        let d = parse_date("2024-12-19T15:30:00").unwrap();
        let name = naming::render_name(&r.template, &game, &d, "Example recording.mkv", ".mp4");
        return send_json(req, json!({ "name": name }), 200);
    }
    let clip = b["kind"].as_str() == Some("clip");
    let remux = b["remux"].as_bool().unwrap_or(false);
    let files: Vec<String> = arr(&b["files"])
        .iter()
        .filter_map(|x| x.as_str().map(|s| s.to_string()))
        .filter(|s| !s.is_empty())
        .take(2000)
        .collect();
    let one = |f: &String| -> Value {
        let rec = naming::stamp_or_manual(f, b["dates"][f].as_str(), &r);
        let ext = if clip || (remux && ext_lower(f) == ".mkv") {
            ".mp4".to_string()
        } else {
            Path::new(f)
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default()
        };
        json!({
            "path": f, "name": naming::render_name(&r.template, &game, &rec.date, f, &ext),
            "date": date_str(&rec.date), "source": rec.source, "label": naming::source_label(rec.source),
            "check": rec.check(),
        })
    };
    // reading the date inside a file starts ffprobe, so a few files are done at once
    let mut out: Vec<Value> = vec![Value::Null; files.len()];
    let per = files.len().div_ceil(6).max(1);
    std::thread::scope(|sc| {
        for (fs, os) in files.chunks(per).zip(out.chunks_mut(per)) {
            let one = &one;
            sc.spawn(move || {
                for (f, o) in fs.iter().zip(os.iter_mut()) {
                    *o = one(f);
                }
            });
        }
    });
    send_json(req, json!({ "names": out }), 200)
}

/// Transcripts and Whisper (see transcribe.rs and whisper.rs).
/// The Voices view and the names in the transcript checker (see voices.rs).
fn voices(mut req: Request, what: &str) {
    use crate::{voices as v, voicetest};
    if crate::transcriptdb::active().is_some()
        && matches!(what, "name" | "rename" | "merge" | "delete" | "move-sample" | "sort-sample" | "learn" | "again")
    {
        if let Err(e) = crate::transcriptdb::ensure_editing() {
            return fail(req, e, 400);
        }
    }
    let b = body(&mut req);
    let text = |k: &str| b[k].as_str().unwrap_or("").to_string();
    let line = |x: &Value| x.as_u64().unwrap_or(u64::MAX) as usize;
    let lines = || arr(&b["lines"]).iter().map(line).collect::<Vec<_>>();
    let done = |r: Result<(), String>| r.map(|_| json!({ "ok": true }));
    let r: Result<Value, String> = match what {
        "view" => Ok(v::view()),
        "name" => v::name(&text("id"), &text("name")),
        "skip" => done(v::skip(&text("id"), b["skipped"] != false)),
        "rename" => done(v::rename(&text("id"), &text("name"))),
        "merge" => done(v::merge(&text("id"), &text("to"))),
        "delete" => done(v::delete(&text("id"))),
        "move-sample" => done(v::move_sample(&text("sample"), &text("to"), &text("name"))),
        "sort-sample" => done(v::sort_sample(&text("sample"), &text("kind"))),
        "lines" => v::lines_of(&text("id")),
        "hear" => done(v::hear_line(&text("out"), line(&b["line"]))),
        "usable" => Ok(json!({ "lines": v::usable(&text("out"), &lines()) })),
        "learn" => {
            let picks: Vec<(String, usize)> = if b["picks"].is_array() {
                arr(&b["picks"]).iter().map(|p| (p["out"].as_str().unwrap_or("").to_string(), line(&p["line"]))).collect()
            } else {
                lines().into_iter().map(|l| (text("out"), l)).collect()
            };
            v::learn(&text("name"), &picks, b["instead"] == true).map(|n| json!({ "count": n }))
        }
        "again" => {
            v::check_again(None);
            Ok(json!({ "ok": true }))
        }
        "download" => done(v::start_download(&text("model"))),
        "stop-download" => {
            v::stop_download();
            Ok(json!({ "ok": true }))
        }
        "test" => done(voicetest::start(arr(&b["models"]).iter().filter_map(|x| x.as_str().map(String::from)).collect())),
        "stop-test" => {
            voicetest::stop();
            Ok(json!({ "ok": true }))
        }
        _ => return fail(req, "not found", 404),
    };
    match r {
        Ok(v) => send_json(req, v, 200),
        Err(e) => fail(req, e, 400),
    }
}

fn transcripts(mut req: Request, what: &str) {
    use crate::{transcribe as tr, whisper};
    let b = body(&mut req);
    let text = |k: &str| b[k].as_str().unwrap_or("").to_string();
    let list = |k: &str| -> Vec<String> {
        arr(&b[k])
            .iter()
            .filter_map(|x| x.as_str().map(|s| s.to_string()))
            .collect()
    };
    let model = || lock(&st().cfg).tr_model.clone();
    let r: Result<Value, String> = match what {
        "view" => {
            let mut v = tr::view();
            v["server"] = crate::said::server_view();
            Ok(v)
        }
        "action" => tr::action(&text("id"), &text("action"), b["replaceEdits"] == true).map(|_| json!({ "ok": true })),
        "db-import" => crate::said::import_start(),
        "db-status" => Ok(crate::said::server_view()),
        "zip" => {
            let out = if text("out").is_empty() { tr::find_out(&text("clip")) } else { text("out") };
            let files = crate::store::all(&out);
            if files.is_empty() {
                Err("This clip has no transcript yet".into())
            } else {
                let mut d = rfd::FileDialog::new()
                    .set_title("Save the transcript as a zip file")
                    .set_file_name(format!("{} transcript.zip", file_name(&out)))
                    .add_filter("Zip file", &["zip"]);
                if let Some(f) = dirs::download_dir().filter(|f| f.is_dir()) {
                    d = d.set_directory(f);
                }
                match with_parent(d).save_file() {
                    Some(to) => crate::store::save_zip(&files, &to).map(|_| json!({ "path": to.display().to_string() })),
                    None => Ok(json!({ "canceled": true })),
                }
            }
        }
        "caption" => {
            let out = if text("out").is_empty() { tr::find_out(&text("clip")) } else { text("out") };
            let srt = match crate::checker::caption_srt(&out) {
                Ok(s) => s,
                Err(e) => return fail(req, e, 400),
            };
            let clip = crate::said::video(&out);
            let default_dir = clip
                .as_deref()
                .and_then(|c| Path::new(c).parent().map(|p| p.to_path_buf()))
                .filter(|p| p.is_dir())
                .or_else(|| dirs::download_dir().filter(|d| d.is_dir()));
            let video_name = clip.as_deref().map(file_name).unwrap_or_else(|| file_name(&out));
            let stem = Path::new(&video_name).file_stem().and_then(|s| s.to_str()).unwrap_or("captions").to_string();
            let mut d = rfd::FileDialog::new()
                .set_title("Save captions as an SRT file")
                .set_file_name(format!("{stem}.captions.srt"))
                .add_filter("SubRip subtitles", &["srt"]);
            if let Some(dir) = default_dir {
                d = d.set_directory(dir);
            }
            match with_parent(d).save_file() {
                Some(to) => std::fs::write(&to, srt.as_bytes())
                    .map_err(|e| e.to_string())
                    .map(|_| json!({ "path": to.display().to_string() })),
                None => Ok(json!({ "canceled": true })),
            }
        }
        "corrected" => tr::corrected_parts(&text("id")),
        "check" => (|| -> Result<Value, String> {
            let out = text("out");
            if !out.is_empty() {
                let _ = crate::transcriptdb::ensure_mirror(&out);
            }
            Ok(crate::checker::load(&text("clip"), &out))
        })(),
        "immich-check" => {
            let id = text("id");
            let existing = crate::immich::links_snapshot().get(&format!("assetout:{id}")).cloned().unwrap_or_default();
            Ok(if !existing.is_empty() && crate::store::taken(&existing) {
                json!({ "out": existing })
            } else {
                json!({ "out": "" })
            })
        }
        "link-immich" => (|| -> Result<Value, String> {
            let (path, id, name) = (text("path"), text("id"), text("name"));
            let out = tr::outs_of(&path).into_iter().next().filter(|o| !o.is_empty()).unwrap_or_else(|| tr::find_out(&path));
            if !out.is_empty() && crate::store::taken(&out) {
                crate::immich::link_asset(&out, &name, &id);
            }
            Ok(json!({ "out": out }))
        })(),
        "immich" => (|| -> Result<Value, String> {
            let (id, name) = (text("id"), text("name"));
            if id.is_empty() {
                return Err("No Immich video given".into());
            }
            if !lock(&st().cfg).tr_on {
                return Err("Transcripts are switched off. Turn them on in Settings > Transcripts first.".into());
            }
            // already linked to a transcript that exists: open it instead of transcribing again
            let existing = crate::immich::links_snapshot().get(&format!("assetout:{id}")).cloned().unwrap_or_default();
            if !existing.is_empty() && crate::store::taken(&existing) {
                return Ok(json!({ "added": 0, "skipped": 1, "queued": 0, "out": existing, "exists": true }));
            }
            let clip = crate::immich::download_to_work(&id, &name)?;
            let clip_s = clip.display().to_string();
            let (added, skipped, queued) = tr::add(&[clip_s.clone()], None, false, false)?;
            let out = tr::outs_of(&clip_s).into_iter().next().unwrap_or_default();
            if !out.is_empty() {
                crate::immich::link_asset(&out, &name, &id);
            }
            Ok(json!({ "added": added, "skipped": skipped, "queued": queued, "out": out }))
        })(),
        "correct" => serde_json::from_value(b["changes"].clone())
            .map_err(|e| e.to_string())
            .and_then(|c| crate::checker::save(&text("out"), &text("role"), &text("version"), c)),
        "scan" => Ok(tr::scan(&list("clips"), b["find"] == true)),
        "add" => tr::add(
            &list("clips"),
            (b["find"] != true).then(|| [b["mic"].as_i64().unwrap_or(0), b["discord"].as_i64().unwrap_or(0)]),
            b["redo"].as_bool().unwrap_or(false),
            b["replaceEdits"] == true,
        )
        .map(|(added, skipped, queued)| json!({ "added": added, "skipped": skipped, "queued": queued })),
        "open-count" => {
            let f = text("folder");
            Ok(tr::open_count(&if f.is_empty() { lock(&st().cfg).source_folder.clone() } else { f }))
        }
        "pick" => {
            // clips, a folder of clips, or the folder transcripts go into
            let start = {
                let c = lock(&st().cfg);
                if c.output_folder.is_empty() { c.source_folder.clone() } else { c.output_folder.clone() }
            };
            let mut d = rfd::FileDialog::new();
            if Path::new(&start).is_dir() {
                d = d.set_directory(&start);
            }
            let folder = |d: rfd::FileDialog, t: &str| with_parent(d.set_title(t)).pick_folder();
            Ok(match text("what").as_str() {
                "folder" => match folder(d, "Folder with clips to transcribe") {
                    Some(f) => json!({ "clips": tr::videos_in(&f), "folder": f.display().to_string() }),
                    None => json!({ "canceled": true }),
                },
                "out" | "open" => match folder(d, if text("what") == "out" { "Where should transcripts go?" } else { "Folder with videos to transcribe" }) {
                    Some(f) => json!({ "folder": f.display().to_string() }),
                    None => json!({ "canceled": true }),
                },
                _ => {
                    let d = d.set_title("Clips to transcribe").add_filter("Videos", &["mp4", "mkv"]);
                    match with_parent(d).pick_files() {
                        Some(f) => json!({ "clips": f.iter().map(|p| p.display().to_string()).collect::<Vec<_>>() }),
                        None => json!({ "canceled": true }),
                    }
                }
            })
        }
        "tracks" => Ok(tr::track_check(&text("clip"))),
        "listen" => tr::listen(b["track"].as_i64().unwrap_or(0)).map(|(_, peak)| json!({ "peak": peak })),
        "count" => Ok(match whisper::count_words(&tr::word_list(&text("words"))) {
            Some((n, limit)) => json!({ "count": n, "limit": limit }),
            None => json!({ "count": null }),
        }),
        "install" => whisper::start_install(&b["model"].as_str().map(String::from).unwrap_or_else(model))
            .map(|_| json!({ "ok": true })),
        "cancel-install" => {
            whisper::cancel_install();
            Ok(json!({ "ok": true }))
        }
        "remove-parakeet" => whisper::remove_parakeet().map(|_| json!({ "ok": true })),
        "uninstall" => whisper::uninstall().map(|_| json!({ "ok": true })),
        "not-a-game" => {
            let mut c = lock(&st().cfg);
            let n = crate::games::clean_name(&text("name"));
            c.tr_games.retain(|g| crate::games::clean_name(g) != n);
            if !n.is_empty() && !c.tr_not_games.contains(&n) {
                c.tr_not_games.push(n);
            }
            c.save();
            Ok(c.transcripts())
        }
        "settings" => save_transcript_settings(&b),
        "db-test" => Ok(db_test(&b)),
        _ => return fail(req, "not found", 404),
    };
    match r {
        Ok(v) => send_json(req, v, 200),
        Err(e) => fail(req, e, 400),
    }
}

fn clear_downloads(dir: &Path, active_downloads: bool, recycle: &dyn Fn(&Path) -> Result<(), String>) -> Result<(u64, Vec<String>), String> {
    if active_downloads {
        return Err("Wait for Immich downloads to finish or cancel them before clearing downloads".into());
    }
    let listed = match std::fs::read_dir(dir) {
        Ok(rd) => rd.collect::<std::io::Result<Vec<_>>>(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((0, vec![])),
        Err(e) => Err(e),
    };
    let entries = listed.map_err(|e| format!("Couldn't read the Downloaded folder: {e}"))?;
    let mut cleared = 0u64;
    let mut failed = Vec::new();
    for entry in entries {
        let path = entry.path();
        if recycle(&path).is_ok() {
            cleared += 1;
        } else {
            let names = failed_names(&path);
            if names.is_empty() {
                failed.push(path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
            } else {
                failed.extend(names);
            }
        }
    }
    failed.sort();
    Ok((cleared, failed))
}

fn failed_names(path: &Path) -> Vec<String> {
    if !path.is_dir() {
        return vec![];
    }
    let mut names = Vec::new();
    let mut stack = vec![path.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.map_while(Result::ok) {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.is_file() {
                    if let Some(n) = p.file_name() {
                        names.push(n.to_string_lossy().to_string());
                    }
                }
            }
        }
    }
    names.sort();
    names
}

fn downloads_list() -> Value {
    fn walk(dir: &Path, out: &mut Vec<Value>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.is_file() {
                let name = file_name(&p.display().to_string());
                if !matches!(ext_lower(&name).as_str(), ".mp4" | ".mkv" | ".mov" | ".webm") {
                    continue;
                }
                if let Ok(m) = e.metadata() {
                    let modified = m.modified().ok();
                    let dt: chrono::DateTime<chrono::Local> = modified.map(Into::into).unwrap_or_else(chrono::Local::now);
                    out.push(json!({
                        "path": p.display().to_string(),
                        "name": name,
                        "size": m.len(),
                        "modified": dt.format("%Y-%m-%d %H:%M").to_string(),
                        "mtime": modified.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0),
                    }));
                }
            }
        }
    }
    let mut out = vec![];
    walk(&paths().downloads, &mut out);
    out.sort_by(|a, b| b["mtime"].as_u64().unwrap_or(0).cmp(&a["mtime"].as_u64().unwrap_or(0)));
    json!({ "items": out })
}

fn dir_stats(p: &Path) -> (u64, usize) {
    let mut bytes = 0u64;
    let mut files = 0usize;
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let Ok(m) = e.metadata() else { continue };
                if m.is_dir() {
                    stack.push(e.path());
                } else if m.is_file() {
                    bytes += m.len();
                    files += 1;
                }
            }
        }
    }
    (bytes, files)
}

fn storage_info() -> Value {
    let p = paths();
    let c = lock(&st().cfg).clone();
    let mut folders: Vec<Value> = vec![];
    let mut add = |label: &str, path: std::path::PathBuf| {
        if path.is_dir() {
            let (bytes, files) = dir_stats(&path);
            folders.push(json!({
                "label": label, "path": path.display().to_string(),
                "bytes": bytes, "files": files,
            }));
        }
    };
    add("Thumbnails and previews", p.thumb_dir.clone());
    add("Transcripts", crate::shelf::folder());
    add("Clips waiting for Immich", p.pending_dir.clone());
    add("Sound waiting to be transcribed", p.sound_dir.clone());
    add("Clips waiting to be checked", p.keep_dir.clone());
    add("Downloaded from Immich", p.downloads.clone());
    add("Temporary working copies", p.work_dir.clone());
    add("Voices", crate::voices::root());
    if !c.whisper_dir.is_empty() {
        add("Whisper", std::path::PathBuf::from(&c.whisper_dir));
    }
    let log = p.settings.with_file_name("clip-creator.log");
    json!({ "folders": folders, "log": log.display().to_string() })
}

fn diagnostics_text() -> String {
    let p = paths();
    let tool = |n: &str| crate::tools::find_tool(n).map(|x| x.display().to_string()).unwrap_or_else(|| "missing".into());
    let mut s = String::new();
    s.push_str(&format!("Clip Creator {}\n", env!("CARGO_PKG_VERSION")));
    s.push_str(&format!("ffmpeg: {}\n", tool("ffmpeg")));
    s.push_str(&format!("ffprobe: {}\n", tool("ffprobe")));
    s.push_str(&format!("settings: {}\n", p.settings.display()));
    s.push_str(&format!("transcripts: {}\n", crate::shelf::folder().display()));
    s.push_str(&format!("thumbnails: {}\n", p.thumb_dir.display()));
    s.push_str(&format!("work: {}\n", p.work_dir.display()));
    let log = p.settings.with_file_name("clip-creator.log");
    match std::fs::read_to_string(&log) {
        Ok(t) => {
            let tail: String = t.chars().rev().take(4000).collect::<String>().chars().rev().collect();
            s.push_str("\n--- clip-creator.log (tail) ---\n");
            s.push_str(&tail);
        }
        Err(_) => s.push_str("\n(no clip-creator.log)\n"),
    }
    s
}

fn said(mut req: Request, what: &str) {
    use crate::said;
    let b = body(&mut req);
    let text = |k: &str| b[k].as_str().unwrap_or("").to_string();
    let r: Result<Value, String> = match what {
        "list" => Ok(said::list()),
        "search" => Ok(said::search(&text("q"), &text("kind"), &text("who"))),
        "open" => (|| -> Result<Value, String> {
            let out = text("out");
            crate::transcriptdb::ensure_mirror(&out)?;
            Ok(said::open(&out, b["lines"] == true))
        })(),
        "find" => (|| -> Result<Value, String> {
            Ok(json!({ "out": crate::shelf::existing_result(&text("clip"))? }))
        })(),
        "voices" => said::voices_only(&text("out")).map(|_| json!({ "ok": true })),
        "mark" => {
            let outs: Vec<String> = arr(&b["outs"]).iter().filter_map(|x| x.as_str().map(String::from)).collect();
            said::mark(&outs, b["checked"] != false).map(|_| json!({ "ok": true }))
        }
        "delete" => said::delete(&text("out")).map(|undo| json!({ "ok": true, "undo": undo })),
        "restore" => said::restore(&text("out")).map(|_| json!({ "ok": true })),
        "immich-find" => {
            let out = text("out");
            let name = said::clip_names(&out).into_iter().next().unwrap_or_default();
            let dur = crate::checker::digest(&crate::store::gather(&out), false).map_or(0.0, |d| d.duration);
            crate::immich::find_videos(&name, dur).map(|c| json!({ "name": name, "candidates": c }))
        }
        "immich-link" => {
            let out = text("out");
            let name = b["name"].as_str().map(String::from).unwrap_or_else(|| said::clip_names(&out).into_iter().next().unwrap_or_default());
            crate::immich::link_asset(&out, &name, &text("asset"));
            Ok(json!({ "ok": true }))
        }
        "immich-unlink" => {
            let out = text("out");
            let name = said::clip_names(&out).into_iter().next().unwrap_or_default();
            crate::immich::unlink_asset(&out, &name);
            Ok(json!({ "ok": true }))
        }
        "immich-download" => {
            let out = text("out");
            let creds = lock(&st().creds).clone();
            let names = said::clip_names(&out);
            let mut id = text("id");
            if id.is_empty() {
                id = names.iter().find_map(|n| crate::immich::linked_asset(&out, n)).unwrap_or_default();
            }
            if id.is_empty() {
                Err("Link this transcript to an Immich video first".into())
            } else {
                let default_name = names.first().cloned().unwrap_or_else(|| format!("{}.mp4", file_name(&out)));
                let mut d = rfd::FileDialog::new()
                    .set_title("Save the video from Immich")
                    .set_file_name(&default_name)
                    .add_filter("Videos", &["mp4", "mkv"]);
                if let Some(dir) = dirs::download_dir().filter(|d| d.is_dir()).or_else(|| Some(paths().keep_dir.clone())) {
                    d = d.set_directory(dir);
                }
                match with_parent(d).save_file() {
                    Some(to) => crate::immich::download_original(&creds, &id, &to).map(|_| json!({ "path": to.display().to_string() })),
                    None => Ok(json!({ "canceled": true })),
                }
            }
        }
        _ => return fail(req, "not found", 404),
    };
    match r {
        Ok(v) => send_json(req, v, 200),
        Err(e) => fail(req, e, 400),
    }
}

fn db_identity(c: &settings::Cfg) -> (String, i64, String, String) {
    (
        c.tr_db_host.trim().to_lowercase(),
        c.tr_db_port,
        c.tr_db_name.trim().to_lowercase(),
        c.tr_db_user.trim().to_lowercase(),
    )
}

/// A saved database password is only reused for the saved server details.
fn db_password(given: &str, host: &str, port: u16, database: &str, user: &str, saved: &settings::Cfg) -> Result<String, String> {
    if !given.is_empty() {
        return Ok(given.to_string());
    }
    if saved.tr_db_pass.is_empty() {
        return Ok(String::new());
    }
    let same = host.eq_ignore_ascii_case(saved.tr_db_host.trim())
        && i64::from(port) == saved.tr_db_port
        && database.eq_ignore_ascii_case(saved.tr_db_name.trim())
        && user.eq_ignore_ascii_case(saved.tr_db_user.trim());
    if same {
        Ok(crate::platform::unprotect(&saved.tr_db_pass))
    } else {
        Err("Enter the database password for this server. A saved password is only used for the saved server details.".into())
    }
}

fn db_test(b: &Value) -> Value {
    let saved = lock(&st().cfg).clone();
    let host = b["host"].as_str().unwrap_or("").trim().to_string();
    if host.is_empty() {
        return json!({ "ok": false, "msg": "Enter the database server address first." });
    }
    let port = match b["port"].as_f64().or_else(|| b["port"].as_str().and_then(|s| s.parse().ok())) {
        Some(n) if n.fract() == 0.0 && (1.0..=65535.0).contains(&n) => n as u16,
        _ => return json!({ "ok": false, "msg": "Enter a port number between 1 and 65535." }),
    };
    let database = b["database"].as_str().unwrap_or("").trim().to_string();
    if database.is_empty() {
        return json!({ "ok": false, "msg": "Enter the database name." });
    }
    let user = b["user"].as_str().unwrap_or("").trim().to_string();
    if user.is_empty() {
        return json!({ "ok": false, "msg": "Enter the database user." });
    }
    let given = b["password"].as_str().unwrap_or("");
    let password = match db_password(given, &host, port, &database, &user, &saved) {
        Ok(p) => p,
        Err(msg) => return json!({ "ok": false, "msg": msg }),
    };
    let db = crate::transcriptdb::DbConfig { host, port, database, user, password };
    let mut out = crate::transcriptdb::test_and_prepare(&db);
    if out["ok"].as_bool() == Some(true) {
        let creds = lock(&st().creds).clone();
        let extra = match crate::immich::me(&creds.url, &creds.key) {
            Ok((id, name)) => {
                out["immichOk"] = json!(true);
                out["ownerId"] = json!(id);
                out["ownerName"] = json!(name);
                let shown = if name.is_empty() { id } else { format!("{name} ({id})") };
                format!("Immich account: {shown}.")
            }
            Err(e) => {
                out["immichOk"] = json!(false);
                out["immichMsg"] = json!(e);
                format!("Immich account couldn't be checked: {}", out["immichMsg"].as_str().unwrap_or(""))
            }
        };
        let msg = format!("{}\n{extra}", out["msg"].as_str().unwrap_or(""));
        out["msg"] = json!(msg);
    }
    out
}

fn save_transcript_settings(b: &Value) -> Result<Value, String> {
    let mut c = lock(&st().cfg).clone();
    let old_db = db_identity(&c);
    let old_owner = c.tr_db_owner.clone();
    let old_pass = c.tr_db_pass.clone();
    let was_server = c.tr_server;
    c.read_transcripts(b);
    let given = b["dbPass"].as_str().unwrap_or("");
    let mut pass_changed = false;
    if b["clearDbPass"].as_bool() == Some(true) {
        c.tr_db_pass.clear();
        pass_changed = true;
    } else if !given.is_empty() {
        c.tr_db_pass = crate::platform::protect(given).map_err(|e| format!("Couldn't save the database password: {e}"))?;
        pass_changed = true;
    } else if db_identity(&c) != old_db && !old_pass.is_empty() {
        return Err("Enter the database password for the changed server details.".into());
    }
    let db_changed = db_identity(&c) != old_db || pass_changed;
    if c.tr_on && !c.tr_find && (c.tr_auto || c.tr_open) {
        crate::transcribe::check_tracks([c.tr_mic, c.tr_discord])?;
    }
    if c.tr_server && (!was_server || db_changed || old_owner.is_empty()) {
        let db = crate::transcriptdb::db_config(&c);
        let out = crate::transcriptdb::test_and_prepare(&db);
        if out["ok"].as_bool() != Some(true) {
            return Err(out["msg"].as_str().unwrap_or("Couldn't connect to the transcript server").to_string());
        }
        let creds = lock(&st().creds).clone();
        match crate::immich::me(&creds.url, &creds.key) {
            Ok((id, name)) => {
                c.tr_db_owner = id;
                c.tr_db_owner_name = name;
            }
            Err(e) => {
                return Err(format!("Couldn't identify your Immich account: {e}. Add user.read to the API key in Immich and update it in Settings > Immich."));
            }
        }
    } else if db_changed && !c.tr_server {
        // a different connection needs checking before it is used again
        c.tr_db_owner.clear();
        c.tr_db_owner_name.clear();
    }
    // a list that's too long would be cut off without a word, so it isn't accepted
    if c.tr_on && b["words"].is_string() {
        if let Some((n, limit)) =
            crate::whisper::count_words(&crate::transcribe::word_list(&c.tr_words))
        {
            if n > limit {
                return Err(format!(
                    "The word list is too long for Whisper: {n} of {limit}. Take some words out."
                ));
            }
        }
    }
    let mut now = lock(&st().cfg);
    let was = (now.tr_on && now.tr_open, now.tr_open_folder.clone());
    let on = now.tr_on;
    now.read_transcripts(b);
    now.tr_db_pass = c.tr_db_pass.clone();
    now.tr_db_owner = c.tr_db_owner.clone();
    now.tr_db_owner_name = c.tr_db_owner_name.clone();
    if on && !now.tr_on {
        // the lanes stop by themselves
        crate::whisper::cancel_install();
        crate::voices::stop_download();
        crate::voicetest::stop();
    }
    if now.tr_on && now.tr_open && was != (true, now.tr_open_folder.clone()) {
        // switched on, or for another folder: the window has asked first
        crate::app::spawn_named("folder to transcribe", crate::transcribe::on_open);
    }
    now.save();
    Ok(now.transcripts())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_database_password_is_only_used_for_the_saved_server() {
        let mut saved = settings::Cfg::default();
        saved.tr_db_host = "192.168.1.50".into();
        saved.tr_db_port = 5433;
        saved.tr_db_name = "clipcreator".into();
        saved.tr_db_user = "clipcreator".into();
        saved.tr_db_pass = crate::platform::protect("secret").unwrap();
        // the saved details can use the saved password
        assert_eq!(db_password("", "192.168.1.50", 5433, "clipcreator", "clipcreator", &saved).unwrap(), "secret");
        // typing a new password always wins
        assert_eq!(db_password("new", "192.168.1.50", 5433, "clipcreator", "clipcreator", &saved).unwrap(), "new");
        // a different server, port, database or user never receives the saved password
        assert!(db_password("", "192.168.1.51", 5433, "clipcreator", "clipcreator", &saved).is_err());
        assert!(db_password("", "192.168.1.50", 5434, "clipcreator", "clipcreator", &saved).is_err());
        assert!(db_password("", "192.168.1.50", 5433, "other", "clipcreator", &saved).is_err());
        assert!(db_password("", "192.168.1.50", 5433, "clipcreator", "other", &saved).is_err());
        // nothing saved and nothing typed: the connection check asks for a password
        let empty = settings::Cfg::default();
        assert_eq!(db_password("", "192.168.1.50", 5433, "clipcreator", "clipcreator", &empty).unwrap(), "");
    }

    #[test]
    fn paths_match_even_when_one_is_canonical() {
        let dir = std::env::temp_dir().join(format!("api-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("download.mp4");
        std::fs::write(&file, b"x").unwrap();
        let normal = file.display().to_string();
        let canonical = file.canonicalize().unwrap().display().to_string();
        #[cfg(windows)]
        assert_ne!(canonical.to_lowercase(), normal.to_lowercase());
        assert!(same_path(&normal, &canonical));
        assert!(same_path(&canonical.to_lowercase(), &normal));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn clearing_downloads_refuses_while_active_and_recycles_otherwise() {
        let root = std::env::temp_dir().join(format!("api-clear-{}", std::process::id()));
        let dir = root.join("downloads");
        let bin = root.join("bin");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(dir.join("asset")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(dir.join("a.mp4"), b"a").unwrap();
        std::fs::write(dir.join("asset").join("b.mp4"), b"b").unwrap();
        let calls = std::cell::Cell::new(0);
        let recycle = |p: &Path| -> Result<(), String> {
            calls.set(calls.get() + 1);
            std::fs::rename(p, bin.join(p.file_name().unwrap())).map_err(|e| e.to_string())
        };
        assert!(clear_downloads(&dir, true, &recycle).is_err());
        assert_eq!(calls.get(), 0);
        assert!(dir.join("a.mp4").is_file() && dir.join("asset").join("b.mp4").is_file());
        assert_eq!(clear_downloads(&dir, false, &recycle), Ok((2, vec![])));
        assert_eq!(calls.get(), 2);
        assert!(bin.join("a.mp4").is_file() && bin.join("asset").join("b.mp4").is_file());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn clearing_downloads_reports_partial_failures_and_keeps_going() {
        let root = std::env::temp_dir().join(format!("api-clear-partial-{}", std::process::id()));
        let dir = root.join("downloads");
        let bin = root.join("bin");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(dir.join("asset")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(dir.join("a.mp4"), b"a").unwrap();
        std::fs::write(dir.join("b.mp4"), b"b").unwrap();
        std::fs::write(dir.join("asset").join("c.mp4"), b"c").unwrap();
        let recycle = |p: &Path| -> Result<(), String> {
            if p.file_name().is_some_and(|n| n == "a.mp4") {
                return Err("in use".into());
            }
            std::fs::rename(p, bin.join(p.file_name().unwrap())).map_err(|e| e.to_string())
        };
        assert_eq!(clear_downloads(&dir, false, &recycle), Ok((2, vec!["a.mp4".into()])));
        assert!(dir.join("a.mp4").is_file());
        assert!(bin.join("b.mp4").is_file());
        assert!(bin.join("asset").join("c.mp4").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn clearing_downloads_names_files_inside_a_failed_asset_folder() {
        let root = std::env::temp_dir().join(format!("api-clear-folder-{}", std::process::id()));
        let dir = root.join("downloads");
        let _ = std::fs::remove_dir_all(&root);
        let guid = "12345678-abcd-4ef0-9876-0123456789ab";
        std::fs::create_dir_all(dir.join(guid)).unwrap();
        std::fs::write(dir.join(guid).join("Game 2026.01.01 - 12.00.00.mp4"), b"v").unwrap();
        let recycle = |_: &Path| -> Result<(), String> { Err("in use".into()) };
        let (cleared, failed) = clear_downloads(&dir, false, &recycle).unwrap();
        assert_eq!(cleared, 0);
        assert_eq!(failed, vec!["Game 2026.01.01 - 12.00.00.mp4"]);
        assert!(!failed.iter().any(|n| n.contains(guid)));
        assert!(dir.join(guid).join("Game 2026.01.01 - 12.00.00.mp4").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn clearing_downloads_reports_when_every_entry_fails() {
        let root = std::env::temp_dir().join(format!("api-clear-allfail-{}", std::process::id()));
        let dir = root.join("downloads");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(dir.join("asset")).unwrap();
        std::fs::write(dir.join("a.mp4"), b"a").unwrap();
        std::fs::write(dir.join("b.mp4"), b"b").unwrap();
        std::fs::write(dir.join("asset").join("c.mp4"), b"c").unwrap();
        let recycle = |_: &Path| -> Result<(), String> { Err("in use".into()) };
        let (cleared, failed) = clear_downloads(&dir, false, &recycle).unwrap();
        assert_eq!(cleared, 0);
        assert_eq!(failed, vec!["a.mp4", "b.mp4", "c.mp4"]);
        assert!(dir.join("a.mp4").is_file());
        assert!(dir.join("b.mp4").is_file());
        assert!(dir.join("asset").join("c.mp4").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn clearing_downloads_errors_when_the_folder_cannot_be_read() {
        let root = std::env::temp_dir().join(format!("api-clear-unreadable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("not-a-folder");
        std::fs::write(&file, b"x").unwrap();
        assert_ne!(std::fs::read_dir(&file).unwrap_err().kind(), std::io::ErrorKind::NotFound);
        let calls = std::cell::Cell::new(0);
        let recycle = |_: &Path| -> Result<(), String> {
            calls.set(calls.get() + 1);
            Ok(())
        };
        let err = clear_downloads(&file, false, &recycle).unwrap_err();
        assert!(err.starts_with("Couldn't read the Downloaded folder:"), "{err}");
        assert_eq!(calls.get(), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn clearing_downloads_treats_a_missing_folder_as_empty() {
        let root = std::env::temp_dir().join(format!("api-clear-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("downloads");
        let calls = std::cell::Cell::new(0);
        let recycle = |_: &Path| -> Result<(), String> {
            calls.set(calls.get() + 1);
            Ok(())
        };
        let res: Result<(u64, Vec<String>), String> = clear_downloads(&dir, false, &recycle);
        assert_eq!(res, Ok((0, vec![])));
        assert_eq!(calls.get(), 0);
    }
}
