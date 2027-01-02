//! Speaker recognition: the voice program, the people it knows, and labelling a clip's lines.
//!
//! After a clip is transcribed (and Parakeet has had its turn), it goes to a lane of its own here
//! (see transcribe.rs). Trouble in it only leaves a note: the transcript is already there.
//!
//! The Voices folder has
//!     voices.json     the people, and new voices that wait for a name, with their voiceprints
//!     samples         a short sound file for each voiceprint
//!     clips           for each clip, the voiceprints of its lines, so names can be worked out
//!                     again when a voice gets a name, without listening to the clip again
//!     models          what the voice program needs (downloaded once)
//! It isn't part of the Transcripts folder, so the 30-day clear-out never touches it. Nothing in
//! it is ever sent anywhere.

use std::io::{BufRead, Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use sha2::Sha256;

use crate::app::*;
use crate::checker::{self, Label};
use crate::media::num;
use crate::speakers::*;
use crate::tools::*;
use crate::util::*;

type Res<T> = Result<T, String>;
pub type Go<'a> = &'a (dyn Fn() -> Res<()> + Sync);

// ---------------------------------------------------------------------------------------------
// Models
// ---------------------------------------------------------------------------------------------

pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
    file: &'static str,
    pub bytes: u64,
    sha256: &'static str,
    /// What a likeness is worth with this model. Measured on the AMI recordings (meetings, four
    /// people each) with voices saved from one meeting and tried on others.
    pub weights: Weights,
}

/// All three are CC BY 4.0. The first one is used unless another is chosen: in tests it did as well
/// as the bigger ones.
pub const MODELS: [Model; 3] = [
    Model {
        id: "wespeaker_en_voxceleb_resnet34_LM", label: "ResNet34 (WeSpeaker)", file: "wespeaker_en_voxceleb_resnet34_LM.onnx", bytes: 26_530_589,
        sha256: "ce2c5db3fb2c438f1d58de35577c951bc27ea0d41ef74968de4a480a1a59e39b", weights: [13.28, 3.82, -1.01, -5.03],
    },
    Model {
        id: "nemo_en_titanet_large", label: "TitaNet Large (NVIDIA)", file: "nemo_en_titanet_large.onnx", bytes: 101_405_493,
        sha256: "d51abcf31717ef28162f26acb9d44dd4127c3d44c9b8624f699f3425daca8e77", weights: [13.1, 4.33, -1.58, -5.06],
    },
    Model {
        id: "wespeaker_en_voxceleb_resnet293_LM", label: "ResNet293 (WeSpeaker)", file: "wespeaker_en_voxceleb_resnet293_LM.onnx", bytes: 114_336_566,
        sha256: "2aabeca5e19cc249b2cffe709953ca7302e7eb6477b9e2ce81ab919be7e9ddcd", weights: [12.76, 4.85, -1.1, -5.04],
    },
];
const MODELS_URL: &str = "https://huggingface.co/csukuangfj/speaker-embedding-models/resolve/7829dca2f727a909e19d85983779c16db91a8f98/";
/// Finds when somebody speaks (pyannote segmentation 3.0, MIT).
const TURNS_FILE: &str = "pyannote-segmentation-3-0.onnx";
const TURNS_URL: &str = "https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0/resolve/9403a6902bb58e3d5ae8c7e77c3422de279db2e0/model.onnx";
const TURNS_BYTES: u64 = 5_992_913;
const TURNS_SHA256: &str = "220ad67ca923bef2fa91f2390c786097bf305bceb5e261d4af67b38e938e1079";

pub fn model_of(id: &str) -> &'static Model {
    MODELS.iter().find(|m| m.id == id).unwrap_or(&MODELS[0])
}

pub fn model() -> &'static Model {
    model_of(&lock(&st().cfg).tr_voice_model)
}

/// The Voices folder.
pub fn root() -> PathBuf {
    if let Some(d) = std::env::var_os("CLIPCREATOR_VOICES") {
        return PathBuf::from(d);
    }
    let used = |d: &Path| d.join("voices.json").is_file() || d.join("models").is_dir();
    let next_to_app = paths().exe_dir.join("Voices");
    if used(&next_to_app) {
        return next_to_app;
    }
    // a new version unzipped into another folder keeps the voices of the old one
    let last = lock(&st().cfg).voices_dir.clone();
    if !last.is_empty() && used(Path::new(&last)) {
        return PathBuf::from(last);
    }
    crate::whisper::app_folder("Voices")
}

fn models_dir() -> PathBuf {
    root().join("models")
}

fn program() -> Option<PathBuf> {
    find_tool("clip-voices")
}

pub fn has_model(m: &Model) -> bool {
    models_dir().join(m.file).is_file() && models_dir().join(TURNS_FILE).is_file()
}

pub fn ready() -> bool {
    program().is_some() && has_model(model())
}

/// Switched on, and everything it needs is there.
pub fn wanted() -> bool {
    let on = lock(&st().cfg).tr_voices;
    on && ready()
}

#[derive(Default, Clone)]
struct Getting {
    running: bool,
    what: String,
    progress: f64,
    error: String,
}

static GETTING: Mutex<Option<Getting>> = Mutex::new(None);
static STOP_GETTING: AtomicBool = AtomicBool::new(false);

fn getting<R>(f: impl FnOnce(&mut Getting) -> R) -> R {
    f(lock(&GETTING).get_or_insert_with(Getting::default))
}

/// Downloads a model in the background. The only time any of this uses the internet.
pub fn start_download(id: &str) -> Res<()> {
    let m = MODELS.iter().find(|m| m.id == id).ok_or("Unknown model")?;
    let busy = getting(|g| {
        let was = g.running;
        if !was {
            *g = Getting { running: true, what: format!("Downloading {}", m.label), ..Default::default() };
        }
        was
    });
    if busy {
        return Err("It's already being downloaded".into());
    }
    STOP_GETTING.store(false, Ordering::SeqCst);
    spawn_named("voice model", move || {
        let r = download(m);
        getting(|g| {
            g.running = false;
            g.error = r.err().unwrap_or_default();
        });
        if ready() {
            let dir = root().display().to_string();
            let mut c = lock(&st().cfg);
            c.voices_dir = dir;
            c.save();
        }
    });
    Ok(())
}

