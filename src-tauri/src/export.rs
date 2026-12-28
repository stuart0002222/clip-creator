//! Exports: lossless clip cutting and joining, and whole-recording exports.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use chrono::NaiveDateTime;
use serde_json::json;

use crate::app::*;
use crate::media::*;
use crate::queue::*;
use crate::tools::*;
use crate::util::*;

pub fn go(fl: &Flags) -> Result<(), String> {
    if fl.cancel.load(Ordering::SeqCst) || stopping() {
        Err("Canceled".into())
    } else {
        Ok(())
    }
}

pub fn set(jr: &JobRef, phase: &str, progress: Option<f64>) {
    let mut j = lock(jr);
    if !phase.is_empty() {
        j.phase = phase.into();
    }
    if let Some(p) = progress {
        j.progress = p;
    }
}

/// Runs ffmpeg for a job: progress mapped into [from, from+span] of the job's bar, stoppable.
pub fn job_ffmpeg(
    jr: &JobRef,
    args: &[String],
    total: f64,
    from: f64,
    span: f64,
) -> Result<ToolOut, String> {
    let ff = ffmpeg()?;
    let jr2 = jr.clone();
    let mut on_line = |l: &str| {
        if let Some(t) = progress_secs(l) {
            if total > 0.0 {
                lock(jr).progress = from + span * (t / total).clamp(0.0, 1.0);
            }
        }
    };
    let on_start = move |pid: u32| lock(&jr2).pid = Some(pid);
    let r = run_tool(&ff, args, Some(&mut on_line), Some(&on_start));
    lock(jr).pid = None;
    r
}

