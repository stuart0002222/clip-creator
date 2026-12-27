//! Timeline thumbnails, the waveform and separate audio tracks for the open recording.

use std::path::Path;
use std::sync::atomic::Ordering;

use serde_json::{json, Value};

use crate::app::*;
use crate::media::*;
use crate::tools::*;
use crate::util::*;

pub fn stop_extras() {
    let mut x = lock(&st().extra);
    x.token = TOKENS.fetch_add(1, Ordering::SeqCst);
    x.id.clear();
    x.strip_state = "none".into();
    x.strip_n = 0;
    x.wave_state = "none".into();
    x.wave.clear();
    x.error.clear();
    x.tracks.clear();
    if let Some(pid) = x.pid.take() {
        kill_pid(pid);
    }
    if let Some(pid) = x.tracks_pid.take() {
        kill_pid(pid);
    }
}

pub fn start_extras(id: &str, src: &str, dur: f64, has_audio: bool) {
    let token = TOKENS.fetch_add(1, Ordering::SeqCst);
    {
        let mut x = lock(&st().extra);
        x.token = token;
        x.id = id.into();
        x.strip_state = "running".into();
        x.strip_n = 0;
        x.wave_state = if has_audio {
            "waiting".into()
        } else {
            "none".into()
        };
        x.wave.clear();
        x.error.clear();
    }
    let (id, src) = (id.to_string(), src.to_string());
    let (id2, src2) = (id.clone(), src.clone());
    std::thread::spawn(move || extras_thread(token, id, src, dur, has_audio));
    if has_audio {
        std::thread::spawn(move || tracks_thread(token, id2, src2));
    }
}

