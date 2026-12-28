//! Reading video details: duration, tracks, keyframes, frame grabs.

use std::path::Path;

use serde_json::Value;

use crate::tools::*;
use crate::util::*;

pub fn frame_grab_args(
    path: &str,
    times: &[f64],
    w: u32,
    h: u32,
    out: &Path,
    q: u32,
) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-nostdin", "-loglevel", "error", "-y"]
        .iter()
        .map(|x| x.to_string())
        .collect();
    let mut flt = String::new();
    let mut outs = String::new();
    for (i, t) in times.iter().enumerate() {
        a.extend([
            "-skip_frame".into(),
            "nokey".into(),
            "-noaccurate_seek".into(),
            "-ss".into(),
            fmt3(*t),
            "-i".into(),
            path.to_string(),
        ]);
        flt.push_str(&format!(
            "[{i}:v:0]trim=end_frame=1,setpts=PTS-STARTPTS,scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:-1:-1:color=black,setsar=1[v{i}];"
        ));
        outs.push_str(&format!("[v{i}]"));
    }
    flt.push_str(&format!("{outs}hstack=inputs={}[out]", times.len()));
    a.extend([
        "-filter_complex".into(),
        flt,
        "-map".into(),
        "[out]".into(),
        "-frames:v".into(),
        "1".into(),
        "-q:v".into(),
        q.to_string(),
        out.display().to_string(),
    ]);
    a
}

pub fn num(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

#[derive(Clone, Debug)]
pub struct VideoInfo {
    pub codec: String,
    pub width: i64,
    pub height: i64,
    /// What the file says about its colours (ffprobe names, "" if it doesn't say).
    pub transfer: String,
    pub matrix: String,
    pub range: String,
}

impl VideoInfo {
    /// Already labelled as HDR (PQ or HLG), so players know what to do with it.
    pub fn tagged_hdr(&self) -> bool {
        matches!(self.transfer.as_str(), "smpte2084" | "arib-std-b67")
    }
}

#[derive(Clone, Debug)]
pub struct Probe {
    pub duration: f64,
    pub start: f64,
    pub video: Option<VideoInfo>,
    pub audio_count: usize,
    /// (codec, track name) of each audio track, in order
    pub audio: Vec<(String, String)>,
}

pub fn probe(file: &str) -> Result<Probe, String> {
    let args = vec![
        s("-v"),
        s("error"),
        s("-show_entries"),
        s("format=duration,start_time:stream=index,codec_type,codec_name,width,height,color_transfer,color_space,color_range:stream_tags=title,handler_name"),
        s("-of"),
        s("json"),
        s(file),
    ];
    let r = run_tool(&ffprobe()?, &args, None, None)?;
    if r.code != 0 {
        return Err(format!("ffprobe failed: {}", r.err));
    }
    let j: Value =
        serde_json::from_str(&r.out).map_err(|e| format!("ffprobe gave unreadable output: {e}"))?;
    let duration = num(&j["format"]["duration"]);
    let start = num(&j["format"]["start_time"]);
    let mut video = None;
    let mut audio_count = 0;
    let mut audio: Vec<(String, String)> = vec![];
    if let Some(streams) = j["streams"].as_array() {
        for st in streams {
            match st["codec_type"].as_str() {
                Some("video") if video.is_none() => {
                    video = Some(VideoInfo {
                        codec: st["codec_name"].as_str().unwrap_or("").to_string(),
                        width: st["width"].as_i64().unwrap_or(0),
                        height: st["height"].as_i64().unwrap_or(0),
                        transfer: st["color_transfer"].as_str().unwrap_or("").to_string(),
                        matrix: st["color_space"].as_str().unwrap_or("").to_string(),
                        range: st["color_range"].as_str().unwrap_or("").to_string(),
                    })
                }
                Some("audio") => {
                    audio_count += 1;
                    audio.push((
                        st["codec_name"].as_str().unwrap_or("").to_string(),
                        st["tags"]["title"]
                            .as_str()
                            .or(st["tags"]["TITLE"].as_str())
                            .or(st["tags"]["handler_name"].as_str().filter(|h| crate::tracks::real_name(h)))
                            .unwrap_or("")
                            .trim()
                            .to_string(),
                    ));
                }
                _ => {}
            }
        }
    }
    Ok(Probe {
        duration,
        start,
        video,
        audio_count,
        audio,
    })
}

#[derive(Clone, Debug, Default)]
pub struct Keyframes {
    pub pts: Vec<f64>,
    pub dts: Vec<f64>,
}

pub fn round6(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}

/// "pts,dts,flags" from ffprobe: keyframes only, relative to `start`.
pub fn parse_kf_line(line: &str, start: f64) -> Option<(f64, f64)> {
    let mut it = line.trim().split(',');
    let p = it.next()?;
    let d = it.next()?;
    let f = it.next()?;
    if !f.starts_with('K') {
        return None;
    }
    let pt = round6(p.parse::<f64>().ok()? - start);
    let dt = if d == "N/A" {
        pt
    } else {
        round6(d.parse::<f64>().ok()? - start)
    };
    Some((pt, dt))
}

/// All keyframes of the first video track (reads the whole file).
pub fn keyframes(file: &str, start: f64) -> Result<Keyframes, String> {
    let args = vec![
        s("-v"),
        s("error"),
        s("-select_streams"),
        s("v:0"),
        s("-show_entries"),
        s("packet=pts_time,dts_time,flags"),
        s("-of"),
        s("csv=p=0"),
        s(file),
    ];
    let mut map: std::collections::BTreeMap<i64, (f64, f64)> = Default::default();
    let mut f = |l: &str| {
        if let Some((p, d)) = parse_kf_line(l, start) {
            map.insert((p * 1e6).round() as i64, (p, d));
        }
    };
    let r = run_tool(&ffprobe()?, &args, Some(&mut f), None)?;
    if r.code != 0 {
        return Err(format!("Couldn't read keyframes: {}", r.err));
    }
    let mut k = Keyframes::default();
    for (_, (p, d)) in map {
        k.pts.push(p);
        k.dts.push(d);
    }
    if k.pts.is_empty() {
        k.pts.push(0.0);
        k.dts.push(0.0);
    }
    Ok(k)
}

/// One keyframe of an MP4, read straight from its index (a fraction of a second however long
/// the file is). `t` is a keyframe time relative to the file start.
pub fn find_keyframe_at(file: &str, t: f64, start: f64) -> Option<(f64, f64)> {
    let args = vec![
        s("-v"),
        s("error"),
        s("-read_intervals"),
        format!("{}%+#3", fmt6(t + start + 0.001)),
        s("-select_streams"),
        s("v:0"),
        s("-show_entries"),
        s("packet=pts_time,dts_time,flags"),
        s("-of"),
        s("csv=p=0"),
        s(file),
    ];
    let r = run_tool(&ffprobe().ok()?, &args, None, None).ok()?;
    if r.code != 0 {
        return None;
    }
    let (p, d) = r.out.lines().find_map(|l| parse_kf_line(l, start))?;
    if (p - t).abs() >= 0.01 {
        return None;
    }
    Some((p, d))
}

/// Time of the first keyframe (relative to the file start), from the first few hundred packets.
pub fn first_keyframe(file: &str, start: f64) -> Option<f64> {
    let args = vec![
        s("-v"),
        s("error"),
        s("-read_intervals"),
        s("%+#300"),
        s("-select_streams"),
        s("v:0"),
        s("-show_entries"),
        s("packet=pts_time,flags"),
        s("-of"),
        s("csv=p=0"),
        s(file),
    ];
    let r = run_tool(&ffprobe().ok()?, &args, None, None).ok()?;
    if r.code != 0 {
        return None;
    }
    r.out
        .lines()
        .filter_map(|l| {
            let mut it = l.trim().split(',');
            let p = it.next()?.parse::<f64>().ok()?;
            if it.next()?.starts_with('K') {
                Some(p - start)
            } else {
                None
            }
        })
        .fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.min(x))))
}

