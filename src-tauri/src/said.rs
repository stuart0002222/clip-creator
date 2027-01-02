//! What everyone said: the list of every transcript, searching them all, and which clips still
//! have to be checked.
//!
//! The list is made from the files that are there (see shelf.rs), so nothing has to be kept in
//! step with them. What's read from them is remembered until they change. Only what the files
//! can't say is saved: which clips are to be checked, which have been, and the clips that are
//! kept for that although they're in Immich.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};

use crate::app::*;
use crate::checker::Gist;
use crate::shelf::{self, Kinds};
use crate::store;
use crate::tools::*;
use crate::transcribe::ROLES;
use crate::util::*;

// ---------------------------------------------------------------------------------------------
// To check, checked, and kept
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Marks {
    /// Where the transcripts of the clips are that still have to be checked, oldest first.
    to_check: Vec<String>,
    checked: Vec<String>,
    /// Immich-only clips: transcripts, clip.
    kept: Vec<(String, String)>,
}

static MARKS: Mutex<Marks> = Mutex::new(Marks { to_check: vec![], checked: vec![], kept: vec![] });

/// How long an Immich-only clip waits to be checked.
const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);

fn marks_file() -> PathBuf {
    paths().transcripts.with_file_name("ClipCreator.checked.json")
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub fn load() {
    let v = read_json(&marks_file()).unwrap_or(Value::Null);
    let list = |k: &str| arr(&v[k]).iter().filter_map(|x| x.as_str().map(String::from)).collect();
    let kept = arr(&v["Kept"]).iter().filter_map(|x| Some((x["Out"].as_str()?.to_string(), x["Clip"].as_str()?.to_string()))).collect();
    *lock(&MARKS) = Marks { to_check: list("ToCheck"), checked: list("Checked"), kept };
    drop_old_kept();
}

fn save(m: &Marks) {
    let kept: Vec<Value> = m.kept.iter().map(|(o, c)| json!({ "Out": o, "Clip": c })).collect();
    let _ = write_atomic(&marks_file(), json!({ "ToCheck": m.to_check, "Checked": m.checked, "Kept": kept }).to_string().as_bytes());
}

fn in_keep_dir(p: &str) -> bool {
    Path::new(p).starts_with(&paths().keep_dir)
}

/// Lets go of an Immich-only clip. Before it's uploaded, the queue still needs its file.
fn let_go(m: &mut Marks, out: &str) {
    m.kept.retain(|(o, clip)| {
        let go = same(o, out);
        if go && in_keep_dir(clip) {
            let _ = std::fs::remove_file(clip);
        }
        !go
    });
}

/// This clip gets new transcripts, so they're to be checked. `clip` = the file to keep for it,
/// if it only goes to Immich.
pub fn to_check(out: &str, clip: Option<&str>) {
    let mut m = lock(&MARKS);
    m.to_check.retain(|o| !same(o, out));
    m.checked.retain(|o| !same(o, out));
    m.to_check.push(out.into());
    if let Some(c) = clip {
        let_go(&mut m, out);
        m.kept.push((out.into(), c.into()));
    }
    save(&m);
}

/// Make the server's checked state match the local marks after a clip save or pending upload.
pub fn sync_mark_from_local(out: &str) {
    let (checked, to_check) = {
        let m = lock(&MARKS);
        (
            m.checked.iter().any(|o| same(o, out)),
            m.to_check.iter().any(|o| same(o, out)),
        )
    };
    if checked || to_check {
        let _ = crate::transcriptdb::sync_clip_mark(out, checked, to_check);
    }
}

/// The transcript has been looked through (or not after all).
pub fn mark(outs: &[String], checked: bool) -> Result<(), String> {
    if crate::transcriptdb::active().is_some() {
        crate::transcriptdb::mark_clips(outs, checked).map_err(|e| format!("The transcript server couldn't save this change: {e}"))?;
    }
    let mut m = lock(&MARKS);
    for out in outs {
        m.to_check.retain(|o| !same(o, out));
        m.checked.retain(|o| !same(o, out));
        if checked {
            m.checked.push(out.clone());
            let_go(&mut m, out);
        } else {
            m.to_check.push(out.clone());
        }
    }
    save(&m);
    Ok(())
}

pub fn is_checked(out: &str) -> bool {
    if crate::transcriptdb::active().is_some() {
        if let Ok(Some(b)) = crate::transcriptdb::clip_checked(out) {
            return b;
        }
    }
    lock(&MARKS).checked.iter().any(|o| same(o, out))
}

/// Nothing is left of this one.
fn forget(out: &str) {
    let mut m = lock(&MARKS);
    m.to_check.retain(|o| !same(o, out));
    m.checked.retain(|o| !same(o, out));
    let_go(&mut m, out);
    save(&m);
}

/// Immich has this clip now. If its transcript still has to be checked, the file moves to where
/// it can wait for that. False = it isn't needed any more.
pub fn keep(clip: &str) -> bool {
    let mut m = lock(&MARKS);
    let Some(i) = m.kept.iter().position(|(_, c)| same(c, clip)) else { return false };
    let to = unique_path(&paths().keep_dir, &file_name(clip));
    if std::fs::rename(clip, &to).is_ok() {
        m.kept[i].1 = to.display().to_string();
    } else {
        m.kept.remove(i);
    }
    save(&m);
    in_keep_dir(&to.display().to_string()) && to.is_file()
}

/// Clears away kept clips that nobody needs, and ones that have waited long enough.
pub fn drop_old_kept() {
    let mut m = lock(&MARKS);
    let before = SystemTime::now().checked_sub(KEEP).unwrap_or(SystemTime::UNIX_EPOCH);
    let had = m.kept.len();
    m.kept.retain(|(_, c)| Path::new(c).is_file());
    for f in std::fs::read_dir(&paths().keep_dir).into_iter().flatten().flatten() {
        let p = f.path().display().to_string();
        // its own date is the recording's, so the one that counts is when it was put here
        let since = f.metadata().ok().and_then(|x| x.created().ok()).unwrap_or(SystemTime::now());
        if since < before || !m.kept.iter().any(|(_, c)| same(c, &p)) {
            let _ = std::fs::remove_file(f.path());
            m.kept.retain(|(_, c)| !same(c, &p));
        }
    }
    if m.kept.len() != had {
        save(&m);
    }
}

/// How many clips have a transcript that's waiting to be checked.
pub fn waiting() -> usize {
    if crate::transcriptdb::active().is_some() {
        if let Ok(n) = crate::transcriptdb::waiting_count() {
            return n;
        }
    }
    let all = lock(&MARKS).to_check.clone();
    all.iter().filter(|o| store::taken(o)).count()
}

#[derive(Default, Clone)]
struct ImportState {
    running: bool,
    started: bool,
    total: usize,
    done: usize,
    failed: usize,
    skipped: usize,
    error: String,
}
static IMPORT: Mutex<ImportState> = Mutex::new(ImportState { running: false, started: false, total: 0, done: 0, failed: 0, skipped: 0, error: String::new() });

pub fn import_status() -> Value {
    let s = lock(&IMPORT).clone();
    json!({ "running": s.running, "started": s.started, "total": s.total, "done": s.done, "failed": s.failed, "skipped": s.skipped, "error": s.error })
}

pub fn server_view() -> Value {
    let s = lock(&IMPORT).clone();
    json!({
        "enabled": crate::transcriptdb::server_on(),
        "pending": crate::transcriptdb::pending_count(),
        "import": { "running": s.running, "started": s.started, "total": s.total, "done": s.done, "failed": s.failed, "skipped": s.skipped, "error": s.error },
    })
}

struct ImportItem {
    out: String,
    checked: bool,
    to_check: bool,
}

/// Send every clip transcript already on this PC to the server. Whole recordings are skipped.
pub fn import_start() -> Result<Value, String> {
    if !crate::transcriptdb::server_on() {
        return Err("Set up and switch on the transcript server first".into());
    }
    if crate::transcriptdb::active().is_none() {
        return Err(crate::transcriptdb::missing_owner_message());
    }
    crate::transcriptdb::ensure_editing()?;
    {
        let mut s = lock(&IMPORT);
        if s.running {
            return Err("Existing transcripts are already being sent to the server".into());
        }
        *s = ImportState { running: true, started: true, total: 0, done: 0, failed: 0, skipped: 0, error: String::new() };
    }
    let (items, total) = {
        let m = lock(&MARKS);
        let mut items = vec![];
        for p in places() {
            // Never upload whole recordings, and leave old clips alone when nothing proves which
            // kind of transcript they are.
            if p.whole || (p.clip.is_empty() && !shelf::in_clips_folder(&p.out)) || store::gather_local(&p.out).is_empty() {
                continue;
            }
            items.push(ImportItem {
                checked: m.checked.iter().any(|o| same(o, &p.out)),
                to_check: m.to_check.iter().any(|o| same(o, &p.out)),
                out: p.out,
            });
        }
        let n = items.len();
        (items, n)
    };
    lock(&IMPORT).total = total;
    spawn_named("sending transcripts", move || {
        for item in items {
            if stopping() {
                break;
            }
            let r: Result<bool, String> = (|| {
                if crate::transcriptdb::clip_exists(&item.out)? {
                    return Ok(false); // already on the server: don't overwrite newer server content
                }
                let files = store::gather_local(&item.out);
                if files.is_empty() {
                    return Err("no transcript files were found on this PC".to_string());
                }
                let clip = video(&item.out);
                {
                    let _files = lock(&crate::checker::FILES);
                    crate::transcriptdb::save_clip_files(&item.out, &files)?;
                    crate::transcriptdb::clear_pending(&item.out);
                }
                if let Some(c) = clip {
                    let _ = crate::transcriptdb::set_clip_video(&item.out, &c);
                }
                let _ = crate::transcriptdb::sync_clip_mark(&item.out, item.checked, !item.checked && item.to_check);
                Ok(true)
            })();
            match r {
                Ok(true) => {}
                Ok(false) => {
                    lock(&IMPORT).skipped += 1;
                }
                Err(e) => {
                    let mut s = lock(&IMPORT);
                    s.failed += 1;
                    if s.error.is_empty() {
                        s.error = format!("{}: {e}", file_name(&item.out));
                    }
                }
            }
            lock(&IMPORT).done += 1;
        }
        lock(&IMPORT).running = false;
    });
    Ok(json!({ "ok": true, "total": total }))
}

// ---------------------------------------------------------------------------------------------
// The list
// ---------------------------------------------------------------------------------------------

/// The files of one place as they are now, to notice changes.
type Stamp = Vec<(String, u64, SystemTime)>;

struct Entry {
    stamp: Stamp,
    whole: bool,
    /// None = there's no transcript in it.
    digest: Option<Gist>,
    /// The words of each line, ready to compare (see `plain`).
    plain: Vec<String>,
}

static INDEX: Mutex<Option<HashMap<String, Arc<Entry>>>> = Mutex::new(None);
/// How many transcripts are still to be read in the background.
static UNREAD: AtomicUsize = AtomicUsize::new(0);

struct Place {
    out: String,
    whole: bool,
    /// The video, if it's known. It may be gone.
    clip: String,
    stamp: Stamp,
}

/// Every place with transcripts: in the Transcripts folder, beside the clips, and wherever else a
/// video's were put. Only folders are looked at, because on Windows that's one question for all
/// the files in it.
fn places() -> Vec<Place> {
    let clips: HashMap<String, String> = shelf::done().into_iter().chain(crate::transcribe::clips()).map(|(clip, out)| (out.to_lowercase(), clip)).collect();
    let own = shelf::all_parts();
    let mut dirs: Vec<PathBuf> = own.to_vec();
    let output = lock(&st().cfg).output_folder.clone();
    if !output.is_empty() {
        dirs.push(output.into());
    }
    dirs.extend(clips.keys().filter_map(|o| Path::new(o).parent().map(PathBuf::from)));
    let mut seen = HashSet::new();
    dirs.retain(|d| seen.insert(d.display().to_string().to_lowercase()));
    let mut kinds: Option<Kinds> = None;
    let mut list: Vec<Place> = vec![];
    let mut had = HashSet::new();
    for dir in dirs {
        let mut files: HashMap<String, Stamp> = HashMap::new();
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            let Some(base) = shelf::base_of(&name) else { continue };
            let Some(m) = e.metadata().ok().filter(|m| m.is_file()) else { continue };
            let at = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            files.entry(base.to_string()).or_default().push((name.clone(), m.len(), at));
        }
        for (base, mut stamp) in files {
            let out = dir.join(&base).display().to_string();
            if !had.insert(out.to_lowercase()) {
                continue;
            }
            stamp.sort();
            let clip = clips.get(&out.to_lowercase()).cloned().unwrap_or_default();
            // a zip that has nothing to do with it, in a folder that isn't Clip Creator's
            if clip.is_empty() && !own.contains(&dir) && stamp.iter().all(|f| f.0.ends_with(".zip")) {
                continue;
            }
            let whole = if dir == own[1] {
                true
            } else if dir == own[0] {
                false
            } else if !clip.is_empty() {
                kinds.get_or_insert_with(Kinds::now).whole(&clip)
            } else {
                // from an older version, and nothing says which it is
                in_folder(&lock(&st().cfg).source_folder, &base).is_some()
            };
            list.push(Place { out, whole, clip, stamp });
        }
    }
    list
}

