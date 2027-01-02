//! Where a video's transcripts are kept: together in one zip, or as loose files.
//!
//! `out` is the place, without an ending: `<folder>/<video name>`. A file in it is named by its
//! `tail`, like "mic.json" or "discord.parakeet.json". Zipped, they're all in `<out>.zip`, and
//! loose they're `<out>.mic.json` and so on. The names and what's in them are the same either way.
//!
//! What's already there stays as it is: the setting only decides about new transcripts. Hold
//! `checker::FILES` while changing anything.

use std::cell::Cell;
use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use crate::app::lock;
use crate::util::*;

thread_local! {
    static PENDING_ALLOWED: Cell<bool> = const { Cell::new(false) };
}

/// Automatic work (transcription, speaker labels, carrying a recording's words onto a clip)
/// may save locally and sync later when the server is away. Manual changes may not.
pub struct PendingGuard(bool);
impl Drop for PendingGuard {
    fn drop(&mut self) {
        PENDING_ALLOWED.with(|c| c.set(self.0));
    }
}
pub fn pending_guard() -> PendingGuard {
    PendingGuard(PENDING_ALLOWED.with(|c| c.replace(true)))
}
fn pending_allowed() -> bool {
    PENDING_ALLOWED.with(|c| c.get())
}

/// Every file that can belong to a video.
pub const TAILS: [&str; 9] = [
    "mic.json", "mic.original.json", "mic.parakeet.json", "mic.srt",
    "discord.json", "discord.original.json", "discord.parakeet.json", "discord.srt", REPORT,
];
/// The readable report of both tracks, with who said each line.
pub const REPORT: &str = "transcript.txt";

pub fn zip_for(out: &str) -> PathBuf {
    PathBuf::from(format!("{out}.zip"))
}

pub fn loose_for(out: &str, tail: &str) -> PathBuf {
    PathBuf::from(format!("{out}.{tail}"))
}

fn inside(out: &str, tail: &str) -> String {
    format!("{}.{tail}", file_name(out))
}

pub type Files = Vec<(String, Vec<u8>)>;

/// Everything in a zip, by name.
pub fn unzip(p: &Path) -> Result<Files, String> {
    let bad = |e: String| format!("Couldn't read {}: {e}", p.display());
    let b = std::fs::read(p).map_err(|e| bad(e.to_string()))?;
    let mut z = zip::ZipArchive::new(Cursor::new(b)).map_err(|e| bad(e.to_string()))?;
    let mut files = vec![];
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| bad(e.to_string()))?;
        let mut data = vec![];
        f.read_to_end(&mut data).map_err(|e| bad(e.to_string()))?;
        files.push((f.name().to_string(), data));
    }
    Ok(files)
}

pub fn zip(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    let how = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in files {
        z.start_file(name.as_str(), how).map_err(|e| e.to_string())?;
        z.write_all(data).map_err(|e| e.to_string())?;
    }
    Ok(z.finish().map_err(|e| e.to_string())?.into_inner())
}

/// One of a video's files, exactly as it was written. None if it isn't there. A server that
/// couldn't be asked is also None; use `read_result` when that distinction matters.
pub fn read(out: &str, tail: &str) -> Option<Vec<u8>> {
    read_result(out, tail).ok().flatten()
}

/// Like `read`, but an unreachable server is an error rather than "no file".
pub fn read_result(out: &str, tail: &str) -> Result<Option<Vec<u8>>, String> {
    if let Some(b) = read_local(out, tail) {
        return Ok(Some(b));
    }
    if crate::transcriptdb::is_server_clip_out(out) {
        return crate::transcriptdb::read_clip_file(out, tail);
    }
    Ok(None)
}

fn read_local(out: &str, tail: &str) -> Option<Vec<u8>> {
    let p = zip_for(out);
    if p.is_file() {
        let name = inside(out, tail);
        if let Some((_, data)) = unzip(&p).ok()?.into_iter().find(|(n, _)| *n == name) {
            return Some(data);
        }
    }
    std::fs::read(loose_for(out, tail)).ok()
}

pub fn exists_local(out: &str, tail: &str) -> bool {
    let p = zip_for(out);
    loose_for(out, tail).is_file() || (p.is_file() && unzip(&p).is_ok_and(|f| f.iter().any(|(n, _)| *n == inside(out, tail))))
}

pub fn exists(out: &str, tail: &str) -> bool {
    exists_local(out, tail)
        || (crate::transcriptdb::is_server_clip_out(out) && crate::transcriptdb::has_clip_file(out, tail).unwrap_or(false))
}

/// Everything a video has, by tail. Opens a zip only once.
pub fn gather(out: &str) -> HashMap<String, Vec<u8>> {
    let local = gather_local(out);
    if !local.is_empty() {
        return local;
    }
    if crate::transcriptdb::is_server_clip_out(out) {
        if let Ok(Some(f)) = crate::transcriptdb::clip_files(out) {
            if !f.is_empty() {
                return f;
            }
        }
    }
    local
}

