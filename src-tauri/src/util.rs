//! Small helpers: folders, JSON files, names, dates, file ids, moving files, history.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use chrono::{Local, NaiveDateTime};
use sha1::{Digest, Sha1};

pub struct Paths {
    /// Folder of the app's exe (ffmpeg.exe and ffprobe.exe live next to it).
    pub exe_dir: PathBuf,
    /// Thumbnails, keyframe lists, waveforms (shared with the earlier PowerShell version).
    pub thumb_dir: PathBuf,
    /// Temporary working copies.
    pub work_dir: PathBuf,
    /// Exports kept only until Immich confirms the upload ("Immich only"). Unlike work_dir,
    /// this is not cleared at startup, so a clip waiting to upload survives a restart.
    pub pending_dir: PathBuf,
    /// Immich-only clips whose transcript hasn't been checked yet.
    pub keep_dir: PathBuf,
    /// Videos downloaded from Immich, kept until the user deletes them (Library > Downloaded).
    pub downloads: PathBuf,
    /// Sound copied out of Immich-only clips, until it's transcribed. Also kept over restarts.
    pub sound_dir: PathBuf,
    pub settings: PathBuf,
    pub history: PathBuf,
    pub queue: PathBuf,
    pub transcripts: PathBuf,
}

pub static PATHS: OnceLock<Paths> = OnceLock::new();

pub fn paths() -> &'static Paths {
    PATHS.get_or_init(|| {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        let data_dir = std::env::var_os("CLIPCREATOR_DATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::config_dir()
                    .unwrap_or_else(|| exe_dir.clone())
                    .join("ClipCreator")
            });
        let local = std::env::var_os("CLIPCREATOR_CACHE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::data_local_dir()
                    .unwrap_or_else(|| exe_dir.clone())
                    .join("ClipCreator")
            });
        let thumb_dir = local.join("thumbs");
        let work_dir = std::env::temp_dir().join("ClipCreatorApp");
        let pending_dir = local.join("waiting-for-immich");
        let sound_dir = local.join("waiting-for-whisper");
        let keep_dir = local.join("waiting-to-be-checked");
        let downloads = local.join("downloads");
        for d in [&data_dir, &thumb_dir, &work_dir, &pending_dir, &sound_dir, &keep_dir, &downloads] {
            let _ = std::fs::create_dir_all(d);
        }
        Paths {
            settings: data_dir.join("ClipCreator.settings.json"),
            history: data_dir.join("ClipCreator.history.jsonl"),
            queue: data_dir.join("ClipCreator.queue.json"),
            transcripts: data_dir.join("ClipCreator.transcripts.json"),
            exe_dir,
            thumb_dir,
            pending_dir,
            sound_dir,
            keep_dir,
            downloads,
            work_dir,
        }
    })
}

pub fn thumb_file(name: &str) -> PathBuf {
    paths().thumb_dir.join(name)
}

pub fn in_work_dir(p: &str) -> bool {
    !p.is_empty() && Path::new(p).starts_with(&paths().work_dir)
}

/// A file the app made only to upload it (deleted once Immich has it).
pub fn in_pending_dir(p: &str) -> bool {
    !p.is_empty() && Path::new(p).starts_with(&paths().pending_dir)
}

pub fn s(x: impl Into<String>) -> String {
    x.into()
}

pub fn fmt6(x: f64) -> String {
    format!("{x:.6}")
}

pub fn fmt3(x: f64) -> String {
    format!("{x:.3}")
}

// JSON files (Windows PowerShell wrote some with a byte-order mark, and lists as {"value":[..]})

pub fn read_json(p: &Path) -> Result<Value, String> {
    let b = std::fs::read(p).map_err(|e| e.to_string())?;
    let t = String::from_utf8_lossy(&b);
    let t = t.trim_start_matches('\u{feff}');
    serde_json::from_str(t).map_err(|e| e.to_string())
}

pub fn arr(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(o) => match o.get("value") {
            Some(Value::Array(a)) => a.clone(),
            _ => vec![],
        },
        Value::Null => vec![],
        other => vec![other.clone()],
    }
}