pub fn sv(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

pub struct Work {
    path: String,
    start: f64,
    offset: f64,
    full: Option<Keyframes>,
}

/// The lossless MP4 to cut from: the editor's copy if the job took it over, otherwise its own.
pub fn job_work(jr: &JobRef, fl: &Flags) -> Result<Work, String> {
    let prep = lock(jr).prep.clone();
    if let Some(p) = prep {
        loop {
            let (state, prog) = {
                let g = lock(&p);
                (g.state.clone(), g.progress)
            };
            if state != "running" {
                break;
            }
            go(fl)?;
            set(
                jr,
                &format!("Waiting for the lossless copy ({:.0}%)", prog * 100.0),
                Some(0.3 * prog),
            );
            std::thread::sleep(Duration::from_millis(300));
        }
        go(fl)?;
        let g = lock(&p);
        if g.state == "done" && !g.work_path.is_empty() && Path::new(&g.work_path).is_file() {
            return Ok(Work {
                path: g.work_path.clone(),
                start: g.work_start,
                offset: g.offset,
                full: None,
            });
        }
    }
    let (src, id, codec) = {
        let j = lock(jr);
        (j.source.clone(), j.id.clone(), j.codec.clone())
    };
    let info = probe(&src)?;
    if ext_lower(&src) == ".mp4" {
        return Ok(Work {
            path: src,
            start: info.start,
            offset: 0.0,
            full: None,
        });
    }
    let work = paths().work_dir.join(format!("job-{id}.mp4"));
    set(jr, "Making a lossless copy to cut from", Some(0.0));
    let (jr1, jr2) = (jr.clone(), jr.clone());
    let dur = info.duration;
    let hevc = codec == "hevc"
        || info
            .video
            .as_ref()
            .map(|v| v.codec == "hevc")
            .unwrap_or(false);
    let r = crate::editor::make_work_copy(
        &src,
        &work,
        hevc,
        dur,
        &move |x| lock(&jr1).progress = 0.3 * x,
        &move |pid| lock(&jr2).pid = Some(pid),
    );
    lock(jr).pid = None;
    if go(fl).is_err() {
        let _ = std::fs::remove_file(&work);
        return Err("Canceled".into());
    }
    r?;
    let w = work.display().to_string();
    let wi = probe(&w)?;
    let off = copy_offset(&src, info.start, &w, wi.start);
    Ok(Work {
        path: w,
        start: wi.start,
        offset: off,
        full: None,
    })
}

/// Exact time and decode time of the working copy's keyframe that matches the original's
/// keyframe at `t`. Read directly from the copy; if that ever fails, the copy is scanned once.
pub fn work_kf(w: &mut Work, t: f64) -> Result<(f64, f64), String> {
    let target = t + w.offset;
    if let Some(k) = find_keyframe_at(&w.path, target, w.start) {
        return Ok(k);
    }
    if w.full.is_none() {
        w.full = Some(keyframes(&w.path, w.start)?);
    }
    let f = w.full.as_ref().unwrap();
    let mut best: Option<(usize, f64)> = None;
    for (i, p) in f.pts.iter().enumerate() {
        let d = (p - target).abs();
        if best.map_or(true, |(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    match best {
        Some((i, d)) if d <= 0.05 => Ok((f.pts[i], f.dts[i])),
        _ => Err(format!(
            "Couldn't find the keyframe at {t:.3}s in the lossless copy"
        )),
    }
}

/// Clip: cut sections (whole groups of frames), join them seamlessly, name, date, replace the
/// original. Nothing is re-encoded, unless "Fix washed-out HDR" makes an SDR version (then the
/// joined, still lossless clip is what gets converted).
pub fn clip_job(jr: &JobRef, fl: &Flags) -> Result<(), String> {
    let (src, file_id, out_folder, game, segs, codec, replace, title, date) = {
        let j = lock(jr);
        (
            j.source.clone(),
            j.file_id.clone(),
            j.out_folder.clone(),
            j.game.clone(),
            j.segments.clone(),
            j.codec.clone(),
            j.replace,
            j.title.clone(),
            j.date.clone(),
        )
    };
    if !Path::new(&src).is_file() {
        return Err(format!("The recording is missing: {src}"));
    }
    let (fix, brightness) = {
        let mut j = lock(jr);
        j.output2.clear();
        (j.fix.clone(), j.brightness)
    };
    let (to_sdr, keep_hdr) = (
        fix == "sdr" || fix == "both",
        fix == "hdr" || fix == "both",
    );
    let mut w = job_work(jr, fl)?;
    type Made = (PathBuf, Option<PathBuf>, f64, usize, NaiveDateTime);
    let result = (|| -> Result<Made, String> {
        go(fl)?;
        // sections were placed on the original's keyframes
        set(jr, "Reading keyframes", None);
        let sinfo = probe(&src)?;
        let video = sinfo.video.clone().ok_or("No video track found")?;
        if !fix.is_empty() && video.tagged_hdr() {
            return Err("This recording is already marked as HDR, so it doesn't need the fix. Export it with \"Fix washed-out HDR\" off.".into());
        }
        let relabel = if keep_hdr {
            crate::hdrfix::relabel_args(&video)?
        } else {
            vec![]
        };
        // the SDR conversion takes most of the time, so it gets most of the progress bar
        let (cut, join) = if to_sdr { (0.05, 0.05) } else { (0.35, 0.3) };
        let kfs = source_keyframes(&src, &file_id, sinfo.start)?.pts;
        let file_dur = sinfo.duration;
        go(fl)?;

        // Start back to the keyframe at or before it, end forward to the next keyframe (or the
        // end of the file). Overlapping sections are merged.
        let tol = 0.01;
        let mut segs = segs.clone();
        segs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        struct C {
            si: usize,
            ei: Option<usize>,
            end_pts: f64,
        }
        let mut clean: Vec<C> = vec![];
        for (st_, en) in segs {
            let mut si = 0;
            for (i, k) in kfs.iter().enumerate() {
                if *k <= st_ + tol {
                    si = i;
                } else {
                    break;
                }
            }
            let ei = (si + 1..kfs.len()).find(|&i| kfs[i] >= en - tol);
            let end_pts = ei.map(|i| kfs[i]).unwrap_or(file_dur);
            if let Some(last) = clean.last_mut() {
                if kfs[si] < last.end_pts - 0.0005 {
                    if end_pts > last.end_pts {
                        last.end_pts = end_pts;
                        last.ei = ei;
                    }
                    continue;
                }
            }
            clean.push(C { si, ei, end_pts });
        }
        if clean.is_empty() {
            return Err("No sections to export".into());
        }
        let total: f64 = clean.iter().map(|c| c.end_pts - kfs[c.si]).sum();
        let pieces: Vec<(f64, f64)> = clean.iter().map(|c| (kfs[c.si], c.end_pts)).collect();
        {
            let mut j = lock(jr);
            j.clip_moments = crate::moments::onto_clip(&j.moments, &pieces);
            j.pieces = pieces;
        }

        let out = PathBuf::from(&out_folder);
        std::fs::create_dir_all(&out)
            .map_err(|e| format!("Can't create the output folder: {e}"))?;
        let (rec_date, name) = job_name(&src, &game, &title, &date, ".mp4");
        let dest = unique_path(&out, &name);
        let partial = PathBuf::from(format!("{}.partial", dest.display()));
        // "both": the lossless HDR version is saved next to it, as "... (HDR).mp4"
        let dest2 = (fix == "both").then(|| {
            let stem = dest
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            unique_path(&out, &format!("{stem} (HDR).mp4"))
        });
        let tmp = out.join(format!(".clipcreator-tmp-{}", lock(jr).id));
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        hide(&tmp);
        let r = (|| -> Result<(), String> {
            let mut done_dur = 0.0;
            let mut list = String::from("ffconcat version 1.0\n");
            let n = clean.len();
            for (i, c) in clean.iter().enumerate() {
                go(fl)?;
                set(jr, &format!("Cutting section {} of {n}", i + 1), None);
                let seg = tmp.join(format!("seg{i:03}.mkv"));
                let ka = work_kf(&mut w, kfs[c.si])?;
                let kb = match c.ei {
                    Some(e) => Some(work_kf(&mut w, kfs[e])?),
                    None => None,
                };
                go(fl)?;
                let ss = ka.0 + 0.005;
                let mut a = sv(&[
                    "-hide_banner",
                    "-nostdin",
                    "-loglevel",
                    "error",
                    "-y",
                    "-progress",
                    "pipe:1",
                    "-nostats",
                    "-ss",
                ]);
                a.push(fmt6(ss));
                a.push("-i".into());
                a.push(w.path.clone());
                if let Some(b) = kb {
                    // stop just before the next keyframe is decoded (ffmpeg's -t counts decode time)
                    let tv = b.1 - ss - 0.003;
                    if tv <= 0.01 {
                        return Err(format!("Section {} is too short to cut", i + 1));
                    }
                    a.push("-t".into());
                    a.push(fmt6(tv));
                }
                a.extend(sv(&[
                    "-map",
                    "0:v",
                    "-map",
                    "0:a?",
                    "-c",
                    "copy",
                    "-avoid_negative_ts",
                    "make_zero",
                    "-f",
                    "matroska",
                ]));
                a.push(seg.display().to_string());
                let seg_len = c.end_pts - kfs[c.si];
                let base = done_dur;
                let ff = ffmpeg()?;
                let jr2 = jr.clone();
                let mut onl = |l: &str| {
                    if let Some(t) = progress_secs(l) {
                        lock(jr).progress =
                            0.3 + cut * ((base + seg_len.min(t.max(0.0))) / total).min(1.0);
                    }
                };
                let ons = move |pid: u32| lock(&jr2).pid = Some(pid);
                let rr = run_tool(&ff, &a, Some(&mut onl), Some(&ons))?;
                lock(jr).pid = None;
                go(fl)?;
                if rr.code != 0 {
                    return Err(format!("Cutting section {} failed: {}", i + 1, rr.err));
                }
                done_dur += seg_len;
                // Each section's video starts at its own small offset. Telling the joiner where it
                // starts and exactly how long it lasts makes every join seamless.
                list.push_str(&format!(
                    "file 'seg{i:03}.mkv'\ninpoint {}\n",
                    fmt6(video_start(&seg.display().to_string()))
                ));
                if let Some(b) = kb {
                    list.push_str(&format!("duration {}\n", fmt6(b.0 - ka.0)));
                }
            }
            let list_file = tmp.join("list.ffconcat");
            std::fs::write(&list_file, list).map_err(|e| e.to_string())?;
            set(jr, "Joining sections", None);
            let mut a = sv(&[
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-progress",
                "pipe:1",
                "-nostats",
                "-f",
                "concat",
                "-safe",
                "0",
                "-i",
            ]);
            a.push(list_file.display().to_string());
            a.extend(sv(&["-map", "0", "-c", "copy"]));
            if codec == "hevc" {
                a.extend(sv(&["-tag:v", "hvc1"]));
            }
            a.extend(relabel.iter().cloned());
            a.extend(crate::tracks::keep_names(&sinfo.audio));
            let joined = if to_sdr {
                tmp.join("joined.mp4")
            } else {
                partial.clone()
            };
            a.extend(sv(&["-movflags", "+faststart", "-f", "mp4"]));
            a.push(joined.display().to_string());
            let rr = job_ffmpeg(jr, &a, total, 0.3 + cut, join)?;
            go(fl)?;
            if rr.code != 0 {
                return Err(format!("Joining sections failed: {}", rr.err));
            }
            let check = |p: &Path, what: &str| -> Result<(), String> {
                let d = probe(&p.display().to_string())?.duration;
                if d < total * 0.9 {
                    return Err(format!("The {what} file is shorter than expected ({d:.1}s vs {total:.1}s), so nothing was replaced."));
                }
                Ok(())
            };
            check(&joined, "joined")?;
            if to_sdr {
                let from = 0.3 + cut + join;
                crate::hdrfix::convert(
                    jr,
                    fl,
                    &joined.display().to_string(),
                    &partial.display().to_string(),
                    &video,
                    brightness,
                    total,
                    from,
                    0.97 - from,
                )?;
                check(&partial, "converted")?;
            }
            if let Some(d2) = &dest2 {
                // same drive (the temporary folder is inside the output folder), so this is instant
                std::fs::rename(&joined, d2).map_err(|e| e.to_string())?;
                let _ = set_file_dates(d2, &rec_date);
            }
            std::fs::rename(&partial, &dest).map_err(|e| e.to_string())?;
            let _ = set_file_dates(&dest, &rec_date);
            Ok(())
        })();
        if r.is_err() {
            let _ = std::fs::remove_file(&partial);
            if let Some(d2) = &dest2 {
                let _ = std::fs::remove_file(d2);
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
        r?;
        Ok((dest, dest2, total, clean.len(), rec_date))
    })();
    // the working copy is no longer needed (only files in the app's temp folder are deleted)
    if in_work_dir(&w.path) {
        let _ = std::fs::remove_file(&w.path);
    }
    lock(jr).prep = None;
    let (dest, dest2, total, sections, rec_date) = result?;

    let mut replaced = false;
    let local = lock(jr).local;
    if replace && !local {
        // Immich only: the original stays until Immich has the clip (see queue::after_upload)
        lock(jr).recycle_after = true;
    } else if replace {
        set(jr, "Sending the original to the Recycle Bin", None);
        match crate::platform::recycle(Path::new(&src)) {
            Ok(()) => {
                replaced = true;
                crate::moments::recycle_with(&src);
            }
            Err(e) => lock(jr).note = format!("Couldn't move the original to the Recycle Bin: {e}"),
        }
    }
    if !file_id.is_empty() {
        let _ = std::fs::remove_file(thumb_file(&format!("{file_id}.marks.json")));
    }
    {
        let mut j = lock(jr);
        j.output = dest.display().to_string();
        j.out_name = file_name(&j.output);
        j.output2 = dest2.map(|d| d.display().to_string()).unwrap_or_default();
        j.length = total;
        j.sections = sections as i64;
        j.date = date_str(&rec_date);
    }
    add_history(crate::app::map_of(&[
        ("action", json!("clip")),
        ("source", json!(src)),
        ("output", json!(dest.display().to_string())),
        ("sections", json!(sections)),
        ("fix", json!(fix)),
        ("length", json!(total)),
        ("replaced", json!(replaced)),
    ]));
    Ok(())
}

pub fn hide(p: &Path) {
    #[cfg(windows)]
    {
        let _ = crate::tools::hidden_command(Path::new("attrib.exe"))
            .arg("+h")
            .arg(p)
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = p;
    }
}

/// Whole recording: name, optional lossless .mkv -> .mp4, copy or replace, dates.
pub fn whole_job(jr: &JobRef, fl: &Flags) -> Result<(), String> {
    let (src, out_folder, game, remux_opt, replace, title, date, local) = {
        let j = lock(jr);
        (
            j.source.clone(),
            j.out_folder.clone(),
            j.game.clone(),
            j.remux,
            j.replace,
            j.title.clone(),
            j.date.clone(),
            j.local,
        )
    };
    if !Path::new(&src).is_file() {
        return Err(format!("file not found: {src}"));
    }
    let will_remux = remux_opt && ext_lower(&src) == ".mkv";
    if !local && !will_remux {
        // Immich only, nothing to convert: the original is uploaded as it is, under its new
        // name. No copy is made. "Replace" sends it to the Recycle Bin after the upload.
        let ext = Path::new(&src)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let (rec_date, name) = job_name(&src, &game, &title, &date, &ext);
        let mut j = lock(jr);
        j.output = src.clone();
        j.out_name = name.clone();
        j.upload_name = name;
        j.date = date_str(&rec_date);
        j.recycle_after = replace;
        return Ok(());
    }
    std::fs::create_dir_all(&out_folder)
        .map_err(|e| format!("Can't create the output folder: {e}"))?;
    let ext = Path::new(&src)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let remux = remux_opt && ext.to_lowercase() == ".mkv";
    let new_ext = if remux {
        ".mp4".to_string()
    } else {
        ext.clone()
    };
    let (rec_date, name) = job_name(&src, &game, &title, &date, &new_ext);
    let dest = unique_path(Path::new(&out_folder), &name);
    if remux {
        set(jr, "Converting to .mp4 (lossless)", None);
        let info = probe(&src)?;
        let partial = PathBuf::from(format!("{}.partial", dest.display()));
        let mut a = sv(&[
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-y",
            "-progress",
            "pipe:1",
            "-nostats",
            "-i",
        ]);
        a.push(src.clone());
        a.extend(sv(&[
            "-map",
            "0:v",
            "-map",
            "0:a?",
            "-c",
            "copy",
            "-map_metadata",
            "0",
        ]));
        a.extend(crate::tracks::keep_names(&info.audio));
        if info
            .video
            .as_ref()
            .map(|v| v.codec == "hevc")
            .unwrap_or(false)
        {
            a.extend(sv(&["-tag:v", "hvc1"]));
        }
        a.extend(sv(&["-movflags", "+faststart", "-f", "mp4"]));
        a.push(partial.display().to_string());
        let r = job_ffmpeg(jr, &a, info.duration, 0.0, 0.95);
        if go(fl).is_err() {
            let _ = std::fs::remove_file(&partial);
            return Err("Canceled".into());
        }
        let r = r?;
        if r.code != 0 {
            let _ = std::fs::remove_file(&partial);
            return Err(format!("remux failed: {}", r.err));
        }
        let out_dur = probe(&partial.display().to_string())
            .map(|p| p.duration)
            .unwrap_or(0.0);
        if info.duration > 0.0 && out_dur < info.duration * 0.98 {
            let _ = std::fs::remove_file(&partial);
            return Err(
                "the .mp4 came out shorter than the original, so nothing was changed".into(),
            );
        }
        std::fs::rename(&partial, &dest).map_err(|e| e.to_string())?;
        if replace && !local {
            lock(jr).recycle_after = true;
        } else if replace {
            if let Err(e) = crate::platform::recycle(Path::new(&src)) {
                lock(jr).note = format!("original not moved to the Recycle Bin: {e}");
            }
            crate::moments::recycle_with(&src);
        }
    } else if replace {
        set(jr, "Moving", None);
        move_file(Path::new(&src), &dest).map_err(|e| e.to_string())?;
        crate::moments::recycle_with(&src);
    } else {
        set(jr, "Copying", None);
        std::fs::copy(&src, &dest).map_err(|e| e.to_string())?;
    }
    let _ = set_file_dates(&dest, &rec_date);
    {
        let mut j = lock(jr);
        j.output = dest.display().to_string();
        j.out_name = file_name(&j.output);
        j.date = date_str(&rec_date);
    }
    add_history(crate::app::map_of(&[
        ("action", json!("whole")),
        ("source", json!(src)),
        ("output", json!(dest.display().to_string())),
        ("remuxed", json!(remux)),
        ("replaced", json!(replace)),
    ]));
    Ok(())
}

/// The date and name chosen when the job was queued. Jobs queued by an earlier version have
/// no date yet, so theirs is worked out now.
fn job_name(src: &str, game: &str, title: &str, date: &str, ext: &str) -> (NaiveDateTime, String) {
    if let Some(d) = parse_date(date).filter(|_| !title.is_empty()) {
        return (d, title.to_string());
    }
    let r = crate::naming::rules();
    let rec = crate::naming::recording_stamp(src, &r);
    let name = crate::naming::render_name(&r.template, game, &rec.date, src, ext);
    (rec.date, name)
}
