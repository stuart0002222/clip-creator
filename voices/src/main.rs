//! Clip Creator's voice program. The app starts it for one job and it ends when the app closes its
//! input. It's a program of its own, so trouble in the libraries it uses never touches the app.
//!
//!     clip-voices --segmentation FILE --voice FILE [--threads N]
//!
//! It reads one question per line from standard input and writes answers to standard output, both
//! as JSON. It opens the sound file and the two models it's told about, and nothing else. It never
//! uses the internet.
//!
//! {"op": "turns", "audio": "x.pcm", "from": 0.0, "to": 600.0}
//!     Who speaks when: {"event": "result", "turns": [[start, end, voice], ...]}. The voices are
//!     only numbers, and they mean nothing outside this answer. Turns overlap where people talk
//!     over each other. Before that: {"event": "progress", "value": 0.4}
//! {"op": "prints", "audio": "x.pcm", "spans": [[[1.0, 2.5], [3.0, 4.0]], ...]}
//!     A voiceprint for each item, made from its pieces of sound together: {"event": "result",
//!     "prints": [[0.1, ...] or null, ...]}
//!
//! The sound is 16 kHz mono, 16-bit. Times are in seconds.

// No console window
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::io::{BufRead, Read, Seek, SeekFrom, Write};

use serde_json::{json, Value};
use sherpa_onnx::{
    FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig, OfflineSpeakerSegmentationModelConfig,
    OfflineSpeakerSegmentationPyannoteModelConfig, SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig,
};

const RATE: f64 = 16000.0;
/// Voices further apart than this are two people. Rather too many voices than too few: the app
/// puts voices together that turn out to be the same person, but can't take them apart.
const APART: f32 = 0.5;
/// How loud every voice is made before its print is taken (its average level, full scale = 1).
const LEVEL: f32 = 0.06;

struct Models {
    segmentation: String,
    voice: String,
    threads: i32,
    turns: Option<OfflineSpeakerDiarization>,
    prints: Option<SpeakerEmbeddingExtractor>,
}

impl Models {
    fn embedding(&self) -> SpeakerEmbeddingExtractorConfig {
        SpeakerEmbeddingExtractorConfig { model: Some(self.voice.clone()), num_threads: self.threads, ..Default::default() }
    }
    fn turns(&mut self) -> Result<&OfflineSpeakerDiarization, String> {
        if self.turns.is_none() {
            self.turns = OfflineSpeakerDiarization::create(&OfflineSpeakerDiarizationConfig {
                segmentation: OfflineSpeakerSegmentationModelConfig {
                    pyannote: OfflineSpeakerSegmentationPyannoteModelConfig { model: Some(self.segmentation.clone()), ..Default::default() },
                    num_threads: self.threads,
                    ..Default::default()
                },
                embedding: self.embedding(),
                clustering: FastClusteringConfig { num_clusters: -1, threshold: APART, ..Default::default() },
                min_duration_on: 0.2,
                min_duration_off: 0.3,
            });
        }
        self.turns.as_ref().ok_or_else(|| "The voice models couldn't be loaded".into())
    }
    fn prints(&mut self) -> Result<&SpeakerEmbeddingExtractor, String> {
        if self.prints.is_none() {
            self.prints = SpeakerEmbeddingExtractor::create(&self.embedding());
        }
        self.prints.as_ref().ok_or_else(|| "The voice model couldn't be loaded".into())
    }
}

fn say(v: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}").and_then(|_| out.flush());
}

/// Part of a sound file. A saved sample is a .wav, which is the same with 44 bytes before it.
fn read(path: &str, from: f64, to: f64) -> Result<Vec<f32>, String> {
    let bad = |e: std::io::Error| format!("Couldn't read the sound: {e}");
    let mut f = std::fs::File::open(path).map_err(bad)?;
    let start = if path.ends_with(".wav") { 44 } else { 0 };
    let all = f.metadata().map_err(bad)?.len().saturating_sub(start) / 2;
    let at = |t: f64| ((t.max(0.0) * RATE).round() as u64).min(all);
    let (a, b) = (at(from), at(to));
    f.seek(SeekFrom::Start(start + a * 2)).map_err(bad)?;
    let mut bytes = vec![0; (b.saturating_sub(a) * 2) as usize];
    f.read_exact(&mut bytes).map_err(bad)?;
    Ok(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect())
}

/// Every voiceprint goes through here, for a saved sample as well as for a line in a clip, so the
/// two can be compared: the pieces are put together and brought to the same level.
fn prepare(path: &str, spans: &Value) -> Result<Vec<f32>, String> {
    let mut sound = vec![];
    for s in spans.as_array().into_iter().flatten() {
        sound.extend(read(path, s[0].as_f64().unwrap_or(0.0), s[1].as_f64().unwrap_or(0.0))?);
    }
    let level = (sound.iter().map(|x| x * x).sum::<f32>() / sound.len().max(1) as f32).sqrt();
    if level > 1e-5 {
        sound.iter_mut().for_each(|x| *x = (*x * LEVEL / level).clamp(-1.0, 1.0));
    }
    Ok(sound)
}

fn answer(m: &mut Models, q: &Value) -> Result<Value, String> {
    let audio = q["audio"].as_str().unwrap_or("");
    match q["op"].as_str() {
        Some("turns") => {
            let from = q["from"].as_f64().unwrap_or(0.0);
            let sound = read(audio, from, q["to"].as_f64().unwrap_or(f64::MAX / RATE))?;
            // nothing on it: no need to look for voices
            if sound.len() < RATE as usize / 2 || sound.iter().all(|x| x.abs() < 0.001) {
                return Ok(json!({ "event": "result", "turns": [] }));
            }
            let found = m.turns()?.process_with_callback(&sound, |done, all| {
                say(json!({ "event": "progress", "value": done as f64 / all.max(1) as f64 }));
            });
            let turns: Vec<Value> = found
                .map(|r| r.sort_by_start_time())
                .unwrap_or_default()
                .iter()
                .map(|s| json!([from + s.start as f64, from + s.end as f64, s.speaker]))
                .collect();
            Ok(json!({ "event": "result", "turns": turns }))
        }
        Some("prints") => {
            let mut prints = vec![];
            for spans in q["spans"].as_array().into_iter().flatten() {
                let sound = prepare(audio, spans)?;
                let x = m.prints()?;
                let print = x.create_stream().and_then(|s| {
                    s.accept_waveform(RATE as i32, &sound);
                    s.input_finished();
                    if x.is_ready(&s) { x.compute(&s) } else { None }
                });
                prints.push(json!(print.map(unit)));
            }
            Ok(json!({ "event": "result", "prints": prints }))
        }
        _ => Err("Unknown question".into()),
    }
}

/// Made as long as 1, so comparing two is only multiplying.
fn unit(v: Vec<f32>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter().map(|x| (x / n * 1e5).round() / 1e5).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned().unwrap_or_default();
    let mut m = Models {
        segmentation: get("--segmentation"),
        voice: get("--voice"),
        threads: get("--threads").parse().unwrap_or(2),
        turns: None,
        prints: None,
    };
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let q: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        say(answer(&mut m, &q).unwrap_or_else(|e| json!({ "event": "error", "message": e })));
    }
}