/// The files on this PC only, without asking the server.
pub fn gather_local(out: &str) -> HashMap<String, Vec<u8>> {
    let start = format!("{}.", file_name(out));
    let mut all: HashMap<String, Vec<u8>> = TAILS.iter().filter_map(|t| Some((t.to_string(), std::fs::read(loose_for(out, t)).ok()?))).collect();
    if zip_for(out).is_file() {
        let zipped = unzip(&zip_for(out)).unwrap_or_default();
        all.extend(zipped.into_iter().filter_map(|(n, b)| Some((n.strip_prefix(&start)?.to_string(), b))));
    }
    all
}

/// Every file a video has, with its name.
pub fn all(out: &str) -> Files {
    let _files = lock(&crate::checker::FILES);
    let files = gather(out);
    TAILS.iter().filter_map(|t| Some((inside(out, t), files.get(*t)?.clone()))).collect()
}

/// Saves a copy of them as a zip file.
pub fn save_zip(files: &[(String, Vec<u8>)], to: &Path) -> Result<(), String> {
    zip(files).and_then(|b| write_atomic(to, &b).map_err(|e| e.to_string())).map_err(|e| format!("Couldn't save {}: {e}", to.display()))
}

fn taken_local(out: &str) -> bool {
    zip_for(out).exists() || TAILS.iter().any(|t| loose_for(out, t).exists())
}

/// Is there anything at this place? An unreachable server is an error, not "nothing".
pub fn taken_result(out: &str) -> Result<bool, String> {
    if taken_local(out) {
        return Ok(true);
    }
    if crate::transcriptdb::is_server_clip_out(out) {
        return crate::transcriptdb::has_any_clip_files(out);
    }
    Ok(false)
}

/// Is there anything at this place? Errors are treated as no.
pub fn taken(out: &str) -> bool {
    taken_result(out).unwrap_or(false)
}

/// Put a complete set of files beside the transcript place (after fetching from the server or
/// rebuilding a cleared mirror).
pub fn write_fresh_mirror(out: &str, files: &HashMap<String, Vec<u8>>) -> Result<(), String> {
    let p = zip_for(out);
    let zipped = p.is_file() || (!taken_local(out) && lock(&crate::app::st().cfg).tr_zip);
    if zipped {
        let entries: Vec<(String, Vec<u8>)> = files.iter().map(|(tail, data)| (inside(out, tail), data.clone())).collect();
        let bytes = zip(&entries)?;
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
        }
        write_atomic(&p, &bytes).map_err(|e| format!("Couldn't save {}: {e}", p.display()))?;
        return Ok(());
    }
    for (tail, data) in files {
        let f = loose_for(out, tail);
        if let Some(dir) = f.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
        }
        write_atomic(&f, data).map_err(|e| format!("Couldn't save {}: {e}", f.display()))?;
    }
    Ok(())
}

/// The file to show in Explorer for one of a video's files.
pub fn shown(out: &str, tail: &str) -> PathBuf {
    let (zip, loose) = (zip_for(out), loose_for(out, tail));
    if zip.is_file() && !loose.is_file() { zip } else { loose }
}

/// Writes and deletes (None) some of a video's files, in this order. In a zip that's all or nothing.
pub fn change(out: &str, changes: &[(&str, Option<&[u8]>)]) -> Result<(), String> {
    if crate::transcriptdb::is_server_clip_out(out) {
        use crate::transcriptdb::PendingEntry;
        let pending = crate::transcriptdb::pending_entry(out);
        let had_pending = pending.is_some();
        let pending_rev = match &pending {
            Some(PendingEntry::Changes(p)) => Some(p.rev),
            _ => None,
        };
        let mut offline: Option<String> = None;
        let mut base = match pending {
            Some(PendingEntry::Changes(p)) => match crate::transcriptdb::clip_files(out) {
                Ok(files) => {
                    let mut b = files.unwrap_or_default();
                    for (tail, data) in &p.changes {
                        match data {
                            Some(d) => {
                                b.insert(tail.clone(), d.clone());
                            }
                            None => {
                                b.remove(tail);
                            }
                        }
                    }
                    b
                }
                Err(e) => {
                    if !pending_allowed() {
                        return Err(format!("The transcript server couldn't save this change: {e}"));
                    }
                    offline = Some(e);
                    HashMap::new()
                }
            },
            Some(PendingEntry::Legacy) => {
                let local = gather_local(out);
                if !local.is_empty() {
                    local
                } else {
                    match crate::transcriptdb::clip_files(out) {
                        Ok(Some(f)) => f,
                        Ok(None) => HashMap::new(),
                        Err(e) => {
                            if !pending_allowed() {
                                return Err(format!("The transcript server couldn't save this change: {e}"));
                            }
                            offline = Some(e);
                            HashMap::new()
                        }
                    }
                }
            }
            None => match crate::transcriptdb::clip_files(out) {
                Ok(Some(f)) => f,
                Ok(None) => gather_local(out),
                Err(e) => {
                    if !pending_allowed() {
                        return Err(format!("The transcript server couldn't save this change: {e}"));
                    }
                    offline = Some(e);
                    HashMap::new()
                }
            },
        };
        for (tail, data) in changes {
            match data {
                Some(d) => {
                    base.insert((*tail).to_string(), d.to_vec());
                }
                None => {
                    base.remove(*tail);
                }
            }
        }
        let saved = match offline {
            Some(e) => Err(e),
            None => crate::transcriptdb::save_clip_files(out, &base),
        };
        match saved {
            Ok(_) => {
                if let Some(rev) = pending_rev {
                    crate::transcriptdb::clear_pending_rev(out, rev);
                } else if had_pending {
                    crate::transcriptdb::clear_pending(out);
                }
                crate::said::sync_mark_from_local(out);
                let w = if had_pending || !taken_local(out) { write_fresh_mirror(out, &base) } else { change_local(out, changes) };
                if let Err(e) = w {
                    log_error(&format!("couldn't update the transcript mirror {out}: {e}"));
                }
                Ok(())
            }
            Err(e) => {
                if !pending_allowed() {
                    return Err(format!("The transcript server couldn't save this change: {e}"));
                }
                change_local(out, changes)?;
                crate::transcriptdb::record_pending_changes(out, changes);
                Ok(())
            }
        }
    } else {
        change_local(out, changes)
    }
}