/// The video with this name in a folder.
fn in_folder(dir: &str, stem: &str) -> Option<String> {
    if dir.is_empty() {
        return None;
    }
    [".mp4", ".mkv"].iter().map(|e| Path::new(dir).join(format!("{stem}{e}"))).find(|p| p.is_file()).map(|p| p.display().to_string())
}

fn read(p: &Place) -> Arc<Entry> {
    let digest = crate::checker::digest(&store::gather(&p.out), !p.whole);
    let plain = digest.iter().flat_map(|d| &d.lines).map(|l| plain(&l.text)).collect();
    Arc::new(Entry { stamp: p.stamp.clone(), whole: p.whole, digest, plain })
}

/// What's known about each place. A few new ones are read straight away, many in the background.
fn index(all: &[Place]) -> HashMap<String, Arc<Entry>> {
    let mut old = lock(&INDEX).take().unwrap_or_default();
    let mut now: HashMap<String, Arc<Entry>> = HashMap::new();
    let mut new: Vec<&Place> = vec![];
    for p in all {
        match old.remove(&p.out) {
            Some(e) if e.stamp == p.stamp && e.whole == p.whole => {
                now.insert(p.out.clone(), e);
            }
            _ => new.push(p),
        }
    }
    let rest = new.split_off(new.len().min(4));
    for p in &new {
        now.insert(p.out.clone(), read(p));
    }
    UNREAD.store(rest.len(), Ordering::SeqCst);
    let all_there = rest.is_empty();
    *lock(&INDEX) = Some(now.clone());
    if !all_there {
        read_more(rest.into_iter().map(|p| Place { out: p.out.clone(), whole: p.whole, clip: String::new(), stamp: p.stamp.clone() }).collect());
    }
    now
}

