//! Immich uploads (POST /api/assets) and albums.

use std::io::Read;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use chrono::NaiveDateTime;
use reqwest::blocking::{multipart, Client};
use serde_json::{json, Value};

use crate::app::Creds;
use crate::queue::Flags;

pub fn base(url: &str) -> String {
    let mut u = url.trim().trim_end_matches('/').to_string();
    if !u.starts_with("http://") && !u.starts_with("https://") {
        u = format!("http://{u}");
    }
    if !u.ends_with("/api") {
        u.push_str("/api");
    }
    u
}

struct Resp {
    code: u16,
    text: String,
    json: Value,
}

fn client(timeout: Duration) -> Result<Client, String> {
    Client::builder()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())
}

fn read(r: reqwest::blocking::Response) -> Resp {
    let code = r.status().as_u16();
    let text = r.text().unwrap_or_default();
    let json = serde_json::from_str(&text).unwrap_or(Value::Null);
    Resp { code, text, json }
}

fn err_text(e: reqwest::Error) -> String {
    let mut s = e.to_string();
    let mut src = std::error::Error::source(&e);
    while let Some(x) = src {
        s = x.to_string();
        src = x.source();
    }
    s
}

fn call(
    c: &Client,
    creds: &Creds,
    method: &str,
    path: &str,
    body: Option<Value>,
    auth: bool,
) -> Result<Resp, String> {
    let url = format!("{}{}", base(&creds.url), path);
    let mut rb = match method {
        "POST" => c.post(&url),
        "PUT" => c.put(&url),
        _ => c.get(&url),
    };
    rb = rb.header("Accept", "application/json");
    if auth {
        rb = rb.header("x-api-key", &creds.key);
    }
    if let Some(b) = body {
        rb = rb.json(&b);
    }
    rb.send().map(read).map_err(err_text)
}

fn error_of(r: &Resp) -> String {
    match &r.json["message"] {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str())
            .collect::<Vec<_>>()
            .join("; "),
        _ => format!("HTTP {}", r.code),
    }
}

/// Counts the bytes sent (for progress and speed) and stops the upload when canceled.
struct Counting {
    f: std::fs::File,
    flags: Option<Arc<Flags>>,
}
impl Read for Counting {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(fl) = &self.flags {
            if fl.upload_cancel.load(Ordering::SeqCst) || crate::app::stopping() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "Canceled",
                ));
            }
        }
        let n = self.f.read(buf)?;
        if let Some(fl) = &self.flags {
            fl.up_sent.fetch_add(n as u64, Ordering::SeqCst);
        }
        Ok(n)
    }
}

fn send_file(
    file: &str,
    name: Option<&str>,
    date: &NaiveDateTime,
    creds: &Creds,
    with_device: bool,
    flags: Option<&Arc<Flags>>,
) -> Result<Resp, String> {
    let name = name
        .map(|n| n.to_string())
        .unwrap_or_else(|| crate::util::file_name(file));
    let size = std::fs::metadata(file).map_err(|e| e.to_string())?.len();
    let iso = crate::naming::zoned(date, &crate::naming::zone())
        .format("%Y-%m-%dT%H:%M:%S%.3f%:z")
        .to_string();
    if let Some(fl) = flags {
        fl.up_sent.store(0, Ordering::SeqCst);
    }
    let reader = Counting {
        f: std::fs::File::open(file).map_err(|e| e.to_string())?,
        flags: flags.cloned(),
    };
    let part = multipart::Part::reader_with_length(reader, size)
        .file_name(name.clone())
        .mime_str("application/octet-stream")
        .map_err(|e| e.to_string())?;
    let mut form = multipart::Form::new()
        .text("fileCreatedAt", iso.clone())
        .text("fileModifiedAt", iso)
        .text("filename", name.clone())
        .text("isFavorite", "false");
    if with_device {
        form = form
            .text(
                "deviceAssetId",
                format!("{name}-{size}")
                    .split_whitespace()
                    .collect::<String>(),
            )
            .text("deviceId", "ClipCreator");
    }
    form = form.part("assetData", part);
    let c = client(Duration::from_secs(6 * 3600))?;
    let r = c
        .post(format!("{}/assets", base(&creds.url)))
        .header("Accept", "application/json")
        .header("x-api-key", &creds.key)
        .multipart(form)
        .send();
    match r {
        Ok(r) => Ok(read(r)),
        Err(e) => {
            if flags
                .map(|f| f.upload_cancel.load(Ordering::SeqCst))
                .unwrap_or(false)
            {
                Err("Canceled".into())
            } else {
                Err(err_text(e))
            }
        }
    }
}

