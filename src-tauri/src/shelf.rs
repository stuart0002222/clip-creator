//! The Transcripts folder: where a video's transcripts go, which videos have been done, and
//! clearing out old ones.
//!
//! New transcripts go into `Transcripts\Clips` or `Transcripts\Recordings`, never beside the
//! video. Older versions put them beside it or straight into the folder. Those stay there and
//! are still found.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};

use crate::app::*;
use crate::store;
use crate::transcribe::ROLES;
use crate::util::*;

/// The Transcripts folder.
pub fn folder() -> PathBuf {
    let f = lock(&st().cfg).tr_folder.clone();
    if f.is_empty() {
        crate::whisper::app_folder("Transcripts")
    } else {
        PathBuf::from(f)
    }
}

fn part(whole: bool) -> PathBuf {
    folder().join(if whole { "Recordings" } else { "Clips" })
}

/// Are the transcripts at this place a whole recording's, as far as the folder says?
pub fn is_whole(out: &str) -> bool {
    Path::new(out).parent() == Some(&part(true))
}

/// Is this place in the current Clips folder?
pub fn in_clips_folder(out: &str) -> bool {
    Path::new(out).parent().is_some_and(|p| p.display().to_string().to_lowercase() == part(false).display().to_string().to_lowercase())
}

/// Is this place a whole recording's transcript, including older places outside Recordings?
pub fn place_is_whole(out: &str) -> bool {
    if is_whole(out) {
        return true;
    }
    let Some(parent) = Path::new(out).parent() else { return false };
    if parent.display().to_string().to_lowercase() == part(false).display().to_string().to_lowercase() {
        return false; // anything in Clips is a clip
    }
    if let Some((clip, _)) = done().into_iter().find(|(_, o)| same(o, out)) {
        return Kinds::now().whole(&clip);
    }
    // from an older version, and nothing says which it is: a recording with its name in the
    // library folder makes it a recording's transcript
    let source = lock(&st().cfg).source_folder.clone();
    !source.is_empty() && [".mp4", ".mkv"].iter().any(|e| Path::new(&source).join(format!("{}{e}", file_name(out))).is_file())
}

/// Everywhere in it that transcripts can be.
pub fn all_parts() -> [PathBuf; 3] {
    [part(false), part(true), folder()]
}

