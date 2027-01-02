//! Transcripts: the queue of clips waiting for Whisper, and the lane that works through it.
//!
//! It's a lane of its own, next to exports and uploads (queue.rs), so none of them waits for
//! another. Clips are done one at a time, each chosen track separately. Clips are only ever
//! read: the results go into new files, "<clip>.mic.json" and "<clip>.discord.json" (shelf.rs
//! says where).
//!
//! With "second opinion" on, a clip then goes to a second lane for Parakeet. That runs on the
//! processor, so Whisper gets on with the next clip meanwhile.
//!
//! With speaker recognition on, it then goes to a third lane, which works out who said what
//! (voices.rs). A clip is done when all of them are.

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
use crate::shelf::{existing, existing_result, new_out, remember, stem, Kinds};
use crate::store;
use crate::whisper::Whisper;

pub use crate::shelf::find_out;

/// The microphone and the voice chat. These names are in the files, so they stay as they are,
/// although the second one doesn't have to be Discord (see tracks.rs).
pub const ROLES: [&str; 2] = ["mic", "discord"];

/// Are transcripts switched on at all?
pub fn on() -> bool {
    lock(&st().cfg).tr_on
}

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
    pub twin_out: String,
    pub parts: [Part; 2], // in the order of ROLES
    /// Replace transcripts that are already there.
    pub redo: bool,
    /// ... even ones that were corrected by hand. Only with the user's yes.
    pub replace_edits: bool,
    /// Don't wait for games ("Transcribe now").
    pub now: bool,
    /// From the folder that's transcribed when the app opens: everything else goes first.
    pub later: bool,
    /// Whisper has finished, and it's Parakeet's turn.
    pub second: bool,
    /// The words are done, and it's the turn of who said them.
    pub voices: bool,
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

/// Is a transcript job waiting on or reading this exact video?
pub fn using_path(path: &str) -> bool {
    snapshot().iter().any(|(j, _)| {
        let j = lock(j);
        (j.state == "waiting" || j.state == "working") && same_path(&j.clip, path)
    })
}

/// Is a transcript job waiting on or reading a video in the Downloaded folder?
pub fn using_downloads() -> bool {
    let root = crate::util::paths().downloads.clone();
    snapshot().iter().any(|(j, _)| {
        let j = lock(j);
        (j.state == "waiting" || j.state == "working")
            && !j.clip.is_empty()
            && std::path::Path::new(&j.clip).starts_with(&root)
    })
}