pub fn stop_download() {
    STOP_GETTING.store(true, Ordering::SeqCst);
}

pub fn download(m: &Model) -> Res<()> {
    let files = [(TURNS_FILE, TURNS_URL.to_string(), TURNS_BYTES, TURNS_SHA256), (m.file, format!("{MODELS_URL}{}", m.file), m.bytes, m.sha256)];
    let all: u64 = files.iter().map(|f| f.2).sum();
    let mut before = 0;
    std::fs::create_dir_all(models_dir()).map_err(|e| format!("Can't create {}: {e}", models_dir().display()))?;
    for (file, url, bytes, sha) in files {
        let to = models_dir().join(file);
        if !to.is_file() {
            fetch(&url, &to, sha, &|n| getting(|g| g.progress = (before + n) as f64 / all as f64))?;
        }
        before += bytes;
    }
    Ok(())
}

fn fetch(url: &str, to: &Path, sha: &str, progress: &dyn Fn(u64)) -> Res<()> {
    let bad = |e: &dyn std::fmt::Display| format!("Couldn't download the voice model: {e}");
    let mut resp = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(1800))
        .build()
        .and_then(|c| c.get(url).send())
        .and_then(|r| r.error_for_status())
        .map_err(|e| bad(&e))?;
    let part = to.with_extension("part");
    let mut f = std::fs::File::create(&part).map_err(|e| bad(&e))?;
    let (mut hash, mut buf, mut n) = (Sha256::new(), vec![0u8; 1 << 16], 0);
    loop {
        if STOP_GETTING.load(Ordering::SeqCst) || stopping() {
            drop(f);
            let _ = std::fs::remove_file(&part);
            return Err("Stopped".into());
        }
        let k = resp.read(&mut buf).map_err(|e| bad(&e))?;
        if k == 0 {
            break;
        }
        f.write_all(&buf[..k]).map_err(|e| bad(&e))?;
        hash.update(&buf[..k]);
        n += k as u64;
        progress(n);
    }
    drop(f);
    if hash.finalize().iter().map(|x| format!("{x:02x}")).collect::<String>() != sha {
        let _ = std::fs::remove_file(&part);
        return Err("The voice model's download was damaged. Try again.".into());
    }
    std::fs::rename(&part, to).map_err(|e| bad(&e))
}

// ---------------------------------------------------------------------------------------------
// The voice program
// ---------------------------------------------------------------------------------------------

/// A running voice program. Dropping it ends it, which frees its memory.
pub struct Program {
    child: Child,
    stdin: Option<ChildStdin>,
    answers: Receiver<Value>,
}

/// How long it may say nothing before it counts as stuck, in half seconds.
const QUIET: u32 = 10 * 60 * 2;

impl Program {
    pub fn start(m: &Model) -> Res<Program> {
        let exe = program().ok_or("clip-voices is missing. Put it next to Clip Creator.")?;
        // a few of the processor's cores, so exports and games keep the rest
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 4).clamp(1, 4);
        let was = LOW_PRIORITY.with(|l| l.replace(true));
        let mut c = hidden_command(&exe);
        LOW_PRIORITY.with(|l| l.set(was));
        let mut child = c
            .arg("--segmentation")
            .arg(models_dir().join(TURNS_FILE))
            .arg("--voice")
            .arg(models_dir().join(m.file))
            .args(["--threads", &threads.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Couldn't start {}: {e}", exe.display()))?;
        lock(children()).insert(child.id());
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let (tx, answers) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Some(o) = stdout {
                for l in std::io::BufReader::new(o).lines().map_while(Result::ok) {
                    if serde_json::from_str::<Value>(&l).is_ok_and(|v| tx.send(v).is_err()) {
                        break;
                    }
                }
            }
        });
        Ok(Program { child, stdin, answers })
    }

    fn ask(&mut self, q: Value, on_progress: &dyn Fn(f64), go: Go) -> Res<Value> {
        let died = || "The voice program stopped unexpectedly".to_string();
        let i = self.stdin.as_mut().ok_or_else(died)?;
        writeln!(i, "{q}").and_then(|_| i.flush()).map_err(|_| died())?;
        let mut quiet = 0;
        loop {
            go()?;
            match self.answers.recv_timeout(Duration::from_millis(500)) {
                Ok(v) => {
                    quiet = 0;
                    match v["event"].as_str() {
                        Some("progress") => on_progress(num(&v["value"])),
                        Some("result") => return Ok(v),
                        _ => return Err(v["message"].as_str().unwrap_or("The voice program failed").into()),
                    }
                }
                Err(RecvTimeoutError::Timeout) if quiet < QUIET => quiet += 1,
                Err(RecvTimeoutError::Timeout) => return Err("The voice program got stuck".into()),
                Err(RecvTimeoutError::Disconnected) => return Err(died()),
            }
        }
    }

    /// Voiceprints for items, each made from some stretches of a sound file. None = too short.
    pub fn prints(&mut self, audio: &Path, items: &[Vec<(f64, f64)>], go: Go) -> Res<Vec<Option<Print>>> {
        let mut out = vec![];
        // in small helpings, so it can be stopped in between
        for some in items.chunks(20) {
            let v = self.ask(json!({ "op": "prints", "audio": audio.display().to_string(), "spans": some }), &|_| {}, go)?;
            let got: Vec<Option<Print>> = serde_json::from_value(v["prints"].clone()).map_err(|e| e.to_string())?;
            out.extend(got.into_iter().map(|p| p.filter(|p| p.iter().all(|x| x.is_finite()))));
        }
        if out.len() == items.len() { Ok(out) } else { Err("The voice program gave a wrong answer".into()) }
    }

    /// Who speaks when.
    fn turns(&mut self, audio: &Path, length: f64, on_progress: &dyn Fn(f64), go: Go) -> Res<Vec<Turn>> {
        // long recordings in parts: finding voices takes a lot of memory otherwise
        const PART: f64 = 600.0;
        let parts = (length / PART).ceil().max(1.0) as usize;
        let mut out: Vec<Turn> = vec![];
        for i in 0..parts {
            let from = i as f64 * PART;
            let first = out.iter().map(|t| t.voice + 1).max().unwrap_or(0);
            let v = self.ask(
                json!({ "op": "turns", "audio": audio.display().to_string(), "from": from, "to": from + PART }),
                &|p| on_progress((i as f64 + p) / parts as f64),
                go,
            )?;
            out.extend(arr(&v["turns"]).iter().map(|t| Turn { start: num(&t[0]), end: num(&t[1]), voice: first + t[2].as_u64().unwrap_or(0) as usize }));
        }
        Ok(out)
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.stdin = None;
        let pid = self.child.id();
        let _ = self.child.kill();
        let _ = self.child.wait();
        lock(children()).remove(&pid);
    }
}

