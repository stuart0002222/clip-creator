//! Shared app state: the editor, the working copy, extras, thumbnails queue, caches.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

use serde_json::{Map, Value};

use crate::queue::QueueState;
use crate::settings::Cfg;

/// The lossless MP4 working copy of an MKV. Belongs to the editor until a queued clip takes it.
#[derive(Debug, Default)]
pub struct Prep {
    pub state: String, // running | done | error
    pub phase: String,
    pub progress: f64,
    pub error: String,
    pub source: String,
    pub work_path: String,
    pub work_start: f64,
    pub offset: f64,
    pub work_dur: f64,
    pub pid: Option<u32>,
    pub canceled: bool,
    pub claimed: bool,
}

pub type PrepRef = Arc<Mutex<Prep>>;

#[derive(Default)]
pub struct Editor {
    pub busy: bool,
    pub kind: String,
    pub phase: String,
    pub progress: f64,
    pub error: String,
    pub result: Value,
    pub preview_path: Option<String>,
    pub source_path: Option<String>,
    pub duration: f64,
    pub codec: String,
    pub open_id: String,
    pub prep: Option<PrepRef>,
    pub skip_prep: bool,
}

#[derive(Default)]
pub struct Extra {
    pub token: u64,
    pub id: String,
    pub strip_state: String,
    pub strip_n: i64,
    pub strip_per: i64,
    pub wave_state: String,
    pub wave: Vec<u8>,
    pub error: String,
    pub pid: Option<u32>,
    /// audio tracks to listen to separately (track 1 plays with the video itself)
    pub tracks: Vec<Track>,
    pub tracks_pid: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub index: usize,
    pub title: String,
    pub state: String, // waiting | running | done | error
    pub path: String,
    /// this track's own waveform (track 1's is `Extra::wave`)
    pub wave_state: String, // none | waiting | running | done | error
    pub wave: Vec<u8>,
}

#[derive(Default)]
pub struct ThumbQueue {
    pub items: VecDeque<(String, String)>,
    pub pending: HashSet<String>,
}

#[derive(Clone, Default)]
pub struct Creds {
    pub url: String,
    pub key: String,
    pub album: String,
}

#[derive(Default)]
pub struct Caches {
    pub ids: HashMap<String, String>,
    pub meta: HashMap<String, Value>,
    pub hist_stamp: Option<std::time::SystemTime>,
    pub hist: HashMap<String, (i64, bool, bool)>,
}

pub struct State {
    pub cfg: Mutex<Cfg>,
    pub ed: Mutex<Editor>,
    pub extra: Mutex<Extra>,
    pub thumbs: Mutex<ThumbQueue>,
    pub thumbs_cv: Condvar,
    pub q: Mutex<QueueState>,
    pub creds: Mutex<Creds>,
    pub stop: AtomicBool,
    pub pending_open: Mutex<Option<String>>,
    pub caches: Mutex<Caches>,
    pub threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
    pub media_base: Mutex<String>,
}

pub static STATE: OnceLock<State> = OnceLock::new();

pub static TOKENS: AtomicU64 = AtomicU64::new(1);

pub fn st() -> &'static State {
    STATE.get_or_init(|| State {
        cfg: Mutex::new(crate::settings::load_cfg()),
        ed: Mutex::new(Editor::default()),
        extra: Mutex::new(Extra {
            strip_state: "none".into(),
            wave_state: "none".into(),
            strip_per: 12,
            ..Default::default()
        }),
        thumbs: Mutex::new(ThumbQueue::default()),
        thumbs_cv: Condvar::new(),
        q: Mutex::new(QueueState::default()),
        creds: Mutex::new(Creds::default()),
        stop: AtomicBool::new(false),
        pending_open: Mutex::new(None),
        caches: Mutex::new(Caches::default()),
        threads: Mutex::new(vec![]),
        media_base: Mutex::new(String::new()),
    })
}

/// A lock that keeps working even if a background thread panicked while holding it.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn stopping() -> bool {
    st().stop.load(Ordering::SeqCst)
}

pub fn spawn_named(name: &str, f: impl FnOnce() + Send + 'static) {
    let h = std::thread::Builder::new()
        .name(name.into())
        .spawn(f)
        .expect("thread");
    lock(&st().threads).push(h);
}

pub fn map_of(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

pub fn shutdown_flag() -> &'static AtomicBool {
    static F: AtomicBool = AtomicBool::new(false);
    &F
}