fn change_local(out: &str, changes: &[(&str, Option<&[u8]>)]) -> Result<(), String> {
    let p = zip_for(out);
    let failed = |p: &Path, e: String| format!("Couldn't save {}: {e}", p.display());
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| failed(dir, e.to_string()))?;
    }
    let zipped = p.is_file() || (!taken_local(out) && lock(&crate::app::st().cfg).tr_zip);
    if !zipped {
        for (tail, data) in changes {
            let f = loose_for(out, tail);
            match data {
                Some(d) => write_atomic(&PathBuf::from(&f), d).map_err(|e| failed(&f, e.to_string()))?,
                None if f.exists() => std::fs::remove_file(&f).map_err(|e| failed(&f, e.to_string()))?,
                None => {}
            }
        }
        return Ok(());
    }
    let mut files = if p.is_file() { unzip(&p)? } else { vec![] };
    for (tail, data) in changes {
        let name = inside(out, tail);
        let at = files.iter().position(|(n, _)| *n == name);
        match (at, data) {
            (Some(i), Some(d)) => files[i].1 = d.to_vec(),
            (None, Some(d)) => files.push((name, d.to_vec())),
            (Some(i), None) => {
                files.remove(i);
            }
            (None, None) => {}
        }
    }
    zip(&files).and_then(|b| write_atomic(&p, &b).map_err(|e| e.to_string())).map_err(|e| failed(&p, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zipped_and_loose_are_the_same() {
        let dir = std::env::temp_dir().join(format!("store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = |n: &str| dir.join(n).display().to_string();
        let (a, b) = (at("a.b é"), at("loose"));
        // what's there decides, not the setting
        std::fs::write(zip_for(&a), zip(&[("a.b é.mic.json".into(), b"old".to_vec()), ("note.txt".into(), b"mine".to_vec())]).unwrap()).unwrap();
        std::fs::write(loose_for(&b, "mic.json"), "old").unwrap();
        std::fs::write(dir.join("loose.mp4"), "video").unwrap();
        std::fs::write(dir.join("loose2.mic.json"), "another").unwrap();
        for out in [&a, &b] {
            change(out, &[("mic.json", Some(b"new")), ("mic.original.json", Some(b"old")), ("discord.srt", None)]).unwrap();
            assert_eq!(read(out, "mic.json").unwrap(), b"new");
            assert!(exists(out, "mic.original.json") && !exists(out, "discord.srt") && taken(out));
            let names: Vec<String> = all(out).into_iter().map(|(n, _)| n).collect();
            assert_eq!(names, [inside(out, "mic.json"), inside(out, "mic.original.json")]);
            change(out, &[("mic.original.json", None)]).unwrap();
            assert!(!exists(out, "mic.original.json"));
        }
        assert_eq!((shown(&a, "mic.json"), shown(&b, "mic.json")), (zip_for(&a), loose_for(&b, "mic.json")));
        assert!(!zip_for(&b).exists() && !loose_for(&a, "mic.json").exists());
        // something else in the zip stays in it
        assert!(unzip(&zip_for(&a)).unwrap().contains(&("note.txt".into(), b"mine".to_vec())));
        // a zip that can't be read is never written over
        std::fs::write(zip_for(&a), "broken").unwrap();
        assert!(change(&a, &[("mic.json", Some(b"new"))]).is_err() && read(&a, "mic.json").is_none());
        assert_eq!(std::fs::read(zip_for(&a)).unwrap(), b"broken");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