fn read_more(list: Vec<Place>) {
    static RUNNING: Mutex<()> = Mutex::new(());
    spawn_named("reading transcripts", move || {
        let Ok(_one) = RUNNING.try_lock() else { return };
        let mut left = list.len();
        for p in list {
            if stopping() {
                return;
            }
            let e = read(&p);
            // the list may be getting put together right now
            let mut l = lock(&INDEX);
            l.get_or_insert_with(HashMap::new).entry(p.out).or_insert(e);
            drop(l);
            left -= 1;
            UNREAD.store(left, Ordering::SeqCst);
        }
    });
}

/// One at a time, so nothing is read twice.
static ONE: Mutex<()> = Mutex::new(());

fn millis(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn server_info(enabled: bool, online: bool, error: String) -> Value {
    json!({
        "enabled": enabled, "online": online, "error": error,
        "pending": crate::transcriptdb::pending_count(), "import": import_status(),
    })
}

fn server_load(include_lines: bool) -> (Option<crate::transcriptdb::RemoteState>, Value) {
    if !crate::transcriptdb::server_on() {
        return (None, server_info(false, true, String::new()));
    }
    if crate::transcriptdb::active().is_none() {
        return (None, server_info(true, false, crate::transcriptdb::missing_owner_message()));
    }
    match crate::transcriptdb::remote_state(include_lines) {
        Ok(Some(state)) => (Some(state), server_info(true, true, String::new())),
        Ok(None) => (None, server_info(true, true, String::new())),
        Err(e) => (None, server_info(true, false, e)),
    }
}

/// Every transcript there is.
pub fn list() -> Value {
    let _one = lock(&ONE);
    let (remote, sinfo) = server_load(false);
    let remote_outs: HashSet<String> = remote
        .as_ref()
        .map(|r| r.clips.iter().map(|c| c.out.to_lowercase()).collect())
        .unwrap_or_default();
    let all: Vec<Place> = places().into_iter().filter(|p| !remote_outs.contains(&p.out.to_lowercase())).collect();
    let index = index(&all);
    let m = lock(&MARKS);
    let checked: HashSet<String> = m.checked.iter().map(|o| o.to_lowercase()).collect();
    let nth: HashMap<String, usize> = m.to_check.iter().enumerate().map(|(i, o)| (o.to_lowercase(), i + 1)).collect();
    drop(m);
    let mut items = vec![];
    let mut names: HashSet<String> = HashSet::new();
    let links = crate::immich::links_snapshot();
    if let Some(r) = &remote {
        names.extend(r.names.iter().cloned());
        let mut pending: Vec<&crate::transcriptdb::RemoteClip> = r.clips.iter().filter(|c| c.to_check_at_ms.is_some()).collect();
        pending.sort_by_key(|c| c.to_check_at_ms.unwrap_or(i64::MAX));
        let rank: HashMap<String, usize> = pending.iter().enumerate().map(|(i, c)| (c.out.to_lowercase(), i + 1)).collect();
        for c in &r.clips {
            let low = c.out.to_lowercase();
            let vid = if !c.local_path.trim().is_empty() { Some(c.local_path.clone()) } else { video(&c.out) };
            let thumb_id = vid.as_deref().and_then(file_id_of).unwrap_or_default();
            let display_name = if c.name.trim().is_empty() { file_name(&c.out) } else { c.name.clone() };
            let immich = crate::immich::linked_in(&links, &c.out, &display_name)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| c.immich_asset_id.clone());
            items.push(json!({
                "out": c.out, "whole": false, "id": thumb_id, "immich": immich,
                "name": display_name,
                "length": c.duration, "doubts": c.doubts, "unsure": c.unsure, "lines": c.line_count,
                "corrected": c.corrected,
                "toCheck": rank.get(&low).copied().unwrap_or(0), "checked": c.checked,
                "when": c.updated_ms.max(0) as u64,
            }));
        }
    }
    for p in &all {
        let low = p.out.to_lowercase();
        let e = index.get(&p.out);
        let d = match e {
            Some(e) => match &e.digest {
                Some(d) => Some(d),
                None => continue, // something else with a name like that
            },
            None => None,
        };
        names.extend(d.iter().flat_map(|d| &d.lines).filter(|l| l.role == ROLES[1] && !l.speaker.is_empty()).map(|l| l.speaker.to_string()));
        let thumb_id = if p.clip.is_empty() { String::new() } else { file_id_of(&p.clip).unwrap_or_default() };
        let display_name = if p.clip.is_empty() { d.map(|d| d.clip.clone()).filter(|c| !c.is_empty()).unwrap_or(file_name(&p.out)) } else { file_name(&p.clip) };
        let immich = crate::immich::linked_in(&links, &p.out, &display_name).unwrap_or_default();
        items.push(json!({
            "out": p.out, "whole": p.whole, "id": thumb_id, "immich": immich,
            "name": display_name,
            "length": d.map_or(0.0, |d| d.duration), "doubts": d.map_or(0, |d| d.doubts), "unsure": d.map_or(0, |d| d.unsure), "lines": d.map_or(0, |d| d.lines.len()),
            "corrected": d.is_some_and(|d| d.corrected),
            "toCheck": nth.get(&low).copied().unwrap_or(0), "checked": checked.contains(&low),
            "when": p.stamp.iter().map(|f| millis(f.2)).max().unwrap_or(0),
        }));
    }
    let mut names: Vec<String> = names.into_iter().collect();
    names.sort();
    json!({ "items": items, "names": names, "unread": UNREAD.load(Ordering::SeqCst), "server": sinfo })
}