pub fn write_atomic(p: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = p.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        // flush the bytes to disk before the rename, so a power cut can't leave a
        // truncated settings/queue file replacing the last good one
        f.sync_all()?;
    }
    std::fs::rename(&tmp, p)?;
    #[cfg(unix)]
    if let Some(dir) = p.parent() {
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

/// Writes an error to the log beside the app's data files (kept under ~2 MB) and to stderr
/// when there is one. Used for problems the window can't show (panics, failed decryption).
pub fn log_error(msg: &str) {
    let line = format!("{} {}\n", now_str(), msg);
    eprintln!("{}", line.trim_end());
    let Some(dir) = paths().settings.parent() else {
        return;
    };
    let p = dir.join("clip-creator.log");
    if let Ok(m) = std::fs::metadata(&p) {
        if m.len() > 2 * 1024 * 1024 {
            let _ = std::fs::rename(&p, dir.join("clip-creator.old.log"));
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        use std::io::Write;
        let _ = f.write_all(line.as_bytes());
    }
}

// Names, dates and files

pub fn clean_game_name(name: &str) -> String {
    name.chars()
        .filter(|c| {
            !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && (*c as u32) >= 32
        })
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn date_str(d: &NaiveDateTime) -> String {
    d.format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub fn parse_date(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").ok()
}

/// The moment a recording date (in the time zone set in Settings) stands for.
pub fn local_to_system(d: &NaiveDateTime) -> SystemTime {
    crate::naming::zoned(d, &crate::naming::zone()).into()
}

/// Sets a file's created and modified dates (the recording's date).
pub fn set_file_dates(path: &Path, d: &NaiveDateTime) -> std::io::Result<()> {
    let t = local_to_system(d);
    let f = std::fs::OpenOptions::new().write(true).open(path)?;
    #[allow(unused_mut)]
    let mut times = std::fs::FileTimes::new().set_modified(t).set_accessed(t);
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        times = times.set_created(t);
    }
    f.set_times(times)
}

pub fn unique_path(folder: &Path, file_name: &str) -> PathBuf {
    let p = Path::new(file_name);
    let base = p
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let ext = p
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    let mut cand = folder.join(file_name);
    let mut n = 1;
    while cand.exists() || PathBuf::from(format!("{}.partial", cand.display())).exists() {
        cand = folder.join(format!("{base}-{n}{ext}"));
        n += 1;
    }
    cand
}

/// Moves a file, also across drives.
pub fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("{} already exists", to.display()),
        ));
    }
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            std::fs::copy(from, to)?;
            std::fs::remove_file(from)
        }
    }
}

/// .NET ticks of a file's last-write time (UTC), as the PowerShell version used for ids.
pub fn ticks(t: SystemTime) -> i64 {
    let d = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    (d.as_secs() as i64) * 10_000_000 + (d.subsec_nanos() as i64) / 100 + 621_355_968_000_000_000
}

/// Short id of a recording (path + size + modified time), so its thumbnails stay valid.
pub fn file_id(path: &str, size: u64, ticks: i64) -> String {
    let mut h = Sha1::new();
    h.update(format!("{}|{}|{}", path.to_lowercase(), size, ticks).as_bytes());
    let d = h.finalize();
    d[..10].iter().map(|b| format!("{b:02x}")).collect()
}

pub fn file_id_of(path: &str) -> Option<String> {
    let m = std::fs::metadata(path).ok()?;
    Some(file_id(path, m.len(), ticks(m.modified().ok()?)))
}

pub fn now_str() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Files read for history: the rotated-out older file (if any), then the current one.
pub fn history_read_paths() -> Vec<PathBuf> {
    let cur = &paths().history;
    let old = cur.with_extension("old.jsonl");
    let mut v = Vec::new();
    if old.is_file() {
        v.push(old);
    }
    v.push(cur.clone());
    v
}

pub fn add_history(mut entry: serde_json::Map<String, Value>) {
    use std::io::Write;
    static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
    let _g = LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    entry.insert("time".into(), Value::String(now_str()));
    let p = paths().history.clone();
    // Keep the log from growing forever: after 5 MB move it aside. The previous file is
    // still read (see history_read_paths), so the library's counts and uploaded badges stay.
    const MAX: u64 = 5 * 1024 * 1024;
    if std::fs::metadata(&p).map(|m| m.len() > MAX).unwrap_or(false) {
        let _ = std::fs::rename(&p, p.with_extension("old.jsonl"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{}", Value::Object(entry));
    }
}

pub fn file_name(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// A path in one form for comparing: canonical where possible (Windows `\\?\` included),
/// lower-case so case doesn't matter.
pub fn path_key(p: &str) -> String {
    let p = Path::new(p);
    p.canonicalize()
        .unwrap_or_else(|_| p.to_path_buf())
        .display()
        .to_string()
        .to_lowercase()
}

/// Do two paths name the same file, even if one is canonical and the other isn't?
pub fn same_path(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || path_key(a) == path_key(b)
}

pub fn ext_lower(p: &str) -> String {
    Path::new(p)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default()
}

/// Free bytes on the drive of `path` (-1 if unknown, e.g. a network share).
pub fn free_space(path: &str) -> i64 {
    platform_free_space(path)
}

#[cfg(windows)]
pub fn platform_free_space(path: &str) -> i64 {
    match Path::new(path).components().next() {
        Some(std::path::Component::Prefix(pr)) => {
            let root = pr.as_os_str().to_string_lossy().to_string();
            if root.starts_with("\\\\") {
                return -1;
            }
            crate::platform::disk_free(&format!("{root}\\")).unwrap_or(-1)
        }
        _ => -1,
    }
}

#[cfg(not(windows))]
pub fn platform_free_space(path: &str) -> i64 {
    let out = std::process::Command::new("df")
        .args(["-k", "--output=avail", path])
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout)
            .lines()
            .nth(1)
            .and_then(|l| l.trim().parse::<i64>().ok())
            .map(|k| k * 1024)
            .unwrap_or(-1),
        Err(_) => -1,
    }
}