/// Is a transcript job waiting on or reading a video in the temporary work folder?
pub fn using_work_dir() -> bool {
    let root = crate::util::paths().work_dir.clone();
    snapshot().iter().any(|(j, _)| {
        let j = lock(j);
        (j.state == "waiting" || j.state == "working")
            && !j.clip.is_empty()
            && std::path::Path::new(&j.clip).starts_with(&root)
    })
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
                "Id": j.id, "Clip": j.clip, "Name": j.name, "Out": j.out, "Twin": j.twin, "TwinOut": j.twin_out, "Later": j.later, "Second": j.second, "Voices": j.voices,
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
                twin_out: s("TwinOut"),
                later: b("Later"),
                second: b("Second"),
                voices: b("Voices"),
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
    /// It was marked, but Parakeet heard the same word there. Only written when true.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    heard_by_parakeet: bool,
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
                heard_by_parakeet: w["heard_by_parakeet"] == true,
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

/// The other way round, for segments from a transcript.
fn onto_sound(segments: &Value, shift: f64) -> Value {
    let mut all = segments.clone();
    let move_ = |v: &mut Value| {
        for k in ["start", "end", "start_raw"] {
            if let Some(t) = v[k].as_f64() {
                v[k] = json!(round3(t + shift));
            }
        }
    };
    for s in all.as_array_mut().into_iter().flatten() {
        move_(s);
        s["words"].as_array_mut().into_iter().flatten().for_each(move_);
    }
    all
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
/// The subtitles for a transcript file.
pub fn srt_of(transcript: &[u8]) -> String {
    let v: Value = serde_json::from_slice(transcript).unwrap_or(Value::Null);
    let words: Vec<Value> = arr(&v["segments"]).iter().flat_map(|s| arr(&s["words"])).collect();
    srt(words.iter().map(|w| (num(&w["start"]), num(&w["end"]), w["word"].as_str().unwrap_or(""))))
}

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

/// Parakeet's file: `<clip>.mic.parakeet.json`. The layout is the same as Whisper's.
fn second_role(role: &str) -> String {
    format!("{role}.parakeet")
}

/// Is a second opinion wanted, and can it be given?
fn second_wanted() -> (bool, bool) {
    let on = {
        let c = lock(&st().cfg);
        // Parakeet only knows English
        c.tr_second && ["auto", "en"].contains(&c.tr_language.as_str())
    };
    (on, on && crate::whisper::parakeet_ready())
}

/// Where every job's transcripts go.
pub fn outs() -> Vec<String> {
    snapshot().iter().flat_map(|(j, _)| places(&lock(j))).map(|(o, _)| o).collect()
}

/// Every job's clip, with where its transcripts go.
pub fn clips() -> Vec<(String, String)> {
    snapshot().iter().map(|(j, _)| lock(j)).map(|j| (j.clip.clone(), j.out.clone())).collect()
}

/// Its transcripts were deleted, so its finished item goes too.
pub fn drop_done(out: &str) {
    lock(&LANE).jobs.retain(|(j, _)| lock(j).out != out);
    save();
}

/// Where the jobs for this clip put its transcripts.
pub fn outs_of(clip: &str) -> Vec<String> {
    snapshot().iter().map(|(j, _)| lock(j)).filter(|j| j.clip == clip).map(|j| j.out.clone()).collect()
}

/// Is a job that isn't finished going to write here?
pub fn in_use(out: &str) -> bool {
    snapshot().iter().any(|(j, _)| {
        let j = lock(j);
        (j.state == "waiting" || j.state == "working") && places(&j).iter().any(|(o, _)| o.eq_ignore_ascii_case(out))
    })
}

/// The places a job writes to, each with the name of its clip.
fn places(job: &Job) -> Vec<(String, String)> {
    let mut places = vec![(job.out.clone(), job.name.clone())];
    if !job.twin.is_empty() {
        let out = if job.twin_out.is_empty() {
            let dir = Path::new(&job.out).parent().unwrap_or(Path::new(""));
            dir.join(stem(&job.twin)).display().to_string()
        } else {
            job.twin_out.clone()
        };
        places.push((out, file_name(&job.twin)));
    }
    places
}

/// Would this job replace a transcript that was corrected by hand? An unreachable server is
/// an error, not "no corrections", so a redo never overwrites corrections it couldn't check.
fn has_corrections(job: &Job, role: &str) -> Result<bool, String> {
    for (out, _) in places(job) {
        if crate::checker::corrected_result(&out, role)? {
            return Ok(true);
        }
    }
    Ok(false)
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
    let mic = job.parts[0].track > 0 && has_corrections(&job, ROLES[0])?;
    let discord = job.parts[1].track > 0 && has_corrections(&job, ROLES[1])?;
    Ok(json!({ "mic": mic, "discord": discord }))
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
}

pub fn check_tracks(tracks: [i64; 2]) -> Result<(), String> {
    if tracks == [0, 0] {
        return Err("Choose which audio track is your microphone, which is the voice chat, or both".into());
    }
    if tracks[0] == tracks[1] {
        return Err("Your microphone and the voice chat can't be the same audio track".into());
    }
    Ok(())
}

/// Clips picked by hand. Ones that already have every wanted transcript are skipped, unless
/// they're to be redone. Ones that were corrected by hand are only redone with `replace_edits`.
/// `tracks`: None = look for them in each one. Returns (added, skipped, already in the queue).
pub fn add(clips: &[String], tracks: Option<[i64; 2]>, redo: bool, replace_edits: bool) -> Result<(usize, usize, usize), String> {
    if !on() {
        return Err("Transcripts are switched off".into());
    }
    let found = match tracks {
        Some(t) => {
            check_tracks(t)?;
            vec![t; clips.len()]
        }
        None => crate::tracks::find(clips),
    };
    if found.iter().all(|t| *t == [0, 0]) {
        return Err(if clips.len() == 1 { "This video has no sound that can be read" } else { "None of these videos has sound that can be read" }.into());
    }
    let busy: Vec<String> = snapshot()
        .iter()
        .map(|(j, _)| lock(j))
        .filter(|j| j.state == "waiting" || j.state == "working")
        .map(|j| j.clip.to_lowercase())
        .collect();
    let (mut added, mut skipped, mut queued) = (0, 0, 0);
    let second = second_wanted().1;
    let kinds = Kinds::now();
    for (c, tracks) in clips.iter().zip(found) {
        if tracks == [0, 0] {
            skipped += 1;
            continue;
        }
        if busy.contains(&c.to_lowercase()) {
            queued += 1;
            continue;
        }
        let mut j = new_job(c, tracks);
        // transcripts that are already there stay where they are, also when they're redone
        j.out = existing_result(c)?.unwrap_or_else(|| new_out(c, kinds.whole(c), &[]));
        j.redo = redo;
        j.replace_edits = redo && replace_edits;
        if redo && !replace_edits {
            for i in 0..2 {
                j.parts[i].done = tracks[i] > 0 && has_corrections(&j, ROLES[i])?;
            }
        }
        let missing = (0..2).any(|i| {
            let made = |role: &str| store::exists(&j.out, &format!("{role}.json"));
            tracks[i] > 0 && !(made(ROLES[i]) && (!second || made(&second_role(ROLES[i]))))
        });
        let unnamed = crate::voices::wanted() && wants_voices(&j);
        let all_kept = !second && !unnamed && (0..2).all(|i| tracks[i] == 0 || j.parts[i].done);
        if (!redo && !missing && !unnamed) || (redo && all_kept) {
            skipped += 1;
            continue;
        }
        // instead of its finished item, so a clip isn't listed twice
        lock(&LANE).jobs.retain(|(old, _)| {
            let old = lock(old);
            old.sound_only || old.state == "waiting" || old.state == "working" || !old.clip.eq_ignore_ascii_case(c)
        });
        if !kinds.whole(c) {
            crate::said::to_check(&j.out, None);
        }
        crate::said::drop_voices(&j.out);
        push(j);
        added += 1;
    }
    save();
    Ok((added, skipped, queued))
}

/// What `on_open` would look through, and how many videos are waiting there.
pub fn open_count(folder: &str) -> Value {
    json!({ "folder": folder, "count": crate::shelf::still_to_do(folder).len() })
}

pub fn open_folder() -> String {
    let c = lock(&st().cfg);
    if c.tr_open_folder.is_empty() { c.source_folder.clone() } else { c.tr_open_folder.clone() }
}

/// Off by default: when the app opens (and when it's switched on), every video in the chosen
/// folder that has no transcript yet goes into the queue, the newest first.
pub fn on_open() {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = lock(&ONE);
    let wanted = || {
        let c = lock(&st().cfg);
        (c.tr_on && c.tr_open).then_some((!c.tr_find).then_some([c.tr_mic, c.tr_discord]))
    };
    if wanted().is_none() {
        return;
    }
    let folder = open_folder();
    let kinds = Kinds::now();
    for (n, clip) in crate::shelf::still_to_do(&folder).into_iter().enumerate() {
        if stopping() || wanted().is_none() || folder != open_folder() {
            break;
        }
        let Some(tracks) = wanted().filter(|t| t.is_none_or(|t| check_tracks(t).is_ok())) else { break };
        let titles = crate::tracks::titles(&clip).unwrap_or_default();
        let has = match tracks {
            // videos that aren't recordings may not have these tracks
            Some(chosen) => chosen.map(|t| if t <= titles.len() as i64 { t } else { 0 }),
            None => crate::tracks::guess(&titles),
        };
        // it may have been added by hand meanwhile
        if has == [0, 0] || !outs_of(&clip).is_empty() {
            continue;
        }
        let mut j = new_job(&clip, has);
        j.out = new_out(&clip, kinds.whole(&clip), &[]);
        j.later = true;
        push(j);
        if n % 20 == 0 {
            save();
        }
    }
    save();
}

/// Which of these clips already have transcripts, and the first one's audio tracks.
/// `find` = also which tracks of each one have the voices.
pub fn scan(clips: &[String], find: bool) -> Value {
    let found = if find { crate::tracks::find(clips) } else { vec![] };
    let list: Vec<Value> = clips
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let out = find_out(c);
            let name = file_name(c);
            let has = |r: &str| store::exists(&out, &format!("{r}.json"));
            json!({ "path": c, "name": name, "found": found.get(i), "mic": has("mic"), "discord": has("discord"),
                "speakers": !crate::voices::wanted() || ROLES.iter().all(|r| !has(r) || crate::checker::has_speakers(&out, r)),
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
    let _pending = crate::store::pending_guard();
    lock(jr).transcript = String::new();
    let (kind, source, pieces, output, twin, out_name, local) = {
        let j = lock(jr);
        (j.kind.clone(), j.source.clone(), j.pieces.clone(), j.output.clone(), j.output2.clone(), j.out_name.clone(), j.local)
    };
    let (auto, whole) = {
        let c = lock(&st().cfg);
        (c.tr_on && c.tr_auto, c.tr_whole)
    };
    if !auto || (kind != "clip" && !whole) {
        return;
    }
    let tracks = tracks_of_export(&source, &output);
    if check_tracks(tracks).is_err() {
        return;
    }
    let mut t = new_job(&output, tracks);
    // the clip is new, so a transcript already there belongs to an older clip with its name
    t.redo = true;
    t.name = out_name;
    t.out = new_out(if local { &output } else { &t.name }, kind != "clip", &[]);
    if local {
        t.twin = twin;
        if !t.twin.is_empty() {
            t.twin_out = new_out(&t.twin, kind != "clip", &[&t.out]);
        }
    } else {
        // Immich only: the clip is deleted once it's uploaded
        t.sound_only = true;
        lock(jr).phase = "Copying the sound for its transcript".into();
        if let Err(e) = keep_sound(&mut t) {
            t.state = "failed".into();
            t.error = e;
        }
    }
    lock(jr).transcript = t.out.clone();
    if kind == "clip" {
        crate::said::to_check(&t.out, (!local).then_some(t.clip.as_str()));
        // the recording's own words are ready at once
        if t.state == "waiting" && take_over(&mut t, &source, &pieces) {
            t.second = second_wanted().1 && wants_second(&t);
            if !t.second {
                move_on(&mut t);
            }
        }
        // words carried over from the recording are ready now: write the caption file too
        if local {
            crate::checker::write_caption_beside(&t.out, &output);
            if !t.twin.is_empty() {
                crate::checker::write_caption_beside(&t.twin_out, &t.twin);
            }
        }
    }
    push(t);
    save();
}

/// Whether everything at a recording's transcript place can be read: a zip there must open and
/// have no loose `<role>.json` beside it (store::read prefers the zip), at least one track's
/// transcript must exist, and every one it has must be readable.
fn recording_transcript_readable(out: &str) -> bool {
    let zip = store::zip_for(out);
    if zip.is_file() {
        if store::unzip(&zip).is_err() {
            return false;
        }
        if ROLES.iter().any(|r| store::loose_for(out, &format!("{r}.json")).is_file()) {
            return false;
        }
    }
    let roles: Vec<&str> = ROLES.iter().copied().filter(|r| store::exists(out, &format!("{r}.json"))).collect();
    !roles.is_empty() && roles.iter().all(|r| crate::checker::lines(out, r).is_ok())
}

/// Whether a transcript place belongs to this recording: it's a whole recording's, or it's in
/// the recording's own folder and every track there was made from the recording, or it's the
/// place the app knows this recording was transcribed to (`done`). A matching file name on its
/// own isn't enough, as an Immich-only clip can share its recording's name.
fn belongs_to_recording(source: &str, out: &str, whole: bool, done: &[(String, String)]) -> bool {
    if whole {
        return true;
    }
    if done.iter().any(|(clip, place)| clip.eq_ignore_ascii_case(source) && place.eq_ignore_ascii_case(out)) {
        return true;
    }
    let same_folder = match (Path::new(source).parent(), Path::new(out).parent()) {
        (Some(a), Some(b)) => a.as_os_str().to_string_lossy().eq_ignore_ascii_case(&b.as_os_str().to_string_lossy()),
        (None, None) => true,
        _ => false,
    };
    if !same_folder {
        return false;
    }
    let name = file_name(source);
    let roles: Vec<&str> = ROLES.iter().copied().filter(|r| store::exists(out, &format!("{r}.json"))).collect();
    !roles.is_empty() && roles.iter().all(|r| crate::shelf::made_from(out, r).is_some_and(|c| c.eq_ignore_ascii_case(&name)))
}

/// The recording's transcript to drop, only when the clip has a separate readable transcript of
/// its own at `clip_out` for every track the recording has, and the recording's own tracks can
/// all be read. `clip_out` is empty when the clip gets no transcript. A recording whose zip
/// can't be opened is kept, as is a transcript that doesn't belong to this recording.
fn recording_transcript_to_drop(source: &str, clip_out: &str) -> Option<String> {
    if clip_out.is_empty() {
        return None;
    }
    let out = crate::shelf::existing(source)?;
    if out.eq_ignore_ascii_case(clip_out) {
        return None;
    }
    if !recording_transcript_readable(&out) {
        return None;
    }
    if !belongs_to_recording(source, &out, crate::shelf::is_whole(&out), &crate::shelf::done()) {
        return None;
    }
    let roles: Vec<&str> = ROLES.iter().copied().filter(|r| store::exists(&out, &format!("{r}.json"))).collect();
    roles.iter().all(|r| crate::checker::lines(clip_out, r).is_ok()).then_some(out)
}

/// When the setting is on: after a clip has been cut from a recording, the recording's own
/// transcript is moved to the Recycle Bin (the clip's carried copy stays).
pub fn drop_recording_transcript(jr: &crate::queue::JobRef) {
    if !lock(&st().cfg).tr_drop_source {
        return;
    }
    let (kind, source, output, transcript) = {
        let j = lock(jr);
        (j.kind.clone(), j.source.clone(), j.output.clone(), j.transcript.clone())
    };
    if kind != "clip" || source.is_empty() || source.eq_ignore_ascii_case(&output) {
        return;
    }
    let Some(out) = recording_transcript_to_drop(&source, &transcript) else { return };
    if let Err(e) = crate::said::delete(&out) {
        crate::util::log_error(&format!("couldn't drop the recording's transcript: {e}"));
    }
}

/// An export has the same tracks as its recording. When they have to be looked for, what was used
/// for the recording counts, and then its names: not every kind of file keeps those.
fn tracks_of_export(source: &str, output: &str) -> [i64; 2] {
    if let Some(t) = crate::tracks::chosen() {
        return t;
    }
    let count = crate::tracks::titles(output).map(|t| t.len()).unwrap_or(0);
    let before = snapshot().iter().map(|(j, _)| lock(j)).filter(|j| j.clip.eq_ignore_ascii_case(source)).map(|j| [j.parts[0].track, j.parts[1].track]).next_back();
    if let Some(t) = before.filter(|t| t.iter().all(|t| *t <= count as i64)) {
        return t;
    }
    match crate::tracks::titles(source) {
        Ok(t) if t.len() == count => crate::tracks::guess(&t),
        _ => crate::tracks::of(output),
    }
}

/// Starts a clip with the words its recording has, if it has them. True = nothing's left for Whisper.
fn take_over(t: &mut Job, recording: &str, pieces: &[(f64, f64)]) -> bool {
    let Some(from) = shelf_place(recording).filter(|_| !pieces.is_empty()) else { return false };
    let srt = lock(&st().cfg).tr_srt;
    // names that were given by hand stay as they are
    let by_hand = !crate::checker::named_by_hand(&from, ROLES[1]).is_empty();
    let named = by_hand || !crate::voices::wanted();
    let all = places(t);
    for (part, role) in t.parts.iter_mut().zip(ROLES).filter(|(p, _)| p.track > 0) {
        part.done = all.iter().all(|(out, clip)| crate::checker::carry(&from, out, clip, role, pieces, srt, named) == Ok(true));
    }
    // what's there now isn't an older clip's, so Whisper only does what's missing
    t.redo = false;
    if !t.sound_only {
        for (clip, (out, _)) in [&t.clip, &t.twin].into_iter().zip(&all) {
            remember(clip, out);
        }
    }
    t.parts.iter().all(|p| p.track == 0 || p.done)
}

/// Where a recording's transcripts are, if they're finished.
fn shelf_place(recording: &str) -> Option<String> {
    existing(recording).filter(|o| !in_use(o))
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
pub fn video_times(file: &str) -> Result<(f64, f64), String> {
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
pub fn copy_sound(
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

/// The next clip for Whisper, for Parakeet (`second`), or for finding out who's talking (`voices`).
fn next(second: bool, voices: bool) -> Option<(JobRef, Arc<AtomicBool>)> {
    snapshot()
        .into_iter()
        .filter(|(j, _)| {
            let j = lock(j);
            j.state == "waiting" && j.voices == voices && (voices || j.second == second)
        })
        // the first of the most urgent ones
        .min_by_key(|(j, _)| {
            let j = lock(j);
            (!j.now, j.later)
        })
}

fn set_game(g: Option<String>) -> bool {
    let mut l = lock(&LANE);
    l.game = g.unwrap_or_default();
    !l.game.is_empty()
}

fn set_loaded(second: bool, loaded: bool) {
    if !second {
        lock(&LANE).loaded = loaded;
    }
}

/// Works through the queue with Whisper.
pub fn lane() {
    work(false)
}

/// Does the second opinions, with a Parakeet of its own, while Whisper is on the next clip.
pub fn second_lane() {
    work(true)
}

fn work(second: bool) {
    let _pending = crate::store::pending_guard();
    let mut whisper: Option<Whisper> = None;
    let nap = || {
        for _ in 0..4 {
            if !stopping() {
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    };
    while !stopping() {
        set_loaded(second, whisper.is_some());
        if !on() {
            // switched off: what's waiting stays on the list for when it's on again
            whisper = None;
            set_loaded(second, false);
            set_game(None);
            nap();
            continue;
        }
        let Some((jr, cancel)) = next(second, false) else {
            whisper = None; // nothing left to do: this frees its memory
            if !snapshot().iter().any(|(j, _)| lock(j).state == "waiting") {
                set_game(None);
            }
            nap();
            continue;
        };
        let model = lock(&st().cfg).tr_model.clone();
        if crate::whisper::installing() || (!second && !crate::whisper::ready(&model)) {
            whisper = None;
            nap();
            continue;
        }
        if second && !second_wanted().1 {
            // it was switched off or removed since: Whisper's transcripts are what there is
            let mut j = lock(&jr);
            j.second = false;
            move_on(&mut j);
            drop(j);
            save();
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
            if j.state != "waiting" {
                continue; // canceled just now
            }
            j.state = "working".into();
            j.phase = "Starting".into();
            j.progress = 0.0;
            if !second {
                j.error.clear();
                if !j.parts.iter().any(|p| p.done) {
                    j.note.clear();
                }
            }
        }
        cancel.store(false, Ordering::SeqCst);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if second {
                run_second(&jr, &cancel, &mut whisper)
            } else {
                run(&jr, &cancel, &mut whisper, &model)
            }
        }))
        .unwrap_or_else(|_| Err("The transcription stopped unexpectedly".into()));
        if r.is_err() {
            whisper = None; // start afresh after any trouble
        }
        let more = !second && second_wanted().1 && wants_second(&lock(&jr).clone());
        let mut j = lock(&jr);
        j.phase.clear();
        j.progress = 0.0;
        match r {
            Err(e) if e == CANCELED => j.state = "canceled".into(),
            Err(e) if e == PAUSED || stopping() => j.state = "waiting".into(),
            r => {
                if let Err(e) = r {
                    j.error = e; // kept until Parakeet has done what did work
                }
                j.second = more;
                if more {
                    j.state = "waiting".into();
                } else {
                    move_on(&mut j);
                }
            }
        }
        drop(j);
        save();
    }
}

/// The words are done. Then it's time for who said them, if that's wanted.
fn move_on(j: &mut Job) {
    j.second = false;
    j.voices = crate::voices::wanted() && wants_voices(j);
    if j.voices {
        j.state = "waiting".into();
    } else {
        finish(j);
    }
}

/// Is there a transcript that doesn't say who's talking?
fn wants_voices(j: &Job) -> bool {
    ROLES.iter().any(|r| store::exists(&j.out, &format!("{r}.json")) && !crate::checker::has_speakers(&j.out, r))
}

/// How the note starts when that went wrong. It's always the last part of the note.
const NO_VOICES: &str = "couldn't find out who's talking";

/// Can the speakers be tried again, without the rest?
fn no_voices(j: &Job) -> bool {
    j.state == "done" && !j.sound_only && j.note.contains(NO_VOICES)
}

fn voices_again(j: &mut Job) {
    if let Some(i) = j.note.find(NO_VOICES) {
        let before = j.note[..i].trim_end_matches(". ").to_string();
        j.note = before;
    }
    j.voices = true;
    j.state = "waiting".into();
}

/// Finds out who said what, with a program of its own. It never holds up the other lanes, and
/// trouble here only leaves a note: the transcripts are already there.
pub fn voices_lane() {
    let _pending = crate::store::pending_guard();
    // not LOW_PRIORITY: ffmpeg would count as getting recordings ready then, and be stopped whenever
    // a clip is opened (see bgprep.rs). The voice program itself does run at low priority.
    let mut program = None;
    let nap = |n: u32| {
        for _ in 0..n * 4 {
            if !stopping() {
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    };
    crate::voices::tidy();
    while !stopping() {
        if !on() {
            program = None;
            nap(1);
            continue;
        }
        let Some((jr, cancel)) = next(false, true) else {
            program = None;
            nap(1);
            continue;
        };
        if !crate::voices::wanted() {
            // switched off since
            let mut j = lock(&jr);
            j.voices = false;
            finish(&mut j);
            drop(j);
            save();
            continue;
        }
        if crate::voicetest::running() || (!lock(&jr).now && set_game(crate::games::running())) {
            program = None;
            nap(2);
            continue;
        }
        set_game(None);
        {
            let mut j = lock(&jr);
            if j.state != "waiting" {
                continue;
            }
            j.state = "working".into();
            j.phase = "Finding out who's talking".into();
            j.progress = 0.0;
        }
        cancel.store(false, Ordering::SeqCst);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_voices(&jr, &cancel, &mut program)))
            .unwrap_or_else(|_| Err("it stopped unexpectedly".into()));
        if r.is_err() {
            program = None;
        }
        let trouble = match r {
            Err(e) if e == CANCELED => {
                lock(&jr).state = "canceled".into();
                None
            }
            Err(e) if e == PAUSED || stopping() => {
                lock(&jr).state = "waiting".into();
                None
            }
            Err(e) => Some(format!("{NO_VOICES}: {e}")),
            Ok(()) => Some(String::new()),
        };
        if let Some(note) = trouble {
            if !note.is_empty() {
                add_note(&jr, &note);
            }
            let mut j = lock(&jr);
            j.voices = false;
            finish(&mut j);
        }
        {
            let mut j = lock(&jr);
            j.phase.clear();
            j.progress = 0.0;
        }
        save();
    }
}

fn run_voices(jr: &JobRef, cancel: &AtomicBool, program: &mut Option<crate::voices::Program>) -> Result<(), String> {
    let mut job = lock(jr).clone();
    if job.parts[1].track == 0 {
        // only the microphone was done now, and the voice chat was before
        job.parts[1].track = crate::tracks::of(&job.clip)[1];
    }
    let go = keep_going(jr, cancel);
    let made = |r: &str| store::exists(&job.out, &format!("{r}.json"));
    // files that were replaced while this waited, or an HDR copy without transcripts, are left out
    let outs: Vec<String> = places(&job).into_iter().map(|p| p.0).filter(|o| ROLES.iter().any(|r| store::exists(o, &format!("{r}.json")))).collect();
    let own = paths().work_dir.join(format!("voices-{}.pcm", job.id));
    let r = (|| {
        let listen = made(ROLES[1]) && job.parts[1].track > 0;
        let (sound, shift) = if listen {
            let s = Source::of(&job)?;
            (Some(s.sound(&job, 1, own.clone(), &go)?), s.shift)
        } else {
            (None, 0.0)
        };
        if made(ROLES[1]) && !listen {
            return Err("it isn't known which audio track is the voice chat".into());
        }
        let work = crate::voices::Work {
            outs,
            name: job.name.clone(),
            video: if job.sound_only { String::new() } else { job.clip.clone() },
            track: job.parts[1].track,
            sound: sound.as_deref(),
            shift,
        };
        crate::voices::label_clip(work, program, &|p| lock(jr).progress = p, &go)
    })();
    let _ = std::fs::remove_file(&own);
    r
}

fn finish(j: &mut Job) {
    // the sound that was kept for this has been used
    j.parts.iter().filter(|p| p.done).for_each(drop_part_sound);
    j.state = if j.error.is_empty() { "done" } else { "failed" }.into();
}

/// Is there a track that Whisper did and Parakeet didn't?
fn wants_second(job: &Job) -> bool {
    (0..2).any(|i| part_wants_second(job, i))
}

fn part_wants_second(job: &Job, i: usize) -> bool {
    let p = &job.parts[i];
    p.track > 0 && p.done && !p.second && (job.redo || !store::exists(&job.out, &format!("{}.json", second_role(ROLES[i]))))
}

/// Says when to stop: canceled, the app is closing, transcripts were switched off, or a game was started.
fn keep_going<'a>(jr: &'a JobRef, cancel: &'a AtomicBool) -> impl Fn() -> Result<(), String> + Sync + 'a {
    let checked = Mutex::new(Instant::now());
    move || {
        if cancel.load(Ordering::SeqCst) {
            return Err(CANCELED.to_string());
        }
        if stopping() || !on() {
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
    }
}

/// Gets a track's sound ready as a file. The one that was kept for an Immich-only clip isn't touched.
struct Source {
    shift: f64,
    duration: f64,
    count: usize,
}

impl Source {
    fn of(job: &Job) -> Result<Source, String> {
        if job.sound_only {
            return Ok(Source { shift: job.shift, duration: job.duration, count: 0 });
        }
        if !Path::new(&job.clip).is_file() {
            return Err("The clip is missing. It may have been moved, renamed or deleted.".into());
        }
        let (shift, duration) = video_times(&job.clip)?;
        Ok(Source { shift, duration, count: probe(&job.clip)?.audio_count })
    }
    fn sound(&self, job: &Job, i: usize, to: PathBuf, go: &(dyn Fn() -> Result<(), String> + Sync)) -> Result<PathBuf, String> {
        let part = &job.parts[i];
        if !job.sound_only {
            copy_sound(&job.clip, part.track, self.count, &to, go)?;
            return Ok(to);
        }
        if !part.problem.is_empty() {
            return Err(part.problem.clone());
        }
        let kept = PathBuf::from(&part.sound);
        if part.sound.is_empty() || !kept.is_file() {
            return Err("The clip's sound wasn't kept, and the clip is only in Immich now".into());
        }
        Ok(kept)
    }
}

const LABELS: [&str; 2] = ["Microphone", "Voice chat"];

fn run(
    jr: &JobRef,
    cancel: &AtomicBool,
    whisper: &mut Option<Whisper>,
    model: &str,
) -> Result<(), String> {
    let job = lock(jr).clone();
    let (words, use_, srt_on, language) = {
        let c = lock(&st().cfg);
        (
            if c.tr_words_on { word_list(&c.tr_words) } else { String::new() },
            c.tr_gpu.clone(),
            c.tr_srt,
            c.tr_language.clone(),
        )
    };
    let (second_on, second) = second_wanted();
    if second_on && !second {
        add_note(jr, "Parakeet isn't downloaded, so there's no second opinion");
    }
    let go = keep_going(jr, cancel);
    let source = Source::of(&job)?;
    let wanted = job.parts.iter().filter(|p| p.track > 0).count().max(1) as f64;
    let mut nth = 0.0;
    let mut problems = vec![];
    for (i, part) in job.parts.iter().enumerate().filter(|(_, p)| p.track > 0) {
        let (role, label) = (ROLES[i], LABELS[i]);
        let from = nth / wanted;
        nth += 1.0;
        if part.done {
            continue;
        }
        if !job.redo && store::exists(&job.out, &format!("{role}.json")) {
            lock(jr).parts[i].done = true;
            continue;
        }
        if !job.replace_edits && has_corrections(&job, role)? {
            problems.push(format!("{label}: {CORRECTED}"));
            continue;
        }
        let show = |p: f64, phase: &str| {
            let mut j = lock(jr);
            j.progress = from + p / wanted;
            j.phase = format!("{label}: {phase}");
        };
        show(0.0, "Reading the sound");
        let own = paths().work_dir.join(format!("transcribe-{}-{role}.pcm", job.id));
        let result = (|| {
            let sound = source.sound(&job, i, own.clone(), &go)?;
            let v = running(whisper, false)?.transcribe(&sound, model, &words, &language, &use_, None, &show, &mut || go())?;
            let segments = onto_video(&v["segments"], source.shift, source.duration);
            let repeat = long_repeat(&segments);
            let spoken = v["language"].as_str().unwrap_or("");
            write(&job, role, None, model, spoken, segments, source.duration, srt_on)?;
            lock(jr).parts[i].done = true;
            if let Some(r) = repeat {
                add_note(jr, &format!("{label} {r}"));
            }
            save();
            Ok(())
        })();
        let _ = std::fs::remove_file(&own);
        match result {
            Ok(()) => {
                // Parakeet and the voices need the sound that was kept as well
                if !second && !crate::voices::wanted() {
                    drop_part_sound(part);
                }
            }
            Err(e) if e == CANCELED || e == PAUSED => return Err(e),
            // the other track would get stuck as well
            Err(e) if whisper.as_ref().is_some_and(|w| w.stuck()) => {
                *whisper = None;
                set_loaded(false, false);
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

/// Parakeet's turn. Trouble here only leaves a note: Whisper's transcript is the one that counts.
fn run_second(jr: &JobRef, cancel: &AtomicBool, parakeet: &mut Option<Whisper>) -> Result<(), String> {
    let job = lock(jr).clone();
    let use_ = lock(&st().cfg).tr_gpu.clone();
    let go = keep_going(jr, cancel);
    let source = Source::of(&job);
    let mine: Vec<usize> = (0..2).filter(|i| part_wants_second(&job, *i)).collect();
    for (nth, &i) in mine.iter().enumerate() {
        let (role, label) = (ROLES[i], LABELS[i]);
        let show = |p: f64, phase: &str| {
            let mut j = lock(jr);
            j.progress = (nth as f64 + p) / mine.len() as f64;
            j.phase = format!("{label}: {phase}");
        };
        show(0.0, "Reading the sound");
        let own = paths().work_dir.join(format!("second-{}-{role}.pcm", job.id));
        let result = (|| {
            let source = source.as_ref().map_err(|e| e.clone())?;
            let sound = source.sound(&job, i, own.clone(), &go)?;
            // Whisper's transcript, with its times counted from the start of the sound again
            let was = store::read(&job.out, &format!("{role}.json")).unwrap_or_default();
            let v: Value = serde_json::from_slice(&was).unwrap_or(Value::Null);
            if v["language"] != "en" {
                return Ok(()); // Parakeet only knows English
            }
            let heard = onto_sound(&v["segments"], source.shift);
            let name = crate::whisper::PARAKEET;
            let r = running(parakeet, true)?.transcribe(&sound, name, "", "en", &use_, Some(&heard), &show, &mut || go())?;
            write(&job, role, Some(Second::Own), name, "en", onto_video(&r["segments"], source.shift, source.duration), source.duration, false)?;
            if r["whisper"].is_array() && r["whisper"] != heard {
                let model = v["model"].as_str().unwrap_or("");
                let segments = onto_video(&r["whisper"], source.shift, source.duration);
                write(&job, role, Some(Second::Whispers(&was)), model, "en", segments, source.duration, false)?;
            }
            Ok(())
        })();
        let _ = std::fs::remove_file(&own);
        match result {
            Err(e) if e == CANCELED || e == PAUSED => return Err(e),
            Err(e) => {
                *parakeet = None;
                add_note(jr, &format!("{label}: no second opinion, because of a problem: {e}"));
            }
            Ok(()) => {}
        }
        lock(jr).parts[i].second = true;
        if !crate::voices::wanted() {
            drop_part_sound(&job.parts[i]);
        }
        save();
    }
    Ok(())
}

/// The Whisper (or Parakeet) that's running, or a new one.
fn running(whisper: &mut Option<Whisper>, second: bool) -> Result<&mut Whisper, String> {
    if whisper.as_mut().map(|w| w.alive()) != Some(true) {
        *whisper = Some(Whisper::start(second)?);
        set_loaded(second, true);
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

/// What's written after a second opinion.
enum Second<'a> {
    /// Parakeet's own transcript.
    Own,
    /// Whisper's transcript again, with doubtful words put right. This is how it was before: if
    /// it's not that any more, it's left alone.
    Whispers(&'a [u8]),
}

fn write(
    job: &Job,
    role: &str,
    second: Option<Second>,
    model: &str,
    language: &str,
    segments: Vec<Segment>,
    duration: f64,
    srt_on: bool,
) -> Result<(), String> {
    let _files = lock(&crate::checker::FILES);
    let main = format!("{role}.json");
    // it may have been corrected while Whisper was listening
    if second.is_none() && !job.replace_edits && has_corrections(job, role)? {
        return Err(CORRECTED.into());
    }
    if let Some(Second::Whispers(was)) = &second {
        if has_corrections(job, role)? || store::read_result(&job.out, &main)?.as_deref() != Some(*was) {
            return Ok(());
        }
    }
    for (out, clip) in places(job) {
        let t = Transcript {
            clip: &clip,
            track: role,
            model,
            language,
            duration,
            segments: segments.clone(),
        };
        let text = serde_json::to_vec_pretty(&t).map_err(|e| e.to_string())?;
        if let Some(Second::Own) = second {
            store::change(&out, &[(&format!("{}.json", second_role(role)), Some(&text))])?;
            continue;
        }
        let (sub, original) = (format!("{role}.srt"), format!("{role}.original.json"));
        let mut changes = vec![(main.as_str(), Some(text.as_slice()))];
        let subtitles = srt(timed(&segments));
        if srt_on || store::exists(&out, &sub) {
            changes.push((&sub, Some(subtitles.as_bytes())));
        }
        if second.is_none() {
            // it belonged to the transcript that's being replaced
            changes.push((&original, None));
            if ROLES.iter().any(|r| crate::checker::has_speakers(&out, r)) {
                changes.push((store::REPORT, None));
            }
        }
        store::change(&out, &changes)?;
        crate::checker::write_caption_beside(&out, &clip);
    }
    if !job.sound_only {
        remember(&job.clip, &job.out);
        if !job.twin.is_empty() {
            remember(&job.twin, &places(job)[1].0);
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
                .map(|i| store::shown(&j.out, &format!("{}.json", ROLES[i])).display().to_string())
                .next();
            json!({
                "id": j.id, "clip": j.clip, "name": j.name, "state": j.state, "error": j.error, "note": j.note,
                "phase": j.phase, "progress": round3(j.progress), "now": j.now, "second": j.second, "voices": j.voices, "soundOnly": j.sound_only,
                "mic": j.parts[0].track, "discord": j.parts[1].track,
                "micDone": j.parts[0].done, "discordDone": j.parts[1].done,
                "file": made, "out": j.out, "canRedo": !j.sound_only, "created": j.created,
                "whole": crate::shelf::is_whole(&j.out), "noVoices": no_voices(&j),
            })
        })
        .collect();
    let (game, loaded) = {
        let l = lock(&LANE);
        (l.game.clone(), l.loaded)
    };
    let model = lock(&st().cfg).tr_model.clone();
    json!({
        "jobs": jobs, "game": game, "loaded": loaded, "toCheck": crate::said::waiting(), "ready": crate::whisper::ready(&model),
        "model": model, "whisper": crate::whisper::status(),
        "defaultFolder": crate::whisper::app_folder("Transcripts").display().to_string(),
        "cleared": *lock(&crate::shelf::CLEARED),
    })
}

fn drop_part_sound(p: &Part) {
    if !p.sound.is_empty() {
        let _ = std::fs::remove_file(&p.sound);
    }
}

/// A job is taken off the list.
fn forget(j: &Job) {
    j.parts.iter().for_each(drop_part_sound);
    if j.state != "done" && !j.parts.iter().any(|p| p.done) {
        remember(&j.clip, ""); // not wanted, so it isn't added again when the app opens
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
    if what == "voicesAll" {
        for (j, _) in snapshot() {
            let mut j = lock(&j);
            if no_voices(&j) {
                voices_again(&mut j);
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
                forget(&j);
            }
            !finished
        });
        save();
        return Ok(());
    }
    let (jr, cancel) = find(id).ok_or("That item is no longer in the list")?;
    let mut j = lock(&jr);
    let [mic, discord] = crate::tracks::chosen().unwrap_or_default(); // looked for: it keeps its own
    match what {
        "cancel" if j.state == "waiting" => j.state = "canceled".into(),
        "cancel" => cancel.store(true, Ordering::SeqCst),
        "now" => j.now = true,
        "retry" if j.state == "failed" || j.state == "canceled" => {
            j.second &= j.parts.iter().all(|p| p.track == 0 || p.done);
            j.state = "waiting".into();
            j.error.clear();
        }
        "voices" if no_voices(&j) => voices_again(&mut j),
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
            if !crate::shelf::is_whole(&j.out) {
                crate::said::to_check(&j.out, None);
            }
            j.replace_edits = replace_edits;
            j.second = false;
            j.voices = false;
            for i in 0..2 {
                // corrected ones stay, unless they're to be replaced
                let kept = !replace_edits && j.parts[i].track > 0 && has_corrections(&j, ROLES[i])?;
                j.parts[i].done = kept;
                j.parts[i].second = false;
            }
            j.state = "waiting".into();
            j.error.clear();
        }
        "remove" if j.state == "working" => return Err("Cancel it first".into()),
        "remove" => {
            forget(&j);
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
    let titles: Vec<String> = t.iter().map(|t| t["title"].as_str().unwrap_or("").to_string()).collect();
    json!({ "clip": clip, "name": file_name(&clip), "tracks": t, "found": crate::tracks::guess(&titles) })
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
        let mut j = Job { out: at("a"), name: "a.mp4".into(), twin: at("a HDR.mp4"), twin_out: at("a HDR"), redo: true, sound_only: true, ..Default::default() };
        // loose files, whatever the setting says
        std::fs::write(at("a.mic.json"), "{}").unwrap();
        std::fs::write(at("a HDR.mic.json"), "{}").unwrap();
        let put = |j: &Job, second: Option<Second>| write(j, "mic", second, "m", "en", onto_video(&heard(), 0.0, 2.0), 2.0, false);
        put(&j, None).unwrap();
        // only the second copy was corrected: neither is touched
        let fixed = r#"{"clip":"a HDR.mp4","corrections":[{"line":0,"checked":true}]}"#;
        std::fs::write(at("a HDR.mic.json"), fixed).unwrap();
        std::fs::write(at("a HDR.mic.original.json"), "{}").unwrap();
        std::fs::write(at("a.mic.json"), "{}").unwrap();
        assert_eq!(put(&j, None).unwrap_err(), CORRECTED);
        assert_eq!(std::fs::read_to_string(at("a.mic.json")).unwrap(), "{}");
        assert_eq!(std::fs::read_to_string(at("a HDR.mic.json")).unwrap(), fixed);
        // Parakeet's file isn't affected
        put(&j, Some(Second::Own)).unwrap();
        assert!(dir.join("a.mic.parakeet.json").exists());
        // with a yes, the original of the old one goes too
        j.replace_edits = true;
        put(&j, None).unwrap();
        assert!(!crate::checker::corrected(&at("a HDR"), "mic") && !dir.join("a HDR.mic.original.json").exists());
        // Whisper's own is only improved if it's still the one that was sent to Parakeet
        let read = || std::fs::read(at("a.mic.json")).unwrap();
        let was = read();
        put(&j, Some(Second::Whispers(b"another one"))).unwrap();
        assert_eq!(read(), was);
        let better = |was: &[u8]| write(&j, "mic", Some(Second::Whispers(was)), "m", "en", vec![], 2.0, false).unwrap();
        better(&was);
        assert_ne!(read(), was);
        std::fs::write(at("a HDR.mic.json"), fixed).unwrap();
        let was = read();
        put(&j, Some(Second::Whispers(&was))).unwrap();
        assert_eq!((read(), std::fs::read_to_string(at("a HDR.mic.json")).unwrap()), (was, fixed.to_string()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn times_go_to_the_sound_and_back() {
        let mut h = heard();
        h[0]["words"][1]["start_raw"] = json!(0.4);
        let there = json!(onto_video(&onto_sound(&h, 0.25), 0.25, 9.0));
        assert_eq!(there, json!(onto_video(&h, 0.0, 9.0)));
        assert_eq!(onto_sound(&h, 0.25)[0]["words"][1]["start_raw"], 0.65);
        assert_eq!(onto_sound(&Value::Null, 0.25), Value::Null);
    }

    #[test]
    fn long_repeats_are_pointed_out() {
        let said = |text: &str| {
            let words = text.split(' ').enumerate().map(|(i, w)| Word { word: w.into(), start: i as f64, end: i as f64 + 0.5, confidence: 1.0, timing_suspect: false, possibly_invented: false, start_raw: None, heard_by_parakeet: false });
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
        marked[0]["words"][2] = json!({ "word": "run!", "start": 1.0, "end": 1.5, "confidence": 0.0, "start_raw": 0.9, "heard_by_parakeet": true });
        let text = serde_json::to_string(&onto_video(&marked, 0.0, 2.0)).unwrap();
        assert!(text.contains(r#""confidence":0.0,"start_raw":0.9,"heard_by_parakeet":true}"#), "{text}");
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

    #[test]
    fn recording_transcript_is_kept_unless_the_clip_has_its_own_readable_one() {
        let dir = std::env::temp_dir().join(format!("drop-source-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rec_out = dir.join("rec").display().to_string();
        let clip_out = dir.join("clip").display().to_string();
        let source = dir.join("rec.mp4").display().to_string();
        let readable = |name: &str| {
            format!(r#"{{"clip":"{name}","track":"mic","model":"m","language":"en","duration":2.0,"segments":[{{"start":0.0,"end":0.5,"text":"hi","words":[{{"word":"hi","start":0.0,"end":0.5,"confidence":0.9}}]}}]}}"#)
        };
        std::fs::write(store::loose_for(&rec_out, "mic.json"), readable("rec.mp4")).unwrap();
        // no clip transcript yet
        assert_eq!(recording_transcript_to_drop(&source, &clip_out), None);
        // the clip's file is there but can't be read
        std::fs::write(store::loose_for(&clip_out, "mic.json"), "not json").unwrap();
        assert_eq!(recording_transcript_to_drop(&source, &clip_out), None);
        // a separate readable clip transcript: safe to drop the recording's
        std::fs::write(store::loose_for(&clip_out, "mic.json"), readable("clip.mp4")).unwrap();
        assert_eq!(recording_transcript_to_drop(&source, &clip_out), Some(rec_out.clone()));
        // the clip shares the recording's own transcript place, not a separate one
        assert_eq!(recording_transcript_to_drop(&source, &rec_out), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recording_transcript_needs_a_readable_clip_copy_of_every_track() {
        let dir = std::env::temp_dir().join(format!("drop-source-tracks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let readable = |clip: &str, role: &str| {
            format!(r#"{{"clip":"{clip}","track":"{role}","model":"m","language":"en","duration":2.0,"segments":[{{"start":0.0,"end":0.5,"text":"hi","words":[{{"word":"hi","start":0.0,"end":0.5,"confidence":0.9}}]}}]}}"#)
        };
        let empty = |clip: &str, role: &str| {
            format!(r#"{{"clip":"{clip}","track":"{role}","model":"m","language":"en","duration":0.0,"segments":[]}}"#)
        };
        let case = |name: &str| {
            let d = dir.join(name);
            std::fs::create_dir_all(&d).unwrap();
            (d.join("rec").display().to_string(), d.join("clip").display().to_string(), d.join("rec.mp4").display().to_string())
        };
        let both_rec = |rec_out: &str| {
            std::fs::write(store::loose_for(rec_out, "mic.json"), readable("rec.mp4", "mic")).unwrap();
            std::fs::write(store::loose_for(rec_out, "discord.json"), readable("rec.mp4", "discord")).unwrap();
        };
        let both_clip = |clip_out: &str| {
            std::fs::write(store::loose_for(clip_out, "mic.json"), readable("clip.mp4", "mic")).unwrap();
            std::fs::write(store::loose_for(clip_out, "discord.json"), readable("clip.mp4", "discord")).unwrap();
        };

        // the clip only has mic: the recording's discord transcript must stay
        let (rec_out, clip_out, source) = case("clip-mic-only");
        both_rec(&rec_out);
        std::fs::write(store::loose_for(&clip_out, "mic.json"), readable("clip.mp4", "mic")).unwrap();
        assert_eq!(recording_transcript_to_drop(&source, &clip_out), None);

        // the clip's discord file is there but can't be read
        let (rec_out, clip_out, source) = case("clip-discord-invalid");
        both_rec(&rec_out);
        std::fs::write(store::loose_for(&clip_out, "mic.json"), readable("clip.mp4", "mic")).unwrap();
        std::fs::write(store::loose_for(&clip_out, "discord.json"), "not json").unwrap();
        assert_eq!(recording_transcript_to_drop(&source, &clip_out), None);

        // both tracks readable in the clip, discord with no segments still counts
        let (rec_out, clip_out, source) = case("clip-both");
        both_rec(&rec_out);
        std::fs::write(store::loose_for(&clip_out, "mic.json"), readable("clip.mp4", "mic")).unwrap();
        std::fs::write(store::loose_for(&clip_out, "discord.json"), empty("clip.mp4", "discord")).unwrap();
        assert_eq!(recording_transcript_to_drop(&source, &clip_out), Some(rec_out));

        // a recording with only mic doesn't ask the clip for discord
        let (rec_out, clip_out, source) = case("rec-mic-only");
        std::fs::write(store::loose_for(&rec_out, "mic.json"), readable("rec.mp4", "mic")).unwrap();
        std::fs::write(store::loose_for(&clip_out, "mic.json"), readable("clip.mp4", "mic")).unwrap();
        assert_eq!(recording_transcript_to_drop(&source, &clip_out), Some(rec_out));

        // the recording's own discord file can't be read
        let (rec_out, clip_out, source) = case("rec-discord-unreadable");
        std::fs::write(store::loose_for(&rec_out, "mic.json"), readable("rec.mp4", "mic")).unwrap();
        std::fs::write(store::loose_for(&rec_out, "discord.json"), "not json").unwrap();
        both_clip(&clip_out);
        assert_eq!(recording_transcript_to_drop(&source, &clip_out), None);

        // the recording's tracks are in a valid zip
        let (rec_out, clip_out, source) = case("zip-both");
        let zipped = store::zip(&[
            (format!("{}.mic.json", file_name(&rec_out)), readable("rec.mp4", "mic").into_bytes()),
            (format!("{}.discord.json", file_name(&rec_out)), readable("rec.mp4", "discord").into_bytes()),
        ])
        .unwrap();
        std::fs::write(store::zip_for(&rec_out), zipped).unwrap();
        both_clip(&clip_out);
        assert_eq!(recording_transcript_to_drop(&source, &clip_out), Some(rec_out));

        let (rec_out, clip_out, source) = case("zip-clip-mic-only");
        let zipped = store::zip(&[
            (format!("{}.mic.json", file_name(&rec_out)), readable("rec.mp4", "mic").into_bytes()),
            (format!("{}.discord.json", file_name(&rec_out)), readable("rec.mp4", "discord").into_bytes()),
        ])
        .unwrap();
        std::fs::write(store::zip_for(&rec_out), zipped).unwrap();
        std::fs::write(store::loose_for(&clip_out, "mic.json"), readable("clip.mp4", "mic")).unwrap();
        assert_eq!(recording_transcript_to_drop(&source, &clip_out), None);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recording_transcript_is_kept_for_a_reused_clip_name() {
        let dir = std::env::temp_dir().join(format!("drop-source-reused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rec_out = dir.join("rec").display().to_string();
        let source = dir.join("rec.mp4").display().to_string();
        let old_clip = dir.join("clip").display().to_string();
        let new_clip = dir.join("clip-1").display().to_string();
        let readable = |clip: &str, role: &str| {
            format!(r#"{{"clip":"{clip}","track":"{role}","model":"m","language":"en","duration":2.0,"segments":[{{"start":0.0,"end":0.5,"text":"hi","words":[{{"word":"hi","start":0.0,"end":0.5,"confidence":0.9}}]}}]}}"#)
        };
        let both = |out: &str, clip: &str| {
            for role in ROLES {
                std::fs::write(store::loose_for(out, &format!("{role}.json")), readable(clip, role)).unwrap();
            }
        };
        both(&rec_out, "rec.mp4");
        // an older clip with the same name was deleted, and its transcript is still there
        both(&old_clip, "clip.mp4");
        // the new export gets no transcript
        assert_eq!(recording_transcript_to_drop(&source, ""), None);
        // a fresh place for the new clip, still empty
        assert_eq!(recording_transcript_to_drop(&source, &new_clip), None);
        // once the new clip has both tracks, the recording's transcript can be dropped
        both(&new_clip, "clip.mp4");
        assert_eq!(recording_transcript_to_drop(&source, &new_clip), Some(rec_out));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recording_transcript_must_be_made_from_the_recording() {
        let dir = std::env::temp_dir().join(format!("drop-source-other-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rec_out = dir.join("rec").display().to_string();
        let clip_out = dir.join("clip").display().to_string();
        let source = dir.join("rec.mp4").display().to_string();
        let readable = |clip: &str| {
            format!(r#"{{"clip":"{clip}","track":"mic","model":"m","language":"en","duration":2.0,"segments":[{{"start":0.0,"end":0.5,"text":"hi","words":[{{"word":"hi","start":0.0,"end":0.5,"confidence":0.9}}]}}]}}"#)
        };
        // found by name for the recording, but made from a different video
        std::fs::write(store::loose_for(&rec_out, "mic.json"), readable("other.mp4")).unwrap();
        std::fs::write(store::loose_for(&clip_out, "mic.json"), readable("clip.mp4")).unwrap();
        assert_eq!(crate::shelf::existing(&source), Some(rec_out.clone()));
        assert_eq!(recording_transcript_to_drop(&source, &clip_out), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recording_transcript_files_must_all_be_readable() {
        let dir = std::env::temp_dir().join(format!("drop-source-readable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let readable = |clip: &str, role: &str| {
            format!(r#"{{"clip":"{clip}","track":"{role}","model":"m","language":"en","duration":2.0,"segments":[{{"start":0.0,"end":0.5,"text":"hi","words":[{{"word":"hi","start":0.0,"end":0.5,"confidence":0.9}}]}}]}}"#)
        };
        let case = |name: &str| {
            let d = dir.join(name);
            std::fs::create_dir_all(&d).unwrap();
            d.join("rec").display().to_string()
        };
        let zip_of = |out: &str| {
            store::zip(&[
                (format!("{}.mic.json", file_name(out)), readable("rec.mp4", "mic").into_bytes()),
                (format!("{}.discord.json", file_name(out)), readable("rec.mp4", "discord").into_bytes()),
            ])
            .unwrap()
        };

        // a damaged zip beside a good loose file can't be read
        let out = case("damaged-zip");
        std::fs::write(store::loose_for(&out, "mic.json"), readable("rec.mp4", "mic")).unwrap();
        std::fs::write(store::zip_for(&out), "broken").unwrap();
        assert!(!recording_transcript_readable(&out));

        // a good zip beside a loose discord.json hides the loose file from store::read
        let out = case("zip-and-loose");
        std::fs::write(store::zip_for(&out), zip_of(&out)).unwrap();
        std::fs::write(store::loose_for(&out, "discord.json"), readable("rec.mp4", "discord")).unwrap();
        assert!(!recording_transcript_readable(&out));

        // a good zip on its own can be read
        let out = case("good-zip");
        std::fs::write(store::zip_for(&out), zip_of(&out)).unwrap();
        assert!(recording_transcript_readable(&out));

        // good loose files on their own can be read
        let out = case("good-loose");
        for role in ROLES {
            std::fs::write(store::loose_for(&out, &format!("{role}.json")), readable("rec.mp4", role)).unwrap();
        }
        assert!(recording_transcript_readable(&out));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recording_transcript_must_belong_to_the_recording() {
        let dir = std::env::temp_dir().join(format!("drop-source-belong-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rec_dir = dir.join("recordings");
        let clips_dir = dir.join("Clips");
        std::fs::create_dir_all(&rec_dir).unwrap();
        std::fs::create_dir_all(&clips_dir).unwrap();
        let source = rec_dir.join("rec.mp4").display().to_string();
        let beside = rec_dir.join("rec").display().to_string();
        let in_clips = clips_dir.join("rec").display().to_string();
        let readable = |clip: &str| {
            format!(r#"{{"clip":"{clip}","track":"mic","model":"m","language":"en","duration":2.0,"segments":[{{"start":0.0,"end":0.5,"text":"hi","words":[{{"word":"hi","start":0.0,"end":0.5,"confidence":0.9}}]}}]}}"#)
        };
        // an older Immich-only clip with the recording's name, kept in Clips
        std::fs::write(store::loose_for(&in_clips, "mic.json"), readable("rec.mp4")).unwrap();
        assert!(!belongs_to_recording(&source, &in_clips, false, &[]));
        // the app's record of this recording having been transcribed there is proof
        let done = vec![(source.clone(), in_clips.clone())];
        assert!(belongs_to_recording(&source, &in_clips, false, &done));
        // an entry for another recording isn't
        let other = vec![(rec_dir.join("other.mp4").display().to_string(), in_clips.clone())];
        assert!(!belongs_to_recording(&source, &in_clips, false, &other));
        // beside the recording and made from it
        std::fs::write(store::loose_for(&beside, "mic.json"), readable("rec.mp4")).unwrap();
        assert!(belongs_to_recording(&source, &beside, false, &[]));
        // beside the recording but made from another name
        std::fs::write(store::loose_for(&beside, "mic.json"), readable("other.mp4")).unwrap();
        assert!(!belongs_to_recording(&source, &beside, false, &[]));
        // a whole recording's transcript is always its own
        assert!(belongs_to_recording(&source, &in_clips, true, &[]));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