// ---------------------------------------------------------------------------------------------
// Searching
// ---------------------------------------------------------------------------------------------

/// A line as it's compared: small letters, no punctuation, and "don't" the same as "dont".
/// It starts with a space, so the start of a word is easy to find.
fn plain(text: &str) -> String {
    let mut out = String::from(" ");
    for c in text.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !matches!(c, '\'' | '\u{2019}') && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.truncate(out.trim_end().len().max(1));
    out
}

/// What to look for: each word, or a whole phrase that's in quotes.
fn wanted(q: &str) -> Vec<String> {
    q.split(['"', '\u{201c}', '\u{201d}'])
        .enumerate()
        .flat_map(|(i, part)| match i % 2 {
            1 => vec![plain(part)],
            _ => plain(part).split_whitespace().map(|w| format!(" {w}")).collect(),
        })
        .filter(|w| w.trim() != "")
        .collect()
}

/// Lines with all of these words, the newest videos first. `who`: "" = anyone, "You" = the microphone.
pub fn search(q: &str, kind: &str, who: &str) -> Value {
    const MOST: usize = 300;
    let _one = lock(&ONE);
    let (remote, sinfo) = server_load(true);
    let remote_outs: HashSet<String> = remote
        .as_ref()
        .map(|r| r.clips.iter().map(|c| c.out.to_lowercase()).collect())
        .unwrap_or_default();
    let all: Vec<Place> = places().into_iter().filter(|p| !remote_outs.contains(&p.out.to_lowercase())).collect();
    let index = index(&all);
    let words = wanted(q);
    let mut places: Vec<&Place> = all.iter().collect();
    places.sort_by_key(|p| std::cmp::Reverse(p.stamp.iter().map(|f| f.2).max()));
    let (mut clips, mut recordings, mut cands): (usize, usize, Vec<(u64, Value)>) = (0, 0, vec![]);
    if !words.is_empty() || !who.is_empty() {
        if let Some(r) = &remote {
            let by_out: HashMap<&str, &crate::transcriptdb::RemoteClip> = r.clips.iter().map(|c| (c.out.as_str(), c)).collect();
            for line in &r.lines {
                let me = line.role == ROLES[0];
                let by = who.is_empty() || (me && who == "You") || (!me && line.speaker == who);
                if !by {
                    continue;
                }
                let text = plain(&line.text);
                if !words.iter().all(|w| text.contains(w.as_str())) {
                    continue;
                }
                clips += 1;
                if kind.is_empty() || kind == "clips" {
                    let c = by_out.get(line.out.as_str());
                    let when = c.map_or(0, |c| c.updated_ms.max(0) as u64);
                    let name = c.map_or_else(|| file_name(&line.out), |c| if c.name.trim().is_empty() { file_name(&c.out) } else { c.name.clone() });
                    cands.push((when, json!({
                        "out": line.out, "whole": false, "name": name,
                        "start": line.start, "role": line.role, "speaker": line.speaker, "text": line.text,
                    })));
                }
            }
        }
        for p in places {
            let Some((e, d)) = index.get(&p.out).and_then(|e| Some((e, e.digest.as_ref()?))) else { continue };
            let when = p.stamp.iter().map(|f| millis(f.2)).max().unwrap_or(0);
            for (l, plain) in d.lines.iter().zip(&e.plain) {
                let me = l.role == ROLES[0];
                let by = who.is_empty() || (me && who == "You") || (!me && l.speaker == who);
                if !by || !words.iter().all(|w| plain.contains(w.as_str())) {
                    continue;
                }
                *(if p.whole { &mut recordings } else { &mut clips }) += 1;
                if kind.is_empty() || (kind == "recordings") == p.whole {
                    cands.push((when, json!({
                        "out": p.out, "whole": p.whole, "name": if p.clip.is_empty() { d.clip.clone() } else { file_name(&p.clip) },
                        "start": l.start, "role": l.role, "speaker": l.speaker, "text": l.text,
                    })));
                }
            }
        }
    }
    cands.sort_by(|a, b| b.0.cmp(&a.0));
    let hits: Vec<Value> = cands.into_iter().take(MOST).map(|x| x.1).collect();
    json!({ "hits": hits, "clips": clips, "recordings": recordings, "unread": UNREAD.load(Ordering::SeqCst), "server": sinfo })
}

