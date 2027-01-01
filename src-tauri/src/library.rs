//! The library: listing recordings, their thumbnails and history, deleting cached files.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::app::*;
use crate::media::*;
use crate::tools::*;
use crate::util::*;

/// One 8-frame strip per recording (640x360 per frame), keyframes only so it is quick.
pub fn new_thumb(path: &str, id: &str) {
    let jpg = thumb_file(&format!("{id}.jpg"));
    if jpg.is_file() {
        return;
    }
    let res: Result<(), String> = (|| {
        let info = probe(path)?;
        let v = info.video.clone().ok_or("no video track")?;
        let meta = json!({ "duration": info.duration, "codec": v.codec, "width": v.width, "height": v.height, "audio": info.audio_count });
        let _ = std::fs::write(thumb_file(&format!("{id}.json")), meta.to_string());
        let times: Vec<f64> = (0..8)
            .map(|i| {
                if info.duration > 0.0 {
                    info.duration * (i as f64 + 0.5) / 8.0
                } else {
                    0.0
                }
            })
            .collect();
        let tmp = PathBuf::from(format!("{}.tmp.jpg", jpg.display()));
        let r = run_tool(
            &ffmpeg()?,
            &frame_grab_args(path, &times, 640, 360, &tmp, 4),
            None,
            None,
        )?;
        if r.code != 0 || !tmp.is_file() {
            return Err(format!("ffmpeg: {}", r.err));
        }
        std::fs::rename(&tmp, &jpg).map_err(|e| e.to_string())
    })();
    if let Err(e) = res {
        let _ = std::fs::write(thumb_file(&format!("{id}.err")), e);
    }
}

pub fn thumb_worker() {
    loop {
        let item = {
            let mut t = lock(&st().thumbs);
            loop {
                if stopping() {
                    return;
                }
                if let Some(i) = t.items.pop_front() {
                    break i;
                }
                t = st()
                    .thumbs_cv
                    .wait_timeout(t, std::time::Duration::from_millis(500))
                    .map(|(g, _)| g)
                    .unwrap_or_else(|e| e.into_inner().0);
            }
        };
        new_thumb(&item.0, &item.1);
        lock(&st().thumbs).pending.remove(&item.1);
    }
}

