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
    date: &NaiveDateTime,
    creds: &Creds,
    with_device: bool,
    flags: Option<&Arc<Flags>>,
) -> Result<Resp, String> {
    let name = crate::util::file_name(file);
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

/// Uploads a file, then adds it to the album if one is set. Returns "uploaded" or "duplicate".
pub fn send(
    file: &str,
    date: &NaiveDateTime,
    creds: &Creds,
    flags: Option<&Arc<Flags>>,
) -> Result<String, String> {
    let mut r = send_file(file, date, creds, true, flags)?;
    // newer Immich versions may reject the old deviceAssetId/deviceId fields
    if r.code == 400 && (r.text.contains("deviceAssetId") || r.text.contains("deviceId")) {
        r = send_file(file, date, creds, false, flags)?;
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
    let album = creds.album.trim();
    if !album.is_empty() && !asset_id.is_empty() {
        let c = client(Duration::from_secs(60))?;
        let l = call(&c, creds, "GET", "/albums", None, true)?;
        if l.code != 200 {
            return Err(format!(
                "uploaded, but can't read albums ({}) - key needs album.read",
                error_of(&l)
            ));
        }
        let found = l.json.as_array().and_then(|a| {
            a.iter()
                .find(|x| x["albumName"].as_str() == Some(album))
                .cloned()
        });
        let album_id = match found {
            Some(a) => a["id"].as_str().unwrap_or("").to_string(),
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
                        "uploaded, but can't create album ({}) - key needs album.create",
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
                "uploaded, but adding to album failed ({}) - key needs albumAsset.create",
                error_of(&a)
            ));
        }
    }
    Ok(result.to_string())
}

pub fn test(url: &str, key: &str) -> Value {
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
    match call(&c, &creds, "GET", "/albums", None, true) {
        Err(e) => json!({ "ok": false, "msg": e }),
        Ok(a) if a.code == 401 => {
            json!({ "ok": false, "msg": "Server found, but the API key was rejected." })
        }
        Ok(a) if a.code == 403 => {
            json!({ "ok": true, "msg": "Connected. The key works (it has no album permissions, which is fine if Album is empty)." })
        }
        Ok(a) if a.code == 200 => json!({ "ok": true, "msg": "Connected. The key works." }),
        Ok(a) => json!({ "ok": false, "msg": format!("Unexpected answer: HTTP {}", a.code) }),
    }
}