pub fn stem(name: &str) -> String {
    Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// Which videos have been done
// ---------------------------------------------------------------------------------------------

/// A video that was transcribed. It stays in this list when its transcripts are cleared out, so
/// it isn't done again by itself.
#[derive(Clone, Debug, PartialEq)]
struct Done {
    clip: String,
    size: u64,
    modified: i64,
    /// Where its transcripts are, or were. "" = the user took it off the queue.
    out: String,
}

static DONE: Mutex<Vec<Done>> = Mutex::new(Vec::new());

fn list_file() -> PathBuf {
    paths().transcripts.with_file_name("ClipCreator.transcribed.json")
}

pub fn load() {
    let v = read_json(&list_file()).unwrap_or(Value::Null);
    *lock(&DONE) = arr(&v["videos"])
        .iter()
        .map(|x| Done {
            clip: x["Clip"].as_str().unwrap_or("").into(),
            size: x["Size"].as_u64().unwrap_or(0),
            modified: x["Modified"].as_i64().unwrap_or(0),
            out: x["Out"].as_str().unwrap_or("").into(),
        })
        .filter(|d| !d.clip.is_empty())
        .collect();
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub fn stamp(clip: &str) -> Option<(u64, i64)> {
    let m = std::fs::metadata(clip).ok()?;
    let at = m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    Some((m.len(), at.as_millis() as i64))
}

/// Remembers that a video was transcribed (`out` = where to), or shouldn't be ("").
pub fn remember(clip: &str, out: &str) {
    let Some((size, modified)) = stamp(clip) else { return };
    let new = Done { clip: clip.into(), size, modified, out: out.into() };
    let mut l = lock(&DONE);
    if l.contains(&new) {
        return;
    }
    l.retain(|d| !same(&d.clip, clip));
    l.push(new);
    let v: Vec<Value> = l
        .iter()
        .map(|d| json!({ "Clip": d.clip, "Size": d.size, "Modified": d.modified, "Out": d.out }))
        .collect();
    let _ = write_atomic(&list_file(), json!({ "videos": v }).to_string().as_bytes());
    drop(l);
    remember_video(out, clip);
}

/// Every video in that list with its place, except the ones that weren't wanted.
pub fn done() -> Vec<(String, String)> {
    lock(&DONE).iter().filter(|d| !d.out.is_empty()).map(|d| (d.clip.clone(), d.out.clone())).collect()
}

/// What's known about this video, also when it was moved or renamed since.
fn known(clip: &str) -> Option<Done> {
    let (size, modified) = stamp(clip)?;
    let l = lock(&DONE);
    l.iter()
        .find(|d| same(&d.clip, clip) && d.size == size)
        .or_else(|| l.iter().find(|d| d.size == size && d.modified == modified && !Path::new(&d.clip).is_file()))
        .cloned()
}

// ---------------------------------------------------------------------------------------------
// Finding a video's transcripts, and a place for new ones
// ---------------------------------------------------------------------------------------------

/// The video a transcript was made from, if there is one at this place.
pub fn made_from(out: &str, role: &str) -> Option<String> {
    let b = store::read(out, &format!("{role}.json"))?;
    let v: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    Some(v["clip"].as_str().unwrap_or_default().to_string())
}

/// Like `has_any`, but tells "the server couldn't be asked" apart from "there is no transcript".
pub fn has_any_result(out: &str) -> Result<bool, String> {
    if ROLES.iter().any(|r| store::exists_local(out, &format!("{r}.json"))) {
        return Ok(true);
    }
    if !crate::transcriptdb::server_on() {
        return Ok(false);
    }
    if crate::transcriptdb::active().is_none() {
        return Err(crate::transcriptdb::missing_owner_message());
    }
    crate::transcriptdb::has_any_clip_files(out)
}

fn remember_video(out: &str, clip: &str) {
    if crate::transcriptdb::is_server_clip_out(out) {
        let _ = crate::transcriptdb::set_clip_video(out, clip);
    }
}

/// Where this video's transcripts are, if it has any. An unreachable transcript server is an
/// error, not "there is no transcript", so callers don't start a new transcript over an old one.
pub fn existing_result(clip: &str) -> Result<Option<String>, String> {
    if let Some(d) = known(clip).filter(|d| !d.out.is_empty()) {
        if has_any_result(&d.out)? {
            return Ok(Some(d.out));
        }
    }
    for o in crate::transcribe::outs_of(clip) {
        if has_any_result(&o)? {
            return Ok(Some(o));
        }
    }
    if let Some(o) = crate::transcriptdb::out_for_clip_result(clip)? {
        if has_any_result(&o)? {
            return Ok(Some(o));
        }
    }
    // made before there was a list, so by name
    let (name, dir) = (file_name(clip), Path::new(clip).parent().unwrap_or(Path::new("")));
    let others: HashSet<String> = lock(&DONE).iter().filter(|d| !same(&d.clip, clip)).map(|d| d.out.to_lowercase()).collect();
    let places: Vec<String> = std::iter::once(dir.to_path_buf())
        .chain(all_parts())
        .map(|d| d.join(stem(clip)).display().to_string())
        .filter(|o| !others.contains(&o.to_lowercase()))
        .collect();
    let made_for = |out: &str, ok: &dyn Fn(&str) -> bool| ROLES.iter().any(|r| made_from(out, r).is_some_and(|c| ok(&c)));
    Ok(places
        .iter()
        .find(|p| made_for(p, &|c| c == name))
        // or for the same recording with another ending (.mkv, .mp4)
        .or(places.iter().find(|p| made_for(p, &|c| !dir.join(c).is_file())))
        .cloned())
}

/// Where this video's transcripts are, if it has any. Use `existing_result` where an offline
/// server must not look like a missing transcript.
pub fn existing(clip: &str) -> Option<String> {
    existing_result(clip).ok().flatten()
}

/// Where a clip's transcripts are, without the ".mic.json" at the end.
pub fn find_out(clip: &str) -> String {
    existing(clip).unwrap_or_else(|| part(false).join(stem(clip)).display().to_string())
}

/// A place for a new video's transcripts that nothing else uses: videos in different folders can
/// have the same name. `also` is taken as well.
pub fn new_out(clip: &str, whole: bool, also: &[&str]) -> String {
    let dir = part(whole);
    let own = crate::transcribe::outs_of(clip); // from an earlier time it was on the queue
    let mut taken: HashSet<String> =
        crate::transcribe::outs().iter().filter(|o| !own.contains(o)).map(|o| o.to_lowercase()).collect();
    taken.extend(also.iter().map(|o| o.to_lowercase()));
    // its own place, if that has been cleared out
    if let Some(d) = known(clip).filter(|d| !d.out.is_empty() && Path::new(&d.out).parent() == Some(&dir)) {
        if !store::taken(&d.out) && !taken.contains(&d.out.to_lowercase()) {
            return d.out;
        }
    }
    taken.extend(lock(&DONE).iter().map(|d| d.out.to_lowercase()));
    let base = dir.join(stem(clip)).display().to_string();
    let mut out = base.clone();
    let mut n = 1;
    while taken.contains(&out.to_lowercase()) || store::taken(&out) {
        out = format!("{base}-{n}");
        n += 1;
    }
    out
}

/// Tells whole recordings from clips cut out of them.
pub struct Kinds {
    /// What Clip Creator exported: whole recording or clip.
    exported: HashMap<String, bool>,
    clips: String,
    recordings: String,
    open: String,
}

impl Kinds {
    pub fn now() -> Kinds {
        let mut exported = HashMap::new();
        for p in history_read_paths() {
            for l in std::fs::read_to_string(&p).unwrap_or_default().lines() {
                let Ok(e) = serde_json::from_str::<Value>(l.trim().trim_start_matches('\u{feff}')) else { continue };
                if let (Some(a @ ("clip" | "whole")), Some(o)) = (e["action"].as_str(), e["output"].as_str()) {
                    exported.insert(o.to_lowercase(), a == "whole");
                }
            }
        }
        let c = lock(&st().cfg);
        Kinds {
            exported,
            clips: c.output_folder.clone(),
            recordings: c.source_folder.clone(),
            open: c.tr_open_folder.clone(),
        }
    }
    pub fn whole(&self, clip: &str) -> bool {
        if let Some(w) = self.exported.get(&clip.to_lowercase()) {
            return *w;
        }
        // the folder it's closest to decides
        let p = PathBuf::from(clip.to_lowercase());
        let near = |f: &String| match f.as_str() {
            "" => 0,
            f if p.starts_with(f.to_lowercase()) => Path::new(f).components().count(),
            _ => 0,
        };
        let (clips, recordings, open) = (near(&self.clips), near(&self.recordings), near(&self.open));
        recordings.max(open) > clips || (recordings > 0 && recordings == clips)
    }
}

// ---------------------------------------------------------------------------------------------
// Transcribing a folder when the app opens
// ---------------------------------------------------------------------------------------------

/// The videos in this folder that still need a transcript, newest first.
pub fn still_to_do(folder: &str) -> Vec<String> {
    let mut list: Vec<(SystemTime, String)> = crate::transcribe::videos_in(Path::new(folder))
        .into_iter()
        .filter_map(|v| {
            let m = std::fs::metadata(&v).ok().filter(crate::bgprep::settled)?;
            Some((m.modified().ok()?, v))
        })
        .filter(|(_, v)| known(v).is_none() && crate::transcribe::outs_of(v).is_empty())
        .filter(|(_, v)| match existing(v) {
            Some(out) => {
                remember(v, &out); // so it counts as done after a clear-out too
                false
            }
            None => true,
        })
        .collect();
    list.sort_by(|a, b| b.cmp(a));
    list.into_iter().map(|(_, v)| v).collect()
}

// ---------------------------------------------------------------------------------------------
// Clearing out old transcripts
// ---------------------------------------------------------------------------------------------

const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Did Clip Creator write this file, and is it still as it was? `all` has the files it came with.
fn ours(tail: &str, data: &[u8], all: &HashMap<String, Vec<u8>>) -> bool {
    if tail == store::REPORT {
        let main: Vec<Vec<u8>> = ROLES.iter().filter_map(|r| all.get(&format!("{r}.json")).cloned()).collect();
        return crate::checker::report_of(&main).as_bytes() == data;
    }
    let (role, kind) = tail.split_once('.').unwrap_or_default();
    if kind == "srt" {
        // one that was edited isn't
        return all.get(&format!("{role}.json")).is_some_and(|j| crate::transcribe::srt_of(j).as_bytes() == data);
    }
    let v: Value = serde_json::from_slice(data).unwrap_or(Value::Null);
    let model = v["model"].as_str().unwrap_or("");
    let right_model = match kind {
        "json" => crate::whisper::MODELS.contains(&model),
        "parakeet.json" => model == crate::whisper::PARAKEET,
        _ => false,
    };
    right_model
        && ROLES.contains(&role)
        && v["track"] == role
        && v["language"].is_string()
        && v["clip"].as_str().is_some_and(|c| !c.is_empty())
        && v["duration"].is_number()
        && v["segments"].is_array()
}

/// The files of one video, if all of them are Clip Creator's, older than `before`, and none was
/// corrected by hand. Anything that isn't certain stays.
fn old_files(out: &str, before: SystemTime) -> Option<Vec<PathBuf>> {
    let old = |p: &Path| {
        let m = std::fs::symlink_metadata(p).ok().filter(|m| m.is_file())?;
        // copying a file keeps one of its dates and renews the other
        let newest = m.modified().ok()?.max(m.created().unwrap_or(SystemTime::UNIX_EPOCH));
        (newest < before).then_some(())
    };
    let mut files = vec![];
    let mut all = HashMap::new();
    let zip = store::zip_for(out);
    if zip.exists() {
        old(&zip)?;
        let start = format!("{}.", file_name(out));
        for (name, data) in store::unzip(&zip).ok()? {
            let tail = name.strip_prefix(&start).filter(|t| store::TAILS.contains(t))?;
            all.insert(tail.to_string(), data);
        }
        files.push(zip);
    }
    for tail in store::TAILS {
        let f = store::loose_for(out, tail);
        if f.exists() {
            old(&f)?;
            // the same file in both places: something's odd, so leave it
            if all.insert(tail.to_string(), std::fs::read(&f).ok()?).is_some() {
                return None;
            }
            files.push(f);
        }
    }
    let corrected = all.iter().any(|(t, b)| t.ends_with("original.json") || crate::checker::has_corrections(b));
    let whispers = ROLES.iter().any(|r| all.contains_key(&format!("{r}.json")));
    (whispers && !corrected && all.iter().all(|(t, b)| ours(t, b, &all))).then_some(files)
}

/// The video's name in the name of something like a transcript.
pub fn base_of(name: &str) -> Option<&str> {
    name.strip_suffix(".zip")
        .or_else(|| store::TAILS.iter().find_map(|t| name.strip_suffix(t)?.strip_suffix('.')))
        .filter(|b| !b.is_empty())
}

/// Every place in a folder (not in the folders inside it) that has something like a transcript.
fn places_in(dir: &Path) -> Vec<String> {
    let mut outs: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            Some(dir.join(base_of(&name)?).display().to_string())
        })
        .collect();
    outs.sort();
    outs.dedup();
    outs
}