// ---------------------------------------------------------------------------------------------
// One video
// ---------------------------------------------------------------------------------------------

/// The video these transcripts belong to, if it's still there.
pub fn video(out: &str) -> Option<String> {
    let there = |c: &String| Path::new(c).is_file();
    if let Some(c) = lock(&MARKS).kept.iter().find(|(o, _)| same(o, out)).map(|k| k.1.clone()).filter(there) {
        return Some(c);
    }
    if let Some((c, _)) = crate::transcribe::clips().into_iter().chain(shelf::done()).find(|(c, o)| same(o, out) && there(c)) {
        return Some(c);
    }
    // from before there was a list: by its name, beside its transcripts or in one of the two folders
    if let Some(name) = ROLES.iter().find_map(|r| shelf::made_from(out, r)) {
        let (output, source) = {
            let c = lock(&st().cfg);
            (c.output_folder.clone(), c.source_folder.clone())
        };
        if let Some(beside) = Path::new(out).parent() {
            let beside = beside.display().to_string();
            let found = [beside, output, source].into_iter().filter(|d| !d.is_empty()).map(|d| Path::new(&d).join(&name).display().to_string()).find(there);
            // a clip's file name can be used again for another one, but then that has a transcript of its own
            if let Some(c) = found.filter(|c| shelf::existing(c).is_none_or(|o| same(&o, out))) {
                return Some(c);
            }
        }
    }
    crate::transcriptdb::video_for_out(out).filter(there)
}

