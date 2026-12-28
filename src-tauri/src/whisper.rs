//! Whisper itself: installing it into the app's own folder, and running it.
//!
//! The Whisper folder holds a private copy of Python with faster-whisper (python), the models
//! (models) and the script that does the work (worker.py, built into the exe). It's put next to
//! Clip Creator.exe, or in %LOCALAPPDATA%\ClipCreator if that folder can't be written to.
//! Nothing outside it is changed, and deleting it removes Whisper completely.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::app::*;
use crate::tools::*;
use crate::util::*;

pub const MODELS: [&str; 2] = ["large-v3-turbo", "large-v3"];
/// The second opinion. It runs on the processor.
pub const PARAKEET: &str = "parakeet-tdt-0.6b-v2";
const WORKER: &str = include_str!("../whisper/worker.py");
const REQUIREMENTS: &str = include_str!("../whisper/requirements.txt");
const PARAKEET_REQUIREMENTS: &str = include_str!("../whisper/parakeet.txt");
/// Python from python.org, as published on nuget.org (runs from any folder, no installer).
const PYTHON_URL: &str =
    "https://api.nuget.org/v3-flatcontainer/python/3.12.10/python.3.12.10.nupkg";
const PYTHON_SHA256: &str = "0eb85c2dfccccf1b17352de4c397f69194035b7d37149eacc16f1147d93de3b8";
/// Free space the install needs, with room for unpacking.
const NEEDS_BYTES: i64 = 8_000_000_000;
/// The longest path inside the Whisper folder is about 155 characters, and Windows stops at 259.
const LONGEST_ROOT: usize = 100;

// ---------------------------------------------------------------------------------------------
// Folders
// ---------------------------------------------------------------------------------------------

fn can_write(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let t = dir.join(".clipcreator-write-test");
    let ok = std::fs::write(&t, b"").is_ok();
    let _ = std::fs::remove_file(&t);
    ok
}

/// A folder next to the app, or in %LOCALAPPDATA%\ClipCreator if the app's folder is read-only.
pub fn app_folder(name: &str) -> PathBuf {
    if can_write(&paths().exe_dir) {
        paths().exe_dir.join(name)
    } else {
        local_folder(name)
    }
}

fn local_folder(name: &str) -> PathBuf {
    paths()
        .thumb_dir
        .parent()
        .unwrap_or(&paths().exe_dir)
        .join(name)
}

fn has_packages(root: &Path) -> bool {
    root.join("packages.ok").is_file()
}

/// Where Whisper is, or where it would be installed.
pub fn root() -> PathBuf {
    if let Some(d) = std::env::var_os("CLIPCREATOR_WHISPER") {
        return PathBuf::from(d);
    }
    let next_to_app = paths().exe_dir.join("Whisper");
    if has_packages(&next_to_app) {
        return next_to_app;
    }
    // a new version unzipped into another folder keeps using the Whisper of the old one
    let last = lock(&st().cfg).whisper_dir.clone();
    if !last.is_empty() && has_packages(Path::new(&last)) {
        return PathBuf::from(last);
    }
    let d = app_folder("Whisper");
    if d.display().to_string().chars().count() > LONGEST_ROOT {
        return local_folder("Whisper");
    }
    d
}

fn python(root: &Path) -> PathBuf {
    match std::env::var_os("CLIPCREATOR_WHISPER_PYTHON") {
        Some(p) => PathBuf::from(p),
        None => root.join("python").join("python.exe"),
    }
}

