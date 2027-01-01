//! The export / upload queue: jobs, the two lanes (export, upload), saving and showing it.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::app::*;
use crate::util::*;

#[derive(Default)]
pub struct Job {
    // saved
    pub id: String,
    pub kind: String,
    pub title: String,
    pub source: String,
    pub source_name: String,
    pub created: String,
    pub game: String,
    pub out_folder: String,
    pub replace: bool,
    pub upload: bool,
    pub remux: bool,
    pub segments: Vec<(f64, f64)>,
    /// The markers on the recording, in seconds from its start.
    pub moments: Vec<f64>,
    pub codec: String,
    pub file_id: String,
    pub sections: i64,
    pub length: f64,
    pub state: String, // queued | working | done | failed | canceled
    pub error: String,
    pub output: String,
    pub out_name: String,
    pub date: String,
    pub note: String,
    pub upload_state: String, // none | queued | uploading | done | failed | canceled
    pub uploaded: String,
    pub upload_error: String,
    /// false = "Immich only": the export goes to a temporary file that is deleted once
    /// Immich confirms the upload.
    pub local: bool,
    /// Immich's id for the uploaded file (for thumbnails, playing it and opening it there).
    pub asset_id: String,
    /// "Replace the original" with Immich only: the original goes to the Recycle Bin only
    /// after Immich has confirmed the upload.
    pub recycle_after: bool,
    /// Name to give the file in Immich when it's uploaded straight from the original.
    pub upload_name: String,
    /// "Fix washed-out HDR": "" (off), "sdr", "hdr" (lossless) or "both" (see hdrfix).
    pub fix: String,
    pub brightness: f64,
    /// With "both": the lossless HDR version that goes with `output`, and its Immich id.
    pub output2: String,
    pub asset_id2: String,
    /// Where its transcripts go ("" = it gets none).
    pub transcript: String,
    // while running
    /// Where `moments` are in the finished clip.
    pub clip_moments: Vec<f64>,
    /// The parts of the recording the finished clip is made of.
    pub pieces: Vec<(f64, f64)>,
    pub phase: String,
    pub progress: f64,
    pub pid: Option<u32>,
    pub prep: Option<PrepRef>,
    pub up_total: u64,
    /// Which of two files is being uploaded, e.g. "1 of 2".
    pub up_part: String,
    pub up_last_bytes: u64,
    pub up_last_time: Option<Instant>,
    pub up_speed: f64,
}

pub type JobRef = Arc<Mutex<Job>>;

/// Shared with the running export / upload: checked often, set from the window.
#[derive(Default)]
pub struct Flags {
    pub cancel: AtomicBool,
    pub upload_cancel: AtomicBool,
    pub up_sent: AtomicU64,
}

#[derive(Default)]
pub struct QueueState {
    pub jobs: Vec<(JobRef, Arc<Flags>)>,
    pub dirty: bool,
}

pub static NEXT: AtomicU64 = AtomicU64::new(1);

pub fn new_job() -> Job {
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    Job {
        id: format!("{:012x}", (t ^ (n << 40)) & 0xffff_ffff_ffff),
        created: now_str(),
        state: "queued".into(),
        upload_state: "none".into(),
        local: true,
        ..Default::default()
    }
}

pub fn snapshot() -> Vec<(JobRef, Arc<Flags>)> {
    lock(&st().q).jobs.clone()
}

pub fn find(id: &str) -> Option<(JobRef, Arc<Flags>)> {
    snapshot().into_iter().find(|(j, _)| lock(j).id == id)
}

pub fn mark_dirty() {
    lock(&st().q).dirty = true;
}

pub fn add(job: Job) -> String {
    let id = job.id.clone();
    let mut q = lock(&st().q);
    q.jobs
        .push((Arc::new(Mutex::new(job)), Arc::new(Flags::default())));
    q.dirty = true;
    id
}

pub fn remove(j: &JobRef) {
    if let Some(p) = lock(j).prep.take() {
        crate::editor::stop_prep_object(&p);
    }
    let mut q = lock(&st().q);
    q.jobs.retain(|(x, _)| !Arc::ptr_eq(x, j));
    q.dirty = true;
}

