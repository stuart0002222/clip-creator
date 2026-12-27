//! Transcripts: the queue of clips waiting for Whisper, and the lane that works through it.
//!
//! It's a lane of its own, next to exports and uploads (queue.rs), so none of them waits for
//! another. Clips are done one at a time, each chosen track separately. Clips are only ever
//! read: the results go into new files, "<clip>.mic.json" and "<clip>.discord.json".

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};

use crate::app::*;
use crate::media::*;
use crate::tools::*;
use crate::util::*;
use crate::whisper::Whisper;

pub const ROLES: [&str; 2] = ["mic", "discord"];

/// One of a clip's two tracks.
#[derive(Clone, Default)]
pub struct Part {
    /// Audio track number, counted from 1. 0 = not wanted.
    pub track: i64,
    pub done: bool,
    /// Parakeet has had its turn too (only with "second opinion" on).
    pub second: bool,
    /// The sound, already copied out of the clip (Immich-only clips).
    pub sound: String,
    /// Why it couldn't be copied out.
    pub problem: String,
}

#[derive(Clone, Default)]
pub struct Job {
    pub id: String,
    pub clip: String,
    /// The clip's file name, as written in the transcript.
    pub name: String,
    /// Where the transcripts go, without the ".mic.json" at the end.
    pub out: String,
    /// The HDR copy saved with it ("Fix washed-out HDR: both") gets the same transcripts.
    pub twin: String,
    pub parts: [Part; 2], // in the order of ROLES
    /// Replace transcripts that are already there.
    pub redo: bool,
    /// ... even ones that were corrected by hand. Only with the user's yes.
    pub replace_edits: bool,
    /// Don't wait for games ("Transcribe now").
    pub now: bool,
    /// The clip itself is gone, only its sound was kept.
    pub sound_only: bool,
    /// How much later the video starts than the sound, and how long it is (sound_only).
    pub shift: f64,
    pub duration: f64,
    pub created: String,
    pub state: String, // waiting | working | done | failed | canceled
    pub error: String,
    /// Something to look at in a finished transcript.
    pub note: String,
    // while running
    pub phase: String,
    pub progress: f64,
}

type JobRef = Arc<Mutex<Job>>;

struct Lane {
    jobs: Vec<(JobRef, Arc<AtomicBool>)>,
    /// The game being waited for.
    game: String,
    loaded: bool,
}

static LANE: Mutex<Lane> = Mutex::new(Lane {
    jobs: vec![],
    game: String::new(),
    loaded: false,
});

fn snapshot() -> Vec<(JobRef, Arc<AtomicBool>)> {
    lock(&LANE).jobs.clone()
}

fn find(id: &str) -> Option<(JobRef, Arc<AtomicBool>)> {
    snapshot().into_iter().find(|(j, _)| lock(j).id == id)
}

// ---------------------------------------------------------------------------------------------
// Saving the queue
// ---------------------------------------------------------------------------------------------

/// Written on every change, so nothing is lost in a crash.
pub fn save() {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = lock(&ONE);
    let list: Vec<Value> = snapshot()
        .iter()
        .map(|(j, _)| {
            let j = lock(j);
            json!({
                "Id": j.id, "Clip": j.clip, "Name": j.name, "Out": j.out, "Twin": j.twin,
                "Parts": j.parts.iter().map(|p| json!({ "Track": p.track, "Done": p.done, "Second": p.second, "Sound": p.sound, "Problem": p.problem })).collect::<Vec<_>>(),
                "Redo": j.redo, "ReplaceEdits": j.replace_edits, "Now": j.now, "SoundOnly": j.sound_only, "Shift": j.shift, "Duration": j.duration,
                "Created": j.created, "State": if j.state == "working" { "waiting" } else { &j.state }, "Error": j.error, "Note": j.note,
            })
        })
        .collect();
    let _ = write_atomic(
        &paths().transcripts,
        json!({ "jobs": list }).to_string().as_bytes(),
    );
}