/// Possible video file names for a transcript, from its `clip` field or the place it's kept.
pub fn clip_names(out: &str) -> Vec<String> {
    let mut v = vec![];
    if let Some(n) = ROLES.iter().find_map(|r| shelf::made_from(out, r)) {
        if !n.trim().is_empty() {
            v.push(n);
        }
    }
    let base = file_name(out);
    if v.is_empty() && !base.is_empty() {
        v.push(format!("{base}.mp4"));
        v.push(format!("{base}.mkv"));
    }
    v
}

/// Finds an Immich asset for a transcript that has no local video: saved link first, then a
/// clear name + duration match in Immich (remembered for next time).
fn remote_asset(out: &str, duration: f64) -> Option<String> {
    let names = clip_names(out);
    for n in &names {
        if let Some(id) = crate::immich::linked_asset(out, n) {
            return Some(id);
        }
    }
    if crate::immich::no_auto_link(out) {
        return None;
    }
    for n in &names {
        let Ok(list) = crate::immich::find_videos(n, duration) else { continue };
        let Some(first) = list.first() else { continue };
        let Some(id) = first["id"].as_str() else { continue };
        let d0 = first["duration"].as_f64().unwrap_or(0.0);
        let clear = list.len() == 1
            || (duration > 0.0
                && (d0 - duration).abs() <= 1.0
                && list.get(1).and_then(|x| x["duration"].as_f64()).is_some_and(|d1| (d1 - duration).abs() > 2.0));
        if clear {
            crate::immich::link_asset(out, n, id);
            return Some(id.to_string());
        }
    }
    None
}

