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
//!
//! With speaker recognition on, every line also has "speaker" (a name or "unsure"),
//! "speaker_confidence" and "overlap", and the file has "speakers" (see voices.rs). Those are put
//! in the original too, so a name that's worked out again never touches a correction.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha1::{Digest, Sha1};

use crate::app::*;
use crate::speakers::{report_line, UNSURE};
use crate::store;
use crate::transcribe::ROLES;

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
    /// It was doubtful, and somebody said it's right.
    #[serde(skip_serializing_if = "off")]
    fine: bool,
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
    /// Words that are right after all, by when they start.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    fine: Vec<f64>,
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
    for w in &mut s.words {
        w.fine |= c.fine.iter().any(|t| (t - w.start).abs() < 0.001);
    }
    if let Some(name) = c.speaker.as_deref() {
        s.speaker = (!name.is_empty()).then(|| name.into());
        if labelled(&s) {
            // named by hand, so there's no match to be sure of
            s.extra.insert("speaker_confidence".into(), Value::Null);
            s.speaker.get_or_insert_with(|| UNSURE.into());
        }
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
    // a name that was already there counts too: now it's sure, and it stays when names are worked out again
    let named = line.speaker.as_deref().is_some_and(|s| s != UNSURE);
    c.speaker = c.speaker.map(|s| tidy(&s)).filter(|s| named || !s.is_empty());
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

fn tail(role: &str, ext: &str) -> String {
    format!("{role}.{ext}")
}

fn read(b: &[u8]) -> Result<Transcript, String> {
    let text = String::from_utf8_lossy(b);
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("This transcript can't be read: {e}"))
}

/// Has this transcript been corrected by hand? An unreachable server is an error, not "no".
pub fn corrected_result(out: &str, role: &str) -> Result<bool, String> {
    Ok(store::read_result(out, &tail(role, "json"))?.is_some_and(|b| has_corrections(&b)))
}

/// Has this transcript been corrected by hand?
pub fn corrected(out: &str, role: &str) -> bool {
    corrected_result(out, role).unwrap_or(false)
}

