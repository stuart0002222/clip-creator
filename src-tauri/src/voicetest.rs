//! Tests speaker recognition on the user's own clips, on their own PC.
//!
//! It uses the names given by hand in the transcript checker as the right answers. Each clip is
//! tried with voices made only from the *other* clips, so a voice is never tested on the clip it
//! was learned from. Nothing that's saved is changed. The result is a text with numbers, names and
//! clip names: no sound and nothing that was said.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use serde_json::{json, Value};

use crate::app::*;
use crate::checker;
use crate::speakers::*;
use crate::util::*;
use crate::voices::{self, Part};

static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
/// What it's doing, and what came out last time or what went wrong.
static SHOW: Mutex<(String, String, String)> = Mutex::new((String::new(), String::new(), String::new()));

pub fn running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

fn result_file() -> std::path::PathBuf {
    voices::root().join("test results.txt")
}

pub fn view() -> Value {
    let s = lock(&SHOW).clone();
    let result = if s.1.is_empty() { std::fs::read_to_string(result_file()).unwrap_or_default() } else { s.1 };
    json!({ "running": running(), "phase": s.0, "result": result, "error": s.2, "file": result_file().display().to_string() })
}

pub fn stop() {
    STOP.store(true, Ordering::SeqCst);
}

/// Tries these models, downloading what's missing.
pub fn start(models: Vec<String>) -> Result<(), String> {
    let models: Vec<&'static voices::Model> = voices::MODELS.iter().filter(|m| models.iter().any(|x| x == m.id)).collect();
    if models.is_empty() {
        return Err("Choose a model to test".into());
    }
    let clips = answers();
    if clips.len() < 2 {
        return Err("Name the voice chat lines of at least two clips in the transcript checker first: one can't be tested on itself".into());
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err("The test is already running".into());
    }
    STOP.store(false, Ordering::SeqCst);
    *lock(&SHOW) = Default::default();
    spawn_named("voice test", move || {
        let r = std::panic::catch_unwind(|| run(&models, &clips)).unwrap_or_else(|_| Err("The test stopped unexpectedly".into()));
        let mut s = lock(&SHOW);
        s.0.clear();
        match r {
            Ok(text) => {
                let _ = write_atomic(&result_file(), text.replace('\n', "\r\n").as_bytes());
                s.1 = text;
            }
            Err(e) => s.2 = e,
        }
        RUNNING.store(false, Ordering::SeqCst);
    });
    Ok(())
}

/// A clip, with the right name for each line that was named by hand.
struct Answers {
    clip: voices::Clip,
    names: BTreeMap<usize, String>,
    /// Lines with a laugh written in them.
    laughs: Vec<usize>,
}

fn answers() -> Vec<Answers> {
    voices::clips()
        .into_iter()
        .filter(|c| Path::new(&c.video).is_file())
        .filter_map(|clip| {
            let out = &clip.outs[0];
            if checker::lines(out, "discord").ok()? != clip.lines {
                return None;
            }
            let names: BTreeMap<usize, String> = checker::named_by_hand(out, "discord").into_iter().filter(|(_, n)| n != UNSURE).collect();
            let laughs = checker::names(out, "discord")
                .iter()
                .enumerate()
                .filter(|(_, n)| n.as_ref().is_some_and(|n| ["haha", "hehe", "ahah", "lmao"].iter().any(|l| n.1.to_lowercase().contains(l))))
                .map(|(i, _)| i)
                .collect();
            (!names.is_empty()).then_some(Answers { clip, names, laughs })
        })
        .collect()
}

/// One line that was tried.
#[derive(Clone, Debug)]
struct Tried {
    truth: String,
    /// Is there a voice of this person from another clip?
    learned: bool,
    secs: f64,
    overlap: bool,
    loud: bool,
    laugh: bool,
    /// The match of the line itself and of everything its voice says.
    own: Option<Match>,
    voice: Option<Match>,
}

