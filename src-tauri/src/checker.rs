//! The transcript checker: reading a clip's transcripts, and saving corrections to them.
//!
//! Corrections go into the transcript itself (`<clip>.mic.json`), so other programs pick them up.
//! The first one copies the file, untouched, to `<clip>.mic.original.json`. From then on the
//! transcript is always worked out from that original plus the list of corrections, which is kept
//! in the transcript under "corrections". So correcting a line twice doesn't blur its times, and
//! every line can go back to what it was.
//!
//! What was in the file before keeps its name and meaning. New are "corrections", "speaker" and
//! "checked" on a line, and "corrected" and "timing_estimated" on a word.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha1::{Digest, Sha1};

use crate::app::*;
use crate::transcribe::{file_for, ROLES};
use crate::util::*;

/// Held while transcripts are written, here or by the transcribing lane.
pub static FILES: Mutex<()> = Mutex::new(());

fn off(x: &bool) -> bool {
    !*x
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
struct Word {
    word: String,
    start: f64,
    end: f64,
    confidence: f64,
    #[serde(skip_serializing_if = "off")]
    timing_suspect: bool,
    #[serde(skip_serializing_if = "off")]
    possibly_invented: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_raw: Option<f64>,
    /// Typed by hand.
    #[serde(skip_serializing_if = "off")]
    corrected: bool,
    /// Its start was worked out from the words around it, not heard.
    #[serde(skip_serializing_if = "off")]
    timing_estimated: bool,
    /// Anything this version doesn't know stays in the file.
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
struct Segment {
    start: f64,
    end: f64,
    text: String,
    words: Vec<Word>,
    #[serde(skip_serializing_if = "Option::is_none")]
    speaker: Option<String>,
    /// Somebody listened to it and it's right.
    #[serde(skip_serializing_if = "off")]
    checked: bool,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
struct Transcript {
    clip: String,
    track: String,
    model: String,
    language: String,
    duration: f64,
    segments: Vec<Segment>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    corrections: Vec<Correction>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// What was changed on one line.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Correction {
    /// The line's place in the original, counted from 0.
    line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    /// "" takes away a name the original has.
    #[serde(skip_serializing_if = "Option::is_none")]
    speaker: Option<String>,
    #[serde(skip_serializing_if = "off")]
    removed: bool,
    #[serde(skip_serializing_if = "off")]
    checked: bool,
    /// Only some words were swapped for Parakeet's, so the rest of the line can still be doubtful.
    #[serde(skip_serializing_if = "off")]
    partly: bool,
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn tidy(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A word without capitals and punctuation, to compare it.
fn plain(word: &str) -> String {
    word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// A word as it's said in full, so "gonna" and "going to" are the same.
fn in_full(word: &str) -> String {
    let p = plain(word);
    const SHORT: [(&str, &str); 8] = [
        ("gonna", "goingto"), ("wanna", "wantto"), ("gotta", "gotto"), ("kinda", "kindof"),
        ("sorta", "sortof"), ("dunno", "dontknow"), ("gimme", "giveme"), ("lemme", "letme"),
    ];
    SHORT.iter().find(|(s, _)| *s == p).map_or(p, |(_, long)| long.to_string())
}

/// How different two words are: 0 the same, 1 nothing in common.
fn distance(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut before = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let same = before + usize::from(a[i - 1] != b[j - 1]);
            before = row[j];
            row[j] = same.min(row[j] + 1).min(row[j - 1] + 1);
        }
    }
    row[b.len()] as f64 / a.len().max(b.len()) as f64
}

// ---------------------------------------------------------------------------------------------
// Times for corrected words
// ---------------------------------------------------------------------------------------------

/// The words of a line as they're written: usually one each, but "10" and "%" are one in "10%".
fn units(s: &Segment) -> Vec<Vec<Word>> {
    let mut out = vec![];
    let mut words = s.words.iter();
    for t in s.text.split_whitespace() {
        let (mut unit, mut text) = (vec![], String::new());
        while text != t {
            match words.next() {
                Some(w) if t.starts_with(&format!("{text}{}", w.word)) && !w.word.is_empty() => {
                    text.push_str(&w.word);
                    unit.push(w.clone());
                }
                _ => return s.words.iter().map(|w| vec![w.clone()]).collect(),
            }
        }
        out.push(unit);
    }
    if words.next().is_some() {
        return s.words.iter().map(|w| vec![w.clone()]).collect();
    }
    out
}

/// Which old words became which new ones: (number of old words, number of new words), in order.
fn match_words(old: &[String], new: &[String]) -> Vec<(usize, usize)> {
    let whole = |words: &[String]| words.iter().map(|w| in_full(w)).collect::<String>();
    let differ = |a: &[String], b: &[String]| distance(&whole(a), &whole(b));
    let cost = |a: &[String], b: &[String]| -> Option<f64> {
        Some(match (a.len(), b.len()) {
            (0, 1) | (1, 0) => 1.0,
            (1, 1) if a == b => 0.0,
            (1, 1) if plain(&a[0]) == plain(&b[0]) => 0.1,
            (1, 1) => 0.4 + 1.2 * differ(a, b),
            // several words written as one, or one as several ("some thing", "gonna"). Only when
            // that explains it better than one of them on its own.
            _ => {
                let together = differ(a, b);
                let (many, one) = if a.len() > 1 { (a, b) } else { (b, a) };
                if many.iter().any(|w| differ(std::slice::from_ref(w), one) <= together) {
                    return None;
                }
                0.5 + 1.2 * together
            }
        })
    };
    const STEPS: [(usize, usize); 7] = [(1, 1), (2, 1), (3, 1), (1, 2), (1, 3), (1, 0), (0, 1)];
    let (n, m) = (old.len(), new.len());
    let mut best = vec![vec![(f64::MAX, (0, 0)); m + 1]; n + 1];
    best[0][0].0 = 0.0;
    for i in 0..=n {
        for j in 0..=m {
            for (a, b) in STEPS {
                if a > i || b > j || best[i - a][j - b].0 == f64::MAX {
                    continue;
                }
                if let Some(c) = cost(&old[i - a..i], &new[j - b..j]) {
                    let c = best[i - a][j - b].0 + c;
                    if c < best[i][j].0 - 1e-9 {
                        best[i][j] = (c, (a, b));
                    }
                }
            }
        }
    }
    let (mut i, mut j, mut out) = (n, m, vec![]);
    while i + j > 0 {
        let step = best[i][j].1;
        out.push(step);
        i -= step.0;
        j -= step.1;
    }
    out.reverse();
    out
}

/// Divides a stretch of time over words, by how long they are.
fn divide(words: &[String], start: f64, end: f64) -> Vec<(f64, f64)> {
    let size = |w: &String| plain(w).chars().count().max(1) as f64;
    let all: f64 = words.iter().map(size).sum();
    let mut at = start;
    words
        .iter()
        .map(|w| {
            let from = at;
            at += (end - start) * size(w) / all;
            (from, at)
        })
        .collect()
}

fn typed(word: &str, (start, end): (f64, f64)) -> Word {
    Word { word: word.into(), start, end, confidence: 1.0, corrected: true, ..Default::default() }
}

/// The words of a corrected line, with times. Words that weren't touched stay exactly as they
/// are, and a retyped word gets the time of the one it replaces. A word that wasn't there before
/// goes into the pause next to the word before it, or shares that word's time if there's no pause.
/// `room` is how far the line may reach before it runs into the ones around it.
fn retime(line: &Segment, text: &str, room: (f64, f64)) -> Vec<Word> {
    let old = units(line);
    let written: Vec<String> = old.iter().map(|u| u.iter().map(|w| w.word.as_str()).collect()).collect();
    let new: Vec<String> = text.split_whitespace().map(String::from).collect();
    if old.is_empty() {
        return divide(&new, line.start, line.end)
            .into_iter()
            .zip(&new)
            .map(|(t, w)| Word { timing_estimated: true, ..typed(w, (round3(t.0), round3(t.1))) })
            .collect();
    }

    let mut out: Vec<Word> = vec![];
    let mut waiting: Vec<String> = vec![]; // new words without a time yet
    let (mut i, mut j) = (0, 0);
    for (a, b) in match_words(&written, &new) {
        let (from, to) = (&old[i..i + a], &new[j..j + b]);
        let before = &written[i..i + a];
        i += a;
        j += b;
        if a == 0 {
            waiting.extend_from_slice(to);
            continue;
        }
        if b == 0 {
            continue;
        }
        let first = &from[0][0];
        let last = from.last().and_then(|u| u.last()).unwrap_or(first);
        let mut now: Vec<Word> = if before == to {
            from.concat()
        } else {
            divide(to, first.start, last.end)
                .into_iter()
                .zip(to)
                .enumerate()
                .map(|(k, (t, w))| Word { timing_estimated: k > 0, ..typed(w, t) })
                .collect()
        };
        if before != to {
            // it still starts where the old word did
            now[0].timing_suspect = first.timing_suspect;
            now[0].start_raw = first.start_raw;
        }
        place(&mut out, &mut waiting, Some(&mut now[0]), room);
        out.extend(now);
    }
    place(&mut out, &mut waiting, None, room);

    let mut at = f64::MIN;
    for w in &mut out {
        w.start = round3(w.start).max(at);
        w.end = round3(w.end).max(round3(w.start + 0.001));
        at = w.end;
    }
    out
}

/// Finds a time for the words in `waiting`, between the last word of `out` and `next`.
fn place(out: &mut Vec<Word>, waiting: &mut Vec<String>, next: Option<&mut Word>, room: (f64, f64)) {
    if waiting.is_empty() {
        return;
    }
    let words = std::mem::take(waiting);
    let need: f64 = words.iter().map(|w| (plain(w).chars().count() as f64 * 0.06).clamp(0.12, 0.6)).sum();
    let from = out.last().map_or(room.0, |w| w.end);
    let to = next.as_ref().map_or(room.1, |w| w.start);
    let times = if to - from >= need * 0.5 {
        let long = need.min(to - from);
        // right after the word before it, or right before the first word of the line
        let start = if out.is_empty() { to - long } else { from };
        divide(&words, start, start + long)
    } else if let Some(before) = out.last_mut() {
        let mut all = vec![before.word.clone()];
        all.extend_from_slice(&words);
        let mut times = divide(&all, before.start, to.max(before.end));
        before.end = times.remove(0).1;
        times
    } else if let Some(next) = next {
        let mut all = words.clone();
        all.push(next.word.clone());
        let mut times = divide(&all, from.min(next.start), next.end);
        next.start = times.pop().unwrap_or_default().0;
        next.timing_estimated = true;
        times
    } else {
        divide(&words, from, to.max(from))
    };
    out.extend(words.iter().zip(times).map(|(w, t)| Word { timing_estimated: true, ..typed(w, t) }));
}

/// A line of the original with its correction. None = taken out.
fn corrected_line(lines: &[Segment], i: usize, duration: f64, c: &Correction) -> Option<Segment> {
    if c.removed {
        return None;
    }
    let mut s = lines[i].clone();
    if let Some(text) = &c.text {
        // halfway into the pause on each side, so two lines never use the same one
        let before = if i > 0 { (lines[i - 1].end + s.start) / 2.0 } else { 0.0 };
        let after = match lines.get(i + 1) {
            Some(n) => (s.end + n.start) / 2.0,
            None if duration > 0.0 => duration,
            None => s.end + 1.0,
        };
        s.words = retime(&s, text, (before.min(s.start), after.max(s.end)));
        s.text = text.clone();
        if let (Some(a), Some(b)) = (s.words.first(), s.words.last()) {
            (s.start, s.end) = (a.start, b.end);
        }
    }
    match c.speaker.as_deref() {
        Some("") => s.speaker = None,
        Some(name) => s.speaker = Some(name.into()),
        None => {}
    }
    s.checked |= c.checked || (c.text.is_some() && !c.partly);
    Some(s)
}

fn apply(original: &Transcript, corrections: &[Correction]) -> Transcript {
    let lines = &original.segments;
    let mut t = original.clone();
    t.segments = (0..lines.len())
        .filter_map(|i| match corrections.iter().find(|c| c.line == i) {
            Some(c) => corrected_line(lines, i, original.duration, c),
            None => Some(lines[i].clone()),
        })
        .collect();
    t.corrections = corrections.to_vec();
    t
}

/// A correction in its shortest form, or None if it changes nothing.
fn clean(mut c: Correction, line: &Segment) -> Option<Correction> {
    c.text = c.text.map(|t| tidy(&t)).filter(|t| *t != tidy(&line.text));
    if c.text.as_deref() == Some("") {
        c.text = None;
        c.removed = true;
    }
    c.speaker = c.speaker.map(|s| tidy(&s)).filter(|s| *s != line.speaker.clone().unwrap_or_default());
    c.checked &= !line.checked;
    c.partly &= c.text.is_some();
    (c != Correction { line: c.line, ..Default::default() }).then_some(c)
}

// ---------------------------------------------------------------------------------------------
// The second opinion
// ---------------------------------------------------------------------------------------------

/// Words that mean the same however they're written.
fn sound_of(word: &str) -> String {
    let p = in_full(word);
    let numbers = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];
    match p.as_str() {
        "okay" => "ok".into(),
        "alright" => "allright".into(),
        _ => numbers.iter().position(|n| *n == p).map_or(p, |n| n.to_string()),
    }
}

/// A stretch of a line where the other program heard something else.
#[derive(Serialize, Debug, PartialEq)]
struct Stretch {
    /// The words it's about: from this one up to, but not including, `to`. The same = none, it
    /// heard something extra before `from`.
    from: usize,
    to: usize,
    /// What it heard, ready to go in their place. "" = nothing.
    heard: String,
}

/// The other program's words, written so they fit where they go: with the punctuation that was
/// there, and a capital only where there was one or where it isn't just its own sentence starting.
fn fitted(ours: &[Word], theirs: &[&Word], starts_sentence: bool) -> String {
    if theirs.is_empty() {
        return String::new();
    }
    let mut text = theirs.iter().map(|w| w.word.as_str()).collect::<Vec<_>>().join(" ");
    let end = |w: &str| w.trim_end_matches(|c: char| !c.is_alphanumeric()).len();
    text.truncate(end(&text));
    if let Some(last) = ours.last() {
        text.push_str(&last.word[end(&last.word)..]);
    }
    let Some(first) = text.chars().next() else { return text };
    let rest = &text[first.len_utf8()..];
    let was = ours.first().and_then(|w| w.word.chars().find(|c| c.is_alphabetic()));
    let is_i = first == 'I' && !rest.starts_with(char::is_alphanumeric);
    if was.is_some_and(char::is_uppercase) {
        first.to_uppercase().chain(rest.chars()).collect()
    } else if starts_sentence && !is_i {
        first.to_lowercase().chain(rest.chars()).collect()
    } else {
        text
    }
}

/// Where the other program heard something else.
fn differences(line: &Segment, other: &[Word]) -> Vec<Stretch> {
    const NEAR: f64 = 0.6;
    let ours: Vec<String> = line.words.iter().map(|w| sound_of(&w.word)).collect();
    let near: Vec<&Word> = other
        .iter()
        .filter(|w| {
            let mid = (w.start + w.end) / 2.0;
            mid > line.start - NEAR && mid < line.end + NEAR && !["", "uh", "um", "erm"].contains(&plain(&w.word).as_str())
        })
        .collect();
    let theirs: Vec<String> = near.iter().map(|w| sound_of(&w.word)).collect();
    // words just outside the line probably belong to the one next to it
    let inside = |w: &Word| (w.start + w.end) / 2.0 > line.start && (w.start + w.end) / 2.0 < line.end;
    let (n, m) = (ours.len(), theirs.len());
    let extra = |i: usize, j: usize| if (i == 0 || i == n) && !inside(near[j]) { 0.0 } else { 0.8 };
    let mut cost = vec![vec![0.0f64; m + 1]; n + 1];
    for i in 0..=n {
        for j in 0..=m {
            let mut c = if i + j == 0 { 0.0 } else { f64::MAX };
            if i > 0 {
                c = c.min(cost[i - 1][j] + 1.1);
            }
            if j > 0 {
                c = c.min(cost[i][j - 1] + extra(i, j - 1));
            }
            if i > 0 && j > 0 {
                c = c.min(cost[i - 1][j - 1] + f64::from(ours[i - 1] != theirs[j - 1]));
            }
            cost[i][j] = c;
        }
    }
    // from the end back: stretches where the two differ, between words they agree on
    let mut out = vec![];
    let mut stretch: (Vec<usize>, Vec<usize>) = (vec![], vec![]);
    let mut finish = |s: &mut (Vec<usize>, Vec<usize>), before: Option<usize>| {
        let (mut a, mut b) = std::mem::take(s);
        a.reverse();
        b.reverse();
        let together = |all: &[String], of: &[usize]| of.iter().map(|k| all[*k].as_str()).collect::<String>();
        if together(&ours, &a) == together(&theirs, &b) {
            return; // "kill joy" and "killjoy"
        }
        let from = a.first().copied().unwrap_or(before.map_or(0, |k| k + 1));
        let to = from + a.len();
        let heard: Vec<&Word> = b.iter().map(|k| near[*k]).collect();
        let starts = b.first().is_some_and(|k| *k == 0 || near[*k - 1].word.ends_with(['.', '?', '!']));
        out.push(Stretch { from, to, heard: fitted(&line.words[from..to], &heard, starts) });
    };
    let (mut i, mut j) = (n, m);
    let is = |a: f64, b: f64| (a - b).abs() < 1e-9;
    while i + j > 0 {
        let c = cost[i][j];
        if i > 0 && j > 0 && ours[i - 1] == theirs[j - 1] && is(c, cost[i - 1][j - 1]) {
            finish(&mut stretch, Some(i - 1));
            (i, j) = (i - 1, j - 1);
        } else if i > 0 && j > 0 && is(c, cost[i - 1][j - 1] + 1.0) {
            stretch.0.push(i - 1);
            stretch.1.push(j - 1);
            (i, j) = (i - 1, j - 1);
        } else if j > 0 && is(c, cost[i][j - 1] + extra(i, j - 1)) {
            if extra(i, j - 1) > 0.0 {
                stretch.1.push(j - 1);
            }
            j -= 1;
        } else {
            stretch.0.push(i - 1);
            i -= 1;
        }
    }
    if n > 0 {
        finish(&mut stretch, None);
    }
    out.reverse();
    out
}

// ---------------------------------------------------------------------------------------------
// The files
// ---------------------------------------------------------------------------------------------

pub fn original_for(out: &str, role: &str) -> PathBuf {
    file_for(out, role, "original.json")
}

fn read(b: &[u8]) -> Result<Transcript, String> {
    let text = String::from_utf8_lossy(b);
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("This transcript can't be read: {e}"))
}

/// Has this transcript been corrected by hand?
pub fn corrected(out: &str, role: &str) -> bool {
    read_json(&file_for(out, role, "json")).is_ok_and(|v| v["corrections"].as_array().is_some_and(|c| !c.is_empty()))
}

struct Opened {
    /// The transcript file as it is now.
    now: Vec<u8>,
    original: Transcript,
    corrections: Vec<Correction>,
    /// The original has a file of its own.
    kept: bool,
}

fn open(out: &str, role: &str) -> Result<Opened, String> {
    let f = file_for(out, role, "json");
    let now = std::fs::read(&f).map_err(|e| format!("Couldn't read {}: {e}", f.display()))?;
    let mut t = read(&now)?;
    let corrections = std::mem::take(&mut t.corrections);
    if !corrections.is_empty() {
        if let Ok(b) = std::fs::read(original_for(out, role)) {
            let mut original = read(&b)?;
            original.corrections.clear();
            if original.clip == t.clip {
                return Ok(Opened { now, original, corrections, kept: true });
            }
        }
    }
    // never corrected, or its original is gone (the clip was moved without it): the lines as they
    // are now are the ones to start from
    Ok(Opened { now, original: t, corrections: vec![], kept: false })
}

fn version(b: &[u8]) -> String {
    Sha1::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn track(out: &str, role: &str) -> Result<Value, String> {
    let o = open(out, role)?;
    let second: Option<Transcript> = std::fs::read(file_for(out, role, "parakeet.json")).ok().and_then(|b| read(&b).ok());
    let heard: Option<Vec<Word>> = second.map(|t| t.segments.into_iter().flat_map(|s| s.words).collect());
    let all = &o.original.segments;
    let lines: Vec<Value> = all
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let c = o.corrections.iter().find(|c| c.line == i);
            let now = match c {
                Some(c) => corrected_line(all, i, o.original.duration, c),
                None => Some(s.clone()),
            };
            let differs: Vec<Stretch> = match (&heard, &now) {
                (Some(h), Some(now)) if !now.checked => differences(now, h),
                _ => vec![],
            };
            json!({ "line": i, "start": s.start, "end": s.end, "text": s.text, "now": now, "correction": c, "differs": differs })
        })
        .collect();
    Ok(json!({
        "role": role, "file": file_for(out, role, "json").display().to_string(), "version": version(&o.now),
        "clip": o.original.clip, "model": o.original.model, "second": heard.is_some(),
        "corrected": !o.corrections.is_empty(), "lines": lines,
    }))
}

/// Both transcripts of a clip. `out` says where they are, "" = work it out.
pub fn load(clip: &str, out: &str) -> Value {
    let out = if out.is_empty() { crate::transcribe::find_out(clip) } else { out.to_string() };
    let _files = lock(&FILES);
    let tracks: Vec<Value> = ROLES
        .iter()
        .filter(|r| file_for(&out, r, "json").is_file())
        .map(|r| track(&out, r).unwrap_or_else(|e| json!({ "role": r, "error": e, "lines": [] })))
        .collect();
    json!({ "out": out, "tracks": tracks })
}

/// Saves corrections. Each one replaces what was corrected on that line before, and one that
/// changes nothing puts the line back. `seen` is the version of the file the window was showing.
pub fn save(out: &str, role: &str, seen: &str, changes: Vec<Correction>) -> Result<Value, String> {
    if !ROLES.contains(&role) {
        return Err("There's no such track".into());
    }
    let _files = lock(&FILES);
    if crate::transcribe::being_replaced(out, role) {
        return Err("This transcript is waiting to be redone. Cancel that in the queue first, or correct the new one".into());
    }
    let o = open(out, role)?;
    if version(&o.now) != seen {
        return Err("This transcript was changed since it was opened, so it's shown again. Please make that change once more".into());
    }
    let mut all = o.corrections;
    for c in changes {
        let line = o.original.segments.get(c.line).ok_or("That line no longer exists")?;
        all.retain(|x| x.line != c.line);
        all.extend(clean(c, line));
    }
    all.sort_by_key(|c| c.line);

    let main = file_for(out, role, "json");
    let kept = original_for(out, role);
    let put = |f: &Path, b: &[u8]| write_atomic(f, b).map_err(|e| format!("Couldn't save {}: {e}", f.display()));
    let result = apply(&o.original, &all);
    if !all.is_empty() {
        if !o.kept {
            put(&kept, &o.now)?;
        }
        put(&main, serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?.as_bytes())?;
    } else if o.kept {
        // nothing left: exactly the file it was
        put(&main, &std::fs::read(&kept).map_err(|e| e.to_string())?)?;
        let _ = std::fs::remove_file(&kept);
    }
    crate::transcribe::corrected_again(out);
    let sub = file_for(out, role, "srt");
    if sub.is_file() {
        let words = result.segments.iter().flat_map(|s| &s.words).map(|w| (w.start, w.end, w.word.as_str()));
        put(&sub, crate::transcribe::srt(words).as_bytes())?;
    }
    track(out, role)
}

/// Puts files into a new zip file.
pub fn zip(files: &[PathBuf], to: &Path) -> Result<(), String> {
    use std::io::Write;
    let _files = lock(&FILES);
    let make = || -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        let how = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for f in files {
            z.start_file(file_name(&f.display().to_string()), how)?;
            z.write_all(&std::fs::read(f)?)?;
        }
        Ok(z.finish()?.into_inner())
    };
    let bytes = make().map_err(|e| format!("Couldn't make the zip file: {e}"))?;
    write_atomic(to, &bytes).map_err(|e| format!("Couldn't save {}: {e}", to.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zip_holds_only_the_transcripts() {
        let dir = std::env::temp_dir().join(format!("zip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["a.mp4", "a.mic.json", "a.mic.original.json", "a.discord.srt", "ab.mic.json"] {
            std::fs::write(dir.join(n), format!("{n} é")).unwrap();
        }
        let to = dir.join("a transcripts.zip");
        zip(&crate::transcribe::files_of(&dir.join("a").display().to_string()), &to).unwrap();
        let mut z = zip::ZipArchive::new(std::fs::File::open(&to).unwrap()).unwrap();
        assert_eq!(z.file_names().collect::<Vec<_>>(), ["a.mic.json", "a.mic.original.json", "a.discord.srt"]);
        assert_eq!(std::io::read_to_string(z.by_name("a.mic.json").unwrap()).unwrap(), "a.mic.json é");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn line(words: &[(&str, f64, f64)]) -> Segment {
        let text = words.iter().map(|w| w.0).collect::<Vec<_>>().join(" ");
        let words: Vec<Word> = words.iter().map(|(w, a, b)| Word { word: s(*w), start: *a, end: *b, confidence: 0.4, ..Default::default() }).collect();
        Segment { start: words[0].start, end: words[words.len() - 1].end, text, words, ..Default::default() }
    }
    fn times(w: &[Word]) -> Vec<(&str, f64, f64)> {
        w.iter().map(|w| (w.word.as_str(), w.start, w.end)).collect()
    }
    fn sample() -> Segment {
        line(&[("push", 1.0, 1.3), ("the", 1.3, 1.4), ("vandle", 1.4, 1.9), ("now", 3.0, 3.3)])
    }

    #[test]
    fn a_retyped_word_keeps_its_time() {
        let mut l = sample();
        l.words[2].start_raw = Some(1.2);
        l.words[2].possibly_invented = true;
        l.words[3].timing_suspect = true;
        let w = retime(&l, "push the Vandal, now", (0.0, 5.0));
        assert_eq!(times(&w), [("push", 1.0, 1.3), ("the", 1.3, 1.4), ("Vandal,", 1.4, 1.9), ("now", 3.0, 3.3)]);
        assert_eq!((w[2].confidence, w[2].corrected, w[2].start_raw, w[2].possibly_invented), (1.0, true, Some(1.2), false));
        // the others are exactly as they were
        assert_eq!([&w[0], &w[1], &w[3]], [&l.words[0], &l.words[1], &l.words[3]]);
    }

    #[test]
    fn taken_out_words_leave_the_rest_alone() {
        assert_eq!(times(&retime(&sample(), "push vandle now", (0.0, 5.0))), [("push", 1.0, 1.3), ("vandle", 1.4, 1.9), ("now", 3.0, 3.3)]);
        // also next to a word that's retyped
        assert_eq!(times(&retime(&sample(), "push vandal now", (0.0, 5.0)))[1], ("vandal", 1.4, 1.9));
    }

    #[test]
    fn joined_and_split_words_share_the_same_time() {
        let l = line(&[("some", 1.0, 1.2), ("thing", 1.2, 1.6), ("gonna", 2.0, 2.7)]);
        let w = retime(&l, "something going to", (0.0, 5.0));
        assert_eq!(times(&w), [("something", 1.0, 1.6), ("going", 2.0, 2.5), ("to", 2.5, 2.7)]);
        assert_eq!(w.iter().map(|w| w.timing_estimated).collect::<Vec<_>>(), [false, false, true]);
    }

    #[test]
    fn added_words_go_into_the_pause_or_share() {
        // into the pause before "now", without moving anything
        let w = retime(&sample(), "push the vandle right now", (0.0, 5.0));
        assert_eq!(times(&w)[2..], [("vandle", 1.4, 1.9), ("right", 1.9, 2.2), ("now", 3.0, 3.3)]);
        assert!(w[3].timing_estimated && w[3].corrected && !w[2].corrected);
        // no pause: "push" gives up its end, the words after it don't move
        let w = retime(&sample(), "push over the vandle now", (0.0, 5.0));
        assert_eq!(times(&w)[..3], [("push", 1.0, 1.15), ("over", 1.15, 1.3), ("the", 1.3, 1.4)]);
        // before the first word, and after the last
        let w = retime(&sample(), "just push the vandle now man", (0.0, 5.0));
        assert_eq!(times(&w)[0], ("just", 0.76, 1.0));
        assert_eq!(times(&w)[5], ("man", 3.3, 3.48));
        // never into the lines around it
        let w = retime(&sample(), "just push the vandle now man", (1.0, 3.3));
        assert_eq!((w[0].start, w[5].end), (1.0, 3.3));
    }

    #[test]
    fn times_always_go_forward() {
        let l = line(&[("a", 1.0, 1.01), ("b", 1.01, 1.02), ("c", 1.02, 1.03)]);
        for text in ["a whole lot of different words all in a tiny space c", "x", "c b a", "b b b b", "abc", "..."] {
            let w = retime(&l, text, (1.0, 1.03));
            assert_eq!(w.len(), text.split(' ').count(), "{text}");
            assert!(w.iter().all(|w| w.end > w.start), "{text}: {:?}", times(&w));
            assert!(w.windows(2).all(|p| p[1].start >= p[0].end), "{text}: {:?}", times(&w));
        }
    }

    #[test]
    fn words_written_together_stay_together() {
        let mut l = line(&[("10", 1.0, 1.4), ("%", 1.4, 1.6), ("left", 1.6, 2.0)]);
        l.text = "10% left".into();
        let w = retime(&l, "10% lift", (0.0, 5.0));
        assert_eq!(times(&w), [("10", 1.0, 1.4), ("%", 1.4, 1.6), ("lift", 1.6, 2.0)]);
        assert!(!w[0].corrected && !w[1].corrected);
    }

    #[test]
    fn the_second_opinion() {
        let heard = |l: &Segment, other: &[(&str, f64, f64)]| differences(l, &line(other).words);
        let l = sample();
        assert!(heard(&l, &[("Push", 1.0, 1.3), ("the", 1.3, 1.4), ("van", 1.4, 1.6), ("dle", 1.6, 1.9), ("now.", 3.0, 3.3)]).is_empty());
        let is = |from: usize, to: usize, heard: &str| Stretch { from, to, heard: s(heard) };
        assert_eq!(heard(&l, &[("push", 1.0, 1.3), ("the", 1.3, 1.4), ("vandal", 1.4, 1.9), ("now", 3.0, 3.3)]), [is(2, 3, "vandal")]);
        // more, less, and the end of the line before this one
        assert_eq!(heard(&l, &[("ok", 0.4, 0.7), ("push", 1.0, 1.3), ("the", 1.3, 1.4), ("vandle", 1.4, 1.9), ("right", 2.0, 2.4)]), [is(3, 4, "right")]);
        assert_eq!(heard(&l, &[("push", 1.0, 1.3), ("the", 1.3, 1.4), ("vandle", 1.4, 1.9), ("right", 2.0, 2.4), ("now", 3.0, 3.3)]), [is(3, 3, "right")]);
        assert_eq!(differences(&l, &[]), [is(0, 4, "")]);
        // two places in one line, one of them split differently
        assert_eq!(
            heard(&l, &[("Bush", 1.0, 1.3), ("the", 1.3, 1.4), ("van", 1.4, 1.6), ("doll.", 1.6, 1.9), ("now", 3.0, 3.3)]),
            [is(0, 1, "bush"), is(2, 3, "van doll")]
        );
    }

    #[test]
    fn swapped_words_fit_in() {
        let l = line(&[("No,", 1.0, 1.3), ("the", 1.3, 1.4), ("main", 1.4, 1.9), ("gate.", 1.9, 2.3)]);
        let fit = |from: usize, to: usize, theirs: &[&str], starts: bool| {
            let w: Vec<Word> = theirs.iter().map(|t| Word { word: s(*t), ..Default::default() }).collect();
            fitted(&l.words[from..to], &w.iter().collect::<Vec<_>>(), starts)
        };
        assert_eq!(fit(0, 1, &["oh."], true), "Oh,");
        assert_eq!(fit(3, 4, &["great"], false), "great.");
        assert_eq!(fit(2, 3, &["Many."], true), "many");
        assert_eq!(fit(2, 3, &["Stormy"], false), "Stormy");
        assert_eq!(fit(2, 3, &["I'm", "in"], true), "I'm in");
        assert_eq!(fit(2, 2, &["Very,"], true), "very");
        assert_eq!(fit(3, 4, &[], false), "");
    }

    #[test]
    fn a_partly_corrected_line_can_still_be_doubtful() {
        let l = Segment { text: s("push the vandle now"), ..sample() };
        let c = Correction { text: Some(s("push the vandal now")), partly: true, ..Default::default() };
        let one = |c: &Correction| corrected_line(std::slice::from_ref(&l), 0, 9.0, c).unwrap().checked;
        assert!(!one(&c));
        assert!(one(&Correction { partly: false, ..c.clone() }) && one(&Correction { checked: true, ..c }));
    }

    #[test]
    fn corrections_are_saved_and_undone() {
        let dir = std::env::temp_dir().join(format!("checker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("clip").display().to_string();
        let main = file_for(&out, "discord", "json");
        // a field this version doesn't know, and formatting of its own
        let before = r#"{ "clip":"clip.mp4","track":"discord","model":"m","language":"en","duration":9.0,"later":7,
          "segments":[{"start":1.0,"end":1.5,"text":"helo there","words":[{"word":"helo","start":1.0,"end":1.2,"confidence":0.3,"new":"x"},{"word":"there","start":1.2,"end":1.5,"confidence":0.9,"timing_suspect":true}]},
          {"start":4.0,"end":4.5,"text":"Thank you.","words":[{"word":"Thank","start":4.0,"end":4.2,"confidence":0.2},{"word":"you.","start":4.2,"end":4.5,"confidence":0.2}]}]}"#;
        std::fs::write(&main, before).unwrap();
        std::fs::write(file_for(&out, "discord", "srt"), "old").unwrap();
        let ver = || version(&std::fs::read(&main).unwrap());
        let change = |line: usize, text: &str, who: &str| Correction { line, text: Some(s(text)), speaker: Some(s(who)), ..Default::default() };

        save(&out, "discord", &ver(), vec![change(0, " hello  there ", "Alex"), change(1, "", "")]).unwrap();
        assert!(corrected(&out, "discord"));
        assert_eq!(std::fs::read_to_string(original_for(&out, "discord")).unwrap(), before);
        let v = read_json(&main).unwrap();
        assert_eq!(v["later"], 7);
        assert_eq!(v["segments"].as_array().unwrap().len(), 1);
        assert_eq!((&v["segments"][0]["text"], &v["segments"][0]["speaker"]), (&json!("hello there"), &json!("Alex")));
        assert_eq!(v["segments"][0]["words"][1], json!({ "word": "there", "start": 1.2, "end": 1.5, "confidence": 0.9, "timing_suspect": true }));
        let srt = std::fs::read_to_string(file_for(&out, "discord", "srt")).unwrap();
        assert!(srt.contains("hello") && !srt.contains("Thank"), "{srt}");

        // an old view of the file can't overwrite it
        assert!(save(&out, "discord", "old", vec![change(0, "x", "")]).is_err());
        // a second change starts from the original, and an empty one puts the line back
        save(&out, "discord", &ver(), vec![Correction { line: 1, ..Default::default() }]).unwrap();
        assert_eq!(read_json(&main).unwrap()["segments"][1]["text"], "Thank you.");
        save(&out, "discord", &ver(), vec![change(0, "helo there", "")]).unwrap();
        assert_eq!(std::fs::read_to_string(&main).unwrap(), before);
        assert!(!original_for(&out, "discord").exists() && !corrected(&out, "discord"));

        // moved without its original: still counts as corrected, and nothing is lost
        save(&out, "discord", &ver(), vec![change(0, "hello there", "Alex")]).unwrap();
        std::fs::remove_file(original_for(&out, "discord")).unwrap();
        save(&out, "discord", &ver(), vec![change(1, "", "")]).unwrap();
        let v = read_json(&main).unwrap();
        assert_eq!((&v["segments"][0]["text"], &v["segments"][0]["speaker"]), (&json!("hello there"), &json!("Alex")));
        assert!(corrected(&out, "discord"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