/// The same for a transcript that's been read.
pub fn has_corrections(transcript: &[u8]) -> bool {
    let v: Value = serde_json::from_slice(transcript).unwrap_or(Value::Null);
    v["corrections"].as_array().is_some_and(|c| !c.is_empty())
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
    let name = tail(role, "json");
    let now = store::read(out, &name).ok_or_else(|| format!("Couldn't read {}", store::shown(out, &name).display()))?;
    let mut t = read(&now)?;
    let corrections = std::mem::take(&mut t.corrections);
    if !corrections.is_empty() {
        if let Some(b) = store::read(out, &tail(role, "original.json")) {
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
    // "speakers" also changes (or appears) when a line on the other track gets a name
    let own = match serde_json::from_slice::<Value>(b) {
        Ok(mut v) => {
            v.as_object_mut().and_then(|o| o.remove("speakers"));
            v.to_string().into_bytes()
        }
        Err(_) => b.to_vec(),
    };
    Sha1::digest(own).iter().map(|x| format!("{x:02x}")).collect()
}

// ---------------------------------------------------------------------------------------------
// Who said it
// ---------------------------------------------------------------------------------------------

/// Who said a line, as far as that's known.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    /// A name, or UNSURE.
    pub speaker: String,
    pub confidence: Option<f64>,
    pub overlap: bool,
}

impl Label {
    pub fn plain(name: &str) -> Label {
        Label { speaker: name.into(), confidence: None, overlap: false }
    }
    fn put(&self, s: &mut Segment) {
        s.speaker = Some(self.speaker.clone());
        s.extra.insert("speaker_confidence".into(), self.confidence.map_or(Value::Null, |c| json!((c * 100.0).round() / 100.0)));
        s.extra.insert("overlap".into(), json!(self.overlap));
    }
}

fn labelled(s: &Segment) -> bool {
    s.extra.contains_key("speaker_confidence")
}

/// Has it been worked out who said the lines of this transcript?
pub fn has_speakers(out: &str, role: &str) -> bool {
    store::read(out, &tail(role, "json")).is_some_and(|b| {
        let v: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
        v["speakers"].is_array()
    })
}

/// The lines of a transcript as they were before any corrections: the times of their words.
pub fn lines(out: &str, role: &str) -> Result<Vec<Vec<(f64, f64)>>, String> {
    let _files = lock(&FILES);
    Ok(times(&open(out, role)?.original))
}

fn times(t: &Transcript) -> Vec<Vec<(f64, f64)>> {
    t.segments.iter().map(|s| s.words.iter().map(|w| (w.start, w.end)).collect()).collect()
}

/// The names that were given by hand: line, name.
pub fn named_by_hand(out: &str, role: &str) -> Vec<(usize, String)> {
    let _files = lock(&FILES);
    let Ok(o) = open(out, role) else { return vec![] };
    o.corrections.into_iter().filter(|c| !c.removed).filter_map(|c| Some((c.line, c.speaker.filter(|s| !s.is_empty())?))).collect()
}

/// The name each line has now (None = it was taken out), for lines as they were before corrections.
pub fn names(out: &str, role: &str) -> Vec<Option<(String, String)>> {
    let _files = lock(&FILES);
    let Ok(o) = open(out, role) else { return vec![] };
    let all = &o.original.segments;
    (0..all.len())
        .map(|i| {
            let s = match o.corrections.iter().find(|c| c.line == i) {
                Some(c) => corrected_line(all, i, o.original.duration, c)?,
                None => all[i].clone(),
            };
            Some((s.speaker.unwrap_or_default(), s.text))
        })
        .collect()
}

/// What's known by itself about who said each line, without the names given by hand.
pub fn labels(out: &str, role: &str) -> Vec<Label> {
    let _files = lock(&FILES);
    let Ok(o) = open(out, role) else { return vec![] };
    o.original
        .segments
        .iter()
        .map(|s| Label {
            speaker: s.speaker.clone().unwrap_or_else(|| UNSURE.into()),
            confidence: s.extra.get("speaker_confidence").and_then(Value::as_f64),
            overlap: s.extra.get("overlap") == Some(&json!(true)),
        })
        .collect()
}

/// Part of a line, with the text that belongs to those words.
fn part(line: &Segment, words: Range<usize>) -> Segment {
    if words == (0..line.words.len()) {
        return line.clone();
    }
    let own = &line.words[words.clone()];
    let (mut at, mut from, mut to) = (0, None, 0);
    for (i, w) in line.words[..words.end].iter().enumerate() {
        let Some(k) = line.text[at..].find(&w.word).map(|k| k + at) else { continue };
        at = k + w.word.len();
        if i >= words.start {
            from.get_or_insert(k);
            to = at;
        }
    }
    let text = from.map(|f| line.text[f..to].to_string()).unwrap_or_default();
    let joined = || own.iter().map(|w| w.word.as_str()).collect::<Vec<_>>().join(" ");
    Segment {
        start: own[0].start,
        end: own[own.len() - 1].end,
        text: if text.is_empty() { joined() } else { text },
        words: own.to_vec(),
        ..line.clone()
    }
}

/// What to write for the Discord track: for each line, how many words belong to whom.
pub type Pieces = Vec<Vec<(usize, Label)>>;

/// One label for a line that isn't cut: a name only if nearly all of it is that person's.
fn one_label(pieces: &[(usize, Label)]) -> Label {
    let Some((_, top)) = pieces.iter().max_by_key(|p| p.0) else { return Label::plain(UNSURE) };
    let all: usize = pieces.iter().map(|p| p.0).sum();
    let same: usize = pieces.iter().filter(|p| p.1.speaker == top.speaker).map(|p| p.0).sum();
    if same * 10 >= all * 8 {
        return top.clone();
    }
    Label { overlap: pieces.iter().any(|p| p.1.overlap), ..Label::plain(UNSURE) }
}

/// Writes who said each line into a clip's transcripts, and the readable report. `me` is the name
/// for the microphone. `was` has the lines `pieces` is about: if the transcript isn't like that
/// any more, nothing is written.
///
/// With `cut`, lines are cut where the speaker changes. A transcript with corrections is never
/// cut, because those are kept by line. Names that were given by hand always stay, except that
/// `renamed` (from, to) goes for them too. Returns whether lines were cut.
pub fn label(out: &str, me: &str, was: &[Vec<(f64, f64)>], pieces: &Pieces, cut: bool, renamed: Option<(&str, &str)>) -> Result<bool, String> {
    let _files = lock(&FILES);
    let mut changes: Changes = vec![];
    let mut did_cut = false;
    for role in ROLES {
        if !store::exists(out, &tail(role, "json")) {
            continue;
        }
        let mut o = open(out, role)?;
        if role == ROLES[0] {
            o.original.segments.iter_mut().for_each(|s| Label::plain(me).put(s));
        } else {
            let own = times(&o.original);
            if own != was || pieces.len() != own.len() {
                return Err("The voice chat transcript was changed meanwhile".into());
            }
            let mut new = vec![];
            did_cut = cut && o.corrections.is_empty();
            for (line, parts) in o.original.segments.iter().zip(pieces) {
                let whole = parts.iter().map(|p| p.0).sum::<usize>() != line.words.len() || parts.is_empty();
                if !did_cut || whole {
                    let mut s = line.clone();
                    one_label(parts).put(&mut s);
                    new.push(s);
                    continue;
                }
                let mut at = 0;
                for (n, l) in parts {
                    let mut s = part(line, at..at + n);
                    at += n;
                    l.put(&mut s);
                    new.push(s);
                }
            }
            o.original.segments = new;
            if let Some((from, to)) = renamed {
                for c in o.corrections.iter_mut().filter(|c| c.speaker.as_deref() == Some(from)) {
                    c.speaker = Some(to.into());
                }
            }
        }
        let text = |t: &Transcript| serde_json::to_vec_pretty(t).map_err(|e| e.to_string());
        if o.corrections.is_empty() {
            changes.push((tail(role, "json"), Some(text(&o.original)?)));
        } else {
            changes.push((tail(role, "original.json"), Some(text(&o.original)?)));
            changes.push((tail(role, "json"), Some(text(&apply(&o.original, &o.corrections))?)));
        }
    }
    commit(out, changes)?;
    refresh_caption(out);
    Ok(did_cut)
}

/// Gives a clip the part of its recording's transcript that's in it. `pieces` are the parts of the
/// recording the clip is made of (start, end), in order. What was corrected in the recording comes
/// along, and from then on the two have nothing to do with each other.
///
/// The files then say who's talking if the recording's do, but only count as done (see
/// `has_speakers`) with `named`. Returns whether there was a transcript to take it from.
pub fn carry(from: &str, to: &str, clip: &str, role: &str, pieces: &[(f64, f64)], srt: bool, named: bool) -> Result<bool, String> {
    let _files = lock(&FILES);
    let mut changes: Changes = vec![];
    for (tail_, main) in [(tail(role, "json"), true), (tail(role, "parakeet.json"), false)] {
        let Some(mut t) = store::read(from, &tail_).and_then(|b| read(&b).ok()) else {
            if main {
                return Ok(false);
            }
            continue;
        };
        t.clip = clip.into();
        t.duration = round3(pieces.iter().map(|p| p.1 - p.0).sum());
        t.corrections.clear();
        t.extra.remove("speakers");
        t.segments = onto_clip(&t.segments, pieces);
        changes.push((tail_, Some(serde_json::to_vec_pretty(&t).map_err(|e| e.to_string())?)));
        if main && srt {
            let words = t.segments.iter().flat_map(|s| &s.words).map(|w| (w.start, w.end, w.word.as_str()));
            changes.push((tail(role, "srt"), Some(crate::transcribe::srt(words).into_bytes())));
        }
    }
    if named {
        commit(to, changes)?;
    } else {
        let changes: Vec<(&str, Option<&[u8]>)> = changes.iter().map(|(t, d)| (t.as_str(), d.as_deref())).collect();
        store::change(to, &changes)?;
    }
    Ok(true)
}

fn onto_clip(lines: &[Segment], pieces: &[(f64, f64)]) -> Vec<Segment> {
    let mut out = vec![];
    let mut before = 0.0;
    for (start, end) in pieces {
        for line in lines.iter().filter(|l| l.end > *start && l.start < *end) {
            // a word belongs to the piece its middle is in
            let inside = |w: &Word| (w.start + w.end) / 2.0 >= *start && (w.start + w.end) / 2.0 < *end;
            let Some(a) = line.words.iter().position(inside) else { continue };
            let b = line.words.iter().rposition(inside).unwrap_or(a);
            let mut s = part(line, a..b + 1);
            let at = |t: f64| round3(before + t.clamp(*start, *end) - start);
            for w in &mut s.words {
                w.start_raw = w.start_raw.map(at);
                (w.start, w.end) = (at(w.start), at(w.end));
            }
            (s.start, s.end) = (s.words[0].start, s.words[s.words.len() - 1].end);
            out.push(s);
        }
        before += end - start;
    }
    out
}

/// What's needed to list and search a video's transcripts.
#[derive(Default)]
pub struct Gist {
    pub clip: String,
    pub duration: f64,
    /// Words that are worth a look.
    pub doubts: usize,
    /// Discord lines without a name, apart from those somebody has said they can't name.
    pub unsure: usize,
    pub corrected: bool,
    pub lines: Vec<Said>,
}

pub struct Said {
    pub start: f64,
    pub end: f64,
    pub role: &'static str,
    /// Empty when it isn't known.
    pub speaker: String,
    pub text: String,
}

/// Reads all of it from the files of one video. `count` = look for doubtful words as well.
pub fn digest(files: &HashMap<String, Vec<u8>>, count: bool) -> Option<Gist> {
    let mut d = Gist::default();
    let mut any = false;
    for role in ROLES {
        let Some(t) = files.get(&tail(role, "json")).and_then(|b| read(b).ok()) else { continue };
        any = true;
        let second: Option<Vec<Word>> = files
            .get(&tail(role, "parakeet.json"))
            .filter(|_| count)
            .and_then(|b| read(b).ok())
            .map(|t| t.segments.into_iter().flat_map(|s| s.words).collect());
        if count {
            d.doubts += t.segments.iter().map(|s| doubts(s, second.as_deref())).sum::<usize>();
        }
        if count && role == ROLES[1] {
            d.unsure = t.segments.iter().filter(|s| s.speaker.as_deref().is_none_or(|n| n.is_empty() || n == UNSURE)).count();
            // the window counts the same way (ckUnsure in checker.js)
            d.unsure -= t.corrections.iter().filter(|c| !c.removed && c.speaker.as_deref().is_some_and(|n| n.is_empty() || n == UNSURE)).count().min(d.unsure);
        }
        d.corrected |= !t.corrections.is_empty();
        d.duration = d.duration.max(t.duration);
        d.clip = t.clip;
        d.lines.extend(t.segments.into_iter().map(|s| Said {
            start: s.start,
            end: s.end,
            role,
            speaker: s.speaker.filter(|n| n != UNSURE).unwrap_or_default(),
            text: tidy(&s.text),
        }));
    }
    d.lines.sort_by(|a, b| a.start.total_cmp(&b.start));
    any.then_some(d)
}

/// Is this word the one that shows a stretch? Something extra shows on the word before it.
fn marked(d: &Stretch, i: usize) -> bool {
    if d.to > d.from { i >= d.from && i < d.to } else { i == d.from.max(1) - 1 }
}

/// Where the two still differ, without what somebody has looked at.
fn unsettled(line: &Segment, other: &[Word]) -> Vec<Stretch> {
    if line.checked {
        return vec![];
    }
    let mut all = differences(line, other);
    all.retain(|d| !line.words.iter().enumerate().any(|(i, w)| w.fine && marked(d, i)));
    all
}

/// How many things there are to look at in a line. The window counts the same way (ckCount in checker.js).
fn doubts(s: &Segment, second: Option<&[Word]>) -> usize {
    if s.checked {
        return 0;
    }
    let differ = second.map(|w| unsettled(s, w)).unwrap_or_default();
    let odd = |w: &Word| !w.fine && (w.possibly_invented || w.timing_suspect || w.confidence < 0.5);
    let own = s.words.iter().enumerate().filter(|(i, w)| odd(w) && !differ.iter().any(|d| marked(d, *i))).count();
    differ.len() + own
}

type Changes = Vec<(String, Option<Vec<u8>>)>;

/// The report: every line of both tracks, in order.
pub fn report_of(transcripts: &[Vec<u8>]) -> String {
    let mut all: Vec<Segment> = transcripts.iter().filter_map(|b| read(b).ok()).flat_map(|t| t.segments).collect();
    all.sort_by(|a, b| a.start.total_cmp(&b.start));
    all.iter()
        .map(|s| report_line(s.start, s.speaker.as_deref().unwrap_or(""), s.extra.get("speaker_confidence").and_then(Value::as_f64), &tidy(&s.text)) + "\r\n")
        .collect()
}

/// Writes changes to a clip's transcripts. If it's known who said the lines, everything that
/// follows from that is brought up to date with them: the list of names in each file, the lines
/// in Parakeet's files and the report.
fn commit(out: &str, mut changes: Changes) -> Result<(), String> {
    let now = |changes: &Changes, t: &str| match changes.iter().rev().find(|c| c.0 == t) {
        Some(c) => c.1.clone(),
        None => store::read(out, t),
    };
    let mut main: Vec<(&str, Transcript)> = vec![];
    for r in ROLES {
        if let Some(b) = now(&changes, &tail(r, "json")) {
            main.push((r, read(&b)?));
        }
    }
    if main.iter().any(|(_, t)| t.segments.iter().any(labelled) || t.extra.contains_key("speakers")) {
        let mut said: Vec<&Segment> = main.iter().flat_map(|(_, t)| &t.segments).collect();
        said.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut names: Vec<String> = vec![];
        for n in said.iter().filter_map(|s| s.speaker.clone()) {
            if n != UNSURE && !names.contains(&n) {
                names.push(n);
            }
        }
        let mut new: Changes = vec![];
        for (role, t) in &main {
            let mut t = t.clone();
            t.extra.insert("speakers".into(), json!(names));
            new.push((tail(role, "json"), Some(serde_json::to_vec_pretty(&t).map_err(|e| e.to_string())?)));
            let second = tail(role, "parakeet.json");
            if let Some(mut p) = now(&changes, &second).and_then(|b| read(&b).ok()) {
                p.segments = p.segments.iter().flat_map(|s| like(s, &t.segments)).collect();
                p.extra.insert("speakers".into(), json!(names));
                new.push((second, Some(serde_json::to_vec_pretty(&p).map_err(|e| e.to_string())?)));
            }
        }
        let texts: Vec<Vec<u8>> = new.iter().filter(|c| !c.0.contains("parakeet")).filter_map(|c| c.1.clone()).collect();
        new.push((store::REPORT.into(), Some(report_of(&texts).into_bytes())));
        changes.retain(|c| !new.iter().any(|n| n.0 == c.0));
        changes.extend(new);
    }
    changes.retain(|(t, d)| d.is_none() || store::read(out, t) != *d);
    let changes: Vec<(&str, Option<&[u8]>)> = changes.iter().map(|(t, d)| (t.as_str(), d.as_deref())).collect();
    if changes.is_empty() { Ok(()) } else { store::change(out, &changes) }
}

/// Parakeet's line with the names of the lines Whisper has at that time, cut where they change.
fn like(line: &Segment, whispers: &[Segment]) -> Vec<Segment> {
    let label = |w: &Word| -> Label {
        let mid = (w.start + w.end) / 2.0;
        let gap = |s: &Segment| (s.start - mid).max(mid - s.end).max(0.0);
        let near = whispers.iter().filter(|s| gap(s) <= 1.0).min_by(|a, b| gap(a).total_cmp(&gap(b)));
        near.map_or(Label::plain(UNSURE), |s| Label {
            speaker: s.speaker.clone().unwrap_or_else(|| UNSURE.into()),
            confidence: s.extra.get("speaker_confidence").and_then(Value::as_f64),
            overlap: s.extra.get("overlap") == Some(&json!(true)),
        })
    };
    let mut runs: Vec<(Range<usize>, Label)> = vec![];
    for (i, w) in line.words.iter().enumerate() {
        let l = label(w);
        match runs.last_mut() {
            Some(r) if r.1.speaker == l.speaker => r.0.end = i + 1,
            _ => runs.push((i..i + 1, l)),
        }
    }
    runs.into_iter()
        .map(|(words, l)| {
            let mut s = part(line, words);
            l.put(&mut s);
            s
        })
        .collect()
}

fn track(out: &str, role: &str) -> Result<Value, String> {
    let o = open(out, role)?;
    let second: Option<Transcript> = store::read(out, &tail(role, "parakeet.json")).and_then(|b| read(&b).ok());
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
                (Some(h), Some(now)) => unsettled(now, h),
                _ => vec![],
            };
            json!({ "line": i, "start": s.start, "end": s.end, "text": s.text, "now": now, "correction": c, "differs": differs })
        })
        .collect();
    Ok(json!({
        "role": role, "file": store::shown(out, &tail(role, "json")).display().to_string(), "version": version(&o.now),
        "clip": o.original.clip, "model": o.original.model, "second": heard.is_some(),
        "corrected": !o.corrections.is_empty(), "lines": lines,
    }))
}