pub struct Sent {
    /// "uploaded" or "duplicate"
    pub status: String,
    pub asset_id: String,
    /// The file is in Immich, but something after that (the album) didn't work.
    pub warning: String,
}

/// Uploads a file (as `name` if given), then adds it to the album if one is set.
pub fn send(
    file: &str,
    name: Option<&str>,
    date: &NaiveDateTime,
    creds: &Creds,
    flags: Option<&Arc<Flags>>,
) -> Result<Sent, String> {
    let mut r = send_file(file, name, date, creds, true, flags)?;
    // newer Immich versions may reject the old deviceAssetId/deviceId fields
    if r.code == 400 && (r.text.contains("deviceAssetId") || r.text.contains("deviceId")) {
        r = send_file(file, name, date, creds, false, flags)?;
    }
    match r.code {
        401 => return Err("API key rejected".into()),
        403 => return Err("API key is missing the asset.upload permission".into()),
        200 | 201 => {}
        _ => return Err(error_of(&r)),
    }
    let asset_id = r.json["id"].as_str().unwrap_or("").to_string();
    let result = if r.json["status"].as_str() == Some("duplicate") {
        "duplicate"
    } else {
        "uploaded"
    };
    let mut warning = String::new();
    let album = creds.album.trim();
    if !album.is_empty() && !asset_id.is_empty() {
        // the file is safely in Immich by now, so an album problem is only a warning
        if let Err(e) = add_to_album(creds, album, &asset_id) {
            warning = format!("In Immich, but not in the album: {e}");
        }
    }
    Ok(Sent {
        status: result.to_string(),
        asset_id,
        warning,
    })
}

/// The id of the album with this name, if it exists.
fn find_album(c: &Client, creds: &Creds, album: &str) -> Result<Option<String>, String> {
    let l = call(c, creds, "GET", "/albums", None, true)?;
    if l.code != 200 {
        return Err(format!(
            "can't read albums ({}) - the key needs album.read",
            error_of(&l)
        ));
    }
    Ok(l.json.as_array().and_then(|a| {
        a.iter()
            .find(|x| x["albumName"].as_str() == Some(album))
            .and_then(|x| x["id"].as_str().map(|s| s.to_string()))
    }))
}

fn add_to_album(creds: &Creds, album: &str, asset_id: &str) -> Result<(), String> {
    let c = client(Duration::from_secs(60))?;
    let album_id = match find_album(&c, creds, album)? {
        Some(id) => id,
        None => {
            let cr = call(
                &c,
                creds,
                "POST",
                "/albums",
                Some(json!({ "albumName": album })),
                true,
            )?;
            if cr.code != 200 && cr.code != 201 {
                return Err(format!(
                    "can't create the album ({}) - the key needs album.create",
                    error_of(&cr)
                ));
            }
            cr.json["id"].as_str().unwrap_or("").to_string()
        }
    };
    let a = call(
        &c,
        creds,
        "PUT",
        &format!("/albums/{album_id}/assets"),
        Some(json!({ "ids": [asset_id] })),
        true,
    )?;
    if a.code != 200 {
        return Err(format!(
            "adding it failed ({}) - the key needs albumAsset.create",
            error_of(&a)
        ));
    }
    Ok(())
}

/// Groups files that are already in Immich into one stack. The first is the one that's shown.
pub fn stack(creds: &Creds, ids: &[String]) -> Result<(), String> {
    let c = client(Duration::from_secs(60))?;
    let body = json!({ "assetIds": ids });
    let r = call(&c, creds, "POST", "/stacks", Some(body), true)?;
    match r.code {
        200 | 201 => Ok(()),
        403 => Err("the key needs stack.create".into()),
        _ => Err(error_of(&r)),
    }
}

// ---------- browsing what's in Immich ----------