/// How many videos' transcripts went to the Recycle Bin since the app opened.
pub static CLEARED: Mutex<usize> = Mutex::new(0);

/// Moves clips' transcripts that are over 30 days old to the Recycle Bin, if that's switched on.
/// Only in the Transcripts folder, and not the ones that were checked. Whole recordings' stay, so
/// they can be searched.
pub fn clear_old() {
    let Some(before) = SystemTime::now().checked_sub(KEEP) else { return };
    // the folder itself has both kinds, from older versions
    let dirs = [part(false), folder()];
    let whole = |out: &str| {
        let clip = done().into_iter().find(|(_, o)| same(o, out)).map(|d| d.0).or_else(|| crate::said::video(out));
        clip.is_none_or(|c| Kinds::now().whole(&c))
    };
    for dir in dirs {
        // without a Recycle Bin (a network drive, a memory stick) files would be gone for good
        if !dir.is_dir() || !crate::platform::has_recycle_bin(&dir) {
            continue;
        }
        for out in places_in(&dir) {
            if stopping() || !crate::transcribe::on() || !lock(&st().cfg).tr_clear {
                return;
            }
            let _files = lock(&crate::checker::FILES);
            if crate::transcribe::in_use(&out) || crate::said::is_checked(&out) {
                continue;
            }
            let Some(files) = old_files(&out, before) else { continue };
            // not certain that it's a clip: it stays
            if dir != part(false) && whole(&out) {
                continue;
            }
            if files.iter().all(|f| crate::platform::recycle(f).is_ok()) {
                *lock(&CLEARED) += 1;
            }
        }
    }
}