/// Both transcripts of a clip. `out` says where they are, "" = work it out. They can turn up
/// somewhere else later (a whole recording's go into another folder), so when there's nothing at
/// `out`, it's worked out again.
pub fn load(clip: &str, out: &str) -> Value {
    let there = ROLES.iter().any(|r| store::exists(out, &tail(r, "json")));
    let out = if out.is_empty() || (!there && !clip.is_empty()) { crate::transcribe::find_out(clip) } else { out.to_string() };
    let _files = lock(&FILES);
    let tracks: Vec<Value> = ROLES
        .iter()
        .filter(|r| store::exists(&out, &tail(r, "json")))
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
        return Err("This transcript is waiting to be redone. Cancel that under Transcripts first, or correct the new one".into());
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

    let [main, kept, sub] = ["json", "original.json", "srt"].map(|e| tail(role, e));
    let result = apply(&o.original, &all);
    let mut changes: Changes = vec![];
    if !all.is_empty() {
        if !o.kept {
            changes.push((kept, Some(o.now)));
        }
        changes.push((main, Some(serde_json::to_vec_pretty(&result).map_err(|e| e.to_string())?)));
    } else if o.kept {
        // nothing left: exactly the file it was
        let was = store::read(out, &kept).ok_or("The original transcript can't be read")?;
        changes.push((main, Some(was)));
        changes.push((kept, None));
    }
    if store::exists(out, &sub) {
        let words = result.segments.iter().flat_map(|s| &s.words).map(|w| (w.start, w.end, w.word.as_str()));
        changes.push((sub, Some(crate::transcribe::srt(words).into_bytes())));
    }
    commit(out, changes)?;
    crate::transcribe::corrected_again(out);
    let res = track(out, role);
    refresh_caption(out);
    res
}