pub fn history_map() -> HashMap<String, (i64, bool, bool)> {
    let files = history_read_paths();
    let stamp = files
        .iter()
        .filter_map(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
        .max();
    let mut c = lock(&st().caches);
    if stamp.is_none() {
        return HashMap::new();
    }
    if c.hist_stamp == stamp {
        return c.hist.clone();
    }
    let mut map: HashMap<String, (i64, bool, bool)> = HashMap::new();
    for p in &files {
        if let Ok(t) = std::fs::read_to_string(p) {
            for line in t.lines() {
                let line = line.trim().trim_start_matches('\u{feff}');
                if line.is_empty() {
                    continue;
                }
                let Ok(e) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let key = e["source"].as_str().unwrap_or("").to_lowercase();
                if key.is_empty() {
                    continue;
                }
                let ent = map.entry(key).or_insert((0, false, false));
                match e["action"].as_str() {
                    Some("clip") => ent.0 += 1,
                    Some("whole") => ent.1 = true,
                    _ => {}
                }
                if matches!(e["uploaded"].as_str(), Some("uploaded") | Some("duplicate")) {
                    ent.2 = true;
                }
            }
        }
    }
    c.hist_stamp = stamp;
    c.hist = map.clone();
    map
}

pub fn file_list(folder: &str) -> Value {
    let hist = history_map();
    let in_queue = crate::queue::queued_sources();
    let mut files: Vec<(PathBuf, std::fs::Metadata)> = vec![];
    if let Ok(rd) = std::fs::read_dir(folder) {
        for e in rd.flatten() {
            let p = e.path();
            let ext = ext_lower(&p.display().to_string());
            if ext != ".mkv" && ext != ".mp4" {
                continue;
            }
            if let Ok(m) = e.metadata() {
                if m.is_file() {
                    files.push((p, m));
                }
            }
        }
    }
    files.sort_by(|a, b| b.1.modified().ok().cmp(&a.1.modified().ok()));
    files.truncate(500);
    let mut out = vec![];
    let mut pending = 0;
    let mut prep_left = 0;
    let mut dates_left = 0;
    let rules = crate::naming::rules();
    for (p, m) in files {
        let path = p.display().to_string();
        let tk = m.modified().map(ticks).unwrap_or(0);
        let ck = format!("{path}|{}|{tk}", m.len());
        let id = {
            let mut c = lock(&st().caches);
            c.ids
                .entry(ck)
                .or_insert_with(|| file_id(&path, m.len(), tk))
                .clone()
        };
        let ready = thumb_file(&format!("{id}.jpg")).is_file();
        let failed = !ready && thumb_file(&format!("{id}.err")).is_file();
        if !ready && !failed {
            pending += 1;
            let mut t = lock(&st().thumbs);
            if t.pending.insert(id.clone()) {
                t.items.push_back((path.clone(), id.clone()));
                st().thumbs_cv.notify_all();
            }
        }
        let meta = {
            let mut c = lock(&st().caches);
            match c.meta.get(&id) {
                Some(v) => Some(v.clone()),
                None => match read_json(&thumb_file(&format!("{id}.json"))) {
                    Ok(v) => {
                        c.meta.insert(id.clone(), v.clone());
                        Some(v)
                    }
                    Err(_) => None,
                },
            }
        };
        let h = hist
            .get(&path.to_lowercase())
            .cloned()
            .unwrap_or((0, false, false));
        let modified: chrono::DateTime<chrono::Local> =
            m.modified().unwrap_or(std::time::SystemTime::now()).into();
        let has_meta = meta.is_some();
        let mv = meta.unwrap_or(Value::Null);
        let prepared = has_meta && crate::bgprep::is_prepared(&id, mv["audio"].as_i64().unwrap_or(1) > 0);
        if !prepared && !failed && crate::bgprep::settled(&m) && !in_queue.contains(&path.to_lowercase()) {
            prep_left += 1;
        }
        let date_check = crate::naming::date_check_quick(&path, &rules);
        if date_check.is_none() {
            dates_left += 1;
        }
        // saved sections from the editor (cleared when the recording is clipped)
        let sections = read_json(&thumb_file(&format!("{id}.marks.json")))
            .map(|v| arr(&v["segs"]).len())
            .unwrap_or(0);
        out.push(json!({
            "id": id, "name": file_name(&path), "path": path, "size": m.len(), "ext": ext_lower(&path),
            "modified": modified.format("%d %b %Y, %H:%M").to_string(),
            "mtime": modified.timestamp_millis(),
            "thumb": ready, "thumbFailed": failed,
            "duration": mv["duration"].as_f64().unwrap_or(0.0), "codec": mv["codec"].as_str().unwrap_or(""),
            "height": mv["height"].as_i64().unwrap_or(0),
            "clips": h.0, "whole": h.1, "uploaded": h.2,
            "queued": in_queue.contains(&path.to_lowercase()),
            "prepared": prepared,
            "sections": sections,
            "dateCheck": date_check,
        }));
    }
    let prep_on = lock(&st().cfg).prep_bg;
    json!({ "folder": folder, "files": out, "pending": pending,
            "prepLeft": if prep_on { prep_left } else { 0 }, "prepNow": crate::bgprep::current(),
            "datesLeft": dates_left })
}

/// A light look at the recordings folder for Clipper. It only lists .mkv and .mp4 files with
/// their size and modified time, without touching thumbnails, history or background prep.
pub fn watch(folder: &str) -> Value {
    let mut files = vec![];
    if let Ok(rd) = std::fs::read_dir(folder) {
        for e in rd.flatten() {
            let p = e.path();
            let ext = ext_lower(&p.display().to_string());
            if ext != ".mkv" && ext != ".mp4" {
                continue;
            }
            if let Ok(m) = e.metadata() {
                if m.is_file() {
                    let mtime = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    files.push(json!({
                        "path": p.display().to_string(), "size": m.len(), "mtime": mtime,
                    }));
                }
            }
        }
    }
    json!({ "folder": folder, "files": files })
}

/// Removes everything cached for a recording (after it was deleted).
pub fn forget_cache(id: &str) {
    if id.is_empty() {
        return;
    }
    let prefix = format!("{id}.");
    if let Ok(rd) = std::fs::read_dir(&paths().thumb_dir) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let mut c = lock(&st().caches);
    c.meta.remove(id);
    c.ids.retain(|_, v| v != id);
}

/// Throws away a recording's previews so they are made again (keyframes, waveform and
/// saved sections are kept).
pub fn remake_previews(id: &str) {
    if id.is_empty() {
        return;
    }
    if let Ok(rd) = std::fs::read_dir(&paths().thumb_dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            let Some(rest) = n.strip_prefix(&format!("{id}.")) else {
                continue;
            };
            if rest == "jpg" || rest == "err" || rest == "json" || rest.starts_with("strip") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    lock(&st().caches).meta.remove(id);
    lock(&st().thumbs).pending.remove(id);
}

fn mtime_ms(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Exported clips that still exist: videos in the output folder plus clip/whole
/// outputs from the history. Read-only.
pub fn exports_in(folder: &str, history: &[PathBuf]) -> Vec<Value> {
    let mut found: Vec<(String, String, i64)> = vec![];
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut add = |path: String, mtime: i64| {
        let key = path.to_lowercase();
        if seen.contains_key(&key) {
            return;
        }
        seen.insert(key, ());
        found.push((path.clone(), file_name(&path), mtime));
    };
    if !folder.is_empty() {
        if let Ok(rd) = std::fs::read_dir(folder) {
            for e in rd.flatten() {
                let p = e.path();
                let path = p.display().to_string();
                let ext = ext_lower(&path);
                if ext != ".mkv" && ext != ".mp4" {
                    continue;
                }
                if let Ok(m) = e.metadata() {
                    if m.is_file() {
                        add(path, mtime_ms(&m));
                    }
                }
            }
        }
    }
    for hp in history {
        let Ok(t) = std::fs::read_to_string(hp) else {
            continue;
        };
        for line in t.lines() {
            let line = line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() {
                continue;
            }
            let Ok(e) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if !matches!(e["action"].as_str(), Some("clip") | Some("whole")) {
                continue;
            }
            let out = e["output"].as_str().unwrap_or("");
            if out.is_empty() {
                continue;
            }
            let ext = ext_lower(out);
            if ext != ".mkv" && ext != ".mp4" {
                continue;
            }
            if let Ok(m) = std::fs::metadata(out) {
                if m.is_file() {
                    add(out.to_string(), mtime_ms(&m));
                }
            }
        }
    }
    found.sort_by(|a, b| b.2.cmp(&a.2));
    found.truncate(5000);
    found
        .into_iter()
        .map(|(path, name, mtime)| json!({ "path": path, "name": name, "mtime": mtime }))
        .collect()
}

pub fn exports() -> Value {
    let folder = lock(&st().cfg).output_folder.clone();
    let history = history_read_paths();
    json!({ "items": exports_in(&folder, &history) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "clipcreator_exports_{}_{}_{}",
            tag,
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(p: &std::path::Path, secs: u64) {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        File::create(p).unwrap();
        let t = UNIX_EPOCH + Duration::from_secs(secs);
        File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    #[test]
    fn exports_lists_folder_and_history() {
        let root = temp_dir("all");
        let folder = root.join("out");
        let other = root.join("other");
        let hist = root.join("history.jsonl");
        std::fs::create_dir_all(&folder).unwrap();
        touch(&folder.join("a.mp4"), 1_700_000_100);
        touch(&folder.join("b.MKV"), 1_700_000_200);
        touch(&folder.join("notes.txt"), 1_700_000_900);
        touch(&folder.join("sub").join("nested.mp4"), 1_700_000_950);
        let missing = other.join("missing.mp4");
        let from_hist = other.join("from_hist.mp4");
        touch(&from_hist, 1_700_000_050);
        let ignored = other.join("ignored.mp4");
        touch(&ignored, 1_700_000_800);
        let lines = [
            json!({"action": "clip", "output": from_hist.display().to_string()}).to_string(),
            json!({"action": "whole", "output": missing.display().to_string()}).to_string(),
            "not json".to_string(),
            json!({"action": "delete", "output": ignored.display().to_string()}).to_string(),
        ];
        let mut text = String::from("\u{feff}");
        text.push_str(&lines.join("\n"));
        text.push('\n');
        std::fs::write(&hist, text).unwrap();

        let items = exports_in(&folder.display().to_string(), &[hist.clone()]);
        let names: Vec<String> = items
            .iter()
            .map(|v| v["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(names, vec!["b.MKV", "a.mp4", "from_hist.mp4"]);
        for v in &items {
            assert!(v["path"].is_string());
            assert!(v["mtime"].as_i64().unwrap() > 1_600_000_000_000);
        }
        let bad = exports_in(&folder.display().to_string(), &[root.join("nohistory.jsonl")]);
        assert_eq!(bad.len(), 2);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn exports_dedupes_case_insensitively() {
        let root = temp_dir("dedupe");
        let clip = root.join("clip.mp4");
        touch(&clip, 1_700_000_100);
        let hist = root.join("history.jsonl");
        let alt = root.join("CLIP.MP4");
        std::fs::write(
            &hist,
            json!({"action": "clip", "output": alt.display().to_string()}).to_string() + "\n",
        )
        .unwrap();
        let items = exports_in(&root.display().to_string(), &[hist]);
        assert_eq!(items.len(), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn exports_newest_first() {
        let root = temp_dir("order");
        touch(&root.join("old.mp4"), 1_700_000_000);
        touch(&root.join("mid.mkv"), 1_700_000_500);
        touch(&root.join("new.mp4"), 1_700_000_900);
        let items = exports_in(&root.display().to_string(), &[]);
        let names: Vec<&str> = items.iter().map(|v| v["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["new.mp4", "mid.mkv", "old.mp4"]);
        let mtimes: Vec<i64> = items.iter().map(|v| v["mtime"].as_i64().unwrap()).collect();
        assert!(mtimes.windows(2).all(|w| w[0] >= w[1]));
        assert_eq!(mtimes[2], 1_700_000_000_000);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn exports_empty_folder_no_history() {
        let items = exports_in("", &[]);
        assert!(items.is_empty());
    }

    #[test]
    fn watch_lists_only_video_files_with_size_and_time() {
        let root = temp_dir("watch");
        touch(&root.join("b.MKV"), 1_700_000_200);
        touch(&root.join("a.mp4"), 1_700_000_100);
        touch(&root.join("notes.txt"), 1_700_000_300);
        std::fs::create_dir_all(root.join("not-a-file.mp4")).unwrap();

        let v = watch(&root.display().to_string());
        let files = v["files"].as_array().unwrap();
        let mut names: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap().rsplit(['\\', '/']).next().unwrap()).collect();
        names.sort();
        assert_eq!(names, vec!["a.mp4", "b.MKV"]);
        let a = files.iter().find(|f| f["path"].as_str().unwrap().ends_with("a.mp4")).unwrap();
        assert_eq!(a["size"].as_u64(), Some(0));
        assert_eq!(a["mtime"].as_i64(), Some(1_700_000_100_000));
        let b = files.iter().find(|f| f["path"].as_str().unwrap().ends_with("b.MKV")).unwrap();
        assert_eq!(b["mtime"].as_i64(), Some(1_700_000_200_000));

        let missing = watch(&root.join("nope").display().to_string());
        assert!(missing["files"].as_array().unwrap().is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
