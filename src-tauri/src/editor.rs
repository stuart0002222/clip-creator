//! The editor's background work: opening a recording, the lossless working copy, preview copies, saved sections.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use crate::extras;
use serde_json::{json, Value};

use crate::app::*;
use crate::media::*;
use crate::tools::*;
use crate::util::*;

// Editor jobs (one at a time: open a recording, make a preview copy)

pub fn set_phase(phase: &str, progress: f64) {
    let mut e = lock(&st().ed);
    e.phase = phase.into();
    e.progress = progress;
}

pub fn start_work(kind: &str, f: impl FnOnce() -> Result<Value, String> + Send + 'static) {
    {
        let mut e = lock(&st().ed);
        e.busy = true;
        e.kind = kind.into();
        e.phase = "Starting".into();
        e.progress = 0.0;
        e.error.clear();
        e.result = Value::Null;
    }
    let kind = kind.to_string();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        let mut e = lock(&st().ed);
        match r {
            Ok(Ok(v)) => e.result = v,
            Ok(Err(m)) => e.error = m,
            Err(_) => e.error = "The background task stopped unexpectedly".into(),
        }
        if kind == "open" {
            if e.skip_prep {
                // the editor was left while the recording was still being read
                stop_editor_prep(&mut e);
                e.preview_path = None;
                e.source_path = None;
            } else if !e.error.is_empty() {
                stop_editor_prep(&mut e);
            } else if let Some(src) = e.source_path.clone() {
                let has_audio = e.result["hasAudio"].as_bool().unwrap_or(false);
                extras::start_extras(&e.open_id.clone(), &src, e.duration, has_audio);
            }
            e.skip_prep = false;
        }
        e.busy = false;
    });
}

pub fn get_status() -> Value {
    let e = lock(&st().ed);
    let prep = match &e.prep {
        Some(p) => {
            let p = lock(p);
            json!({ "state": p.state, "phase": p.phase, "progress": (p.progress * 1000.0).round() / 1000.0, "error": p.error, "source": p.source })
        }
        None => json!({ "state": "none", "progress": 0, "error": "", "source": "" }),
    };
    json!({
        "busy": e.busy, "kind": e.kind, "phase": e.phase, "progress": (e.progress * 1000.0).round() / 1000.0,
        "error": e.error, "result": e.result, "prep": prep,
    })
}

pub fn open_job(path: String, id: String) -> Result<Value, String> {
    ffmpeg()?;
    ffprobe()?;
    if !Path::new(&path).is_file() {
        return Err(format!("File not found: {path}"));
    }
    set_phase("Reading recording", 0.0);
    let info = probe(&path)?;
    if info.duration <= 0.0 {
        return Err("Couldn't read the video length".into());
    }
    let v = info.video.clone().ok_or("No video track found")?;
    set_phase("Finding keyframes", 0.5);
    let k = source_keyframes(&path, &id, info.start)?;
    let rec = crate::naming::recording_stamp(&path, &crate::naming::rules());
    let is_mp4 = ext_lower(&path) == ".mp4";
    // without saved markers of its own, the editor shows the moments saved beside the clip
    let marks = read_json(&thumb_file(&format!("{id}.marks.json"))).unwrap_or_else(|_| {
        json!({ "segs": [], "markers": crate::moments::load(&path) })
    });
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    {
        let mut e = lock(&st().ed);
        e.open_id = id.clone();
        e.source_path = Some(path.clone());
        e.duration = info.duration;
        e.codec = v.codec.clone();
        e.preview_path = Some(path.clone());
        if is_mp4 {
            // an MP4 can be cut directly, no working copy needed
            e.prep = Some(Arc::new(Mutex::new(Prep {
                state: "done".into(),
                progress: 1.0,
                source: path.clone(),
                work_path: path.clone(),
                work_start: info.start,
                offset: 0.0,
                work_dur: info.duration,
                ..Default::default()
            })));
        }
    }
    Ok(json!({
        "kind": "open", "path": path, "name": file_name(&path), "ext": ext_lower(&path),
        "duration": info.duration, "keyframes": k.pts, "codec": v.codec, "audioTracks": info.audio_count,
        "date": date_str(&rec.date), "dateSource": rec.source,
        "dateLabel": crate::naming::source_label(rec.source), "dateCheck": rec.check(), "size": size,
        "needPrep": !is_mp4, "hasAudio": info.audio_count > 0, "taggedHdr": v.tagged_hdr(), "id": id, "marks": marks,
    }))
}