pub fn queued_sources() -> HashSet<String> {
    snapshot()
        .iter()
        .filter_map(|(j, _)| {
            let j = lock(j);
            if j.state == "queued" || j.state == "working" {
                Some(j.source.to_lowercase())
            } else {
                None
            }
        })
        .collect()
}

pub fn save() {
    let list: Vec<Value> = snapshot()
        .iter()
        .map(|(j, _)| {
            let j = lock(j);
            json!({
                "Id": j.id, "Kind": j.kind, "Title": j.title, "Source": j.source, "SourceName": j.source_name,
                "Created": j.created, "Game": j.game, "OutFolder": j.out_folder, "Replace": j.replace,
                "Upload": j.upload, "Remux": j.remux,
                "Segments": j.segments.iter().map(|(a, b)| json!({ "start": a, "end": b })).collect::<Vec<_>>(),
                "Moments": j.moments, "Codec": j.codec, "FileId": j.file_id, "Sections": j.sections, "Length": j.length,
                "State": j.state, "Error": j.error, "Output": j.output, "OutName": j.out_name, "Date": j.date,
                "Note": j.note, "UploadState": j.upload_state, "Uploaded": j.uploaded, "UploadError": j.upload_error,
                "Local": j.local, "AssetId": j.asset_id, "RecycleAfter": j.recycle_after, "UploadName": j.upload_name,
                "Fix": j.fix, "Brightness": j.brightness, "Output2": j.output2, "AssetId2": j.asset_id2,
                "Transcript": j.transcript,
            })
        })
        .collect();
    match write_atomic(
        &paths().queue,
        json!({ "jobs": list }).to_string().as_bytes(),
    ) {
        Ok(()) => lock(&st().q).dirty = false,
        // leave it dirty so the saver tries again shortly; the error goes in the log
        Err(e) => crate::util::log_error(&format!("couldn't save the queue: {e}")),
    }
}

pub fn load() {
    let Ok(v) = read_json(&paths().queue) else {
        return;
    };
    let mut q = lock(&st().q);
    for x in arr(&v["jobs"]) {
        let s = |k: &str| x[k].as_str().unwrap_or("").to_string();
        if s("Id").is_empty() {
            continue;
        }
        let mut j = Job {
            id: s("Id"),
            kind: s("Kind"),
            title: s("Title"),
            source: s("Source"),
            source_name: s("SourceName"),
            created: s("Created"),
            game: s("Game"),
            out_folder: s("OutFolder"),
            replace: x["Replace"].as_bool().unwrap_or(false),
            upload: x["Upload"].as_bool().unwrap_or(false),
            remux: x["Remux"].as_bool().unwrap_or(false),
            segments: arr(&x["Segments"])
                .iter()
                .map(|g| {
                    (
                        g["start"].as_f64().unwrap_or(0.0),
                        g["end"].as_f64().unwrap_or(0.0),
                    )
                })
                .collect(),
            moments: arr(&x["Moments"]).iter().filter_map(|m| m.as_f64()).collect(),
            codec: s("Codec"),
            file_id: s("FileId"),
            sections: x["Sections"].as_i64().unwrap_or(0),
            length: x["Length"].as_f64().unwrap_or(0.0),
            state: s("State"),
            error: s("Error"),
            output: s("Output"),
            out_name: s("OutName"),
            date: s("Date"),
            note: s("Note"),
            upload_state: s("UploadState"),
            uploaded: s("Uploaded"),
            upload_error: s("UploadError"),
            local: x["Local"].as_bool().unwrap_or(true),
            asset_id: s("AssetId"),
            recycle_after: x["RecycleAfter"].as_bool().unwrap_or(false),
            upload_name: s("UploadName"),
            fix: crate::hdrfix::clean_mode(&s("Fix")).into(),
            brightness: crate::hdrfix::clean_brightness(x["Brightness"].as_f64()),
            output2: s("Output2"),
            asset_id2: s("AssetId2"),
            transcript: s("Transcript"),
            ..Default::default()
        };
        // anything interrupted by closing the app starts again
        if j.state == "working" {
            j.state = "queued".into();
        }
        if j.state.is_empty() {
            j.state = "queued".into();
        }
        if j.upload_state == "uploading" {
            j.upload_state = "queued".into();
        }
        if j.upload_state.is_empty() {
            j.upload_state = "none".into();
        }
        q.jobs
            .push((Arc::new(Mutex::new(j)), Arc::new(Flags::default())));
    }
}