impl Tried {
    fn name(&self, sure: f64) -> Option<String> {
        decide(self.own.as_ref(), self.voice.as_ref(), self.secs, self.overlap, sure).map(|m| m.id)
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
struct Count {
    right: usize,
    wrong: usize,
    unsure: usize,
}

fn count<'a>(t: impl Iterator<Item = &'a Tried>, sure: f64) -> Count {
    let mut c = Count::default();
    for x in t {
        match x.name(sure) {
            None => c.unsure += 1,
            Some(n) if n == x.truth => c.right += 1,
            Some(_) => c.wrong += 1,
        }
    }
    c
}

fn run(models: &[&'static voices::Model], clips: &[Answers]) -> Result<String, String> {
    let go = || if STOP.load(Ordering::SeqCst) || stopping() { Err("Stopped".to_string()) } else { Ok(()) };
    let say = |t: String| lock(&SHOW).0 = t;
    let sure = lock(&st().cfg).tr_sure;
    let mut text = format!(
        "Clip Creator {} speaker test\n{} clips, {} lines named by hand. Each clip was tried with voices learned from the other clips only.\n",
        env!("CARGO_PKG_VERSION"),
        clips.len(),
        clips.iter().map(|c| c.names.len()).sum::<usize>()
    );
    for a in clips {
        text += &format!("  {}: {} lines\n", a.clip.name, a.names.len());
    }
    for m in models {
        go()?;
        if !voices::has_model(m) {
            say(format!("Downloading {}", m.label));
            voices::download(m)?;
        }
        let mut program = voices::Program::start(m)?;
        let mut heard: Vec<(Vec<Part>, Vec<(Option<Print>, f64)>)> = vec![];
        let (mut took, mut length) = (0.0, 0.0);
        for (i, a) in clips.iter().enumerate() {
            say(format!("{}: clip {} of {}", m.label, i + 1, clips.len()));
            let from = Instant::now();
            let sound = paths().work_dir.join(format!("voicetest-{i}.pcm"));
            let r = (|| {
                let (shift, duration) = crate::transcribe::video_times(&a.clip.video)?;
                let count = crate::media::probe(&a.clip.video)?.audio_count;
                crate::transcribe::copy_sound(&a.clip.video, a.clip.track, count, &sound, &go)?;
                let lines: Vec<Vec<(f64, f64)>> = a.clip.lines.iter().map(|l| l.iter().map(|t| (t.0 + shift, t.1 + shift)).collect()).collect();
                length += duration;
                voices::listen(&mut program, m, &sound, &lines, &|_| {}, &go)
            })();
            let _ = std::fs::remove_file(&sound);
            heard.push(r?);
            took += from.elapsed().as_secs_f64();
        }
        let tried = try_all(clips, &heard, &m.weights);
        text += &format!("\n=== {} ({} MB) ===\n", m.label, m.bytes / 1_000_000);
        text += &table(&tried, sure);
        text += &format!("Time: {:.0} seconds for a 2 minute clip\n", took / length.max(1.0) * 120.0);
    }
    Ok(text)
}

/// The part of a line that says most, when the voice changes inside it.
fn main_part(parts: &[Part], line: usize) -> Option<&Part> {
    parts.iter().filter(|p| p.line == line).max_by_key(|p| p.words.len())
}

fn try_all(clips: &[Answers], heard: &[(Vec<Part>, Vec<(Option<Print>, f64)>)], w: &Weights) -> Vec<Tried> {
    let mut out = vec![];
    for (i, a) in clips.iter().enumerate() {
        // everybody's samples from the other clips, picked like when a voice is named
        let mut theirs: BTreeMap<&str, Vec<(Print, f64, f64)>> = BTreeMap::new();
        for (k, b) in clips.iter().enumerate().filter(|(k, _)| *k != i) {
            for (line, name) in &b.names {
                if let Some(p) = main_part(&heard[k].0, *line).filter(|p| !p.overlap && p.secs() >= 1.0) {
                    if let Some(x) = &p.print {
                        theirs.entry(name).or_default().push((x.clone(), p.secs(), p.loud));
                    }
                }
            }
        }
        let known: Vec<Known> = theirs
            .iter()
            .filter_map(|(n, items)| Known::new(n, varied(items, 6).into_iter().map(|k| items[k].0.clone()).collect()))
            .collect();
        let (parts, voices) = &heard[i];
        let whole: Vec<Option<Match>> = voices.iter().map(|(p, secs)| best(p.as_ref()?, *secs, &known, w)).collect();
        let mut usual: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
        for (line, name) in &a.names {
            if let Some(p) = main_part(parts, *line).filter(|p| p.secs() > 0.3) {
                usual.entry(name).or_default().push(p.loud);
            }
        }
        usual.values_mut().for_each(|v| v.sort_by(f64::total_cmp));
        for (line, name) in &a.names {
            let Some(p) = main_part(parts, *line) else { continue };
            out.push(Tried {
                truth: name.clone(),
                learned: known.iter().any(|k| k.id == *name),
                secs: p.secs(),
                overlap: p.overlap,
                loud: usual.get(name.as_str()).is_some_and(|v| p.loud > v[v.len() / 2] + 6.0),
                laugh: a.laughs.contains(line),
                own: p.print.as_ref().and_then(|x| best(x, p.secs(), &known, w)),
                voice: p.voice.and_then(|v| whole[v].clone()),
            });
        }
    }
    out
}

fn table(tried: &[Tried], sure: f64) -> String {
    let row = |name: &str, c: Count| format!("  {name:<26}{:>7}{:>7}{:>8}\n", c.right, c.wrong, c.unsure);
    let head = |t: &str| format!("{t:<28}{:>7}{:>7}{:>8}\n", "right", "wrong", "unsure");
    let mut s = head(&format!("At {:.0}% sure", sure * 100.0));
    let mut people: Vec<&str> = tried.iter().map(|t| t.truth.as_str()).collect();
    people.sort();
    people.dedup();
    for p in &people {
        let learned = tried.iter().filter(|t| t.truth == *p && t.learned);
        if learned.clone().count() > 0 {
            s += &row(p, count(learned, sure));
        }
    }
    s += &row("Everybody", count(tried.iter().filter(|t| t.learned), sure));
    let strangers = || tried.iter().filter(|t| !t.learned);
    if strangers().count() > 0 {
        s += &row("Not in the other clips", count(strangers(), sure));
    }
    s += &head("Kinds of lines");
    let kinds: [(&str, &dyn Fn(&&Tried) -> bool); 5] = [
        ("Under 1 second", &|t| t.secs < 1.0 && !t.overlap),
        ("1 second or more", &|t| t.secs >= 1.0 && !t.overlap),
        ("Loud (shouting)", &|t| t.loud && !t.overlap),
        ("Laughing (from the words)", &|t| t.laugh),
        ("Talking over each other", &|t| t.overlap),
    ];
    for (name, is) in kinds {
        s += &row(name, count(tried.iter().filter(is), sure));
    }
    s += &head("Other thresholds, everybody");
    for x in [0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95] {
        s += &row(&format!("{:.0}%", x * 100.0), count(tried.iter(), x));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(line: usize, print: [f32; 2], secs: f64) -> Part {
        Part { line, words: 0..1, voice: Some(0), overlap: false, clean: vec![(0.0, secs)], print: Some(print.to_vec()), loud: -20.0 }
    }

    #[test]
    fn a_clip_is_never_tested_on_itself() {
        let clip = |names: &[(usize, &str)]| Answers { clip: Default::default(), names: names.iter().map(|(i, n)| (*i, s(*n))).collect(), laughs: vec![] };
        // Josh is in both, Ali only in the first
        let clips = [clip(&[(0, "Josh"), (1, "Ali")]), clip(&[(0, "Josh")])];
        let heard = [
            (vec![part(0, [1.0, 0.0], 3.0), part(1, [0.0, 1.0], 3.0)], vec![(None, 0.0)]),
            (vec![part(0, [1.0, 0.0], 3.0)], vec![(None, 0.0)]),
        ];
        let t = try_all(&clips, &heard, &voices::MODELS[0].weights);
        assert_eq!(t.iter().map(|t| (t.truth.as_str(), t.learned)).collect::<Vec<_>>(), [("Josh", true), ("Ali", false), ("Josh", true)]);
        assert_eq!(count(t.iter(), 0.8), Count { right: 2, wrong: 0, unsure: 1 });
        let text = table(&t, 0.8);
        assert!(text.contains("Josh") && text.contains("Not in the other clips") && !text.contains("Ali"), "{text}");
    }
}