// ---------------------------------------------------------------------------------------------
// Caption SRT for video editors (DaVinci Resolve and others)
// ---------------------------------------------------------------------------------------------

/// Writes `<clip>.captions.srt` beside a local clip, if the setting is on. Skips temporary
/// working copies and clips that aren't on disk.
pub fn write_caption_beside(out: &str, clip: &str) {
    let (on, cap) = {
        let c = lock(&st().cfg);
        (c.tr_on, c.tr_caption)
    };
    if !on || !cap || clip.is_empty() || !std::path::Path::new(clip).is_file() || crate::util::in_work_dir(clip) {
        return;
    }
    let Ok(srt) = caption_srt(out) else { return };
    let to = std::path::Path::new(clip).with_extension("captions.srt");
    if let Err(e) = crate::util::write_atomic(&to, srt.as_bytes()) {
        crate::util::log_error(&format!("couldn't write {}: {e}", to.display()));
    }
}

/// Rewrites the caption file for this transcript's local clip, if it has one.
pub fn refresh_caption(out: &str) {
    let (on, cap) = {
        let c = lock(&st().cfg);
        (c.tr_on, c.tr_caption)
    };
    if !on || !cap {
        return;
    }
    if let Some(clip) = crate::said::video(out) {
        write_caption_beside(out, &clip);
    }
}