pub fn view() -> Value {
    let now = Instant::now();
    let mut out = vec![];
    for (jr, fl) in snapshot() {
        let mut j = lock(&jr);
        let (mut up_p, mut up_speed, mut up_eta) = (0.0f64, 0.0f64, -1i64);
        if j.upload_state == "uploading" && j.up_total > 0 {
            let bytes = fl.up_sent.load(Ordering::SeqCst);
            up_p = (bytes as f64 / j.up_total as f64).min(1.0);
            match j.up_last_time {
                Some(t) => {
                    let dt = now.duration_since(t).as_secs_f64();
                    if dt >= 0.4 {
                        let inst = bytes.saturating_sub(j.up_last_bytes) as f64 / dt;
                        j.up_speed = if j.up_speed > 0.0 {
                            0.7 * j.up_speed + 0.3 * inst
                        } else {
                            inst
                        };
                        j.up_last_bytes = bytes;
                        j.up_last_time = Some(now);
                    }
                }
                None => {
                    j.up_last_bytes = bytes;
                    j.up_last_time = Some(now);
                }
            }
            up_speed = j.up_speed;
            if up_speed > 1.0 {
                up_eta = (j.up_total.saturating_sub(bytes) as f64 / up_speed) as i64;
            }
        } else if j.upload_state == "done" {
            up_p = 1.0;
        }
        out.push(json!({
            "id": j.id, "kind": j.kind, "title": j.title, "outName": j.out_name, "output": j.output,
            "source": j.source, "sourceName": j.source_name, "created": j.created,
            "state": j.state, "phase": j.phase, "progress": (j.progress * 1000.0).round() / 1000.0, "error": j.error, "note": j.note,
            "sections": j.sections, "length": j.length, "replace": j.replace,
            "upload": j.upload, "uploadState": j.upload_state, "uploaded": j.uploaded, "uploadError": j.upload_error,
            "upProgress": (up_p * 10000.0).round() / 10000.0, "upSpeed": up_speed.round(), "upEta": up_eta, "upTotal": j.up_total,
            "local": j.local, "assetId": j.asset_id, "recycleAfter": j.recycle_after,
            "fix": j.fix, "upPart": j.up_part, "transcript": j.transcript,
            // with Immich only, the file only exists until the upload is confirmed
            "temp": in_pending_dir(&j.output) && Path::new(&j.output).is_file(),
        }));
    }
    let out_folder = lock(&st().cfg).output_folder.clone();
    json!({
        "jobs": out,
        "outputFree": if out_folder.is_empty() { -1 } else { free_space(&out_folder) },
        "tempFree": free_space(&paths().work_dir.display().to_string()),
        "pendingFree": free_space(&paths().pending_dir.display().to_string()),
        "outputFolder": out_folder,
    })
}

pub fn next_export() -> Option<(JobRef, Arc<Flags>)> {
    let q = lock(&st().q);
    for (j, f) in q.jobs.iter() {
        let mut g = lock(j);
        if g.state == "queued" {
            crate::bgprep::interrupt();
            g.state = "working".into();
            g.phase = "Starting".into();
            g.progress = 0.0;
            g.error.clear();
            f.cancel.store(false, Ordering::SeqCst);
            drop(g);
            let r = (j.clone(), f.clone());
            drop(q);
            mark_dirty();
            return Some(r);
        }
    }
    None
}