// ---------------------------------------------------------------------------------------------
// Listening to a clip
// ---------------------------------------------------------------------------------------------

/// Part of a line and who might have said it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Part {
    /// The line in the transcript, and which of its words.
    pub line: usize,
    pub words: Range<usize>,
    /// Number of the voice in `Clip::voices`.
    pub voice: Option<usize>,
    pub overlap: bool,
    /// Where it can be heard on its own, counted from the start of the sound.
    pub clean: Vec<(f64, f64)>,
    pub print: Option<Print>,
    /// How loud, in dB.
    pub loud: f64,
}

impl Part {
    pub fn secs(&self) -> f64 {
        length(&self.clean)
    }
    /// Good enough to learn a voice from.
    fn sample(&self) -> bool {
        !self.overlap && self.print.is_some() && self.secs() >= 1.0
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Clip {
    /// Where its transcripts are. More than one if there's an HDR copy.
    pub outs: Vec<String>,
    pub name: String,
    /// The video, and which of its audio tracks is the voice chat.
    pub video: String,
    pub track: i64,
    pub model: String,
    /// The times of the words in each line, to tell whether it's still the same transcript.
    pub lines: Vec<Vec<(f64, f64)>>,
    pub parts: Vec<Part>,
    /// Everything each voice says in the clip together: its voiceprint and seconds.
    pub voices: Vec<(Option<Print>, f64)>,
}

/// Finds the voices on a track and gives them the words. `lines` has the times of the words, in
/// seconds from the start of the sound.
pub fn listen(p: &mut Program, m: &Model, audio: &Path, lines: &[Vec<(f64, f64)>], show: &dyn Fn(f64), go: Go) -> Res<(Vec<Part>, Vec<(Option<Print>, f64)>)> {
    let sound = std::fs::metadata(audio).map_err(|e| e.to_string())?.len() as f64 / 32000.0;
    let turns = p.turns(audio, sound, &|x| show(x * 0.7), go)?;
    let count = turns.iter().map(|t| t.voice + 1).max().unwrap_or(0);
    // the same person is often found as more than one voice, so put those together first
    let alone: Vec<Vec<(f64, f64)>> = (0..count).map(|v| on_its_own(&turns, v)).collect();
    let prints = p.prints(audio, &alone, go)?;
    let secs: Vec<f64> = alone.iter().map(|s| length(s)).collect();
    let turns = join(&turns, &same_voices(&prints, &secs, &m.weights));
    show(0.8);

    let pieces = cut(lines, &turns);
    let mut ask: Vec<Vec<(f64, f64)>> = pieces.iter().map(|p| if p.secs() >= TOO_SHORT { p.clean.clone() } else { vec![] }).collect();
    let mut numbers: Vec<usize> = pieces.iter().filter_map(|p| p.voice).collect();
    numbers.sort();
    numbers.dedup();
    let whole: Vec<Vec<(f64, f64)>> = numbers.iter().map(|v| on_its_own(&turns, *v)).collect();
    ask.extend(whole.iter().cloned());
    let prints = p.prints(audio, &ask, go)?;
    let pcm = std::fs::read(audio).map_err(|e| e.to_string())?;
    let parts = pieces
        .into_iter()
        .zip(&prints)
        .map(|(p, print)| Part {
            line: p.line,
            words: p.words.clone(),
            voice: p.voice.and_then(|v| numbers.iter().position(|n| *n == v)),
            overlap: p.overlap,
            loud: loudness(&sound_of(&pcm, &p.clean)),
            print: print.clone(),
            clean: p.clean,
        })
        .collect();
    let voices = prints[prints.len() - whole.len()..].iter().zip(&whole).map(|(p, s)| (p.clone(), length(s))).collect();
    Ok((parts, voices))
}

/// Up to 40 seconds of a voice without anybody else.
fn on_its_own(turns: &[Turn], voice: usize) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = vec![];
    for t in turns.iter().filter(|t| t.voice == voice) {
        let mut free = vec![(t.start, t.end)];
        for o in turns.iter().filter(|o| o.voice != voice && o.start < t.end && o.end > t.start) {
            free = free.into_iter().flat_map(|(a, b)| [(a, b.min(o.start)), (a.max(o.end), b)]).filter(|(a, b)| b > a).collect();
        }
        out.extend(free);
    }
    // the longest ones say most
    out.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
    let mut left = 40.0;
    out.retain_mut(|s| {
        s.1 = s.1.min(s.0 + left);
        left -= s.1 - s.0;
        s.1 - s.0 > 0.1
    });
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

fn sound_of(pcm: &[u8], spans: &[(f64, f64)]) -> Vec<u8> {
    let at = |t: f64| ((t.max(0.0) * 16000.0).round() as usize * 2).min(pcm.len());
    spans.iter().flat_map(|s| &pcm[at(s.0)..at(s.1).max(at(s.0))]).copied().collect()
}

fn loudness(pcm: &[u8]) -> f64 {
    let n = (pcm.len() / 2).max(1) as f64;
    let sum: f64 = pcm.chunks_exact(2).map(|b| (i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.0).powi(2)).sum();
    (10.0 * (sum / n + 1e-10).log10() * 10.0).round() / 10.0
}

/// Who said each part, in order. `known` are the people, by name.
pub fn who(parts: &[Part], voices: &[(Option<Print>, f64)], known: &[Known], w: &Weights, sure: f64) -> Vec<Option<Match>> {
    let whole: Vec<Option<Match>> = voices.iter().map(|(p, secs)| best(p.as_ref()?, *secs, known, w)).collect();
    parts
        .iter()
        .map(|p| {
            let own = p.print.as_ref().and_then(|x| best(x, p.secs(), known, w));
            decide(own.as_ref(), p.voice.and_then(|v| whole[v].as_ref()), p.secs(), p.overlap, sure)
        })
        .collect()
}

fn pieces(c: &Clip, people: &[Voice], known: &[Known], sure: f64) -> checker::Pieces {
    let found = who(&c.parts, &c.voices, known, &model_of(&c.model).weights, sure);
    let mut out: checker::Pieces = vec![vec![]; c.lines.len()];
    for (p, m) in c.parts.iter().zip(found) {
        let name = m.as_ref().and_then(|m| people.iter().find(|v| v.id == m.id)).map(|v| v.name.clone());
        let label = Label { confidence: name.as_ref().and(m.map(|m| m.sure)), overlap: p.overlap, speaker: name.unwrap_or_else(|| UNSURE.into()) };
        if let Some(l) = out.get_mut(p.line) {
            // the same person again, for a voice that was found as two. Unknown ones stay apart:
            // they can still turn out to be two people
            match l.last_mut() {
                Some((n, was)) if label.speaker != UNSURE && was.speaker == label.speaker && was.overlap == label.overlap => {
                    *n += p.words.len();
                    was.confidence = was.confidence.zip(label.confidence).map(|(a, b)| a.min(b));
                }
                _ => l.push((p.words.len(), label)),
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The people
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sample {
    pub id: String,
    /// The model its voiceprint is from: prints from different models can't be compared.
    pub model: String,
    pub print: Print,
    /// The clip it's from.
    pub clip: String,
    pub out: String,
    pub secs: f64,
    pub loud: f64,
    /// talking, laughing or shouting, as the user sorted it.
    pub kind: String,
}

pub const KINDS: [&str; 3] = ["talking", "laughing", "shouting"];
/// The most samples one person can have.
const MOST: usize = 24;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Voice {
    pub id: String,
    /// "" for a voice without a name.
    pub name: String,
    /// The user doesn't want to name it.
    pub skipped: bool,
    pub samples: Vec<Sample>,
    /// Voices without a name: the clips it was heard in (where their transcripts are).
    pub seen: Vec<String>,
}

impl Voice {
    fn known(&self, model: &str) -> Option<Known> {
        Known::new(&self.id, self.samples.iter().filter(|s| s.model == model && !s.print.is_empty()).map(|s| s.print.clone()).collect())
    }
}

/// None = not read yet.
static BOOK: Mutex<Option<Vec<Voice>>> = Mutex::new(None);
/// Set when voices.json can't be read. Then it's never written over.
static BROKEN: AtomicBool = AtomicBool::new(false);

fn read_book() -> Vec<Voice> {
    let f = root().join("voices.json");
    if !f.is_file() {
        return vec![];
    }
    match read_json(&f).and_then(|v| serde_json::from_value(v["voices"].clone()).map_err(|e| e.to_string())) {
        Ok(v) => v,
        Err(_) => {
            BROKEN.store(true, Ordering::SeqCst);
            vec![]
        }
    }
}

pub fn book() -> Vec<Voice> {
    lock(&BOOK).get_or_insert_with(read_book).clone()
}

/// Changes the people and saves them. Nothing is changed if that fails.
fn change<R>(f: impl FnOnce(&mut Vec<Voice>) -> Res<R>) -> Res<R> {
    let mut b = lock(&BOOK);
    let old = b.get_or_insert_with(read_book);
    if BROKEN.load(Ordering::SeqCst) {
        return Err(format!("{} can't be read, so nothing was changed", root().join("voices.json").display()));
    }
    let mut new = old.clone();
    let r = f(&mut new)?;
    // nobody without samples: there'd be nothing to recognise or name them by
    new.retain(|v| !v.name.is_empty() || !v.samples.is_empty());
    let dir = root();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_vec(&json!({ "version": 1, "voices": new })).map_err(|e| e.to_string())?;
    write_atomic(&dir.join("voices.json"), &text).map_err(|e| format!("Couldn't save the voices: {e}"))?;
    let gone: Vec<String> = old.iter().flat_map(|v| &v.samples).map(|s| s.id.clone()).filter(|id| !new.iter().flat_map(|v| &v.samples).any(|s| s.id == *id)).collect();
    *old = new;
    for id in gone {
        let _ = std::fs::remove_file(sample_file(&id));
    }
    Ok(r)
}

fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() < 40 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

pub fn sample_file(id: &str) -> PathBuf {
    root().join("samples").join(if is_id(id) { format!("{id}.wav") } else { "none".into() })
}

fn new_id(kind: &str) -> String {
    format!("{kind}-{:x}-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()), TOKENS.fetch_add(1, Ordering::SeqCst))
}

/// A sound file of 16 kHz mono.
fn wav(pcm: &[u8]) -> Vec<u8> {
    let mut b = vec![];
    b.extend(b"RIFF");
    b.extend((36 + pcm.len() as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    for x in [1u16, 1] {
        b.extend(x.to_le_bytes());
    }
    for x in [16000u32, 32000] {
        b.extend(x.to_le_bytes());
    }
    for x in [2u16, 16] {
        b.extend(x.to_le_bytes());
    }
    b.extend(b"data");
    b.extend((pcm.len() as u32).to_le_bytes());
    b.extend(pcm);
    b
}

/// Saves a part of a clip as a sample. `pcm` is its sound.
fn save_sample(c: &Clip, p: &Part, pcm: &[u8]) -> Res<Sample> {
    let id = new_id("s");
    let f = sample_file(&id);
    std::fs::create_dir_all(f.parent().unwrap_or(Path::new(""))).map_err(|e| e.to_string())?;
    std::fs::write(&f, wav(pcm)).map_err(|e| format!("Couldn't save the sample: {e}"))?;
    Ok(Sample {
        id,
        model: c.model.clone(),
        print: p.print.clone().unwrap_or_default(),
        clip: c.name.clone(),
        out: c.outs.first().cloned().unwrap_or_default(),
        secs: round1(p.secs()),
        loud: p.loud,
        kind: KINDS[0].into(),
    })
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn people(b: &[Voice]) -> Vec<Voice> {
    b.iter().filter(|v| !v.name.is_empty()).cloned().collect()
}

fn all_known(v: &[Voice], model: &str) -> Vec<Known> {
    v.iter()
        .filter_map(|v| {
            let mut k = v.known(model)?;
            k.unnamed = v.name.is_empty();
            Some(k)
        })
        .collect()
}

/// Samples saved with another model get a voiceprint from this one, from their sound.
pub fn bring_up_to_date(p: &mut Program, m: &Model, go: Go) -> Res<()> {
    let old: Vec<Sample> = book().into_iter().flat_map(|v| v.samples).filter(|s| s.model != m.id).collect();
    for s in old {
        let f = sample_file(&s.id);
        let Ok(meta) = std::fs::metadata(&f) else { continue };
        let print = p.prints(&f, &[vec![(0.0, meta.len() as f64 / 32000.0)]], go)?.pop().flatten();
        change(|b| {
            for x in b.iter_mut().flat_map(|v| &mut v.samples).filter(|x| x.id == s.id) {
                x.model = m.id.into();
                x.print = print.clone().unwrap_or_default();
            }
            Ok(())
        })?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Clips
// ---------------------------------------------------------------------------------------------

fn clip_file(out: &str) -> PathBuf {
    let name: String = Sha1::digest(out.to_lowercase().as_bytes()).iter().map(|x| format!("{x:02x}")).collect();
    root().join("clips").join(format!("{name}.json"))
}

fn read_clip(f: &Path) -> Option<Clip> {
    read_json(f).ok().and_then(|v| serde_json::from_value(v).ok())
}

pub fn clip_at(out: &str) -> Option<Clip> {
    read_clip(&clip_file(out))
}

pub fn clips() -> Vec<Clip> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root().join("clips")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    files.sort();
    files.iter().filter_map(|f| read_clip(f)).filter(|c| !c.outs.is_empty()).collect()
}

fn save_clip(c: &Clip) -> Res<()> {
    let f = clip_file(&c.outs[0]);
    std::fs::create_dir_all(f.parent().unwrap_or(Path::new(""))).map_err(|e| e.to_string())?;
    write_atomic(&f, &serde_json::to_vec(c).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Forgets the voiceprints of clips whose transcripts are gone. Never deletes when a
/// transcript server is configured but off or unreachable; it cannot confirm the clip is gone.
pub fn tidy() {
    if crate::transcriptdb::configured() {
        return;
    }
    for c in clips() {
        if !c.outs.iter().any(|o| crate::store::taken(o)) {
            // only when the folder itself is there: a drive can be unplugged
            if c.outs.iter().all(|o| Path::new(o).parent().is_some_and(|d| d.is_dir())) {
                let _ = std::fs::remove_file(clip_file(&c.outs[0]));
            }
        }
    }
}

fn me_and_sure() -> (String, f64) {
    let c = lock(&st().cfg);
    (if c.tr_me.trim().is_empty() { "Me".into() } else { c.tr_me.trim().to_string() }, c.tr_sure)
}

/// What the lane has to do for a clip. `sound` is the voice chat track, None if it isn't transcribed.
pub struct Work<'a> {
    pub outs: Vec<String>,
    pub name: String,
    pub video: String,
    pub track: i64,
    pub sound: Option<&'a Path>,
    /// How much later the video starts than the sound.
    pub shift: f64,
}

/// Finds out who said what in a clip, writes it into its transcripts, and keeps voices it doesn't
/// know for the user to name.
pub fn label_clip(w: Work, p: &mut Option<Program>, show: &dyn Fn(f64), go: Go) -> Res<()> {
    let (me, sure) = me_and_sure();
    let Some(sound) = w.sound else {
        for out in &w.outs {
            checker::label(out, &me, &[], &vec![], false, None)?;
        }
        return Ok(());
    };
    let m = model();
    let lines = checker::lines(&w.outs[0], "discord")?;
    let on_sound: Vec<Vec<(f64, f64)>> = lines.iter().map(|l| l.iter().map(|t| (t.0 + w.shift, t.1 + w.shift)).collect()).collect();
    let (parts, voices) = if lines.is_empty() {
        (vec![], vec![])
    } else {
        if p.is_none() {
            *p = Some(Program::start(m)?);
        }
        let prog = p.as_mut().unwrap();
        bring_up_to_date(prog, m, go)?;
        listen(prog, m, sound, &on_sound, show, go)?
    };
    let mut c = Clip { outs: w.outs, name: w.name, video: w.video, track: w.track, model: m.id.into(), lines, parts, voices };
    let all = book();
    let known_people = people(&all);
    let labels = pieces(&c, &known_people, &all_known(&all, m.id), sure);
    let mut cut = false;
    for out in &c.outs {
        cut = checker::label(out, &me, &c.lines, &labels, true, None)?;
    }
    if cut {
        after_cut(&mut c, &labels);
    }
    save_clip(&c)?;
    let pcm = std::fs::read(sound).map_err(|e| e.to_string())?;
    remember_strangers(&c, &pcm, sure)
}

/// Every piece is a line now.
fn after_cut(c: &mut Clip, labels: &checker::Pieces) {
    let old = std::mem::take(&mut c.lines);
    let mut parts = c.parts.iter_mut().peekable();
    for (i, pieces) in labels.iter().enumerate() {
        if pieces.is_empty() {
            c.lines.push(old[i].clone());
            continue;
        }
        let mut at = 0;
        for (n, _) in pieces {
            let line = c.lines.len();
            while let Some(p) = parts.next_if(|p| p.line == i && p.words.start < at + n) {
                p.words = p.words.start - at..p.words.end - at;
                // a line number that can't be mistaken for an old one until all are done
                p.line = usize::MAX - line;
            }
            c.lines.push(old[i][at..at + n].to_vec());
            at += n;
        }
    }
    for p in &mut c.parts {
        p.line = usize::MAX - p.line;
    }
}

/// How sure it must be that two clips have the same unnamed voice.
const SAME_STRANGER: f64 = 0.7;
/// A voice has to say this much in a clip to be asked about.
const WORTH_ASKING: f64 = 3.0;

/// Keeps samples of voices that weren't recognised. One that was heard in an earlier clip is
/// added to that, so it's only asked about once. Skipped ones aren't asked about again.
fn remember_strangers(c: &Clip, pcm: &[u8], sure: f64) -> Res<()> {
    let w = &model_of(&c.model).weights;
    let out = c.outs[0].clone();
    // the clip was done before: that's replaced
    change(|b| {
        for v in b.iter_mut().filter(|v| v.name.is_empty()) {
            v.seen.retain(|o| *o != out);
            v.samples.retain(|s| s.out != out);
        }
        Ok(())
    })?;
    let b = book();
    let found = who(&c.parts, &c.voices, &all_known(&b, &c.model), w, sure);
    for (i, (print, secs)) in c.voices.iter().enumerate() {
        let mine: Vec<usize> = (0..c.parts.len()).filter(|k| c.parts[*k].voice == Some(i) && c.parts[*k].sample()).collect();
        let said: f64 = mine.iter().map(|k| c.parts[*k].secs()).sum();
        let named: f64 = mine.iter().filter(|k| found[**k].is_some()).map(|k| c.parts[*k].secs()).sum();
        let Some(print) = print.as_ref().filter(|_| said >= WORTH_ASKING && named < said * 0.5) else { continue };
        let items: Vec<(Print, f64, f64)> = mine.iter().map(|k| (c.parts[*k].print.clone().unwrap_or_default(), c.parts[*k].secs(), c.parts[*k].loud)).collect();
        let mut samples = vec![];
        for k in varied(&items, 5) {
            let part = &c.parts[mine[k]];
            samples.push(save_sample(c, part, &sound_of(pcm, &part.clean))?);
        }
        change(|b| {
            let strangers: Vec<Known> = b.iter().filter(|v| v.name.is_empty()).filter_map(|v| v.known(&c.model)).collect();
            let same = best(print, *secs, &strangers, w).filter(|m| m.sure >= SAME_STRANGER);
            match same.and_then(|m| b.iter_mut().find(|v| v.id == m.id)) {
                Some(v) => {
                    v.seen.push(out.clone());
                    v.samples.extend(samples.drain(..));
                    v.samples.truncate(8);
                }
                None => b.push(Voice { id: new_id("v"), samples: std::mem::take(&mut samples), seen: vec![out.clone()], ..Default::default() }),
            }
            Ok(())
        })?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Working names out again
// ---------------------------------------------------------------------------------------------

/// Clips left to check again.
static AGAIN: Mutex<usize> = Mutex::new(0);

/// Works out the names in every clip again from the voiceprints that were kept, in the
/// background. Names given by hand and corrected words stay as they are.
pub fn check_again(renamed: Option<(String, String)>) {
    // counted straight away, so the window sees it's busy
    *lock(&AGAIN) += 1;
    spawn_named("checking names", move || {
        let _pending = crate::store::pending_guard();
        static ONE: Mutex<()> = Mutex::new(());
        let _one = lock(&ONE);
        let all = clips();
        *lock(&AGAIN) += all.len();
        for c in all {
            if !stopping() {
                let _ = std::panic::catch_unwind(|| again(&c, renamed.as_ref()));
            }
            *lock(&AGAIN) -= 1;
        }
        *lock(&AGAIN) -= 1;
    });
}

fn again(c: &Clip, renamed: Option<&(String, String)>) -> Res<()> {
    let (me, sure) = me_and_sure();
    let all = book();
    let known_people = people(&all);
    let found = pieces(c, &known_people, &all_known(&all, &c.model), sure);
    let usable = known_people.iter().any(|v| v.known(&c.model).is_some());
    for out in &c.outs {
        if !crate::store::exists(out, "discord.json") {
            continue;
        }
        let mut labels = found.clone();
        let now = checker::labels(out, "discord");
        for (line, l) in labels.iter_mut().enumerate() {
            let Some(was) = now.get(line) else { continue };
            let new_name = renamed.filter(|r| r.0 == was.speaker).map_or(was.speaker.clone(), |r| r.1.clone());
            // made with another model: nothing to compare with, so only a new name is written.
            // And somebody who was deleted since keeps the lines they had.
            let gone = was.speaker != UNSURE && !known_people.iter().any(|p| p.name == new_name);
            let nobody = l.iter().all(|x| x.1.speaker == UNSURE);
            if !usable || (gone && nobody) {
                let n = c.lines[line].len();
                *l = vec![(n, Label { speaker: new_name, ..was.clone() })];
            }
        }
        checker::label(out, &me, &c.lines, &labels, false, renamed.map(|r| (r.0.as_str(), r.1.as_str())))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// What the window can do
// ---------------------------------------------------------------------------------------------

fn tidy_name(n: &str) -> Res<String> {
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() || n.chars().count() > 40 {
        return Err("Type a name of up to 40 characters".into());
    }
    if n.eq_ignore_ascii_case(UNSURE) {
        return Err("That's what lines without a name are called. Choose another name".into());
    }
    Ok(n)
}

fn at<'a>(b: &'a mut [Voice], id: &str) -> Res<&'a mut Voice> {
    b.iter_mut().find(|v| v.id == id).ok_or_else(|| "That voice is no longer there".into())
}

/// Names go into the transcript checker's list as well.
fn into_list(name: &str, instead_of: &str) {
    let mut c = lock(&st().cfg);
    let there = c.tr_friends.iter().any(|f| f == name);
    if let Some(i) = c.tr_friends.iter().position(|f| f == instead_of && f != name) {
        if there {
            c.tr_friends.remove(i);
        } else {
            c.tr_friends[i] = name.into();
        }
    } else if !there {
        c.tr_friends.push(name.into());
    }
    c.save();
}

/// Puts all of `from` into `to`.
fn into(b: &mut Vec<Voice>, from: &str, to: &str) -> Res<()> {
    let i = b.iter().position(|v| v.id == from).ok_or("That voice is no longer there")?;
    at(b, to)?;
    let v = b.remove(i);
    let t = at(b, to)?;
    t.samples.extend(v.samples);
    t.samples.truncate(MOST);
    Ok(())
}

/// Gives a voice a name. If there's somebody with that name, it becomes theirs.
pub fn name(id: &str, name: &str) -> Res<Value> {
    let name = tidy_name(name)?;
    let name = change(|b| {
        let same = b.iter().find(|v| v.name.to_lowercase() == name.to_lowercase() && v.id != id).map(|v| (v.id.clone(), v.name.clone()));
        if let Some((to, name)) = same {
            into(b, id, &to)?;
            return Ok(name);
        }
        let v = at(b, id)?;
        v.name = name.clone();
        v.skipped = false;
        v.seen.clear();
        Ok(name)
    })?;
    into_list(&name, "");
    check_again(None);
    Ok(json!({ "name": name }))
}

pub fn rename(id: &str, name: &str) -> Res<()> {
    let name = tidy_name(name)?;
    let was = change(|b| {
        if b.iter().any(|v| v.id != id && v.name.to_lowercase() == name.to_lowercase()) {
            return Err(format!("There's already somebody called {name}. Use Merge to put the two together"));
        }
        let v = at(b, id)?;
        Ok(std::mem::replace(&mut v.name, name.clone()))
    })?;
    if was != name {
        into_list(&name, &was);
        check_again(Some((was, name)));
    }
    Ok(())
}

pub fn merge(id: &str, to: &str) -> Res<()> {
    if id == to {
        return Err("Choose somebody else".into());
    }
    let (was, name) = change(|b| {
        let (was, name) = (at(b, id)?.name.clone(), at(b, to)?.name.clone());
        into(b, id, to)?;
        Ok((was, name))
    })?;
    into_list(&name, &was);
    check_again(Some((was, name)));
    Ok(())
}

pub fn delete(id: &str) -> Res<()> {
    let was = change(|b| {
        let i = b.iter().position(|v| v.id == id).ok_or("That voice is no longer there")?;
        Ok(b.remove(i).name)
    })?;
    let mut c = lock(&st().cfg);
    c.tr_friends.retain(|f| *f != was);
    c.save();
    Ok(())
}

pub fn skip(id: &str, skipped: bool) -> Res<()> {
    change(|b| {
        at(b, id)?.skipped = skipped;
        Ok(())
    })
}

/// Moves a sample to somebody else. `to` = "new" makes a voice of its own of it, with `name` if
/// that isn't empty. "" deletes the sample.
pub fn move_sample(sample: &str, to: &str, name: &str) -> Res<()> {
    let name = if to == "new" && !name.is_empty() { tidy_name(name)? } else { String::new() };
    change(|b| {
        let v = b.iter_mut().find(|v| v.samples.iter().any(|s| s.id == sample)).ok_or("That sample is no longer there")?;
        let (seen, i) = (v.seen.clone(), v.samples.iter().position(|s| s.id == sample).unwrap_or(0));
        if !v.name.is_empty() && v.samples.len() == 1 {
            return Err(format!("It's the only sample of {}. Delete or merge {} instead", v.name, v.name));
        }
        let s = v.samples.remove(i);
        match to {
            "" => {}
            "new" => match b.iter_mut().find(|v| !name.is_empty() && v.name.to_lowercase() == name.to_lowercase()) {
                Some(v) => v.samples.push(s),
                None => b.push(Voice { id: new_id("v"), name: name.clone(), seen: if name.is_empty() { seen } else { vec![] }, samples: vec![s], ..Default::default() }),
            },
            _ => at(b, to)?.samples.push(s),
        }
        Ok(())
    })?;
    if !name.is_empty() {
        into_list(&name, "");
    }
    Ok(())
}

pub fn sort_sample(sample: &str, kind: &str) -> Res<()> {
    if !KINDS.contains(&kind) {
        return Err("Unknown kind".into());
    }
    change(|b| {
        b.iter_mut().flat_map(|v| &mut v.samples).filter(|s| s.id == sample).for_each(|s| s.kind = kind.into());
        Ok(())
    })
}

/// Reads part of a clip's voice chat track.
fn sound_from(c: &Clip, spans: &[(f64, f64)]) -> Res<Vec<u8>> {
    if c.video.is_empty() || !Path::new(&c.video).is_file() {
        return Err("The video isn't there any more, so its sound can't be used".into());
    }
    let (from, to) = (spans.first().map_or(0.0, |s| s.0), spans.last().map_or(0.0, |s| s.1));
    let f = paths().work_dir.join(format!("{}.pcm", new_id("line")));
    let args = [
        "-hide_banner", "-nostdin", "-loglevel", "error", "-y", "-ss", &fmt3(from), "-i", &c.video, "-t", &fmt3(to - from), "-map", &format!("0:a:{}", c.track - 1),
        "-vn", "-sn", "-dn", "-af", "aresample=async=1:first_pts=0", "-ac", "1", "-ar", "16000", "-f", "s16le", &f.display().to_string(),
    ]
    .map(String::from);
    let r = run_tool(&ffmpeg()?, &args, None, None);
    let b = std::fs::read(&f);
    let _ = std::fs::remove_file(&f);
    match (r?, b) {
        (r, Ok(b)) if r.code == 0 && !b.is_empty() => Ok(sound_of(&b, &spans.iter().map(|s| (s.0 - from, s.1 - from)).collect::<Vec<_>>())),
        (r, _) => Err(format!("Couldn't read the clip's sound: {}", r.err)),
    }
}

/// Uses lines of a clip as samples of somebody, after the user said yes. Returns how many were
/// good enough. `instead` = in place of the samples they have.
pub fn learn(who: &str, picks: &[(String, usize)], instead: bool) -> Res<usize> {
    let who = tidy_name(who)?;
    let mut new = vec![];
    let mut problem = None;
    for (out, line) in picks {
        let Some(c) = clip_at(out) else { continue };
        for p in c.parts.iter().filter(|p| p.line == *line && p.sample()) {
            match sound_from(&c, &p.clean).and_then(|pcm| save_sample(&c, p, &pcm)) {
                Ok(s) => new.push(s),
                Err(e) => problem = Some(e),
            }
        }
    }
    if new.is_empty() {
        return Err(problem.unwrap_or_else(|| "That's too short, or somebody else talks over it, so it can't be used as a sample".into()));
    }
    let n = new.len();
    change(|b| {
        let i = match b.iter().position(|v| v.name.to_lowercase() == who.to_lowercase()) {
            Some(i) => i,
            None => {
                b.push(Voice { id: new_id("v"), name: who.clone(), ..Default::default() });
                b.len() - 1
            }
        };
        let v = &mut b[i];
        if instead {
            v.samples.clear();
        }
        // the oldest make room
        let extra = (v.samples.len() + n).saturating_sub(MOST).min(v.samples.len());
        v.samples.drain(..extra);
        v.samples.extend(new);
        Ok(())
    })?;
    into_list(&who, "");
    if instead {
        check_again(None);
    }
    Ok(n)
}

/// Which of these lines could be used as a sample? The ones with the most sound come first.
pub fn usable(out: &str, lines: &[usize]) -> Vec<usize> {
    let Some(c) = clip_at(out).filter(|c| Path::new(&c.video).is_file()) else { return vec![] };
    let mut good: Vec<&Part> = c.parts.iter().filter(|p| lines.contains(&p.line) && p.sample()).collect();
    good.sort_by(|a, b| b.secs().total_cmp(&a.secs()));
    let mut out: Vec<usize> = vec![];
    for p in good {
        if !out.contains(&p.line) {
            out.push(p.line);
        }
    }
    out
}

/// Lines somebody said in the clips so far, to record them again from: the longest first.
pub fn lines_of(id: &str) -> Res<Value> {
    let who = book().into_iter().find(|v| v.id == id).ok_or("That voice is no longer there")?.name;
    let mut all: Vec<(f64, Value)> = vec![];
    for c in clips().iter().filter(|c| Path::new(&c.video).is_file()) {
        let names = checker::names(&c.outs[0], "discord");
        for p in c.parts.iter().filter(|p| p.sample()) {
            if let Some(Some((n, text))) = names.get(p.line) {
                if *n == who {
                    all.push((p.secs(), json!({ "out": c.outs[0], "line": p.line, "clip": c.name, "text": text, "secs": round1(p.secs()), "loud": p.loud })));
                }
            }
        }
    }
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    all.truncate(40);
    Ok(json!({ "lines": all.into_iter().map(|x| x.1).collect::<Vec<_>>() }))
}

/// Makes one line ready to be heard (see api.rs, /media/voice).
pub fn hear_line(out: &str, line: usize) -> Res<()> {
    let c = clip_at(out).ok_or("That clip is no longer there")?;
    let p = c.parts.iter().find(|p| p.line == line).ok_or("That line is no longer there")?;
    std::fs::write(line_file(), wav(&sound_from(&c, &p.clean)?)).map_err(|e| e.to_string())
}

pub fn line_file() -> PathBuf {
    paths().work_dir.join("voice-line.wav")
}

pub fn view() -> Value {
    let (on, me, sure, m) = {
        let c = lock(&st().cfg);
        (c.tr_voices, c.tr_me.clone(), c.tr_sure, model_of(&c.tr_voice_model))
    };
    let b = book();
    let g = getting(|g| g.clone());
    let known = all_known(&people(&b), m.id);
    let voices: Vec<Value> = b
        .iter()
        .map(|v| {
            let like = if v.name.is_empty() {
                middle(v.samples.iter().filter(|s| s.model == m.id).map(|s| (&s.print, 1.0)))
                    .and_then(|p| best(&p, 3.0, &known, &m.weights))
                    .filter(|x| x.sure >= 0.3)
                    .and_then(|x| b.iter().find(|p| p.id == x.id))
                    .map(|p| p.name.clone())
            } else {
                None
            };
            json!({
                "id": v.id, "name": v.name, "skipped": v.skipped, "like": like, "seen": v.seen,
                "clips": v.seen.iter().map(|o| file_name(o)).collect::<Vec<_>>(),
                "model": v.samples.first().map(|s| model_of(&s.model).label),
                "samples": v.samples.iter().map(|s| json!({ "id": s.id, "clip": s.clip, "secs": s.secs, "kind": s.kind, "model": model_of(&s.model).label })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "on": on, "me": me, "sure": sure, "model": m.id, "ready": ready(), "program": program().is_some(), "folder": root().display().to_string(),
        "models": MODELS.iter().map(|x| json!({ "id": x.id, "label": x.label, "mb": (x.bytes + TURNS_BYTES) / 1_000_000, "there": has_model(x) })).collect::<Vec<_>>(),
        "getting": { "running": g.running, "what": g.what, "progress": g.progress, "error": g.error },
        "voices": voices, "again": *lock(&AGAIN), "test": crate::voicetest::view(),
        "error": if BROKEN.load(Ordering::SeqCst) { format!("{} can't be read. Nothing in it will be changed.", root().join("voices.json").display()) } else { String::new() },
    })
}
