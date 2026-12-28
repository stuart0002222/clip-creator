//! Finding and running ffmpeg / ffprobe (hidden, stoppable, tracked so they end with the app).

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::util::*;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

// ffmpeg / ffprobe

/// "ffmpeg" or "ffprobe": next to the app, in a tools folder, or on the PATH.
pub fn find_tool(name: &str) -> Option<PathBuf> {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let p = paths();
    let mut dirs: Vec<PathBuf> = vec![p.exe_dir.clone(), p.exe_dir.join("tools")];
    if let Some(d) = std::env::var_os("CLIPCREATOR_TOOLS") {
        dirs.push(PathBuf::from(d));
    }
    // while developing (cargo tauri dev): the project's own tools folder
    #[cfg(debug_assertions)]
    dirs.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("tools"),
    );
    for d in dirs {
        let c = d.join(&file);
        if c.is_file() {
            return Some(c);
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path) {
            let c = d.join(&file);
            if c.is_file() {
                return Some(c);
            }
        }
    }
    None
}

pub fn ffmpeg() -> Result<PathBuf, String> {
    find_tool("ffmpeg")
        .ok_or_else(|| "ffmpeg.exe is missing. Put it next to Clip Creator.exe.".to_string())
}

pub fn ffprobe() -> Result<PathBuf, String> {
    find_tool("ffprobe")
        .ok_or_else(|| "ffprobe.exe is missing. Put it next to Clip Creator.exe.".to_string())
}

pub fn tools_ok() -> bool {
    find_tool("ffmpeg").is_some() && find_tool("ffprobe").is_some()
}

/// Every ffmpeg/ffprobe this app has running, so they can all be stopped when it closes.
pub static CHILDREN: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();

pub fn children() -> &'static Mutex<HashSet<u32>> {
    CHILDREN.get_or_init(|| Mutex::new(HashSet::new()))
}

thread_local! {
    /// Set on threads doing background work, so their ffmpeg runs at low priority.
    pub static LOW_PRIORITY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn hidden_command(exe: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW, plus BELOW_NORMAL_PRIORITY_CLASS for background work
        let low = LOW_PRIORITY.with(|l| l.get());
        c.creation_flags(0x0800_0000 | if low { 0x0000_4000 } else { 0 });
    }
    c
}

pub fn kill_pid(pid: u32) {
    #[cfg(windows)]
    {
        let _ = hidden_command(Path::new("taskkill.exe"))
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
    }
}

pub fn kill_all_children() {
    let pids: Vec<u32> = children().lock().unwrap().iter().copied().collect();
    for p in pids {
        kill_pid(p);
    }
}

pub struct ToolOut {
    pub code: i32,
    pub out: String,
    pub err: String,
}

/// Runs a tool with no window. With `on_line`, standard output is handed over line by line
/// (and `out` stays empty). `on_start` gets the process id, so the caller can stop it.
pub fn run_tool(
    exe: &Path,
    args: &[String],
    mut on_line: Option<&mut dyn FnMut(&str)>,
    on_start: Option<&dyn Fn(u32)>,
) -> Result<ToolOut, String> {
    let mut child = hidden_command(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't start {}: {e}", exe.display()))?;
    let pid = child.id();
    children().lock().unwrap().insert(pid);
    if LOW_PRIORITY.with(|l| l.get()) {
        crate::bgprep::started(pid);
    }
    if let Some(f) = on_start {
        f(pid);
    }
    let mut stderr = child.stderr.take().unwrap();
    let err_thread = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = stderr.read_to_end(&mut s);
        String::from_utf8_lossy(&s).to_string()
    });
    let stdout = child.stdout.take().unwrap();
    let mut out = String::new();
    match on_line.as_mut() {
        Some(f) => {
            let mut r = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match r.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf);
                        f(line.trim_end_matches(['\r', '\n']));
                    }
                }
            }
        }
        None => {
            let mut r = BufReader::new(stdout);
            let mut b = Vec::new();
            let _ = r.read_to_end(&mut b);
            out = String::from_utf8_lossy(&b).to_string();
        }
    }
    let status = child.wait();
    children().lock().unwrap().remove(&pid);
    let err_all = err_thread.join().unwrap_or_default();
    let lines: Vec<&str> = err_all
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    let mut err = lines[lines.len().saturating_sub(3)..].join(" ");
    let code = status.ok().and_then(|s| s.code()).unwrap_or(-1);
    if code != 0 && err.is_empty() {
        err = format!("it was stopped before it was done (code {code})");
    }
    Ok(ToolOut { code, out, err })
}

/// Parses ffmpeg's "-progress" lines: seconds written so far.
pub fn progress_secs(line: &str) -> Option<f64> {
    line.strip_prefix("out_time_us=")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .map(|us| us / 1e6)
}