/// Immich asset ids are UUIDs. Anything else is refused before it goes into a URL.
pub fn is_asset_id(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// One page of videos, newest first: the album's if `album_only` and an album is set,
/// otherwise every video in the library. `next` is passed back to get the following page.
pub fn videos(creds: &Creds, album_only: bool, next: &Value) -> Result<Value, String> {
    if creds.url.is_empty() || creds.key.is_empty() {
        return Err("Immich is not set up. Add the server and API key in Settings.".into());
    }
    let c = client(Duration::from_secs(30))?;
    let album = creds.album.trim();
    let mut body = json!({ "type": "VIDEO", "size": 60, "order": "desc", "withDeleted": false });
    let mut album_missing = false;
    if album_only && !album.is_empty() {
        match find_album(&c, creds, album)? {
            Some(id) => body["albumIds"] = json!([id]),
            None => album_missing = true,
        }
    }
    if album_missing {
        return Ok(json!({ "items": [], "next": null, "albumMissing": true }));
    }
    // Immich 3.2+ pages with a cursor; earlier versions with a page number
    match next {
        Value::String(cur) if !cur.is_empty() => {
            if cur.bytes().all(|b| b.is_ascii_digit()) {
                body["page"] = json!(cur.parse::<u64>().unwrap_or(1));
            } else {
                body["cursor"] = json!(cur);
            }
        }
        _ => body["page"] = json!(1),
    }
    let r = call(&c, creds, "POST", "/search/metadata", Some(body), true)?;
    match r.code {
        200 => {}
        401 => return Err("The API key was rejected.".into()),
        403 => {
            return Err(
                "The API key can't list your library. Give it the asset.read and asset.view permissions in Immich.".into(),
            )
        }
        _ => return Err(error_of(&r)),
    }
    let a = &r.json["assets"];
    let items: Vec<Value> = a["items"]
        .as_array()
        .map(|v| v.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter(|x| x["isTrashed"].as_bool() != Some(true))
        .map(|x| {
            json!({
                "id": x["id"], "name": x["originalFileName"],
                // the time the video was recorded, as it was in that place
                "date": x["localDateTime"].as_str().or(x["fileCreatedAt"].as_str()),
                "duration": duration_secs(x["duration"].as_str().unwrap_or("")),
                "favorite": x["isFavorite"],
            })
        })
        .collect();
    let next = match (&a["nextCursor"], &a["nextPage"]) {
        (Value::String(s), _) if !s.is_empty() => json!(s),
        (_, Value::String(s)) if !s.is_empty() => json!(s),
        _ => Value::Null,
    };
    Ok(json!({ "items": items, "next": next, "albumMissing": false }))
}

/// Immich gives a video's length as "0:01:23.456000".
fn duration_secs(d: &str) -> f64 {
    let p: Vec<f64> = d.split(':').map(|x| x.parse().unwrap_or(0.0)).collect();
    match p.as_slice() {
        [h, m, s] => h * 3600.0 + m * 60.0 + s,
        [m, s] => m * 60.0 + s,
        [s] => *s,
        _ => 0.0,
    }
}

/// What to fetch from Immich for the window: a thumbnail, or the playable video.
pub enum Media {
    Thumb,
    Video,
}

/// Fetches a thumbnail or (part of) a video from Immich, passing the player's Range on.
/// The API key stays in the app; the window only ever talks to the app.
pub fn fetch(
    creds: &Creds,
    id: &str,
    what: Media,
    range: Option<&str>,
) -> Result<reqwest::blocking::Response, String> {
    if !is_asset_id(id) {
        return Err("bad id".into());
    }
    if creds.url.is_empty() || creds.key.is_empty() {
        return Err("Immich is not set up".into());
    }
    let path = match what {
        Media::Thumb => format!("/assets/{id}/thumbnail?size=preview"),
        Media::Video => format!("/assets/{id}/video/playback"),
    };
    // no overall time limit: a video streams for as long as it's watched
    let c = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(None)
        .build()
        .map_err(|e| e.to_string())?;
    let mut rb = c
        .get(format!("{}{}", base(&creds.url), path))
        .header("x-api-key", &creds.key);
    if let Some(r) = range {
        rb = rb.header("Range", r);
    }
    rb.send().map_err(err_text)
}

/// The page for this video in Immich's own web app.
pub fn web_url(creds: &Creds, id: &str) -> Option<String> {
    if !is_asset_id(id) || creds.url.trim().is_empty() {
        return None;
    }
    let b = base(&creds.url);
    let site = b.trim_end_matches("/api");
    Some(format!("{site}/photos/{id}"))
}

pub fn test(url: &str, key: &str, album: &str) -> Value {
    if url.trim().is_empty() {
        return json!({ "ok": false, "msg": "Enter the server address first." });
    }
    let creds = Creds {
        url: url.to_string(),
        key: key.to_string(),
        album: String::new(),
    };
    let c = match client(Duration::from_secs(10)) {
        Ok(c) => c,
        Err(e) => return json!({ "ok": false, "msg": e }),
    };
    let p = match call(&c, &creds, "GET", "/server/ping", None, false) {
        Ok(p) => p,
        Err(e) => return json!({ "ok": false, "msg": format!("Can't reach the server: {e}") }),
    };
    if p.code != 200 {
        return json!({ "ok": false, "msg": format!("The server answered HTTP {}. Check the address and port (usually :2283).", p.code) });
    }
    if key.is_empty() {
        return json!({ "ok": false, "msg": "Server found. Now add an API key." });
    }
    // which of the permissions the app uses this key has (see PERMISSIONS)
    let albums = match call(&c, &creds, "GET", "/albums", None, true) {
        Err(e) => return json!({ "ok": false, "msg": e }),
        Ok(a) if a.code == 401 => {
            return json!({ "ok": false, "msg": "Server found, but the API key was rejected." })
        }
        Ok(a) => a.code,
    };
    let search = call(
        &c,
        &creds,
        "POST",
        "/search/metadata",
        Some(json!({ "type": "VIDEO", "size": 1, "page": 1 })),
        true,
    );
    let (read_ok, first) = match &search {
        Ok(r) if r.code == 200 => (
            Some(true),
            r.json["assets"]["items"][0]["id"].as_str().map(|s| s.to_string()),
        ),
        Ok(r) if r.code == 403 => (Some(false), None),
        _ => (None, None),
    };
    // asset.view can only be checked on a video that's there
    let view_ok = first.and_then(|id| {
        let r = c
            .get(format!("{}/assets/{id}/thumbnail?size=thumbnail", base(url)))
            .header("x-api-key", key)
            .send()
            .ok()?;
        match r.status().as_u16() {
            200 => Some(true),
            403 => Some(false),
            _ => None,
        }
    });
    let mark = |v: Option<bool>| match v {
        Some(true) => "✓",
        Some(false) => "✗ missing",
        None => "? couldn't check yet",
    };
    let has_album = !album.trim().is_empty();
    let album_ok = match albums {
        200 => Some(true),
        403 => Some(false),
        _ => None,
    };
    let mut lines = vec!["Connected. The key works.".to_string(), String::new()];
    lines.push(format!("{}  asset.read (list videos for In Immich)", mark(read_ok)));
    lines.push(format!("{}  asset.view (thumbnails and playing them)", mark(view_ok)));
    if has_album {
        lines.push(format!("{}  album.read (find the album)", mark(album_ok)));
    }
    // An empty stack is always refused, but a key without the permission is refused differently.
    let stack_ok = match call(&c, &creds, "POST", "/stacks", Some(json!({ "assetIds": [] })), true) {
        Ok(r) if r.code == 400 => Some(true),
        Ok(r) if r.code == 403 => Some(false),
        _ => None,
    };
    lines.push(format!(
        "{}  stack.create (only for keeping SDR and HDR versions together)",
        mark(stack_ok)
    ));
    let unchecked = if has_album {
        "asset.upload, album.create and albumAsset.create"
    } else {
        "asset.upload"
    };
    lines.push(format!(
        "?  {unchecked}: can't be checked without uploading, so make sure they're ticked."
    ));
    let missing = read_ok == Some(false)
        || view_ok == Some(false)
        || (has_album && album_ok == Some(false));
    if missing {
        lines[0] = "Connected, but the key is missing a permission.".into();
        lines.push(String::new());
        lines.push(
            "Edit the key in Immich (Account Settings → API Keys) and tick what's missing."
                .into(),
        );
    }
    json!({ "ok": !missing, "msg": lines.join("\n") })
}

