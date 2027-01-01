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
    let links = links_snapshot();
    let items: Vec<Value> = a["items"]
        .as_array()
        .map(|v| v.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter(|x| x["isTrashed"].as_bool() != Some(true))
        .map(|x| {
            let id = x["id"].as_str().unwrap_or("");
            let transcript = links.get(&format!("assetout:{id}")).cloned().unwrap_or_default();
            json!({
                "id": x["id"], "name": x["originalFileName"],
                // the time the video was recorded, as it was in that place
                "date": x["localDateTime"].as_str().or(x["fileCreatedAt"].as_str()),
                "duration": duration_secs(x["duration"].as_str().unwrap_or("")),
                "favorite": x["isFavorite"],
                "transcript": transcript,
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

// ---------------------------------------------------------------------------------------------
// Links between local transcripts and Immich assets (so a missing local video can be streamed)
// ---------------------------------------------------------------------------------------------

fn links_file() -> std::path::PathBuf {
    crate::util::paths().transcripts.with_file_name("ClipCreator.immich-links.json")
}

/// Saved links: "out:<transcript out lower>" -> asset id, "name:<file name lower>" -> asset id,
/// and "assetout:<asset id>" -> transcript out (to show transcript badges in the Immich grid).
pub fn links_snapshot() -> std::collections::HashMap<String, String> {
    let v = crate::util::read_json(&links_file()).unwrap_or(Value::Null);
    v["links"]
        .as_object()
        .map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
        .unwrap_or_default()
}

fn save_links(m: &std::collections::HashMap<String, String>) {
    let mut o = serde_json::Map::new();
    for (k, v) in m {
        o.insert(k.clone(), json!(v));
    }
    if let Err(e) = crate::util::write_atomic(&links_file(), json!({ "links": o }).to_string().as_bytes()) {
        crate::util::log_error(&format!("couldn't save Immich links: {e}"));
    }
}

fn clip_file_name(name: &str) -> String {
    crate::util::file_name(name).trim().to_lowercase()
}

pub fn linked_in(m: &std::collections::HashMap<String, String>, out: &str, clip_name: &str) -> Option<String> {
    if !out.is_empty() {
        if m.contains_key(&format!("nolink:{}", out.to_lowercase())) {
            return None;
        }
        if let Some(id) = m.get(&format!("out:{}", out.to_lowercase())) {
            return Some(id.clone());
        }
    }
    let n = clip_file_name(clip_name);
    if !n.is_empty() {
        if let Some(id) = m.get(&format!("name:{n}")) {
            return Some(id.clone());
        }
    }
    None
}

/// True after the user unlinked this transcript: don't link it again by name on its own.
pub fn no_auto_link(out: &str) -> bool {
    !out.is_empty() && links_snapshot().contains_key(&format!("nolink:{}", out.to_lowercase()))
}

pub fn linked_asset(out: &str, clip_name: &str) -> Option<String> {
    linked_in(&links_snapshot(), out, clip_name)
}

pub fn link_asset(out: &str, clip_name: &str, asset_id: &str) {
    if asset_id.is_empty() || !is_asset_id(asset_id) {
        return;
    }
    let mut m = links_snapshot();
    if !out.is_empty() {
        m.remove(&format!("nolink:{}", out.to_lowercase()));
        m.insert(format!("out:{}", out.to_lowercase()), asset_id.to_string());
        m.insert(format!("assetout:{asset_id}"), out.to_string());
    }
    let n = clip_file_name(clip_name);
    if !n.is_empty() {
        m.insert(format!("name:{n}"), asset_id.to_string());
    }
    save_links(&m);
}

pub fn unlink_asset(out: &str, clip_name: &str) {
    let mut m = links_snapshot();
    if !out.is_empty() {
        m.remove(&format!("out:{}", out.to_lowercase()));
        m.insert(format!("nolink:{}", out.to_lowercase()), "1".into());
        let stale: Vec<String> = m.iter().filter(|(k, v)| k.starts_with("assetout:") && v.eq_ignore_ascii_case(out)).map(|(k, _)| k.clone()).collect();
        for k in stale { m.remove(&k); }
    }
    let n = clip_file_name(clip_name);
    if !n.is_empty() {
        m.remove(&format!("name:{n}"));
    }
    save_links(&m);
}

/// Videos in Immich with this exact file name, the closest length first.
pub fn find_videos(clip_name: &str, duration: f64) -> Result<Vec<Value>, String> {
    let creds = crate::app::lock(&crate::app::st().creds).clone();
    if creds.url.is_empty() || creds.key.is_empty() {
        return Err("Immich is not set up in Settings".into());
    }
    let name = crate::util::file_name(clip_name);
    if name.is_empty() {
        return Ok(vec![]);
    }
    let c = client(Duration::from_secs(20))?;
    let body = json!({ "type": "VIDEO", "originalFileName": name, "size": 30, "withDeleted": false });
    let r = call(&c, &creds, "POST", "/search/metadata", Some(body), true)?;
    if r.code != 200 {
        return Err(error_of(&r));
    }
    let mut out: Vec<Value> = vec![];
    for x in r.json["assets"]["items"].as_array().cloned().unwrap_or_default() {
        if x["isTrashed"].as_bool() == Some(true) {
            continue;
        }
        let n = x["originalFileName"].as_str().unwrap_or("");
        if !n.eq_ignore_ascii_case(&name) {
            continue;
        }
        let d = duration_secs(x["duration"].as_str().unwrap_or(""));
        out.push(json!({
            "id": x["id"], "name": n, "duration": d,
            "date": x["localDateTime"].as_str().or(x["fileCreatedAt"].as_str()),
        }));
    }
    out.sort_by(|a, b| {
        (a["duration"].as_f64().unwrap_or(0.0) - duration)
            .abs()
            .total_cmp(&(b["duration"].as_f64().unwrap_or(0.0) - duration).abs())
    });
    Ok(out)
}

struct DlState {
    id: String,
    active: bool,
    name: String,
    total: u64,
    done: u64,
    canceled: bool,
    error: String,
}

static DL: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, DlState>>> =
    std::sync::OnceLock::new();

fn dl_lock() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, DlState>> {
    DL.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub fn download_cancel(id: &str) {
    let mut g = dl_lock();
    if id.is_empty() {
        for d in g.values_mut() {
            if d.active {
                d.canceled = true;
            }
        }
    } else if let Some(d) = g.get_mut(id) {
        if d.active {
            d.canceled = true;
        }
    }
}

pub fn download_status() -> Value {
    let g = dl_lock();
    let list: Vec<Value> = g
        .values()
        .filter(|d| d.active)
        .map(|d| json!({ "id": d.id, "name": d.name, "total": d.total, "done": d.done, "error": d.error }))
        .collect();
    json!({ "downloads": list })
}

fn dl_fail(id: &str, e: &str) {
    if let Some(d) = dl_lock().get_mut(id) {
        d.active = false;
        d.error = e.to_string();
    }
}

/// Saves the original file of an Immich asset to `to`, with progress in `download_status`.
pub fn download_original(creds: &Creds, id: &str, to: &std::path::Path) -> Result<(), String> {
    use std::io::Write;
    if !is_asset_id(id) {
        return Err("bad id".into());
    }
    if creds.url.is_empty() || creds.key.is_empty() {
        return Err("Immich is not set up".into());
    }
    let name = crate::util::file_name(&to.display().to_string());
    {
        let mut g = dl_lock();
        if g.get(id).map(|d| d.active).unwrap_or(false) {
            return Err("That video is already downloading.".into());
        }
        g.insert(
            id.to_string(),
            DlState {
                id: id.to_string(),
                active: true,
                name: name.clone(),
                total: 0,
                done: 0,
                canceled: false,
                error: String::new(),
            },
        );
    }
    let tmp = to.with_extension("part");
    let have = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
    let c = match Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(None)
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            let s = e.to_string();
            dl_fail(id, &s);
            return Err(s);
        }
    };
    let mut req = c
        .get(format!("{}/assets/{id}/original", base(&creds.url)))
        .header("x-api-key", &creds.key);
    if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let mut r = match req.send() {
        Ok(r) => r,
        Err(e) => {
            let s = err_text(e);
            dl_fail(id, &s);
            return Err(s);
        }
    };
    let code = r.status().as_u16();
    if code == 416 {
        // the partial file doesn't match the server's copy any more: start again from nothing
        let _ = std::fs::remove_file(&tmp);
        if let Some(d) = dl_lock().get_mut(id) {
            d.active = false;
        }
        return download_original(creds, id, to);
    }
    if !(200..300).contains(&code) {
        let msg = match code {
            403 => "The API key can't download originals. Give it the asset.download permission in Immich.".to_string(),
            401 => "The API key was rejected by Immich.".to_string(),
            _ => format!("Immich answered HTTP {code}"),
        };
        dl_fail(id, &msg);
        return Err(msg);
    }
    let resume = have > 0 && code == 206;
    let start = if resume { have } else { 0 };
    let total = if r.content_length().unwrap_or(0) > 0 { start + r.content_length().unwrap_or(0) } else { 0 };
    if let Some(d) = dl_lock().get_mut(id) {
        d.total = total;
        d.done = start;
        d.canceled = false;
    }
    let res = (|| -> Result<u64, String> {
        let mut f = if resume {
            std::fs::OpenOptions::new().append(true).open(&tmp)
        } else {
            std::fs::File::create(&tmp)
        }
        .map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = start;
        loop {
            if dl_lock().get(id).map(|d| d.canceled).unwrap_or(false) {
                return Err("Canceled".into());
            }
            let n = r.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            done += n as u64;
            if let Some(d) = dl_lock().get_mut(id) {
                d.done = done;
            }
        }
        f.flush().map_err(|e| e.to_string())?;
        Ok(done)
    })();
    match res {
        Ok(done) => match std::fs::rename(&tmp, to) {
            Ok(()) => {
                if let Some(d) = dl_lock().get_mut(id) {
                    d.active = false;
                    d.done = done;
                    if d.total == 0 {
                        d.total = done;
                    }
                }
                Ok(())
            }
            Err(e) => {
                let s = e.to_string();
                dl_fail(id, &s);
                Err(s)
            }
        },
        Err(e) => {
            // the partial file is kept so the next try can continue from it
            dl_fail(id, &e);
            Err(e)
        }
    }
}

/// Downloads an asset's original into the Downloaded folder so the editor can open it straight
/// away. The same asset is reused if it is already there.
pub fn download_to_work(id: &str, name: &str) -> Result<std::path::PathBuf, String> {
    let creds = crate::app::lock(&crate::app::st().creds).clone();
    if !is_asset_id(id) {
        return Err("bad id".into());
    }
    if creds.url.is_empty() || creds.key.is_empty() {
        return Err("Immich is not set up in Settings".into());
    }
    let clean: String = crate::util::file_name(name)
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 32 {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = if clean.trim().is_empty() { format!("{id}.mp4") } else { clean.trim().to_string() };
    let dir = crate::util::paths().downloads.join(id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let to = dir.join(&clean);
    if to.is_file() && std::fs::metadata(&to).map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(to);
    }
    download_original(&creds, id, &to)?;
    Ok(to)
}

/// Sets the `asset_id` from an upload for whichever transcript key is known now.
pub fn link_upload(out: &str, output: &str, out_name: &str, asset_id: &str) {
    if asset_id.is_empty() {
        return;
    }
    let mut key = out.to_string();
    if key.is_empty() {
        key = crate::shelf::find_out(output);
    }
    let name = if !out_name.is_empty() { out_name.to_string() } else { crate::util::file_name(output) };
    link_asset(&key, &name, asset_id);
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

/// Which Immich account this API key belongs to (needs `user.read`). Returns (id, name).
pub fn me(url: &str, key: &str) -> Result<(String, String), String> {
    if url.trim().is_empty() {
        return Err("Immich is not set up.".into());
    }
    if key.is_empty() {
        return Err("No Immich API key is saved.".into());
    }
    let c = client(Duration::from_secs(10))?;
    let creds = Creds { url: url.to_string(), key: key.to_string(), album: String::new() };
    let r = call(&c, &creds, "GET", "/users/me", None, true)
        .map_err(|e| format!("Couldn't reach Immich: {e}"))?;
    match r.code {
        200 => {
            let id = r.json["id"].as_str().unwrap_or("").trim().to_string();
            let name = r.json["name"].as_str().unwrap_or("").trim().to_string();
            if id.is_empty() {
                return Err("Immich didn't say which user the API key belongs to.".into());
            }
            Ok((id, name))
        }
        401 => Err("Immich rejected the API key.".into()),
        403 => Err("The Immich API key lacks the user.read permission.".into()),
        _ => Err(format!("Immich answered HTTP {}.", r.code)),
    }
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
    let view_ok = first.clone().and_then(|id| {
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
    // asset.download is checked on the original of the same video, asking for one byte only
    let download_ok = first.and_then(|id| {
        let r = c
            .get(format!("{}/assets/{id}/original", base(url)))
            .header("x-api-key", key)
            .header("Range", "bytes=0-0")
            .send()
            .ok()?;
        match r.status().as_u16() {
            200 | 206 => Some(true),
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
    lines.push(format!("{}  asset.download (downloading originals to edit or transcribe)", mark(download_ok)));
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
    let me_ok = match call(&c, &creds, "GET", "/users/me", None, true) {
        Ok(r) if r.code == 200 => Some(true),
        Ok(r) if r.code == 403 => Some(false),
        _ => None,
    };
    lines.push(format!(
        "{}  user.read (identifying which Immich account owns your clips)",
        mark(me_ok)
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
        || download_ok == Some(false)
        || me_ok == Some(false)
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

