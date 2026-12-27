//! Getting recordings ready for the editor in the background: keyframes, timeline
//! thumbnails and the waveform are worked out ahead of time for every recording in the
//! library folder, so opening one is instant. They're kept with the library thumbnails
//! (%LOCALAPPDATA%\ClipCreator\thumbs), the same place the editor keeps them.
//!
//! It only runs while nothing else is: no export, no recording being opened, no working
//! copy being made, no library thumbnails still to do. Its ffmpeg runs at low priority and
//! is stopped the moment you open a recording or an export starts (that recording is
//! simply done again later).

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use crate::app::*;
use crate::extras::{compute_wave, new_strip};
use crate::media::*;
use crate::tools::*;
use crate::util::*;

/// Recordings changed in the last 2 minutes are left alone (OBS may still be writing them).
pub const SETTLE: Duration = Duration::from_secs(120);

static PID: AtomicU32 = AtomicU32::new(0);
static INTERRUPTED: AtomicBool = AtomicBool::new(false);
/// What's being prepared right now (file name), for the library's info line.
static CURRENT: Mutex<String> = Mutex::new(String::new());

pub fn current() -> String {
    CURRENT.lock().map(|c| c.clone()).unwrap_or_default()
}

/// Called for every ffmpeg / ffprobe started by the background worker.
pub fn started(pid: u32) {
    PID.store(pid, Ordering::SeqCst);
    if INTERRUPTED.load(Ordering::SeqCst) {
        kill_pid(pid);
    }
}

/// Stop whatever is being prepared right now (it's done again later).
pub fn interrupt() {
    INTERRUPTED.store(true, Ordering::SeqCst);
    let pid = PID.swap(0, Ordering::SeqCst);
    if pid != 0 {
        kill_pid(pid);
    }
}

/// Is everything for the editor already worked out for this recording?
/// `audio`: whether it has sound (no waveform needed otherwise).
pub fn is_prepared(id: &str, audio: bool) -> bool {
    let done = |s: &str| thumb_file(&format!("{id}.{s}")).is_file();
    done("prep.err") || (done("kf.json") && done("strip.json") && (!audio || done("wave")))
}

/// Old enough that it's not still being recorded.
pub fn settled(m: &std::fs::Metadata) -> bool {
    m.modified()
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map(|d| d >= SETTLE)
        .unwrap_or(true)
}

fn enabled() -> bool {
    lock(&st().cfg).prep_bg
}

/// Something else is working, so wait.
fn others_busy() -> bool {
    {
        let e = lock(&st().ed);
        if e.busy {
            return true;
        }
        if let Some(p) = &e.prep {
            if lock(p).state == "running" {
                return true;
            }
        }
    }
    {
        let x = lock(&st().extra);
        if x.strip_state == "running" || x.wave_state == "running" {
            return true;
        }
    }
    if !lock(&st().thumbs).items.is_empty() {
        return true;
    }
    crate::queue::snapshot()
        .iter()
        .any(|(j, _)| lock(j).state == "working")
}

/// The next recording in the library folder that still needs work (newest first).
fn next_item() -> Option<(String, String)> {
    let folder = lock(&st().cfg).source_folder.clone();
    let rd = std::fs::read_dir(&folder).ok()?;
    let mut files: Vec<(std::path::PathBuf, std::fs::Metadata)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let ext = ext_lower(&p.display().to_string());
            if ext != ".mkv" && ext != ".mp4" {
                return None;
            }
            let m = e.metadata().ok()?;
            m.is_file().then_some((p, m))
        })
        .collect();
    files.sort_by(|a, b| b.1.modified().ok().cmp(&a.1.modified().ok()));
    files.truncate(500);
    let queued = crate::queue::queued_sources();
    let open_id = lock(&st().ed).open_id.clone();
    for (p, m) in files {
        if !settled(&m) {
            continue;
        }
        let path = p.display().to_string();
        if queued.contains(&path.to_lowercase()) {
            continue;
        }
        let Ok(t) = m.modified() else { continue };
        let id = file_id(&path, m.len(), ticks(t));
        if id == open_id {
            continue;
        }
        // its library thumbnail first (that also says how long it is and if it has sound)
        let meta = read_json(&thumb_file(&format!("{id}.json"))).ok();
        let Some(meta) = meta else { continue };
        let audio = meta["audio"].as_i64().unwrap_or(1) > 0;
        if !is_prepared(&id, audio) {
            return Some((path, id));
        }
    }
    None
}

fn set_current(name: &str) {
    if let Ok(mut c) = CURRENT.lock() {
        *c = name.to_string();
    }
}

/// Works out whatever is still missing for one recording. Returns false if it was stopped.
fn prepare(path: &str, id: &str) -> bool {
    INTERRUPTED.store(false, Ordering::SeqCst);
    let stopped = || INTERRUPTED.load(Ordering::SeqCst) || stopping();
    let res: Result<(), String> = (|| {
        let info = probe(path)?;
        if stopped() {
            return Ok(());
        }
        source_keyframes(path, id, info.start)?;
        if stopped() {
            return Ok(());
        }
        if !thumb_file(&format!("{id}.strip.json")).is_file() {
            new_strip(path, id, info.duration)?;
        }
        if stopped() {
            return Ok(());
        }
        let wf = thumb_file(&format!("{id}.wave"));
        if info.audio_count > 0 && !wf.is_file() {
            let data = compute_wave(path, &mut |_| {}, &|_| {})?;
            if !stopped() {
                let _ = std::fs::write(&wf, &data);
            }
        }
        Ok(())
    })();
    PID.store(0, Ordering::SeqCst);
    if stopped() {
        return false;
    }
    if let Err(e) = res {
        // don't keep trying a recording that can't be read
        let _ = std::fs::write(thumb_file(&format!("{id}.prep.err")), e);
    }
    true
}

pub fn worker() {
    LOW_PRIORITY.with(|l| l.set(true));
    loop {
        // a short rest between recordings, a longer one when there's nothing to do
        let mut wait = Duration::from_secs(3);
        if !stopping() && enabled() && !others_busy() {
            if let Some((path, id)) = next_item() {
                if Path::new(&path).is_file() {
                    set_current(&file_name(&path));
                    prepare(&path, &id);
                    set_current("");
                }
                wait = Duration::from_millis(500);
            } else {
                wait = Duration::from_secs(10);
            }
        }
        let until = std::time::Instant::now() + wait;
        while std::time::Instant::now() < until {
            if stopping() {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}