/// Copies audio tracks 2, 3, ... into their own small files (one read of the recording),
/// so any of them can be listened to in step with the video.
pub fn tracks_thread(token: u64, id: String, src: String) {
    let Ok(info) = probe(&src) else { return };
    let mut tracks: Vec<Track> = info
        .audio
        .iter()
        .enumerate()
        .map(|(i, (_, title))| Track {
            index: i,
            title: if title.is_empty() {
                String::new()
            } else {
                title.clone()
            },
            state: if i == 0 {
                "done".into()
            } else {
                "running".into()
            },
            path: String::new(),
            wave_state: if i == 0 { "none" } else { "waiting" }.into(),
            wave: vec![],
        })
        .collect();
    {
        let mut x = lock(&st().extra);
        if x.token != token {
            return;
        }
        x.tracks = tracks.clone();
    }
    if tracks.len() < 2 {
        return;
    }
    let ff = match ffmpeg() {
        Ok(f) => f,
        Err(_) => return,
    };
    let mut a: Vec<String> = [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-y",
        "-i",
        &src,
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    for (i, (codec, _)) in info.audio.iter().enumerate().skip(1) {
        let out = paths()
            .work_dir
            .join(format!("audio-{}-{id}-{i}.m4a", std::process::id()));
        a.extend([
            "-map".to_string(),
            format!("0:a:{i}"),
            "-vn".to_string(),
            "-sn".to_string(),
            "-dn".to_string(),
        ]);
        if codec == "aac" {
            a.extend(["-c:a".to_string(), "copy".to_string()]);
        } else {
            a.extend([
                "-c:a".to_string(),
                "aac".to_string(),
                "-b:a".to_string(),
                "192k".to_string(),
            ]);
        }
        a.extend([
            "-movflags".to_string(),
            "+faststart".to_string(),
            "-f".to_string(),
            "mp4".to_string(),
        ]);
        a.push(out.display().to_string());
        tracks[i].path = out.display().to_string();
    }
    let start = |pid: u32| {
        let mut x = lock(&st().extra);
        if x.token == token {
            x.tracks_pid = Some(pid);
        } else {
            kill_pid(pid);
        }
    };
    let r = run_tool(&ff, &a, None, Some(&start));
    let ok = matches!(&r, Ok(o) if o.code == 0);
    for t in tracks.iter_mut().skip(1) {
        t.state = if ok && Path::new(&t.path).is_file() {
            "done".into()
        } else {
            t.wave_state = "error".into();
            "error".into()
        };
    }
    let mut x = lock(&st().extra);
    if x.token != token {
        for t in &tracks {
            if !t.path.is_empty() {
                let _ = std::fs::remove_file(&t.path);
            }
        }
        return;
    }
    x.tracks_pid = None;
    x.tracks = tracks.clone();
    drop(x);
    for t in tracks.iter().skip(1).filter(|t| t.state == "done") {
        if !track_wave(token, &id, t, &start) {
            return;
        }
    }
}

/// The waveform of a track other than the first, made from its own small file (kept, like
/// the first track's). Returns false once another recording has been opened.
fn track_wave(token: u64, id: &str, t: &Track, on_start: &dyn Fn(u32)) -> bool {
    let set = |state: &str, wave: Option<Vec<u8>>| {
        let mut x = lock(&st().extra);
        if x.token != token {
            return false;
        }
        if let Some(own) = x.tracks.iter_mut().find(|o| o.index == t.index) {
            own.wave_state = state.into();
            if let Some(w) = wave {
                own.wave = w;
            }
        }
        true
    };
    let wf = thumb_file(&format!("{id}.wave{}", t.index));
    if let Ok(b) = std::fs::read(&wf) {
        return set("done", Some(b));
    }
    if !set("running", None) {
        return false;
    }
    let mut partial = |buf: &[u8]| {
        set("running", Some(buf.to_vec()));
    };
    let res = compute_wave(&t.path, &mut partial, on_start);
    let mut x = lock(&st().extra);
    if x.token != token {
        return false;
    }
    x.tracks_pid = None;
    drop(x);
    match res {
        Ok(data) => {
            let _ = std::fs::write(&wf, &data);
            set("done", Some(data))
        }
        Err(_) => set("error", None),
    }
}

pub fn extras_thread(token: u64, id: String, src: String, dur: f64, has_audio: bool) {
    let mine = || lock(&st().extra).token == token;
    // timeline thumbnails (kept, so the second time is instant)
    let sj = thumb_file(&format!("{id}.strip.json"));
    let cached = read_json(&sj).ok().and_then(|o| {
        let n = o["n"].as_i64().unwrap_or(0);
        if n > 0 {
            Some((n, o["per"].as_i64().unwrap_or(12)))
        } else {
            None
        }
    });
    let strip = match cached {
        Some(c) => Ok(c),
        None => new_strip(&src, &id, dur),
    };
    if !mine() {
        return;
    }
    {
        let mut x = lock(&st().extra);
        match strip {
            Ok((n, per)) => {
                x.strip_n = n;
                x.strip_per = per;
                x.strip_state = "done".into();
            }
            Err(e) => {
                x.strip_state = "error".into();
                x.error = e;
            }
        }
    }
    if !has_audio {
        lock(&st().extra).wave_state = "none".into();
        return;
    }
    let wf = thumb_file(&format!("{id}.wave"));
    if let Ok(b) = std::fs::read(&wf) {
        let mut x = lock(&st().extra);
        if x.token == token {
            x.wave = b;
            x.wave_state = "done".into();
        }
        return;
    }
    lock(&st().extra).wave_state = "running".into();
    let mut partial = |buf: &[u8]| {
        let mut x = lock(&st().extra);
        if x.token == token {
            x.wave = buf.to_vec();
        }
    };
    let start = |pid: u32| {
        let mut x = lock(&st().extra);
        if x.token == token {
            x.pid = Some(pid);
        }
    };
    let res = compute_wave(&src, &mut partial, &start);
    let mut x = lock(&st().extra);
    if x.token != token {
        return;
    }
    x.pid = None;
    match res {
        Ok(data) => {
            let _ = std::fs::write(&wf, &data);
            x.wave = data;
            x.wave_state = "done".into();
        }
        Err(e) => {
            x.wave_state = "error".into();
            x.error = e;
        }
    }
}

/// Suggested moments for the open recording, once the waveforms of its microphone and Discord
/// tracks are done. Which tracks those are comes from the transcript settings, or else their names.
/// If neither is known it's the first track, game sound and all.
pub fn suggestions() -> Value {
    let (chosen, how_many) = {
        let c = lock(&st().cfg);
        ([c.tr_mic, c.tr_discord], c.suggest.clone())
    };
    let (id, known, voices) = {
        let x = lock(&st().extra);
        let mut voices: Vec<(&str, &str, Vec<u8>)> = vec![];
        for (i, who, words) in [(0, "mic", &["mic"][..]), (1, "discord", &["discord", "chat", "voice", "friends"][..])] {
            let named = |t: &&Track| {
                let title = t.title.to_lowercase();
                words.iter().any(|w| title.contains(w))
            };
            let own = x.tracks.iter().find(|t| t.index as i64 + 1 == chosen[i]);
            // the names only help while neither has been chosen
            let own = own.or_else(|| x.tracks.iter().find(named).filter(|_| chosen == [0, 0]));
            let Some(t) = own else { continue };
            let (state, wave) = if t.index == 0 { (&x.wave_state, &x.wave) } else { (&t.wave_state, &t.wave) };
            voices.push((who, state.as_str(), wave.clone()));
        }
        let known = !voices.is_empty();
        if !known {
            voices.push(("all", &x.wave_state, x.wave.clone()));
        }
        let voices: Vec<(String, bool, Vec<u8>)> = voices
            .into_iter()
            .filter(|v| !matches!(v.1, "error" | "none"))
            .map(|(who, state, wave)| (who.to_string(), state == "done", wave))
            .collect();
        (x.id.clone(), known, voices)
    };
    let ready = voices.iter().all(|v| v.1);
    let waves: Vec<&[u8]> = voices.iter().map(|v| v.2.as_slice()).collect();
    let found = if ready && how_many != "off" { crate::suggest::moments(&waves, &how_many) } else { vec![] };
    json!({
        "id": id, "ready": ready, "known": known,
        "moments": found.iter().map(|m| json!({
            "start": m.start, "end": m.end, "who": m.tracks.iter().map(|t| voices[*t].0.as_str()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

/// The waveform: one loudness value (0-255) per 1/20 s of the file's first audio track.
/// `partial` gets what's done so far now and then.
pub fn compute_wave(
    src: &str,
    partial: &mut dyn FnMut(&[u8]),
    on_start: &dyn Fn(u32),
) -> Result<Vec<u8>, String> {
    let prefix = "lavfi.astats.Overall.RMS_level=";
    let af = "aresample=48000,aformat=channel_layouts=mono,asetnsamples=n=2400:p=0,astats=metadata=1:reset=1,ametadata=mode=print:key=lavfi.astats.Overall.RMS_level:file=-";
    let args: Vec<String> = [
        "-hide_banner",
        "-nostdin",
        "-v",
        "error",
        "-i",
        src,
        "-map",
        "0:a:0",
        "-vn",
        "-sn",
        "-dn",
        "-af",
        af,
        "-f",
        "null",
        "-",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    let mut buf: Vec<u8> = Vec::new();
    let mut f = |l: &str| {
        if let Some(v) = l.strip_prefix(prefix) {
            let db = v
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|d| d.is_finite())
                .unwrap_or(-120.0);
            let lvl = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
            buf.push((lvl * 255.0).round() as u8);
            if buf.len() % 400 == 0 {
                partial(&buf);
            }
        }
    };
    let r = run_tool(&ffmpeg()?, &args, Some(&mut f), Some(on_start))?;
    if r.code != 0 {
        return Err(format!("waveform failed: {}", r.err));
    }
    Ok(buf)
}

/// Timeline thumbnails: n frames (multiple of 12), 160x90 each, in files of 12 frames.
pub fn new_strip(path: &str, id: &str, dur: f64) -> Result<(i64, i64), String> {
    let mut n = (dur / 5.0).round() as i64;
    n = n.clamp(24, 120);
    n = ((n + 11) / 12) * 12;
    let per = 12;
    let ff = ffmpeg()?;
    for b in 0..(n / per) {
        let times: Vec<f64> = (0..per)
            .map(|k| {
                if dur > 0.0 {
                    dur * ((b * per + k) as f64 + 0.5) / n as f64
                } else {
                    0.0
                }
            })
            .collect();
        let jpg = thumb_file(&format!("{id}.strip{b}.jpg"));
        let r = run_tool(
            &ff,
            &frame_grab_args(path, &times, 160, 90, &jpg, 5),
            None,
            None,
        )?;
        if r.code != 0 || !jpg.is_file() {
            return Err(format!("timeline thumbnails failed: {}", r.err));
        }
    }
    let _ = std::fs::write(
        thumb_file(&format!("{id}.strip.json")),
        json!({ "n": n, "per": per }).to_string(),
    );
    Ok((n, per))
}