pub fn load() {
    let v = read_json(&paths().transcripts).unwrap_or(Value::Null);
    let mut jobs = vec![];
    for x in arr(&v["jobs"]) {
        let s = |k: &str| x[k].as_str().unwrap_or("").to_string();
        let b = |k: &str| x[k].as_bool().unwrap_or(false);
        let part = |i: usize| {
            let p = &x["Parts"][i];
            Part {
                track: p["Track"].as_i64().unwrap_or(0),
                done: p["Done"].as_bool().unwrap_or(false),
                second: p["Second"].as_bool().unwrap_or(false),
                sound: p["Sound"].as_str().unwrap_or("").to_string(),
                problem: p["Problem"].as_str().unwrap_or("").to_string(),
            }
        };
        if s("Id").is_empty() {
            continue;
        }
        jobs.push((
            Arc::new(Mutex::new(Job {
                id: s("Id"),
                clip: s("Clip"),
                name: s("Name"),
                out: s("Out"),
                twin: s("Twin"),
                parts: [part(0), part(1)],
                redo: b("Redo"),
                replace_edits: b("ReplaceEdits"),
                now: b("Now"),
                sound_only: b("SoundOnly"),
                shift: x["Shift"].as_f64().unwrap_or(0.0),
                duration: x["Duration"].as_f64().unwrap_or(0.0),
                created: s("Created"),
                state: s("State"),
                error: s("Error"),
                note: s("Note"),
                ..Default::default()
            })),
            Arc::new(AtomicBool::new(false)),
        ));
    }
    // sound left behind by jobs that no longer exist
    let used: Vec<PathBuf> = jobs
        .iter()
        .flat_map(|(j, _)| lock(j).parts.clone())
        .map(|p| PathBuf::from(p.sound))
        .collect();
    if let Ok(rd) = std::fs::read_dir(&paths().sound_dir) {
        for e in rd.flatten() {
            if !used.contains(&e.path()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    lock(&LANE).jobs = jobs;
}

// ---------------------------------------------------------------------------------------------
// Transcript files
// ---------------------------------------------------------------------------------------------

// This is the layout other tools read. Keep the names, the order and the types.
#[derive(Serialize)]
struct Transcript<'a> {
    clip: &'a str,
    track: &'a str,
    model: &'a str,
    language: &'a str,
    duration: f64,
    segments: Vec<Segment>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
struct Segment {
    start: f64,
    end: f64,
    text: String,
    words: Vec<Word>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
struct Word {
    word: String,
    start: f64,
    end: f64,
    confidence: f64,
    /// Nobody speaks where the word is, so its time is probably wrong. Only written when true.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    timing_suspect: bool,
    /// There's almost no sound under the word. Only written when true.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    possibly_invented: bool,
    /// Whisper's own start time. Only written when the start was corrected.
    #[serde(skip_serializing_if = "Option::is_none")]
    start_raw: Option<f64>,
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Times counted from the start of the sound become times counted from the start of the video,
/// `shift` seconds later. Words outside the video are left out.
fn onto_video(segments: &Value, shift: f64, duration: f64) -> Vec<Segment> {
    let end = if duration > 0.0 { duration } else { f64::MAX };
    let mut out = vec![];
    for s in arr(segments) {
        let all = arr(&s["words"]);
        let words: Vec<Word> = all
            .iter()
            .map(|w| Word {
                word: w["word"].as_str().unwrap_or("").to_string(),
                start: num(&w["start"]) - shift,
                end: num(&w["end"]) - shift,
                confidence: num(&w["confidence"]),
                timing_suspect: w["timing_suspect"] == true,
                possibly_invented: w["possibly_invented"] == true,
                start_raw: w["start_raw"].as_f64().map(|t| t - shift),
            })
            .filter(|w| w.end > 0.0 && w.start < end)
            .map(|w| Word {
                start: round3(w.start.max(0.0)),
                end: round3(w.end.min(end)),
                start_raw: w.start_raw.map(|t| round3(t.max(0.0))).filter(|t| *t != round3(w.start.max(0.0))),
                ..w
            })
            .collect();
        let (Some(a), Some(b)) = (words.first(), words.last()) else {
            continue;
        };
        out.push(Segment {
            start: a.start,
            end: b.end,
            text: if words.len() == all.len() {
                s["text"].as_str().unwrap_or("").to_string()
            } else {
                words.iter().map(|w| w.word.as_str()).collect::<Vec<_>>().join(" ")
            },
            words,
        });
    }
    out
}

/// How often in a row counts as unusual: 10 times for one word, 5 for a phrase.
fn unusual(words_in_phrase: usize) -> usize {
    if words_in_phrase == 1 { 10 } else { 5 }
}

/// The longest run of the same word or phrase (up to 10 words) over and over, if it's unusually
/// long. Whisper can get stuck repeating itself, but people do it too, so it's only pointed out.
fn long_repeat(segments: &[Segment]) -> Option<String> {
    let words: Vec<(&Word, String)> = segments
        .iter()
        .flat_map(|s| &s.words)
        .map(|w| (w, w.word.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()))
        .filter(|(_, plain)| !plain.is_empty())
        .collect();
    let mut best: Option<(usize, usize, usize)> = None; // words covered, first word, phrase length
    for n in 1..=10 {
        let mut same = 0; // how many words in a row match the one n before
        for i in n..=words.len() {
            if i < words.len() && words[i].1 == words[i - n].1 {
                same += 1;
                continue;
            }
            // on a tie the shorter phrase wins ("no", not "no no")
            if same / n + 1 >= unusual(n) && best.is_none_or(|b| same + n > b.0) {
                best = Some((same + n, i - same - n, n));
            }
            same = 0;
        }
    }
    let (covered, first, n) = best?;
    let phrase: Vec<&str> = words[first..first + n].iter().map(|w| w.1.as_str()).collect();
    let at = words[first].0.start as u64;
    Some(format!(
        "repeats \u{201c}{}\u{201d} {} times in a row at {}:{:02}",
        phrase.join(" "),
        covered / n,
        at / 60,
        at % 60
    ))
}

fn timed(segments: &[Segment]) -> impl Iterator<Item = (f64, f64, &str)> {
    segments.iter().flat_map(|s| &s.words).map(|w| (w.start, w.end, w.word.as_str()))
}

/// Subtitles with one word each.
pub fn srt<'a>(words: impl Iterator<Item = (f64, f64, &'a str)>) -> String {
    let t = |x: f64| {
        let ms = (x * 1000.0).round() as u64;
        format!(
            "{:02}:{:02}:{:02},{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    words
        .enumerate()
        .map(|(i, (start, end, word))| format!("{}\n{} --> {}\n{word}\n\n", i + 1, t(start), t(end)))
        .collect()
}

pub fn file_for(out: &str, role: &str, ext: &str) -> PathBuf {
    PathBuf::from(format!("{out}.{role}.{ext}"))
}

/// The clip a transcript was made from, if there is one at this place.
fn made_from(out: &str, role: &str) -> Option<String> {
    let p = file_for(out, role, "json");
    if !p.is_file() {
        return None;
    }
    Some(
        read_json(&p)
            .ok()
            .and_then(|v| v["clip"].as_str().map(|s| s.to_string()))
            .unwrap_or_default(),
    )
}

/// Parakeet's file: `<clip>.mic.parakeet.json`. The layout is the same as Whisper's.
fn second_role(role: &str) -> String {
    format!("{role}.parakeet")
}

/// Is a second opinion wanted, and can it be given?
fn second_wanted() -> (bool, bool) {
    let on = lock(&st().cfg).tr_second;
    (on, on && crate::whisper::parakeet_ready())
}

/// The folder for Immich-only clips, and for everything with "one folder" on.
pub fn folder() -> PathBuf {
    let f = lock(&st().cfg).tr_folder.clone();
    if f.is_empty() {
        crate::whisper::app_folder("Transcripts")
    } else {
        PathBuf::from(f)
    }
}

fn stem(name: &str) -> String {
    Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn out_for(clip: &str) -> String {
    let dir = if lock(&st().cfg).tr_one_folder {
        folder()
    } else {
        Path::new(clip).parent().map(|p| p.to_path_buf()).unwrap_or_default()
    };
    dir.join(stem(clip)).display().to_string()
}

/// Where a clip's transcripts are, without the ".mic.json" at the end. They may have been made with
/// other settings, or for the same recording with another ending (.mkv, .mp4).
pub fn find_out(clip: &str) -> String {
    let (name, dir) = (file_name(clip), Path::new(clip).parent().unwrap_or(Path::new("")));
    let mut places = vec![
        out_for(clip),
        dir.join(stem(clip)).display().to_string(),
        folder().join(stem(clip)).display().to_string(),
    ];
    places.extend(snapshot().iter().map(|(j, _)| lock(j)).filter(|j| j.clip == clip).map(|j| j.out.clone()));
    let made_for = |out: &str, ok: &dyn Fn(&str) -> bool| ROLES.iter().any(|r| made_from(out, r).is_some_and(|c| ok(&c)));
    places
        .iter()
        .find(|p| made_for(p, &|c| c == name))
        .or(places.iter().find(|p| made_for(p, &|c| !dir.join(c).is_file())))
        .unwrap_or(&places[0])
        .clone()
}

/// A clip's transcript files that exist: Whisper's, the ones before corrections, Parakeet's and
/// the subtitles.
pub fn files_of(out: &str) -> Vec<PathBuf> {
    ROLES
        .iter()
        .flat_map(|r| ["json", "original.json", "parakeet.json", "srt"].map(|e| file_for(out, r, e)))
        .filter(|f| f.is_file())
        .collect()
}

/// The places a job writes to, each with the name of its clip.
fn places(job: &Job) -> Vec<(String, String)> {
    let mut places = vec![(job.out.clone(), job.name.clone())];
    if !job.twin.is_empty() {
        let dir = Path::new(&job.out).parent().unwrap_or(Path::new(""));
        places.push((
            dir.join(stem(&job.twin)).display().to_string(),
            file_name(&job.twin),
        ));
    }
    places
}

/// Would this job replace a transcript that was corrected by hand?
fn has_corrections(job: &Job, role: &str) -> bool {
    places(job).iter().any(|(out, _)| crate::checker::corrected(out, role))
}

const CORRECTED: &str = "you've corrected this transcript, so it wasn't replaced. Press Redo to choose what happens to it";

/// Is a job about to replace this transcript, corrections included?
pub fn being_replaced(out: &str, role: &str) -> bool {
    snapshot().iter().any(|(j, _)| {
        let j = lock(j);
        let part = &j.parts[usize::from(role == ROLES[1])];
        (j.state == "waiting" || j.state == "working")
            && j.redo
            && j.replace_edits
            && part.track > 0
            && !part.done
            && places(&j).iter().any(|(o, _)| o == out)
    })
}

/// A yes to replacing corrections was about the ones there were then, not about new ones.
pub fn corrected_again(out: &str) {
    let mut any = false;
    for (j, _) in snapshot() {
        let mut j = lock(&j);
        let active = j.state == "waiting" || j.state == "working"; // see being_replaced
        if !active && j.replace_edits && places(&j).iter().any(|(o, _)| o == out) {
            j.replace_edits = false;
            any = true;
        }
    }
    if any {
        save();
    }
}

/// Which of a job's transcripts were corrected by hand.
pub fn corrected_parts(id: &str) -> Result<Value, String> {
    let job = lock(&find(id).ok_or("That item is no longer in the list")?.0).clone();
    let has = |i: usize| job.parts[i].track > 0 && has_corrections(&job, ROLES[i]);
    Ok(json!({ "mic": has(0), "discord": has(1) }))
}

/// A name in the transcripts folder that nothing uses yet, for a new clip.
fn free_out(name: &str) -> String {
    let base = folder().join(stem(name)).display().to_string();
    let taken: Vec<String> = snapshot().iter().map(|(j, _)| lock(j).out.clone()).collect();
    let mut out = base.clone();
    let mut n = 1;
    while taken.contains(&out) || ROLES.iter().any(|r| file_for(&out, r, "json").exists()) {
        out = format!("{base}-{n}");
        n += 1;
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Adding clips
// ---------------------------------------------------------------------------------------------

fn new_job(clip: &str, tracks: [i64; 2]) -> Job {
    Job {
        id: crate::queue::new_job().id,
        clip: clip.into(),
        name: file_name(clip),
        parts: tracks.map(|track| Part { track, ..Default::default() }),
        created: now_str(),
        state: "waiting".into(),
        ..Default::default()
    }
}

fn push(job: Job) {
    lock(&LANE)
        .jobs
        .push((Arc::new(Mutex::new(job)), Arc::new(AtomicBool::new(false))));
    save();
}

pub fn check_tracks(tracks: [i64; 2]) -> Result<(), String> {
    if tracks == [0, 0] {
        return Err("Choose which audio track is your microphone, which is Discord, or both".into());
    }
    if tracks[0] == tracks[1] {
        return Err("Your microphone and Discord can't be the same audio track".into());
    }
    Ok(())
}

/// Clips picked by hand. Ones that already have every wanted transcript are skipped, unless
/// they're to be redone. Ones that were corrected by hand are only redone with `replace_edits`. Returns (added, skipped, already in the queue).
pub fn add(clips: &[String], tracks: [i64; 2], redo: bool, replace_edits: bool) -> Result<(usize, usize, usize), String> {
    check_tracks(tracks)?;
    let busy: Vec<String> = snapshot()
        .iter()
        .map(|(j, _)| lock(j))
        .filter(|j| j.state == "waiting" || j.state == "working")
        .map(|j| j.clip.to_lowercase())
        .collect();
    let (mut added, mut skipped, mut queued) = (0, 0, 0);
    let second = second_wanted().1;
    for c in clips {
        if busy.contains(&c.to_lowercase()) {
            queued += 1;
            continue;
        }
        let mut j = new_job(c, tracks);
        j.out = out_for(c);
        j.redo = redo;
        j.replace_edits = redo && replace_edits;
        if redo && !replace_edits {
            for i in 0..2 {
                j.parts[i].done = tracks[i] > 0 && has_corrections(&j, ROLES[i]);
            }
        }
        let missing = (0..2).any(|i| {
            let made = |role: &str| made_from(&j.out, role).as_deref() == Some(j.name.as_str());
            tracks[i] > 0 && !(made(ROLES[i]) && (!second || made(&second_role(ROLES[i]))))
        });
        let all_kept = !second && (0..2).all(|i| tracks[i] == 0 || j.parts[i].done);
        if (!redo && !missing) || (redo && all_kept) {
            skipped += 1;
            continue;
        }
        push(j);
        added += 1;
    }
    Ok((added, skipped, queued))
}

/// Was this file changed or put here after `since`? A copied file keeps its old Modified date, so
/// the Created date counts too. (milliseconds since 1970)
fn added_after(m: &std::fs::Metadata, since: i64) -> bool {
    [m.modified(), m.created()]
        .into_iter()
        .flatten()
        .any(|t| chrono::DateTime::<chrono::Utc>::from(t).timestamp_millis() > since)
}

/// Experimental, off by default: when the app opens, videos that were added to the library folder
/// since the last look go into the queue. Ones with a transcript are skipped.
pub fn add_new() {
    let (on, since, folder, tracks) = {
        let c = lock(&st().cfg);
        (c.tr_new, c.tr_new_since, c.source_folder.clone(), [c.tr_mic, c.tr_discord])
    };
    if !on || check_tracks(tracks).is_err() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(&folder) else {
        return; // e.g. a drive that isn't connected: they're still new next time
    };
    let now = chrono::Utc::now().timestamp_millis();
    for e in rd.flatten() {
        if stopping() {
            return;
        }
        let path = e.path().display().to_string();
        let Ok(m) = e.metadata() else { continue };
        if !m.is_file()
            || !matches!(ext_lower(&path).as_str(), ".mp4" | ".mkv")
            || !added_after(&m, since)
            || !crate::bgprep::settled(&m)
        {
            continue;
        }
        // videos that aren't recordings may not have these tracks
        let count = probe(&path).map(|p| p.audio_count).unwrap_or(0) as i64;
        let has = tracks.map(|t| if t <= count { t } else { 0 });
        let _ = add(&[path], has, false, false);
    }
    // a file that's still being written stays new, so it's found next time
    let mut c = lock(&st().cfg);
    c.tr_new_since = c.tr_new_since.max(now - crate::bgprep::SETTLE.as_millis() as i64);
    c.save();
}

/// Which of these clips already have transcripts, and the first one's audio tracks.
pub fn scan(clips: &[String]) -> Value {
    let list: Vec<Value> = clips
        .iter()
        .map(|c| {
            let out = out_for(c);
            let name = file_name(c);
            let has = |r: &str| made_from(&out, r).as_deref() == Some(name.as_str());
            json!({ "path": c, "name": name, "mic": has("mic"), "discord": has("discord"),
                "corrected": ROLES.iter().filter(|r| crate::checker::corrected(&out, r)).collect::<Vec<_>>() })
        })
        .collect();
    json!({ "clips": list, "tracks": clips.first().map(|c| tracks(c)).unwrap_or_default() })
}

fn tracks(clip: &str) -> Vec<Value> {
    probe(clip)
        .map(|p| {
            p.audio
                .iter()
                .enumerate()
                .map(|(i, (_, title))| json!({ "track": i + 1, "title": title }))
                .collect()
        })
        .unwrap_or_default()
}

/// Every video in a folder and the folders inside it.
pub fn videos_in(folder: &Path) -> Vec<String> {
    let mut out = vec![];
    let mut todo = vec![folder.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(t) = e.file_type() else { continue };
            let p = e.path();
            if t.is_dir() {
                if !e.file_name().to_string_lossy().starts_with('.') {
                    todo.push(p);
                }
            } else if t.is_file() {
                let s = p.display().to_string();
                if matches!(ext_lower(&s).as_str(), ".mp4" | ".mkv") {
                    out.push(s);
                }
            }
        }
        if out.len() >= 5000 {
            break;
        }
    }
    out.sort();
    out.truncate(5000);
    out
}

/// Called when an export has just been saved.
pub fn after_export(jr: &crate::queue::JobRef) {
    let (kind, output, twin, out_name, local) = {
        let j = lock(jr);
        (j.kind.clone(), j.output.clone(), j.output2.clone(), j.out_name.clone(), j.local)
    };
    let (on, whole, tracks, one_folder) = {
        let c = lock(&st().cfg);
        (c.tr_auto, c.tr_whole, [c.tr_mic, c.tr_discord], c.tr_one_folder)
    };
    if !on || (kind != "clip" && !whole) || check_tracks(tracks).is_err() {
        return;
    }
    let mut t = new_job(&output, tracks);
    // the clip is new, so a transcript already there belongs to an older clip with its name
    t.redo = true;
    t.name = out_name;
    if local {
        t.twin = twin;
        t.out = if one_folder { free_out(&t.name) } else { out_for(&output) };
    } else {
        // Immich only: the clip is deleted once it's uploaded
        t.out = free_out(&t.name);
        t.sound_only = true;
        lock(jr).phase = "Copying the sound for its transcript".into();
        if let Err(e) = keep_sound(&mut t) {
            t.state = "failed".into();
            t.error = e;
        }
    }
    push(t);
}

fn keep_sound(t: &mut Job) -> Result<(), String> {
    (t.shift, t.duration) = video_times(&t.clip)?;
    let count = probe(&t.clip)?.audio_count;
    for (i, p) in t.parts.iter_mut().enumerate().filter(|(_, p)| p.track > 0) {
        let f = paths().sound_dir.join(format!("{}-{}.pcm", t.id, ROLES[i]));
        match copy_sound(&t.clip, p.track, count, &f, &|| Ok(())) {
            Ok(()) => p.sound = f.display().to_string(),
            Err(e) => {
                let _ = std::fs::remove_file(&f);
                p.problem = e;
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Reading a clip
// ---------------------------------------------------------------------------------------------

/// How long after the file's own start the video starts (ffmpeg counts the sound from the
/// file's start), and how long the video is.
fn video_times(file: &str) -> Result<(f64, f64), String> {
    let r = run_tool(
        &ffprobe()?,
        &[
            "-v", "error", "-select_streams", "v:0", "-show_entries",
            "format=start_time,duration:stream=start_time,duration", "-of", "json", file,
        ]
        .map(String::from),
        None,
        None,
    )?;
    if r.code != 0 {
        return Err(format!("Couldn't read the clip: {}", r.err));
    }
    let v: Value = serde_json::from_str(&r.out).map_err(|e| e.to_string())?;
    let s = &v["streams"][0];
    if s.is_null() {
        return Err("No video track found".into());
    }
    let start = num(&v["format"]["start_time"]);
    let shift = if s["start_time"].is_string() { num(&s["start_time"]) - start } else { 0.0 };
    let own = num(&s["duration"]);
    let duration = if own > 0.0 { own } else { num(&v["format"]["duration"]) - shift };
    Ok((round6(shift), round3(duration.max(0.0))))
}

/// Copies one audio track (and only that one) into a file for Whisper: 16 kHz mono. Gaps in it,
/// and a late start, are filled with silence so its times stay right.
fn copy_sound(
    clip: &str,
    track: i64,
    count: usize,
    to: &Path,
    keep_going: &(dyn Fn() -> Result<(), String> + Sync),
) -> Result<(), String> {
    if track as usize > count {
        return Err(format!(
            "The clip has {count} audio track{}, so there's no track {track}",
            if count == 1 { "" } else { "s" }
        ));
    }
    let map = format!("0:a:{}", track - 1);
    let out = to.display().to_string();
    let args = [
        "-hide_banner", "-nostdin", "-loglevel", "error", "-y", "-i", clip, "-map", &map, "-vn", "-sn",
        "-dn", "-af", "aresample=async=1:first_pts=0", "-ac", "1", "-ar", "16000", "-f", "s16le", &out,
    ]
    .map(String::from);
    // stopped when asked to, and in any case after 20 minutes, so it can't hold up an export
    let pid = Mutex::new(None);
    let done = AtomicBool::new(false);
    let ff = ffmpeg()?;
    let r = std::thread::scope(|s| {
        s.spawn(|| {
            let until = Instant::now() + Duration::from_secs(1200);
            while !done.load(Ordering::SeqCst) {
                if keep_going().is_err() || Instant::now() > until {
                    if let Some(p) = lock(&pid).take() {
                        kill_pid(p);
                    }
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let r = run_tool(&ff, &args, None, Some(&|p| *lock(&pid) = Some(p)));
        done.store(true, Ordering::SeqCst);
        r
    })?;
    keep_going()?;
    if r.code != 0 {
        return Err(format!("Couldn't read audio track {track}: {}", r.err));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The lane
// ---------------------------------------------------------------------------------------------

const GAME_CHECK: Duration = Duration::from_secs(3);
/// Errors that mean "stopped", not "failed".
const CANCELED: &str = "\u{1}canceled";
const PAUSED: &str = "\u{1}paused";

fn next() -> Option<(JobRef, Arc<AtomicBool>)> {
    let waiting: Vec<_> = snapshot()
        .into_iter()
        .filter(|(j, _)| lock(j).state == "waiting")
        .collect();
    waiting
        .iter()
        .find(|(j, _)| lock(j).now)
        .or(waiting.first())
        .cloned()
}

fn set_game(g: Option<String>) -> bool {
    let mut l = lock(&LANE);
    l.game = g.unwrap_or_default();
    !l.game.is_empty()
}

pub fn lane() {
    let mut whisper: Option<Whisper> = None;
    let nap = || {
        for _ in 0..4 {
            if !stopping() {
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    };
    while !stopping() {
        lock(&LANE).loaded = whisper.is_some();
        let Some((jr, cancel)) = next() else {
            whisper = None; // nothing left to do: this frees the graphics card's memory
            set_game(None);
            nap();
            continue;
        };
        let model = lock(&st().cfg).tr_model.clone();
        if !crate::whisper::ready(&model) || crate::whisper::installing() {
            whisper = None;
            nap();
            continue;
        }
        if !lock(&jr).now && set_game(crate::games::running()) {
            whisper = None;
            nap();
            nap();
            continue;
        }
        set_game(None);
        {
            let mut j = lock(&jr);
            j.state = "working".into();
            j.phase = "Starting".into();
            j.progress = 0.0;
            j.error.clear();
            if !j.parts.iter().any(|p| p.done) {
                j.note.clear();
            }
        }
        cancel.store(false, Ordering::SeqCst);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(&jr, &cancel, &mut whisper, &model)
        }))
        .unwrap_or_else(|_| Err("The transcription stopped unexpectedly".into()));
        if r.is_err() {
            whisper = None; // start afresh after any trouble
        }
        let mut j = lock(&jr);
        j.phase.clear();
        j.progress = 0.0;
        match r {
            Ok(()) => j.state = "done".into(),
            Err(e) if e == CANCELED => j.state = "canceled".into(),
            Err(e) if e == PAUSED || stopping() => j.state = "waiting".into(),
            Err(e) => {
                j.state = "failed".into();
                j.error = e;
            }
        }
        drop(j);
        save();
    }
}

fn run(
    jr: &JobRef,
    cancel: &AtomicBool,
    whisper: &mut Option<Whisper>,
    model: &str,
) -> Result<(), String> {
    let job = lock(jr).clone();
    let (words, use_, srt_on) = {
        let c = lock(&st().cfg);
        (
            if c.tr_words_on { word_list(&c.tr_words) } else { String::new() },
            c.tr_gpu.clone(),
            c.tr_srt,
        )
    };
    let (second_on, second) = second_wanted();
    if second_on && !second {
        add_note(jr, "Parakeet isn't downloaded, so there's no second opinion");
    }
    let checked = Mutex::new(Instant::now());
    let keep_going = || {
        if cancel.load(Ordering::SeqCst) {
            return Err(CANCELED.to_string());
        }
        if stopping() {
            return Err(PAUSED.to_string());
        }
        let mut c = lock(&checked);
        if c.elapsed() >= GAME_CHECK {
            *c = Instant::now();
            if !lock(jr).now && set_game(crate::games::running()) {
                return Err(PAUSED.to_string());
            }
        }
        Ok(())
    };
    let have_clip = Path::new(&job.clip).is_file();
    if !job.sound_only && !have_clip {
        return Err("The clip is missing. It may have been moved, renamed or deleted.".into());
    }
    let (shift, duration, count) = if job.sound_only {
        (job.shift, job.duration, 0)
    } else {
        let (s, d) = video_times(&job.clip)?;
        (s, d, probe(&job.clip)?.audio_count)
    };
    let wanted = job.parts.iter().filter(|p| p.track > 0).count().max(1) as f64;
    let mut nth = 0.0;
    let mut problems = vec![];
    for (i, part) in job.parts.iter().enumerate().filter(|(_, p)| p.track > 0) {
        let role = ROLES[i];
        let label = ["Microphone", "Discord"][i];
        let from = nth / wanted;
        nth += 1.0;
        let mut done = part.done;
        if !done && !job.redo {
            match made_from(&job.out, role) {
                Some(c) if c == job.name => {
                    lock(jr).parts[i].done = true;
                    done = true;
                }
                Some(c) => {
                    problems.push(format!(
                        "{label}: there's already a transcript with this name, made from {}. Use Redo to replace it",
                        if c.is_empty() { "something else" } else { &c }
                    ));
                    continue;
                }
                None => {}
            }
        }
        if !done && !job.replace_edits && has_corrections(&job, role) {
            problems.push(format!("{label}: {CORRECTED}"));
            continue;
        }
        let second = second
            && !part.second
            && (job.redo || made_from(&job.out, &second_role(role)).as_deref() != Some(job.name.as_str()));
        if done && !second {
            continue;
        }
        // Whisper takes most of the time, when both have work to do
        let share = Mutex::new((0.0, if second && !done { 0.8 } else { 1.0 }));
        let show = |p: f64, phase: &str| {
            let (at, span) = *lock(&share);
            let mut j = lock(jr);
            j.progress = from + (at + p * span) / wanted;
            j.phase = format!("{label}: {phase}");
        };
        show(0.0, "Reading the sound");
        let kept = !part.sound.is_empty();
        let sound = if kept {
            PathBuf::from(&part.sound)
        } else {
            paths().work_dir.join(format!("transcribe-{}-{role}.pcm", job.id))
        };
        let result = (|| {
            if job.sound_only {
                if !part.problem.is_empty() {
                    return Err(part.problem.clone());
                }
                if !kept || !sound.is_file() {
                    return Err("The clip's sound wasn't kept, and the clip is only in Immich now".into());
                }
            } else {
                copy_sound(&job.clip, part.track, count, &sound, &keep_going)?;
            }
            if !done {
                let v = running(whisper)?.transcribe(&sound, model, &words, &use_, &show, &mut || keep_going())?;
                let segments = onto_video(&v, shift, duration);
                let repeat = long_repeat(&segments);
                write(&job, role, false, model, segments, duration, srt_on)?;
                lock(jr).parts[i].done = true;
                if let Some(r) = repeat {
                    add_note(jr, &format!("{label} {r}"));
                }
                save();
                *lock(&share) = (0.8, 0.2);
            }
            if second {
                let name = crate::whisper::PARAKEET;
                let r = running(whisper)
                    .and_then(|w| w.transcribe(&sound, name, "", &use_, &show, &mut || keep_going()))
                    .and_then(|v| write(&job, role, true, name, onto_video(&v, shift, duration), duration, false));
                match r {
                    Err(e) if e == CANCELED || e == PAUSED => return Err(e),
                    // Whisper's transcript is there, and that's the one that counts
                    Err(e) => {
                        *whisper = None;
                        lock(&LANE).loaded = false;
                        add_note(jr, &format!("{label}: no second opinion, because of a problem: {e}"));
                    }
                    Ok(()) => {}
                }
                lock(jr).parts[i].second = true;
            }
            Ok(())
        })();
        if !kept {
            let _ = std::fs::remove_file(&sound);
        }
        match result {
            Ok(()) => {
                save();
                if kept {
                    let _ = std::fs::remove_file(&sound);
                }
            }
            Err(e) if e == CANCELED || e == PAUSED => return Err(e),
            // the other track would get stuck as well
            Err(e) if whisper.as_ref().is_some_and(|w| w.stuck()) => {
                *whisper = None;
                lock(&LANE).loaded = false;
                problems.push(format!("{label}: {e}"));
                break;
            }
            // the other track may still work
            Err(e) => problems.push(format!("{label}: {e}")),
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(". "))
    }
}

/// The Whisper that's running, or a new one.
fn running(whisper: &mut Option<Whisper>) -> Result<&mut Whisper, String> {
    if whisper.as_mut().map(|w| w.alive()) != Some(true) {
        *whisper = Some(Whisper::start()?);
        lock(&LANE).loaded = true;
    }
    Ok(whisper.as_mut().unwrap())
}

fn add_note(jr: &JobRef, text: &str) {
    let mut j = lock(jr);
    if !j.note.contains(text) {
        let gap = if j.note.is_empty() { "" } else { ". " };
        j.note = format!("{}{gap}{text}", j.note);
    }
}

fn write(
    job: &Job,
    role: &str,
    second: bool,
    model: &str,
    segments: Vec<Segment>,
    duration: f64,
    srt_on: bool,
) -> Result<(), String> {
    let _files = lock(&crate::checker::FILES);
    // it may have been corrected while Whisper was listening
    if !second && !job.replace_edits && has_corrections(job, role) {
        return Err(CORRECTED.into());
    }
    for (out, clip) in places(job) {
        let t = Transcript {
            clip: &clip,
            track: role,
            model,
            language: "en",
            duration,
            segments: segments.clone(),
        };
        let text = serde_json::to_string_pretty(&t).map_err(|e| e.to_string())?;
        let to = if second {
            file_for(&out, &second_role(role), "json")
        } else {
            file_for(&out, role, "json")
        };
        let save = |p: &Path, text: &str| {
            p.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| write_atomic(p, text.as_bytes()))
                .map_err(|e| format!("Couldn't save {}: {e}", p.display()))
        };
        save(&to, &text)?;
        if !second {
            // it belonged to the transcript that was just replaced
            let _ = std::fs::remove_file(crate::checker::original_for(&out, role));
        }
        let sub = file_for(&out, role, "srt");
        if srt_on {
            save(&sub, &srt(timed(&segments)))?;
        }
    }
    Ok(())
}

/// The word list as Whisper gets it: one line, separated by commas.
pub fn word_list(text: &str) -> String {
    text.split(['\n', ','])
        .map(|w| w.trim())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

// ---------------------------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------------------------

pub fn view() -> Value {
    let jobs: Vec<Value> = snapshot()
        .iter()
        .map(|(j, _)| {
            let j = lock(j);
            let made = (0..2)
                .filter(|i| j.parts[*i].track > 0 && j.parts[*i].done)
                .map(|i| file_for(&j.out, ROLES[i], "json").display().to_string())
                .next();
            json!({
                "id": j.id, "clip": j.clip, "name": j.name, "state": j.state, "error": j.error, "note": j.note,
                "phase": j.phase, "progress": round3(j.progress), "now": j.now, "soundOnly": j.sound_only,
                "mic": j.parts[0].track, "discord": j.parts[1].track,
                "micDone": j.parts[0].done, "discordDone": j.parts[1].done,
                "file": made, "out": j.out, "canRedo": !j.sound_only,
            })
        })
        .collect();
    let (game, loaded) = {
        let l = lock(&LANE);
        (l.game.clone(), l.loaded)
    };
    let model = lock(&st().cfg).tr_model.clone();
    json!({
        "jobs": jobs, "game": game, "loaded": loaded, "ready": crate::whisper::ready(&model),
        "model": model, "whisper": crate::whisper::status(),
        "defaultFolder": crate::whisper::app_folder("Transcripts").display().to_string(),
    })
}

fn drop_sound(j: &Job) {
    for p in j.parts.iter().filter(|p| !p.sound.is_empty()) {
        let _ = std::fs::remove_file(&p.sound);
    }
}

pub fn action(id: &str, what: &str, replace_edits: bool) -> Result<(), String> {
    if what == "nowAll" {
        for (j, _) in snapshot() {
            let mut j = lock(&j);
            if j.state == "waiting" {
                j.now = true;
            }
        }
        save();
        return Ok(());
    }
    if what == "cancelAll" {
        for (j, _) in snapshot() {
            let mut j = lock(&j);
            if j.state == "waiting" {
                j.state = "canceled".into();
            }
        }
        save();
        return Ok(());
    }
    if what == "clear" {
        lock(&LANE).jobs.retain(|(j, _)| {
            let j = lock(j);
            let finished = j.state == "done" || j.state == "canceled";
            if finished {
                drop_sound(&j);
            }
            !finished
        });
        save();
        return Ok(());
    }
    let (jr, cancel) = find(id).ok_or("That item is no longer in the list")?;
    let mut j = lock(&jr);
    let (mic, discord) = {
        let c = lock(&st().cfg);
        (c.tr_mic, c.tr_discord)
    };
    match what {
        "cancel" if j.state == "waiting" => j.state = "canceled".into(),
        "cancel" => cancel.store(true, Ordering::SeqCst),
        "now" => j.now = true,
        "retry" if j.state == "failed" || j.state == "canceled" => {
            j.state = "waiting".into();
            j.error.clear();
        }
        // from the clip again, with the tracks set in Settings now
        "redo" if j.state != "working" && !j.sound_only => {
            j.redo = true;
            if check_tracks([mic, discord]).is_ok() {
                for (p, t) in j.parts.iter_mut().zip([mic, discord]) {
                    if p.track > 0 && t > 0 {
                        p.track = t;
                    }
                }
            }
            j.replace_edits = replace_edits;
            for i in 0..2 {
                // corrected ones stay, unless they're to be replaced
                let kept = !replace_edits && j.parts[i].track > 0 && has_corrections(&j, ROLES[i]);
                j.parts[i].done = kept;
                j.parts[i].second = false;
            }
            j.state = "waiting".into();
            j.error.clear();
        }
        "remove" if j.state == "working" => return Err("Cancel it first".into()),
        "remove" => {
            drop_sound(&j);
            drop(j);
            lock(&LANE).jobs.retain(|(x, _)| !Arc::ptr_eq(x, &jr));
            save();
            return Ok(());
        }
        _ => {}
    }
    drop(j);
    save();
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Listening to a clip's tracks, to find out which is which
// ---------------------------------------------------------------------------------------------

static LISTEN: Mutex<String> = Mutex::new(String::new());

/// The audio tracks of a clip (or of the newest one), and which clip that is.
pub fn track_check(clip: &str) -> Value {
    let clip = if clip.is_empty() {
        let (a, b) = {
            let c = lock(&st().cfg);
            (c.output_folder.clone(), c.source_folder.clone())
        };
        [a, b]
            .iter()
            .filter(|f| !f.is_empty())
            .find_map(|f| {
                std::fs::read_dir(f)
                    .ok()?
                    .flatten()
                    .filter(|e| matches!(ext_lower(&e.path().display().to_string()).as_str(), ".mp4" | ".mkv"))
                    .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
                    .map(|e| e.path().display().to_string())
            })
            .unwrap_or_default()
    } else {
        clip.to_string()
    };
    let t = if clip.is_empty() { vec![] } else { tracks(&clip) };
    *lock(&LISTEN) = clip.clone();
    json!({ "clip": clip, "name": file_name(&clip), "tracks": t })
}

/// Makes a two-minute listening copy of one track of that clip. Returns its path and loudness.
pub fn listen(track: i64) -> Result<(String, f64), String> {
    let clip = lock(&LISTEN).clone();
    let info = probe(&clip)?;
    if track < 1 || track as usize > info.audio_count {
        return Err("There's no such track".into());
    }
    let to = paths().work_dir.join(format!("listen-{track}.m4a")).display().to_string();
    let from = if info.duration > 240.0 { info.duration / 3.0 } else { 0.0 };
    let args = [
        "-hide_banner", "-nostdin", "-nostats", "-y", "-ss", &fmt3(from), "-i", &clip, "-t", "120", "-map",
        &format!("0:a:{}", track - 1), "-vn", "-af", "astats=metadata=0:measure_perchannel=none:measure_overall=Peak_level",
        "-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart", &to,
    ]
    .map(String::from);
    let out = hidden_command(&ffmpeg()?)
        .args(&args)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("Couldn't read audio track {track}"));
    }
    let peak = String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter_map(|l| l.split("Peak level dB:").nth(1)?.trim().parse::<f64>().ok())
        .next_back()
        .filter(|p| p.is_finite())
        .unwrap_or(-120.0);
    Ok((to, peak))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard() -> Value {
        json!([{ "start": 0.01, "end": 1.5, "text": "Oh fuck, run!", "words": [
            { "word": "Oh", "start": 0.01, "end": 0.02, "confidence": 0.9 },
            { "word": "fuck,", "start": 0.5, "end": 0.9, "confidence": 0.99 },
            { "word": "run!", "start": 1.0, "end": 1.5, "confidence": 0.0 },
        ]}])
    }

    #[test]
    fn times_count_from_the_video() {
        // the video starts 0.1 s after the sound, so "Oh" was before it
        let s = onto_video(&heard(), 0.1, 1.3);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].start, s[0].end), (0.4, 1.3));
        assert_eq!(s[0].text, "fuck, run!");
        assert_eq!((s[0].words[1].start, s[0].words[1].end), (0.9, 1.3));
        // nothing cut off: the text stays exactly as Whisper wrote it
        assert_eq!(onto_video(&heard(), 0.0, 10.0)[0].text, "Oh fuck, run!");
    }

    #[test]
    fn corrected_transcripts_are_not_replaced_without_asking() {
        let dir = std::env::temp_dir().join(format!("redo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = |n: &str| dir.join(n).display().to_string();
        let mut j = Job { out: at("a"), name: "a.mp4".into(), twin: at("a HDR.mp4"), redo: true, ..Default::default() };
        let put = |j: &Job, second: bool| write(j, "mic", second, "m", onto_video(&heard(), 0.0, 2.0), 2.0, false);
        put(&j, false).unwrap();
        // only the second copy was corrected: neither is touched
        let fixed = r#"{"clip":"a HDR.mp4","corrections":[{"line":0,"checked":true}]}"#;
        std::fs::write(at("a HDR.mic.json"), fixed).unwrap();
        std::fs::write(at("a HDR.mic.original.json"), "{}").unwrap();
        std::fs::write(at("a.mic.json"), "{}").unwrap();
        assert_eq!(put(&j, false).unwrap_err(), CORRECTED);
        assert_eq!(std::fs::read_to_string(at("a.mic.json")).unwrap(), "{}");
        assert_eq!(std::fs::read_to_string(at("a HDR.mic.json")).unwrap(), fixed);
        // Parakeet's file isn't affected
        put(&j, true).unwrap();
        // with a yes, the original of the old one goes too
        j.replace_edits = true;
        put(&j, false).unwrap();
        assert!(!crate::checker::corrected(&at("a HDR"), "mic") && !dir.join("a HDR.mic.original.json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn long_repeats_are_pointed_out() {
        let said = |text: &str| {
            let words = text.split(' ').enumerate().map(|(i, w)| Word { word: w.into(), start: i as f64, end: i as f64 + 0.5, confidence: 1.0, timing_suspect: false, possibly_invented: false, start_raw: None });
            // in several segments, as a run can go on from one to the next
            let all: Vec<Word> = words.collect();
            all.chunks(4).map(|w| Segment { start: 0.0, end: 1.0, text: String::new(), words: w.to_vec() }).collect::<Vec<_>>()
        };
        assert_eq!(long_repeat(&said("oh no no no no no no he's behind you")), None);
        assert_eq!(long_repeat(&said("go go go go")), None);
        assert_eq!(long_repeat(&[]), None);
        let stuck = format!("oh {}run", "No, ".repeat(12));
        assert_eq!(long_repeat(&said(&stuck)).unwrap(), "repeats \u{201c}no\u{201d} 12 times in a row at 0:01");
        let phrase = format!("{}bye", "thank you. ".repeat(6));
        assert_eq!(long_repeat(&said(&phrase)).unwrap(), "repeats \u{201c}thank you\u{201d} 6 times in a row at 0:00");
    }

    #[test]
    fn the_file_layout_is_fixed() {
        let t = Transcript { clip: "a.mp4", track: "mic", model: "large-v3", language: "en", duration: 2.0, segments: onto_video(&heard(), 0.0, 2.0) };
        let text = serde_json::to_string(&t).unwrap();
        assert!(text.starts_with(r#"{"clip":"a.mp4","track":"mic","model":"large-v3","language":"en","duration":2.0,"segments":[{"start":0.01,"end":1.5,"text":"Oh fuck, run!","words":[{"word":"Oh","start":0.01,"end":0.02,"confidence":0.9}"#), "{text}");
        assert!(text.contains(r#""confidence":0.0}"#));
        // the marks come after the fields that were always there, and only on the words they're about
        let mut marked = heard();
        marked[0]["words"][1]["timing_suspect"] = json!(true);
        marked[0]["words"][2]["possibly_invented"] = json!(true);
        let text = serde_json::to_string(&onto_video(&marked, 0.0, 2.0)).unwrap();
        assert!(text.contains(r#""end":0.02,"confidence":0.9}"#), "{text}");
        assert!(text.contains(r#""confidence":0.99,"timing_suspect":true}"#), "{text}");
        assert!(text.contains(r#""confidence":0.0,"possibly_invented":true}"#), "{text}");
        // a corrected start keeps the one Whisper gave, moved onto the video like the other times
        let mut moved = heard();
        moved[0]["words"][1]["start_raw"] = json!(0.25);
        let text = serde_json::to_string(&onto_video(&moved, 0.0, 2.0)).unwrap();
        assert!(text.contains(r#""confidence":0.99,"start_raw":0.25}"#), "{text}");
        assert_eq!(text.matches("start_raw").count(), 1);
        assert_eq!(onto_video(&moved, 0.1, 2.0)[0].words.iter().filter_map(|w| w.start_raw).collect::<Vec<_>>(), [0.15]);
        let none = Transcript { segments: onto_video(&json!([]), 0.0, 2.0), ..t };
        assert!(serde_json::to_string(&none).unwrap().ends_with(r#""segments":[]}"#));
    }

    #[test]
    fn one_word_per_subtitle() {
        let s = srt(timed(&onto_video(&heard(), 0.0, 2.0)));
        assert!(s.contains("2\n00:00:00,500 --> 00:00:00,900\nfuck,\n\n"), "{s}");
    }

    #[test]
    fn word_list_is_one_line() {
        assert_eq!(word_list("Ana,  Bob\n\nValorant ,"), "Ana, Bob, Valorant");
    }

    #[test]
    fn mic_and_discord_are_different_tracks() {
        assert!(check_tracks([0, 0]).is_err());
        assert!(check_tracks([2, 2]).is_err());
        assert!(check_tracks([2, 0]).is_ok());
        assert!(check_tracks([3, 2]).is_ok());
    }
}