pub fn export_lane() {
    while !stopping() {
        let Some((jr, fl)) = next_export() else {
            std::thread::sleep(Duration::from_millis(400));
            continue;
        };
        let kind = lock(&jr).kind.clone();
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if kind == "clip" {
                crate::export::clip_job(&jr, &fl)
            } else {
                crate::export::whole_job(&jr, &fl)
            }
        }))
        .unwrap_or_else(|_| Err("The export stopped unexpectedly".into()));
        if res.is_ok() {
            // Before the upload may start: an Immich-only clip is deleted after it, so its sound
            // is copied out now. Whatever goes wrong here never affects the clip.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::transcribe::after_export(&jr)
            }));
            if kind == "clip" {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    crate::transcribe::drop_recording_transcript(&jr)
                }));
            }
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::moments::after_export(&jr)
            }));
        }
        let mut j = lock(&jr);
        j.phase.clear();
        j.pid = None;
        match res {
            Ok(()) => {
                j.progress = 1.0;
                if j.upload {
                    j.upload_state = "queued".into();
                }
                j.state = "done".into();
            }
            Err(msg) => {
                if stopping() {
                    j.state = "queued".into(); // app closing: carry on next time
                    j.error.clear();
                    j.progress = 0.0;
                } else if fl.cancel.load(Ordering::SeqCst) || msg == "Canceled" {
                    j.state = "canceled".into();
                    j.error.clear();
                } else {
                    j.state = "failed".into();
                    j.error = msg;
                }
            }
        }
        fl.cancel.store(false, Ordering::SeqCst);
        drop(j);
        mark_dirty();
    }
}

pub fn next_upload() -> Option<(JobRef, Arc<Flags>)> {
    let q = lock(&st().q);
    for (j, f) in q.jobs.iter() {
        let mut g = lock(j);
        if g.state == "done" && g.upload_state == "queued" {
            g.upload_state = "uploading".into();
            g.upload_error.clear();
            g.up_total = 0;
            g.up_part.clear();
            g.up_last_bytes = 0;
            g.up_last_time = None;
            g.up_speed = 0.0;
            f.upload_cancel.store(false, Ordering::SeqCst);
            f.up_sent.store(0, Ordering::SeqCst);
            drop(g);
            let r = (j.clone(), f.clone());
            drop(q);
            mark_dirty();
            return Some(r);
        }
    }
    None
}

pub fn upload_lane() {
    while !stopping() {
        let Some((jr, fl)) = next_upload() else {
            std::thread::sleep(Duration::from_millis(500));
            continue;
        };
        let res = (|| -> Result<crate::immich::Sent, String> {
            let c = lock(&st().creds).clone();
            if c.url.is_empty() || c.key.is_empty() {
                return Err(
                    "Immich is not set up. Add the server and API key in Settings, then retry."
                        .into(),
                );
            }
            let (output, date, source, name, second) = {
                let j = lock(&jr);
                (
                    j.output.clone(),
                    j.date.clone(),
                    j.source.clone(),
                    j.upload_name.clone(),
                    j.output2.clone(),
                )
            };
            if !Path::new(&output).is_file() {
                return Err(format!("The file is missing: {output}"));
            }
            let d = parse_date(&date).unwrap_or_else(|| chrono::Local::now().naive_local());
            let size = std::fs::metadata(&output).map(|m| m.len()).unwrap_or(0);
            lock(&jr).up_total = size;
            let name = if name.is_empty() {
                None
            } else {
                Some(name.as_str())
            };
            let r = if second.is_empty() {
                crate::immich::send(&output, name, &d, &c, Some(&fl))?
            } else {
                upload_pair(&jr, &fl, &output, &second, &d, &c)?
            };
            add_history(crate::app::map_of(&[
                ("action", json!("upload")),
                ("source", json!(source)),
                ("output", json!(output)),
                ("uploaded", json!(r.status)),
                ("asset", json!(r.asset_id)),
            ]));
            Ok(r)
        })();
        let mut j = lock(&jr);
        match res {
            Ok(r) => {
                j.uploaded = r.status;
                j.asset_id = r.asset_id.clone();
                j.upload_state = "done".into();
                if !r.warning.is_empty() {
                    j.note = r.warning;
                }
                let (transcript, output, upload_name, asset) = (j.transcript.clone(), j.output.clone(), j.upload_name.clone(), j.asset_id.clone());
                drop(j);
                crate::immich::link_upload(&transcript, &output, &upload_name, &asset);
                after_upload(&jr);
                j = lock(&jr);
            }
            Err(e) => {
                if stopping() {
                    j.upload_state = "queued".into();
                    j.upload_error.clear();
                } else if fl.upload_cancel.load(Ordering::SeqCst) {
                    j.upload_state = "canceled".into();
                    j.upload_error.clear();
                } else {
                    j.upload_state = "failed".into();
                    j.upload_error = e;
                }
            }
        }
        fl.upload_cancel.store(false, Ordering::SeqCst);
        drop(j);
        mark_dirty();
    }
}