/// What the window needs to show one. A whole recording comes with its lines, to read and not to change.
/// `lines` = a clip as well, for beside the video in the editor.
pub fn open(out: &str, lines: bool) -> Value {
    let whole = if crate::transcriptdb::is_server_clip_out(out) {
        false
    } else {
        let _one = lock(&ONE);
        places().iter().find(|p| same(&p.out, out)).is_some_and(|p| p.whole)
    };
    let video = video(out);
    let mut immich = String::new();
    if video.is_none() {
        let dur = if whole || lines {
            crate::checker::digest(&store::gather(out), false).map_or(0.0, |d| d.duration)
        } else {
            // the duration is in the transcript file itself, no need to read every line
            ROLES
                .iter()
                .find_map(|r| store::read(out, &format!("{r}.json")))
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .and_then(|v| v["duration"].as_f64())
                .unwrap_or(0.0)
        };
        immich = remote_asset(out, dur).unwrap_or_default();
    }
    let mut v = json!({ "out": out, "whole": whole, "video": video, "immich": immich, "kept": video.as_deref().is_some_and(|c| in_keep_dir(c) || in_pending_dir(c)) });
    if whole || lines {
        let d = crate::checker::digest(&store::gather(out), false).unwrap_or_default();
        v["length"] = json!(d.duration);
        v["lines"] = d.lines.iter().map(|l| json!({ "start": l.start, "end": l.end, "role": l.role, "speaker": l.speaker, "text": l.text })).collect();
    }
    v
}