pub fn stop_prep_object(p: &PrepRef) {
    let mut g = lock(p);
    g.canceled = true;
    if let Some(pid) = g.pid.take() {
        kill_pid(pid);
    }
    if g.state == "done" && in_work_dir(&g.work_path) {
        let _ = std::fs::remove_file(&g.work_path);
    }
}

pub fn stop_editor_prep(e: &mut Editor) {
    if let Some(p) = e.prep.take() {
        let claimed = lock(&p).claimed;
        if !claimed {
            stop_prep_object(&p);
        }
    }
}

/// Starts the lossless MP4 working copy of an MKV straight away, alongside reading the recording.
pub fn start_editor_prep(e: &mut Editor, src: &str) {
    let p: PrepRef = Arc::new(Mutex::new(Prep {
        state: "running".into(),
        phase: "copy".into(),
        source: src.into(),
        ..Default::default()
    }));
    e.prep = Some(p.clone());
    std::thread::spawn(move || prep_thread(p));
}

pub fn make_work_copy(
    src: &str,
    work: &Path,
    hevc: bool,
    dur: f64,
    on_progress: &dyn Fn(f64),
    on_start: &dyn Fn(u32),
) -> Result<(), String> {
    let mut args: Vec<String> = [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-y",
        "-progress",
        "pipe:1",
        "-nostats",
        "-i",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    args.push(src.into());
    args.extend(
        ["-map", "0:v", "-map", "0:a?", "-c", "copy"]
            .iter()
            .map(|x| x.to_string()),
    );
    if hevc {
        args.extend(["-tag:v".to_string(), "hvc1".to_string()]);
    }
    args.extend([
        "-f".to_string(),
        "mp4".to_string(),
        work.display().to_string(),
    ]);
    let mut f = |l: &str| {
        if let Some(t) = progress_secs(l) {
            if dur > 0.0 {
                on_progress((t / dur).clamp(0.0, 1.0));
            }
        }
    };
    let r = run_tool(&ffmpeg()?, &args, Some(&mut f), Some(on_start))?;
    if r.code != 0 {
        let _ = std::fs::remove_file(work);
        return Err(format!("Couldn't make the lossless copy: {}", r.err));
    }
    Ok(())
}

pub fn prep_thread(p: PrepRef) {
    let mine = || !lock(&p).canceled;
    let src = lock(&p).source.clone();
    let work = paths().work_dir.join(format!(
        "work-{}-{}.mp4",
        std::process::id(),
        TOKENS.fetch_add(1, Ordering::SeqCst)
    ));
    let res: Result<(), String> = (|| {
        let info = probe(&src)?;
        if !mine() {
            return Ok(());
        }
        let hevc = info
            .video
            .as_ref()
            .map(|v| v.codec == "hevc")
            .unwrap_or(false);
        let pp = p.clone();
        let pp2 = p.clone();
        make_work_copy(
            &src,
            &work,
            hevc,
            info.duration,
            &move |x| lock(&pp).progress = x.min(0.99),
            &move |pid| {
                let mut g = lock(&pp2);
                g.pid = Some(pid);
                if g.canceled {
                    kill_pid(pid);
                }
            },
        )?;
        lock(&p).pid = None;
        if !mine() {
            let _ = std::fs::remove_file(&work);
            return Ok(());
        }
        let w = work.display().to_string();
        let wi = probe(&w)?;
        let off = copy_offset(&src, info.start, &w, wi.start);
        let mut g = lock(&p);
        if g.canceled {
            drop(g);
            let _ = std::fs::remove_file(&work);
            return Ok(());
        }
        g.work_start = wi.start;
        g.offset = off;
        g.work_dur = wi.duration;
        g.work_path = w;
        g.progress = 1.0;
        g.state = "done".into();
        Ok(())
    })();
    if let Err(e) = res {
        let mut g = lock(&p);
        if !g.canceled {
            g.state = "error".into();
            g.error = e;
        } else {
            let _ = std::fs::remove_file(&work);
        }
    }
}

pub fn proxy_job(src: String, dur: f64) -> Result<Value, String> {
    let ff = ffmpeg()?;
    let proxy = paths().work_dir.join(format!(
        "preview-{}-{}.mp4",
        std::process::id(),
        TOKENS.fetch_add(1, Ordering::SeqCst)
    ));
    set_phase("Making a preview copy (viewing only)", 0.0);
    let mut onl = |l: &str| {
        if let Some(t) = progress_secs(l) {
            if dur > 0.0 {
                lock(&st().ed).progress = (t / dur).clamp(0.0, 0.99);
            }
        }
    };
    let common: Vec<String> = [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-y",
        "-progress",
        "pipe:1",
        "-nostats",
        "-i",
        &src,
        "-map",
        "0:v:0",
        "-map",
        "0:a:0?",
        "-vf",
        "scale=-2:720",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    let mut a = common.clone();
    a.extend(
        [
            "-c:v", "h264_amf", "-quality", "speed", "-b:v", "4M", "-g", "30", "-f", "mp4",
        ]
        .iter()
        .map(|x| x.to_string()),
    );
    a.push(proxy.display().to_string());
    let mut r = run_tool(&ff, &a, Some(&mut onl), None)?;
    if r.code != 0 {
        set_phase("Making a preview copy (viewing only, slower method)", 0.0);
        let mut b = common.clone();
        b.extend(
            [
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "26",
                "-g",
                "30",
                "-f",
                "mp4",
            ]
            .iter()
            .map(|x| x.to_string()),
        );
        b.push(proxy.display().to_string());
        r = run_tool(&ff, &b, Some(&mut onl), None)?;
    }
    if r.code != 0 {
        return Err(format!("Couldn't make preview copy: {}", r.err));
    }
    let mut e = lock(&st().ed);
    if e.source_path.as_deref() == Some(src.as_str()) {
        e.preview_path = Some(proxy.display().to_string());
    }
    Ok(json!({ "kind": "proxy" }))
}

pub fn clear_previews() {
    if let Ok(rd) = std::fs::read_dir(&paths().work_dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if (n.starts_with("preview-") && n.ends_with(".mp4"))
                || (n.starts_with("audio-") && n.ends_with(".m4a"))
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

pub fn clear_work_dir() {
    if let Ok(rd) = std::fs::read_dir(&paths().work_dir) {
        for e in rd.flatten() {
            if e.path().is_file() {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

pub fn marks_save(b: &Value) {
    let (id, path, duration) = {
        let e = lock(&st().ed);
        (e.open_id.clone(), e.source_path.clone(), e.duration)
    };
    if id.is_empty() || b["id"].as_str() != Some(id.as_str()) {
        return;
    }
    let segs: Vec<Value> = arr(&b["segs"]).iter().filter(|x| x.is_object())
        .map(|x| json!({ "start": x["start"].as_f64().unwrap_or(0.0), "end": x["end"].as_f64().unwrap_or(0.0) })).collect();
    let markers: Vec<f64> = arr(&b["markers"])
        .iter()
        .filter_map(|x| x.as_f64())
        .collect();
    // suggested moments that were kept or dismissed, so they aren't suggested again
    let handled: Vec<f64> = arr(&b["handled"]).iter().filter_map(|x| x.as_f64()).collect();
    // [marker, where the loud part it was placed before ends], for the kept ones
    let kept: Vec<Value> = arr(&b["kept"])
        .iter()
        .filter(|x| x[0].is_number() && x[1].is_number())
        .map(|x| json!([x[0], x[1]]))
        .collect();
    let f = thumb_file(&format!("{id}.marks.json"));
    if segs.is_empty() && markers.is_empty() && handled.is_empty() {
        let _ = std::fs::remove_file(f);
    } else {
        let _ = std::fs::write(f, json!({ "segs": segs, "markers": markers, "handled": handled, "kept": kept }).to_string());
    }
    if let Some(p) = path {
        let _ = crate::moments::save(&p, duration, &markers);
    }
}

/// The markers on a recording: the editor's, or else the ones saved beside it.
pub fn markers_of(path: &str) -> Vec<f64> {
    file_id_of(path)
        .and_then(|id| read_json(&thumb_file(&format!("{id}.marks.json"))).ok())
        .map(|v| arr(&v["markers"]).iter().filter_map(|x| x.as_f64()).collect())
        .unwrap_or_else(|| crate::moments::load(path))
}