/// "Keep both": uploads the SDR version and then the lossless HDR one, and stacks them so they
/// show as one video with the SDR version on top. It only succeeds once Immich has confirmed
/// both files, because that's what allows the original to go to the Recycle Bin.
fn upload_pair(
    jr: &JobRef,
    fl: &Arc<Flags>,
    sdr: &str,
    hdr: &str,
    date: &chrono::NaiveDateTime,
    creds: &Creds,
) -> Result<crate::immich::Sent, String> {
    if !Path::new(hdr).is_file() {
        return Err(format!("The file is missing: {hdr}"));
    }
    // only the SDR version goes in the album, so the clip isn't in there twice
    let no_album = Creds {
        album: String::new(),
        ..creds.clone()
    };
    let mut warnings = vec![];
    let mut status = String::new();
    let mut ids = {
        let j = lock(jr);
        [j.asset_id.clone(), j.asset_id2.clone()]
    };
    for (i, file) in [sdr, hdr].into_iter().enumerate() {
        if !ids[i].is_empty() {
            continue; // Immich confirmed this one before the upload was interrupted
        }
        {
            let mut j = lock(jr);
            j.up_part = format!("{} of 2", i + 1);
            j.up_total = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
            j.up_last_bytes = 0;
            j.up_last_time = None;
            fl.up_sent.store(0, Ordering::SeqCst);
        }
        let c = if i == 0 { creds } else { &no_album };
        let r = crate::immich::send(file, None, date, c, Some(fl))?;
        if r.asset_id.is_empty() {
            return Err("Immich didn't confirm the upload".into());
        }
        if !r.warning.is_empty() {
            warnings.push(r.warning);
        }
        if i == 0 {
            status = r.status;
            lock(jr).asset_id = r.asset_id.clone();
        } else {
            lock(jr).asset_id2 = r.asset_id.clone();
        }
        ids[i] = r.asset_id;
        mark_dirty();
    }
    {
        let (transcript, output, upload_name) = { let j = lock(jr); (j.transcript.clone(), j.output.clone(), j.upload_name.clone()) };
        crate::immich::link_upload(&transcript, &output, &upload_name, &ids[0]);
    }
    // both files are safely in Immich by now, so a stacking problem is only a warning
    if ids[0] != ids[1] {
        if let Err(e) = crate::immich::stack(creds, &ids) {
            warnings.push(format!("Both versions are in Immich, but not stacked: {e}"));
        }
    }
    Ok(crate::immich::Sent {
        status: if status.is_empty() {
            "uploaded".into()
        } else {
            status
        },
        asset_id: ids[0].clone(),
        warning: warnings.join(" · "),
    })
}

/// Immich has the file now: with Immich only, the temporary export is deleted, and the
/// original goes to the Recycle Bin if "Replace the original" was ticked.
fn after_upload(jr: &JobRef) {
    let (local, outputs, source, recycle) = {
        let j = lock(jr);
        (
            j.local,
            [j.output.clone(), j.output2.clone()],
            j.source.clone(),
            j.recycle_after,
        )
    };
    if local {
        return;
    }
    for f in outputs.iter().filter(|f| in_pending_dir(f)) {
        // one whose transcript still has to be checked stays a while, so it can be played
        if !crate::said::keep(f) {
            let _ = std::fs::remove_file(f);
        }
    }
    if recycle && Path::new(&source).is_file() {
        match crate::platform::recycle(Path::new(&source)) {
            Ok(()) => {
                lock(jr).recycle_after = false;
                crate::moments::recycle_with(&source);
            }
            Err(e) => lock(jr).note = format!("Couldn't move the original to the Recycle Bin: {e}"),
        }
    }
}

/// Deletes a job's temporary Immich-only export (when the job is removed before the upload).
pub fn drop_pending_file(jr: &JobRef) {
    let outs = {
        let j = lock(jr);
        [j.output.clone(), j.output2.clone()]
    };
    for f in outs.iter().filter(|f| in_pending_dir(f)) {
        let _ = std::fs::remove_file(f);
    }
}

/// Saves the queue whenever it changed (at most once a second).
pub fn saver() {
    while !stopping() {
        std::thread::sleep(Duration::from_millis(1000));
        if lock(&st().q).dirty {
            save();
        }
    }
}