/// Start time of the first video track (used to line up joined sections exactly).
pub fn video_start(file: &str) -> f64 {
    let args = vec![
        s("-v"),
        s("error"),
        s("-select_streams"),
        s("v:0"),
        s("-show_entries"),
        s("stream=start_time"),
        s("-of"),
        s("csv=p=0"),
        s(file),
    ];
    match ffprobe().and_then(|f| run_tool(&f, &args, None, None)) {
        Ok(r) if r.code == 0 => r.out.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// How far the working copy's timestamps are shifted from the original's (MKV and MP4 can
/// store the same frames with a small fixed offset).
pub fn copy_offset(src: &str, src_start: f64, work: &str, work_start: f64) -> f64 {
    match (
        first_keyframe(src, src_start),
        first_keyframe(work, work_start),
    ) {
        (Some(a), Some(b)) => round6(b - a),
        _ => 0.0,
    }
}

/// A recording's keyframes, read once and then kept with the thumbnails.
pub fn source_keyframes(file: &str, id: &str, start: f64) -> Result<Keyframes, String> {
    let cache = if id.is_empty() {
        None
    } else {
        Some(thumb_file(&format!("{id}.kf.json")))
    };
    if let Some(c) = &cache {
        if let Ok(v) = read_json(c) {
            let pts: Vec<f64> = arr(&v["pts"]).iter().map(num).collect();
            let dts: Vec<f64> = arr(&v["dts"]).iter().map(num).collect();
            if !pts.is_empty() && pts.len() == dts.len() {
                return Ok(Keyframes { pts, dts });
            }
        }
    }
    let k = keyframes(file, start)?;
    if let Some(c) = &cache {
        let _ = std::fs::write(
            c,
            serde_json::json!({ "pts": k.pts, "dts": k.dts }).to_string(),
        );
    }
    Ok(k)
}