fn srt_time(t: f64) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

/// Breaks one caption into lines of roughly `width` characters.
fn caption_wrap(text: &str, width: usize) -> String {
    let mut lines: Vec<String> = vec![];
    let mut cur = String::new();
    for w in text.split_whitespace() {
        let add = if cur.is_empty() { w.chars().count() } else { cur.chars().count() + 1 + w.chars().count() };
        if add > width && !cur.is_empty() {
            lines.push(cur);
            cur = w.to_string();
        } else {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(w);
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines.join("\n")
}

/// Splits one corrected segment into short, readable caption cues.
fn caption_cues(s: &Segment, who: Option<&str>, out: &mut Vec<(f64, f64, String)>) {
    let text = tidy(&s.text);
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.is_empty() {
        return;
    }
    // Use the word timings when they line up with the text; otherwise share the time by length.
    let words: Vec<(f64, f64)> = if s.words.len() == tokens.len() {
        s.words.iter().map(|w| (w.start, w.end)).collect()
    } else {
        let total: usize = tokens.iter().map(|t| t.chars().count().max(1)).sum();
        let mut at = s.start;
        let span = (s.end - s.start).max(0.05);
        tokens
            .iter()
            .map(|t| {
                let d = span * t.chars().count().max(1) as f64 / total as f64;
                let a = at;
                at += d;
                (a, at)
            })
            .collect()
    };
    let prefix = who.map(|w| format!("{w}: ")).unwrap_or_default();
    let max_chars = 84usize.saturating_sub(prefix.chars().count()).max(24);
    let mut i = 0;
    while i < tokens.len() {
        let start = i;
        let mut len = 0usize;
        let mut j = i;
        while j < tokens.len() {
            let tlen = tokens[j].chars().count();
            let next = if j == start { tlen } else { len + 1 + tlen };
            if j > start && (next > max_chars || words[j].1 - words[start].0 > 6.5) {
                break;
            }
            len = next;
            j += 1;
            if j < tokens.len() && words[j].0 - words[j - 1].1 > 0.9 {
                break;
            }
        }
        let a = words[start].0.max(0.0).min(s.end.max(0.0));
        let mut b = words[j - 1].1.max(a + 0.05);
        // keep a caption up for a moment, but never push it into the next cue
        let want = a + 0.9;
        if b < want {
            b = match (j < tokens.len()).then(|| words[j].0 - 0.02) {
                Some(n) if n > a + 0.08 => want.min(n),
                Some(_) => b,
                None => want,
            };
        }
        let line = format!("{prefix}{}", tokens[start..j].join(" "));
        out.push((a, b, caption_wrap(&line, 42)));
        i = j;
    }
}

/// A caption-ready SRT for video editors: readable phrases, speaker names and all tracks
/// merged in time order, built from the corrected transcript.
pub fn caption_srt(out: &str) -> Result<String, String> {
    let files = store::gather(out);
    let mut cues: Vec<(f64, f64, String)> = vec![];
    for role in ROLES {
        let Some(raw) = files.get(&tail(role, "json")) else { continue };
        let Ok(t) = read(raw) else { continue };
        // The saved transcript's segments are already the corrected ones (the same ones the
        // window shows), so don't apply the corrections list a second time.
        for s in t.segments {
            let speaker = s.speaker.as_deref().filter(|n| !n.is_empty() && *n != UNSURE);
            let who = if role == ROLES[0] { Some("You") } else { speaker };
            caption_cues(&s, who, &mut cues);
        }
    }
    if cues.is_empty() {
        return Err("There are no lines to turn into captions yet".into());
    }
    cues.sort_by(|a, b| a.0.total_cmp(&b.0));
    for i in 0..cues.len().saturating_sub(1) {
        let next = cues[i + 1].0;
        if cues[i].1 > next - 0.02 {
            cues[i].1 = (next - 0.02).max(cues[i].0 + 0.02);
        }
    }
    let mut srt = String::new();
    for (n, (a, b, text)) in cues.iter().enumerate() {
        srt.push_str(&format!(
            "{}\r\n{} --> {}\r\n{}\r\n\r\n",
            n + 1,
            srt_time(*a),
            srt_time(b.max(*a + 0.05)),
            text
        ));
    }
    Ok(srt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::{read_json, s};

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
        let main = store::loose_for(&out, "discord.json");
        // a field this version doesn't know, and formatting of its own
        let before = r#"{ "clip":"clip.mp4","track":"discord","model":"m","language":"en","duration":9.0,"later":7,
          "segments":[{"start":1.0,"end":1.5,"text":"helo there","words":[{"word":"helo","start":1.0,"end":1.2,"confidence":0.3,"new":"x"},{"word":"there","start":1.2,"end":1.5,"confidence":0.9,"timing_suspect":true}]},
          {"start":4.0,"end":4.5,"text":"Thank you.","words":[{"word":"Thank","start":4.0,"end":4.2,"confidence":0.2},{"word":"you.","start":4.2,"end":4.5,"confidence":0.2}]}]}"#;
        std::fs::write(&main, before).unwrap();
        std::fs::write(store::loose_for(&out, "discord.srt"), "old").unwrap();
        let ver = || version(&std::fs::read(&main).unwrap());
        let change = |line: usize, text: &str, who: &str| Correction { line, text: Some(s(text)), speaker: Some(s(who)), ..Default::default() };

        save(&out, "discord", &ver(), vec![change(0, " hello  there ", "Alex"), change(1, "", "")]).unwrap();
        assert!(corrected(&out, "discord"));
        assert_eq!(std::fs::read_to_string(store::loose_for(&out, "discord.original.json")).unwrap(), before);
        let v = read_json(&main).unwrap();
        assert_eq!(v["later"], 7);
        assert_eq!(v["segments"].as_array().unwrap().len(), 1);
        assert_eq!((&v["segments"][0]["text"], &v["segments"][0]["speaker"]), (&json!("hello there"), &json!("Alex")));
        assert_eq!(v["segments"][0]["words"][1], json!({ "word": "there", "start": 1.2, "end": 1.5, "confidence": 0.9, "timing_suspect": true }));
        let srt = std::fs::read_to_string(store::loose_for(&out, "discord.srt")).unwrap();
        assert!(srt.contains("hello") && !srt.contains("Thank"), "{srt}");

        // an old view of the file can't overwrite it
        assert!(save(&out, "discord", "old", vec![change(0, "x", "")]).is_err());
        // a second change starts from the original, and an empty one puts the line back
        save(&out, "discord", &ver(), vec![Correction { line: 1, ..Default::default() }]).unwrap();
        assert_eq!(read_json(&main).unwrap()["segments"][1]["text"], "Thank you.");
        save(&out, "discord", &ver(), vec![change(0, "helo there", "")]).unwrap();
        assert_eq!(std::fs::read_to_string(&main).unwrap(), before);
        assert!(!store::loose_for(&out, "discord.original.json").exists() && !corrected(&out, "discord"));

        // moved without its original: still counts as corrected, and nothing is lost
        save(&out, "discord", &ver(), vec![change(0, "hello there", "Alex")]).unwrap();
        std::fs::remove_file(store::loose_for(&out, "discord.original.json")).unwrap();
        save(&out, "discord", &ver(), vec![change(1, "", "")]).unwrap();
        let v = read_json(&main).unwrap();
        assert_eq!((&v["segments"][0]["text"], &v["segments"][0]["speaker"]), (&json!("hello there"), &json!("Alex")));
        assert!(corrected(&out, "discord"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A transcript in a folder of its own. `lines`: start, words of half a second.
    fn made(name: &str, files: &[(&str, &[(f64, &str)])]) -> (std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("clip").display().to_string();
        std::fs::write(store::loose_for(&out, "keep.loose"), "").unwrap();
        for (role, lines) in files {
            let segments: Vec<Value> = lines
                .iter()
                .map(|(at, text)| {
                    let words: Vec<Value> = text.split(' ').enumerate().map(|(i, w)| json!({ "word": w, "start": at + i as f64 * 0.5, "end": at + i as f64 * 0.5 + 0.5, "confidence": 0.9 })).collect();
                    json!({ "start": at, "end": words.last().unwrap()["end"], "text": text, "words": words })
                })
                .collect();
            let t = json!({ "clip": "clip.mp4", "track": role.split('.').next(), "model": "m", "language": "en", "duration": 60.0, "segments": segments });
            std::fs::write(store::loose_for(&out, &format!("{role}.json")), t.to_string()).unwrap();
        }
        (dir, out)
    }
    fn is(name: &str, c: f64) -> Label {
        Label { speaker: s(name), confidence: Some(c), overlap: false }
    }
    fn who(v: &Value) -> Vec<(String, String)> {
        v["segments"].as_array().unwrap().iter().map(|s| (s["speaker"].as_str().unwrap().into(), s["text"].as_str().unwrap().into())).collect()
    }

    #[test]
    fn speakers_are_written_and_lines_cut() {
        let (dir, out) = made("label", &[
            ("mic", &[(3.0, "over here")]),
            ("discord", &[(1.0, "Where are you? I'm at the door."), (6.0, "eh?")]),
            ("discord.parakeet", &[(1.0, "where are you i'm at the door")]),
        ]);
        let get = |t: &str| read_json(&store::loose_for(&out, t)).unwrap();
        let was = lines(&out, "discord").unwrap();
        let pieces = vec![vec![(3, is("Josh", 0.931)), (4, is("Ali", 0.88))], vec![(1, Label { overlap: true, ..Label::plain(UNSURE) })]];
        assert!(!has_speakers(&out, "discord"));
        assert_eq!(label(&out, "Stuart", &was, &pieces, true, None), Ok(true));
        let v = get("discord.json");
        assert_eq!(who(&v), [(s("Josh"), s("Where are you?")), (s("Ali"), s("I'm at the door.")), (s("unsure"), s("eh?"))]);
        assert_eq!(v["speakers"], json!(["Josh", "Ali", "Stuart"]));
        let line = &v["segments"][1];
        assert_eq!((&line["start"], &line["end"], &line["speaker_confidence"], &line["overlap"]), (&json!(2.5), &json!(4.5), &json!(0.88), &json!(false)));
        assert_eq!((&v["segments"][2]["speaker_confidence"], &v["segments"][2]["overlap"]), (&Value::Null, &json!(true)));
        // everything that was in the file is still there, unchanged
        assert_eq!((&v["clip"], &v["track"], &v["duration"], &line["words"][0]), (&json!("clip.mp4"), &json!("discord"), &json!(60.0), &json!({ "word": "I'm", "start": 2.5, "end": 3.0, "confidence": 0.9 })));
        let m = get("mic.json");
        assert_eq!((who(&m), &m["segments"][0]["speaker_confidence"], &m["speakers"]), (vec![(s("Stuart"), s("over here"))], &Value::Null, &v["speakers"]));
        assert_eq!(who(&get("discord.parakeet.json")), [(s("Josh"), s("where are you")), (s("Ali"), s("i'm at the door"))]);
        let report = || std::fs::read_to_string(store::loose_for(&out, store::REPORT)).unwrap();
        assert_eq!(report(), "[00:01.0] Josh (93%): Where are you?\r\n[00:02.5] Ali (88%): I'm at the door.\r\n[00:03.0] Stuart: over here\r\n[00:06.0] unsure: eh?\r\n");
        // from the lines as they are now, and only if they're still the same
        assert!(label(&out, "Stuart", &was, &pieces, true, None).is_err());

        // a name by hand, and one that's confirmed by hand
        let ver = || version(&std::fs::read(store::loose_for(&out, "discord.json")).unwrap());
        let (mic, seen) = (version(&std::fs::read(store::loose_for(&out, "mic.json")).unwrap()), ver());
        let by_hand = |line: usize, who: &str| Correction { line, speaker: Some(s(who)), ..Default::default() };
        save(&out, "discord", &seen, vec![by_hand(2, "James"), by_hand(1, "Ali")]).unwrap();
        let v = get("discord.json");
        assert_eq!((&v["segments"][2]["speaker"], &v["segments"][2]["speaker_confidence"], &v["segments"][1]["speaker_confidence"]), (&json!("James"), &Value::Null, &Value::Null));
        assert_eq!(get("mic.json")["speakers"], json!(["Josh", "Ali", "Stuart", "James"]));
        assert!(report().contains("[00:06.0] James: eh?") && report().contains("] Ali: I'm"));
        // naming a Discord line doesn't make an open microphone transcript out of date
        assert_eq!(mic, version(&std::fs::read(store::loose_for(&out, "mic.json")).unwrap()));
        assert_eq!(named_by_hand(&out, "discord"), [(1, s("Ali")), (2, s("James"))]);

        // worked out again: only the line without a name by hand changes, also in the original
        let was = lines(&out, "discord").unwrap();
        let again: Pieces = vec![vec![(3, is("Sam", 0.9))], vec![(4, is("Sam", 0.9))], vec![(1, is("Sam", 0.9))]];
        assert_eq!(label(&out, "Stuart", &was, &again, true, None), Ok(false));
        assert_eq!(who(&get("discord.json")).iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Sam", "Ali", "James"]);
        label(&out, "Stu", &was, &again, false, Some(("James", "Jim"))).unwrap();
        assert_eq!((who(&get("discord.json"))[2].0.as_str(), who(&get("mic.json"))[0].0.as_str()), ("Jim", "Stu"));
        // taking the names away again leaves what was worked out
        save(&out, "discord", &ver(), vec![Correction { line: 1, ..Default::default() }, Correction { line: 2, ..Default::default() }]).unwrap();
        assert_eq!(who(&get("discord.json")).iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Sam", "Sam", "Sam"]);
        assert!(!store::loose_for(&out, "discord.original.json").exists());
        // "Can't tell" stays that way when names are worked out again, and isn't asked about any more
        let unsure = || digest(&store::gather(&out), true).unwrap().unsure;
        let nobody: Pieces = vec![vec![(3, is("Sam", 0.9))], vec![(4, Label::plain(UNSURE))], vec![(1, Label::plain(UNSURE))]];
        label(&out, "Stuart", &was, &nobody, false, None).unwrap();
        assert_eq!(unsure(), 2);
        save(&out, "discord", &ver(), vec![by_hand(1, UNSURE), by_hand(2, "Ali")]).unwrap();
        assert_eq!(unsure(), 0);
        label(&out, "Stuart", &was, &again, false, None).unwrap();
        assert_eq!(who(&get("discord.json")).iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Sam", "unsure", "Ali"]);
        save(&out, "discord", &ver(), vec![Correction { line: 1, ..Default::default() }, Correction { line: 2, ..Default::default() }]).unwrap();
        // "No name"
        save(&out, "discord", &ver(), vec![by_hand(0, "")]).unwrap();
        assert_eq!((&get("discord.json")["segments"][0]["speaker"], report().contains("[00:01.0] unsure: Where")), (&json!("unsure"), true));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_word_can_be_right_after_all() {
        let (dir, out) = made("fine", &[("mic", &[(1.0, "behind the read wall now")]), ("mic.parakeet", &[(1.0, "behind the red ball now")])]);
        let ver = || version(&std::fs::read(store::loose_for(&out, "mic.json")).unwrap());
        let count = || digest(&store::gather(&out), true).unwrap().doubts;
        assert_eq!(count(), 1);
        // it stays right when another word in the line is changed, and can be undone
        let c = Correction { line: 0, fine: vec![2.0, 2.5], ..Default::default() };
        let v = save(&out, "mic", &ver(), vec![c.clone()]).unwrap();
        assert_eq!((count(), &v["lines"][0]["differs"], &v["lines"][0]["now"]["words"][2]["fine"]), (0, &json!([]), &json!(true)));
        save(&out, "mic", &ver(), vec![Correction { text: Some(s("behind that read wall now")), partly: true, ..c }]).unwrap();
        assert_eq!(count(), 0);
        save(&out, "mic", &ver(), vec![Correction { line: 0, ..Default::default() }]).unwrap();
        assert_eq!((count(), corrected(&out, "mic")), (1, false));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_clip_starts_with_its_recordings_words() {
        let (dir, out) = made("carry", &[
            ("discord", &[(1.0, "one two three four"), (10.0, "five six"), (20.0, "seven eight")]),
            ("discord.parakeet", &[(1.0, "one too three four"), (20.0, "seven eight")]),
        ]);
        let was = lines(&out, "discord").unwrap();
        let named: Pieces = vec![vec![(4, is("Josh", 0.9))], vec![(2, is("Ali", 0.9))], vec![(2, is("Josh", 0.9))]];
        label(&out, "Me", &was, &named, true, None).unwrap();
        let ver = version(&std::fs::read(store::loose_for(&out, "discord.json")).unwrap());
        save(&out, "discord", &ver, vec![Correction { line: 2, text: Some(s("seven ate")), ..Default::default() }]).unwrap();
        let before = store::gather(&out);

        // words are half a second long: "two three" and everything from 19 seconds on
        let pieces = [(1.5, 2.5), (19.0, 25.0)];
        let to = dir.join("cut").display().to_string();
        std::fs::write(store::loose_for(&to, "mic.srt"), "").unwrap(); // so it's loose
        assert_eq!(carry(&out, &to, "cut.mp4", "discord", &pieces, true, true), Ok(true));
        assert_eq!(carry(&out, &to, "cut.mp4", "mic", &pieces, true, true), Ok(false));
        let v = read_json(&store::loose_for(&to, "discord.json")).unwrap();
        assert_eq!(who(&v), [(s("Josh"), s("two three")), (s("Josh"), s("seven ate"))]);
        assert_eq!((&v["clip"], &v["duration"], &v["segments"][0]["start"], &v["segments"][1]["start"]), (&json!("cut.mp4"), &json!(7.0), &json!(0.0), &json!(2.0)));
        assert!(!corrected(&to, "discord") && has_speakers(&to, "discord") && v["segments"][1]["checked"] == true);
        assert!(std::fs::read_to_string(store::loose_for(&to, store::REPORT)).unwrap().contains("Josh"));
        assert_eq!(store::gather(&out), before);
        let d = digest(&store::gather(&to), true).unwrap();
        assert_eq!((d.doubts, d.lines.len(), d.lines[0].speaker.as_str(), d.duration), (1, 2, "Josh", 7.0));

        // the names can come along without counting as worked out
        carry(&out, &to, "cut.mp4", "discord", &pieces, false, false).unwrap();
        assert!(!has_speakers(&to, "discord") && who(&read_json(&store::loose_for(&to, "discord.json")).unwrap())[0].0 == "Josh");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_corrected_transcript_is_never_cut() {
        let (dir, out) = made("nocut", &[("discord", &[(1.0, "one two three four five")])]);
        let ver = version(&std::fs::read(store::loose_for(&out, "discord.json")).unwrap());
        save(&out, "discord", &ver, vec![Correction { line: 0, text: Some(s("one two tree four five")), ..Default::default() }]).unwrap();
        let was = lines(&out, "discord").unwrap();
        let v = |a: usize| {
            label(&out, "Me", &was, &vec![vec![(a, is("Josh", 0.9)), (5 - a, is("Ali", 0.9))]], true, None).unwrap();
            who(&read_json(&store::loose_for(&out, "discord.json")).unwrap())
        };
        // two people in it: a name only when it's nearly all theirs
        assert_eq!(v(3), [(s("unsure"), s("one two tree four five"))]);
        assert_eq!(v(4), [(s("Josh"), s("one two tree four five"))]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn captions_are_readable_phrases_with_speakers() {
        let (dir, out) = made("captions", &[
            ("mic", &[(1.0, "Hello there friend")]),
            ("discord", &[(4.0, "This is a much longer line that should stay readable in the subtitle track")]),
        ]);
        let srt = caption_srt(&out).unwrap();
        assert!(srt.contains("1\r\n00:00:01,000 --> "), "{srt}");
        assert!(srt.contains("You: Hello there friend"), "{srt}");
        assert!(srt.matches(" --> ").count() >= 2, "{srt}");
        // corrections are used
        let ver = version(&std::fs::read(store::loose_for(&out, "mic.json")).unwrap());
        save(&out, "mic", &ver, vec![Correction { line: 0, text: Some(s("Hello there, mate")), ..Default::default() }]).unwrap();
        let srt = caption_srt(&out).unwrap();
        assert!(srt.contains("You: Hello there, mate"), "{srt}");
        assert!(!srt.contains("Hello there friend"), "{srt}");
        // a line taken out is left out (not applied to the wrong line)
        let disc = "discord";
        let ver = version(&std::fs::read(store::loose_for(&out, "discord.json")).unwrap());
        save(&out, disc, &ver, vec![Correction { line: 0, removed: true, ..Default::default() }]).unwrap();
        let srt = caption_srt(&out).unwrap();
        assert!(!srt.contains("much longer line"), "{srt}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