/// When the app opens, and once a day while it's open.
pub fn keep_tidy() {
    loop {
        clear_old();
        crate::said::drop_old_kept();
        let next = SystemTime::now() + Duration::from_secs(24 * 60 * 60);
        while SystemTime::now() < next {
            if stopping() {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json_for(track: &str, model: &str, extra: &str) -> Vec<u8> {
        format!(r#"{{"clip":"a.mp4","track":"{track}","model":"{model}","language":"en","duration":2.0,"segments":[{{"start":0.0,"end":0.5,"text":"hi","words":[{{"word":"hi","start":0.0,"end":0.5,"confidence":0.9}}]}}]{extra}}}"#).into_bytes()
    }

    #[test]
    fn whole_recordings_and_clips_are_told_apart() {
        let is = |clips: &str, recordings: &str, open: &str, f: &str| {
            let exported = HashMap::from([("/v/clips/whole.mp4".into(), true), ("/v/rec/cut.mp4".into(), false)]);
            Kinds { exported, clips: clips.into(), recordings: recordings.into(), open: open.into() }.whole(f)
        };
        assert!(is("/v/Clips", "/v/rec", "", "/v/rec/game/A.mkv") && !is("/v/Clips", "/v/rec", "", "/v/clips/a.mp4"));
        // what it exported is known
        assert!(is("/v/clips", "/v/rec", "", "/v/clips/Whole.mp4") && !is("/v/clips", "/v/rec", "", "/v/rec/cut.mp4"));
        // folders inside each other, or the same one
        assert!(!is("/v/clips", "/v", "", "/v/clips/a.mp4") && is("/v", "/v/rec", "", "/v/rec/a.mkv") && is("/v", "/v", "", "/v/a.mkv"));
        assert!(is("/v/clips", "/v/rec", "/old", "/old/a.mkv") && !is("/v/clips", "/v/rec", "/v/clips", "/v/clips/a.mp4"));
        assert!(!is("", "", "", "/x/a.mp4"));
    }

    #[test]
    fn only_old_untouched_transcripts_are_cleared() {
        let dir = std::env::temp_dir().join(format!("shelf-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let put = |name: &str, b: &[u8]| std::fs::write(dir.join(name), b).unwrap();
        let (mic, second) = (json_for("mic", "large-v3-turbo", ""), json_for("mic", crate::whisper::PARAKEET, ""));
        let fixed = json_for("mic", "large-v3-turbo", r#","corrections":[{"line":0,"checked":true}]"#);
        let srt = crate::transcribe::srt_of(&mic).into_bytes();
        let zip = |f: &[(&str, &[u8])]| store::zip(&f.iter().map(|(n, b)| (n.to_string(), b.to_vec())).collect::<Vec<_>>()).unwrap();

        put("loose.mic.json", &mic);
        put("loose.mic.parakeet.json", &second);
        put("loose.mic.srt", &srt);
        let report = crate::checker::report_of(&[mic.clone()]).into_bytes();
        put("zipped.zip", &zip(&[("zipped.mic.json", &mic), ("zipped.mic.parakeet.json", &second), ("zipped.mic.srt", &srt), ("zipped.transcript.txt", &report)]));
        put("myreport.mic.json", &mic);
        put("myreport.transcript.txt", b"my own notes");
        // these stay
        put("fixed.mic.json", &fixed);
        put("fixed.mic.original.json", &mic);
        put("fixedzip.zip", &zip(&[("fixedzip.mic.json", &fixed), ("fixedzip.mic.original.json", &mic)]));
        put("halffixed.discord.json", &json_for("discord", "large-v3", ""));
        put("halffixed.mic.json", &fixed);
        put("original.mic.json", &mic);
        put("original.mic.original.json", &mic);
        put("mysub.mic.json", &mic);
        put("mysub.mic.srt", b"my own subtitles");
        put("holiday.zip", &zip(&[("photo.jpg", b"x")]));
        put("mixed.zip", &zip(&[("mixed.mic.json", &mic), ("photo.jpg", b"x")]));
        put("othername.zip", &zip(&[("else.mic.json", &mic)]));
        put("empty.zip", &zip(&[]));
        put("broken.zip", b"PK not a zip");
        put("other.mic.json", br#"{"clip":"a.mp4"}"#);
        put("wrongtrack.discord.json", &mic);
        put("onlysecond.mic.parakeet.json", &second);
        put("game.moments.json", br#"{"moments":[1]}"#);
        put("game.mp4", b"video");
        put("twice.mic.json", &mic);
        put("twice.zip", &zip(&[("twice.mic.json", &mic)]));
        std::fs::create_dir_all(dir.join("folder.zip")).unwrap();

        let soon = SystemTime::now() + Duration::from_secs(60);
        let go = |before| -> Vec<String> {
            places_in(&dir).iter().filter_map(|o| old_files(o, before)).flatten().map(|f| file_name(&f.display().to_string())).collect()
        };
        assert_eq!(go(soon), ["loose.mic.json", "loose.mic.parakeet.json", "loose.mic.srt", "zipped.zip"]);
        // nothing is old yet
        assert!(go(SystemTime::now() - Duration::from_secs(60)).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