fn packages_version() -> String {
    let mut h = Sha256::new();
    h.update(REQUIREMENTS.as_bytes());
    h.update(PYTHON_SHA256.as_bytes());
    hex(&h.finalize())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn has_model(root: &Path, model: &str) -> bool {
    root.join("models").join(model).join("downloaded.ok").is_file()
}

/// Are the installed packages the ones this version of the app works with?
fn up_to_date(root: &Path) -> bool {
    std::fs::read_to_string(root.join("packages.ok")).is_ok_and(|t| t.trim() == packages_version())
}

/// Ready to transcribe with this model?
pub fn ready(model: &str) -> bool {
    let r = root();
    up_to_date(&r) && has_model(&r, model)
}

/// Can Parakeet give a second opinion? It needs Whisper's packages as well as its own.
pub fn parakeet_ready() -> bool {
    let r = root();
    up_to_date(&r) && has_parakeet(&r)
}

fn has_parakeet(root: &Path) -> bool {
    has_model(root, PARAKEET) && root.join("parakeet").join("onnx_asr").is_dir()
}

fn folder_size(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => folder_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

// ---------------------------------------------------------------------------------------------
// Installing
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Install {
    running: bool,
    phase: String,
    /// 0 to 1, or -1 when there's no telling
    progress: f64,
    error: String,
    warning: String,
    pid: Option<u32>,
}

static INSTALL: Mutex<Option<Install>> = Mutex::new(None);
static CANCEL: AtomicBool = AtomicBool::new(false);

fn install<R>(f: impl FnOnce(&mut Install) -> R) -> R {
    f(lock(&INSTALL).get_or_insert_with(Install::default))
}

pub fn installing() -> bool {
    install(|i| i.running)
}

pub fn status() -> Value {
    let r = root();
    let mut v = install(|i| {
        json!({ "installing": i.running, "phase": i.phase, "progress": i.progress,
                "error": i.error, "warning": i.warning })
    });
    v["folder"] = json!(r.display().to_string());
    v["installed"] = json!(has_packages(&r));
    v["outdated"] = json!(has_packages(&r) && !up_to_date(&r));
    v["parakeet"] = json!(has_parakeet(&r));
    v["models"] = json!(MODELS
        .iter()
        .filter(|m| has_model(&r, m))
        .collect::<Vec<_>>());
    v
}

fn go() -> Result<(), String> {
    if CANCEL.load(Ordering::SeqCst) || stopping() {
        Err("Stopped".into())
    } else {
        Ok(())
    }
}

fn phase(text: &str, progress: f64) {
    install(|i| {
        i.phase = text.into();
        i.progress = progress;
    });
}

/// Installs whatever is still missing for this model, in the background.
pub fn start_install(model: &str) -> Result<(), String> {
    if !MODELS.contains(&model) && model != PARAKEET {
        return Err("Unknown model".into());
    }
    if model == PARAKEET && !up_to_date(&root()) {
        return Err("Install or update Whisper first".into());
    }
    let busy = install(|i| {
        let was = i.running;
        if !was {
            *i = Install {
                running: true,
                phase: "Starting".into(),
                progress: -1.0,
                ..Default::default()
            };
        }
        was
    });
    if busy {
        return Err("Whisper is already being installed".into());
    }
    CANCEL.store(false, Ordering::SeqCst);
    let model = model.to_string();
    spawn_named("whisper install", move || {
        let r = std::panic::catch_unwind(|| run_install(&model))
            .unwrap_or_else(|_| Err("The install stopped unexpectedly".into()));
        install(|i| {
            i.running = false;
            i.pid = None;
            i.phase.clear();
            if let Err(e) = r {
                i.error = if CANCEL.load(Ordering::SeqCst) {
                    "Stopped. Install again to carry on.".into()
                } else {
                    e
                };
            }
        });
    });
    Ok(())
}

pub fn cancel_install() {
    CANCEL.store(true, Ordering::SeqCst);
    if let Some(pid) = install(|i| i.pid) {
        kill_pid(pid);
    }
}

fn run_install(model: &str) -> Result<(), String> {
    let r = root();
    std::fs::create_dir_all(&r).map_err(|e| format!("Can't create {}: {e}", r.display()))?;
    if cfg!(not(windows)) && std::env::var_os("CLIPCREATOR_WHISPER_PYTHON").is_none() {
        return Err("Whisper can only be installed on Windows".into());
    }
    let marker = r.join("packages.ok");
    let tmp = r.join("tmp");
    let res = (|| {
        if !up_to_date(&r) {
            let free = free_space(&r.display().to_string());
            if free >= 0 && free < NEEDS_BYTES {
                return Err(format!(
                    "Whisper needs about {} GB free on this drive, and there's {} GB.",
                    NEEDS_BYTES / 1_000_000_000,
                    free / 1_000_000_000
                ));
            }
            let _ = std::fs::remove_dir_all(&tmp);
            std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
            if has_packages(&r) {
                // an earlier version's packages: start clean, so nothing it used is left behind
                std::fs::write(&marker, "updating").map_err(|e| e.to_string())?;
                phase("Removing the old version", -1.0);
                let old = r.join("python");
                if old.exists() {
                    std::fs::remove_dir_all(&old).map_err(|e| format!("Couldn't delete {}: {e}", old.display()))?;
                }
                for d in ["align", "torch", "matplotlib"] {
                    let _ = std::fs::remove_dir_all(r.join("models").join(d));
                }
            }
            if !python(&r).is_file() {
                get_python(&r, &tmp)?;
            }
            go()?;
            phase("Step 2 of 3: installing Whisper (about 1.3 GB)", -1.0);
            pip(&r, &tmp, REQUIREMENTS, None)?;
            let c = worker_answer(&r, &tmp, &["--check"])?;
            if c["cuda"].as_bool() != Some(true) {
                install(|i| i.warning = "Whisper is installed, but it can't use an NVIDIA graphics card here. Update the NVIDIA driver and try again.".into());
            }
            std::fs::write(&marker, packages_version()).map_err(|e| e.to_string())?;
        }
        go()?;
        if model == PARAKEET {
            return get_parakeet(&r, &tmp);
        }
        if !has_model(&r, model) {
            std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
            let size = if model == "large-v3" { 3.09e9 } else { 1.62e9 };
            let text = format!("Step 3 of 3: downloading the {model} model ({:.1} GB)", size / 1e9);
            fetch_model(&r, &tmp, model, size, text)?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    res?;
    let mut c = lock(&st().cfg);
    c.whisper_dir = r.display().to_string();
    c.save();
    Ok(())
}

/// Installs exactly these packages (checked against their hashes), into Python itself or `to`.
fn pip(root: &Path, tmp: &Path, requirements: &str, to: Option<&Path>) -> Result<(), String> {
    let req = tmp.join("requirements.txt");
    std::fs::write(&req, requirements).map_err(|e| e.to_string())?;
    let mut a: Vec<String> = [
        "-I", "-m", "pip", "install", "--no-input", "--disable-pip-version-check",
        "--no-cache-dir", "--no-deps", "--only-binary", ":all:",
        "--index-url", "https://pypi.org/simple", "--require-hashes", "-r",
    ]
    .map(String::from)
    .to_vec();
    a.push(req.display().to_string());
    if let Some(t) = to {
        a.extend(["--target".to_string(), t.display().to_string()]);
    }
    python_step(root, tmp, &a).map(|_| ())
}

/// Downloads a model, showing how far it is.
fn fetch_model(root: &Path, tmp: &Path, model: &str, size: f64, text: String) -> Result<(), String> {
    let folder = root.join("models").join(model);
    phase(&text, 0.0);
    let done = std::sync::Arc::new(AtomicBool::new(false));
    let (d2, f2) = (done.clone(), folder.clone());
    std::thread::spawn(move || {
        while !d2.load(Ordering::SeqCst) {
            phase(&text, (folder_size(&f2) as f64 / size).min(0.99));
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    let got = worker_answer(root, tmp, &["--fetch", model]);
    done.store(true, Ordering::SeqCst);
    got?;
    std::fs::write(folder.join("downloaded.ok"), b"").map_err(|e| e.to_string())
}

/// Parakeet's package goes into a folder of its own, so Whisper's packages stay as they are.
fn get_parakeet(root: &Path, tmp: &Path) -> Result<(), String> {
    if has_parakeet(root) {
        return Ok(());
    }
    let _ = std::fs::remove_dir_all(tmp);
    std::fs::create_dir_all(tmp).map_err(|e| e.to_string())?;
    let to = root.join("parakeet");
    let _ = std::fs::remove_dir_all(&to);
    phase("Installing Parakeet", -1.0);
    pip(root, tmp, PARAKEET_REQUIREMENTS, Some(&to))?;
    go()?;
    if !has_model(root, PARAKEET) {
        fetch_model(root, tmp, PARAKEET, 0.646e9, "Downloading Parakeet (0.65 GB)".into())?;
    }
    Ok(())
}

/// Deletes Parakeet and leaves Whisper alone.
pub fn remove_parakeet() -> Result<(), String> {
    if installing() {
        return Err("Stop the install first".into());
    }
    let r = root();
    for p in [r.join("parakeet"), r.join("models").join(PARAKEET)] {
        if p.exists() {
            std::fs::remove_dir_all(&p).map_err(|e| format!("Couldn't delete {}: {e}", p.display()))?;
        }
    }
    Ok(())
}

/// Downloads Python, checks it's the exact file expected, and unpacks it.
fn get_python(root: &Path, tmp: &Path) -> Result<(), String> {
    phase("Step 1 of 3: downloading Python", 0.0);
    let mut resp = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(600))
        .build()
        .and_then(|c| c.get(PYTHON_URL).send())
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Couldn't download Python: {e}"))?;
    let total = resp.content_length().unwrap_or(14_500_000) as f64;
    let mut data = Vec::new();
    let mut buf = [0u8; 65536];
    loop {
        go()?;
        let n = resp
            .read(&mut buf)
            .map_err(|e| format!("Couldn't download Python: {e}"))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        phase("Step 1 of 3: downloading Python", (data.len() as f64 / total).min(1.0));
    }
    if hex(&Sha256::digest(&data)) != PYTHON_SHA256 {
        return Err("The Python download was damaged. Try again.".into());
    }
    let zip = tmp.join("python.zip");
    std::fs::write(&zip, &data).map_err(|e| e.to_string())?;
    // Windows' own tar.exe opens zip files too
    let tar = Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()))
        .join("System32\\tar.exe");
    let out = run_tool(
        &tar,
        &[
            "-xf".into(),
            zip.display().to_string(),
            "-C".into(),
            tmp.display().to_string(),
            "tools".into(),
        ],
        None,
        None,
    )?;
    if out.code != 0 {
        return Err(format!("Couldn't unpack Python: {}", out.err));
    }
    let to = root.join("python");
    let _ = std::fs::remove_dir_all(&to);
    std::fs::rename(tmp.join("tools"), &to).map_err(|e| format!("Couldn't unpack Python: {e}"))
}

/// The Whisper folder's Python, hidden, at low priority and kept to its own folder.
fn command(root: &Path, tmp: Option<&Path>) -> std::process::Command {
    let was = LOW_PRIORITY.with(|l| l.replace(true));
    let mut c = hidden_command(&python(root));
    LOW_PRIORITY.with(|l| l.set(was));
    if let Some(t) = tmp {
        c.env("TEMP", t).env("TMP", t);
    }
    for k in ["PYTHONPATH", "PYTHONHOME", "PIP_CONFIG_FILE"] {
        c.env_remove(k);
    }
    c.env("PYTHONUTF8", "1");
    c
}

fn python_step(root: &Path, tmp: &Path, args: &[String]) -> Result<String, String> {
    go()?;
    let log = root.join("install.log");
    let err = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)
        .map_err(|e| e.to_string())?;
    let mut child = command(root, Some(tmp))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(err)
        .spawn()
        .map_err(|e| format!("Couldn't start Python: {e}"))?;
    let pid = child.id();
    lock(children()).insert(pid);
    install(|i| i.pid = Some(pid));
    if go().is_err() {
        kill_pid(pid);
    }
    let mut out = String::new();
    if let Some(mut o) = child.stdout.take() {
        let _ = o.read_to_string(&mut out);
    }
    let status = child.wait();
    lock(children()).remove(&pid);
    install(|i| i.pid = None);
    go()?;
    if status.map(|s| s.success()).unwrap_or(false) {
        return Ok(out);
    }
    if let Some(m) = json_lines(&out).iter().find_map(|v| v["message"].as_str()) {
        return Err(m.to_string());
    }
    Err(format!(
        "{} (details in {})",
        last_line(&log).unwrap_or_else(|| "That step failed".into()),
        log.display()
    ))
}

fn worker_answer(root: &Path, tmp: &Path, args: &[&str]) -> Result<Value, String> {
    let mut a = worker_args(root)?;
    a.extend(args.iter().map(|x| x.to_string()));
    let out = python_step(root, tmp, &a)?;
    json_lines(&out)
        .pop()
        .ok_or_else(|| "Whisper gave no answer".into())
}

fn worker_args(root: &Path) -> Result<Vec<String>, String> {
    let w = root.join("worker.py");
    // another one may be starting right now, so the file is never half there
    static ONE: Mutex<()> = Mutex::new(());
    let _one = lock(&ONE);
    if std::fs::read(&w).ok().as_deref() != Some(WORKER.as_bytes()) {
        std::fs::write(&w, WORKER).map_err(|e| format!("Can't write to {}: {e}", root.display()))?;
    }
    Ok(vec![
        "-I".into(),
        "-u".into(),
        w.display().to_string(),
        "--root".into(),
        root.display().to_string(),
    ])
}

fn json_lines(t: &str) -> Vec<Value> {
    t.lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn last_line(p: &Path) -> Option<String> {
    let b = std::fs::read(p).ok()?;
    let t = String::from_utf8_lossy(&b);
    t.lines()
        .map(|l| l.trim())
        .rfind(|l| !l.is_empty())
        .map(|l| l.chars().take(300).collect())
}

/// Deletes Whisper and its models (only the things the install made).
pub fn uninstall() -> Result<(), String> {
    if installing() {
        return Err("Stop the install first".into());
    }
    let r = root();
    let _ = std::fs::remove_file(r.join("packages.ok"));
    for d in ["python", "models", "parakeet", "tmp"] {
        let p = r.join(d);
        if p.exists() {
            std::fs::remove_dir_all(&p).map_err(|e| format!("Couldn't delete {}: {e}", p.display()))?;
        }
    }
    for f in ["worker.py", "worker.log", "parakeet.log", "install.log"] {
        let _ = std::fs::remove_file(r.join(f));
    }
    let _ = std::fs::remove_dir(&r); // only if nothing else is in there
    Ok(())
}

/// Measures a word list with the model's own tokenizer: (length, limit). None if no model has
/// been downloaded yet, so it can't be measured.
pub fn count_words(words: &str) -> Option<(i64, i64)> {
    let r = root();
    let model = MODELS.iter().find(|m| ready(m))?;
    let mut a = worker_args(&r).ok()?;
    a.extend(["--count".to_string(), model.to_string()]);
    let mut child = command(&r, None)
        .args(&a)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let _ = child.stdin.take()?.write_all(words.as_bytes());
    let out = child.wait_with_output().ok()?;
    let v = json_lines(&String::from_utf8_lossy(&out.stdout)).pop()?;
    Some((v["count"].as_i64()?, v["limit"].as_i64()?))
}

// ---------------------------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------------------------

/// How long Whisper may say nothing before it counts as stuck, in half seconds: 5 minutes while
/// it loads, 10 while it works. Counted in waits, so time the PC spends asleep doesn't count.
const QUIET_LOADING: u32 = 5 * 60 * 2;
const QUIET_WORKING: u32 = 10 * 60 * 2;

/// A running Whisper. Ending it is what frees the graphics card's memory.
pub struct Whisper {
    child: Child,
    stdin: Option<ChildStdin>,
    answers: Receiver<Value>,
    log: PathBuf,
    stuck: bool,
}

fn quiet_limit(loading: bool) -> u32 {
    // "CLIPCREATOR_WHISPER_QUIET" (in half seconds) is for testing
    static TEST: std::sync::LazyLock<Option<u32>> = std::sync::LazyLock::new(|| {
        std::env::var("CLIPCREATOR_WHISPER_QUIET").ok()?.parse().ok()
    });
    TEST.unwrap_or(if loading { QUIET_LOADING } else { QUIET_WORKING })
}

impl Whisper {
    /// `second`: one that only runs Parakeet, so it stays off the graphics card.
    pub fn start(second: bool) -> Result<Whisper, String> {
        let r = root();
        let args = worker_args(&r)?;
        let log = r.join(if second { "parakeet.log" } else { "worker.log" });
        let err = std::fs::File::create(&log).map_err(|e| e.to_string())?;
        let mut c = command(&r, None);
        if second {
            c.env("CLIPCREATOR_WHISPER_DEVICE", "cpu");
        }
        let mut child = c
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(err)
            .spawn()
            .map_err(|e| format!("Couldn't start Whisper: {e}"))?;
        lock(children()).insert(child.id());
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let (tx, answers) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead;
            if let Some(o) = stdout {
                for l in std::io::BufReader::new(o).lines().map_while(Result::ok) {
                    if let Ok(v) = serde_json::from_str::<Value>(&l) {
                        if tx.send(v).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        Ok(Whisper {
            child,
            stdin,
            answers,
            log,
            stuck: false,
        })
    }

    /// Transcribes one track. `keep_going` is asked twice a second; an error from it stops
    /// Whisper on the spot. Returns the segments, timed from the start of the audio.
    pub fn transcribe(
        &mut self,
        audio: &Path,
        model: &str,
        words: &str,
        language: &str,
        gpu_use: &str,
        whispers: Option<&Value>,
        on_progress: &dyn Fn(f64, &str),
        keep_going: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Value, String> {
        let id = format!("{}", TOKENS.fetch_add(1, Ordering::SeqCst));
        let job = json!({ "id": id, "audio": audio.display().to_string(), "model": model, "words": words, "language": language, "use": gpu_use, "whisper": whispers });
        let sent = self
            .stdin
            .as_mut()
            .map(|i| writeln!(i, "{job}").and_then(|_| i.flush()).is_ok());
        if sent != Some(true) {
            return Err(self.died());
        }
        let mut seen = VecDeque::new();
        let (mut quiet, mut loading) = (0, true);
        loop {
            keep_going()?;
            match self.answers.recv_timeout(Duration::from_millis(500)) {
                Ok(v) => {
                    quiet = 0;
                    seen.push_back(v);
                }
                Err(RecvTimeoutError::Timeout) => {
                    quiet += 1;
                    if quiet >= quiet_limit(loading) {
                        self.stuck = true;
                        return Err(format!(
                            "Whisper got stuck while {} and was stopped (details in {})",
                            if loading { "loading" } else { "transcribing" },
                            self.log.display()
                        ));
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Err(self.died()),
            }
            while let Some(v) = seen.pop_front() {
                let message = || v["message"].as_str().unwrap_or("Whisper failed").to_string();
                match v["event"].as_str() {
                    Some("fatal") => return Err(message()),
                    _ if v["id"].as_str() != Some(id.as_str()) => {}
                    Some("progress") => {
                        let phase = v["phase"].as_str().unwrap_or("");
                        loading = phase.starts_with("Loading");
                        on_progress(v["value"].as_f64().unwrap_or(0.0), phase)
                    }
                    Some("result") => return Ok(v),
                    Some("error") => return Err(message()),
                    _ => {}
                }
            }
        }
    }

    fn died(&self) -> String {
        format!(
            "Whisper stopped unexpectedly: {} (details in {})",
            last_line(&self.log).unwrap_or_else(|| "no message".into()),
            self.log.display()
        )
    }

    /// It stopped answering, so it can't be used again.
    pub fn stuck(&self) -> bool {
        self.stuck
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Whisper {
    fn drop(&mut self) {
        self.stdin = None;
        let pid = self.child.id();
        if self.alive() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        lock(children()).remove(&pid);
    }
}