fn voices_file(out: &str) -> PathBuf {
    use sha1::{Digest, Sha1};
    let id: String = Sha1::digest(out.to_lowercase().as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
    paths().work_dir.join(format!("voices-only-{id}.m4a"))
}

pub fn voices_made(out: &str) -> Option<String> {
    Some(voices_file(out)).filter(|f| f.is_file()).map(|f| f.display().to_string())
}

/// Makes one sound file of the microphone and the voice chat together, without the game.
pub fn voices_only(out: &str) -> Result<(), String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = lock(&ONE);
    let to = voices_file(out);
    if to.is_file() {
        return Ok(());
    }
    let clip = video(out).ok_or("The clip isn't there any more")?;
    let info = crate::media::probe(&clip)?;
    if info.duration > 1800.0 {
        return Err("Voices only works for clips, not for whole recordings".into());
    }
    let mut tracks = crate::tracks::voices_only(&clip).to_vec();
    tracks.retain(|t| *t > 0 && *t as usize <= info.audio_count);
    if tracks.is_empty() || info.audio_count < 2 {
        return Err("This clip has no separate tracks for the voices".into());
    }
    let mut filter: String = tracks.iter().map(|t| format!("[0:a:{}]aresample=48000:async=1:first_pts=0[t{t}];", t - 1)).collect();
    filter.extend(tracks.iter().map(|t| format!("[t{t}]")));
    filter += &format!("amix=inputs={}:normalize=0:duration=longest,alimiter=limit=0.95[a]", tracks.len());
    let part = to.with_extension("part");
    let args = ["-hide_banner", "-nostdin", "-loglevel", "error", "-y", "-i", &clip, "-filter_complex", &filter, "-map", "[a]", "-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart", "-f", "mp4", &part.display().to_string()].map(String::from);
    let r = run_tool(&ffmpeg()?, &args, None, None)?;
    if r.code != 0 {
        let _ = std::fs::remove_file(&part);
        return Err(format!("Couldn't read the voices: {}", r.err));
    }
    std::fs::rename(&part, &to).map_err(|e| e.to_string())
}

/// The clip was made again, so its sound may be different.
pub fn drop_voices(out: &str) {
    let _ = std::fs::remove_file(voices_file(out));
}

/// Undo a server clip delete. The local mirror is fetched again when it is opened.
pub fn restore(out: &str) -> Result<(), String> {
    if crate::transcriptdb::active().is_none() {
        return Err("Undo is only available while clip transcripts are stored on the server".into());
    }
    match crate::transcriptdb::restore_clip(out)? {
        true => Ok(()),
        false => Err("That transcript can't be put back".into()),
    }
}

/// A video's transcripts go to the Recycle Bin. The video stays, and isn't transcribed again by itself.
/// Returns true when a server row was soft-deleted and can be restored with `restore`.
pub fn delete(out: &str) -> Result<bool, String> {
    if crate::transcribe::in_use(out) {
        return Err("This is still being transcribed. Cancel that first".into());
    }
    let server_clip = crate::transcriptdb::is_server_clip_out(out);
    let mut server_deleted = false;
    if server_clip {
        match crate::transcriptdb::delete_clip(out) {
            Ok(deleted) => {
                server_deleted = deleted;
                crate::transcriptdb::clear_pending(out);
            }
            Err(e) => return Err(format!("The transcript server couldn't delete this clip. {e}")),
        }
    }
    let _files = lock(&crate::checker::FILES);
    let mut files: Vec<PathBuf> = store::TAILS.iter().map(|t| store::loose_for(out, t)).collect();
    files.push(store::zip_for(out));
    files.retain(|f| f.is_file());
    if files.is_empty() && !server_clip {
        return Err("This transcript isn't there any more".into());
    }
    for f in files {
        crate::platform::recycle(&f).map_err(|e| format!("Couldn't move {} to the Recycle Bin: {e}", f.display()))?;
    }
    if !server_clip {
        crate::transcriptdb::clear_pending(out);
    }
    crate::transcribe::drop_done(out);
    forget(out);
    Ok(server_deleted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searching_is_forgiving() {
        let has = |text: &str, q: &str| {
            let (p, w) = (plain(text), wanted(q));
            !w.is_empty() && w.iter().all(|w| p.contains(w.as_str()))
        };
        assert!(has("He's BEHIND the red wall, watch out!", "behind wall") && has("He's behind", "hes") && has("Don\u{2019}t look", "don't"));
        // the start of a word is enough, the middle isn't
        assert!(has("He's behind you", "beh") && !has("He's behind you", "hind"));
        assert!(has("one left, one left", "\"left one\"") && !has("one left, two left", "\"left one\"") && has("one left, two left", "left one"));
        assert!(!has("anything", "") && !has("anything", " ?! ") && !has("", "a"));
        assert_eq!((plain(""), plain("  Hi -- you!  ")), (" ".to_string(), " hi you".to_string()));
    }
}
