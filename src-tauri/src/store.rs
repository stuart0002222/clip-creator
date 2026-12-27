//! Where a video's transcripts are kept: together in one zip, or as loose files.
//!
//! `out` is the place, without an ending: `<folder>/<video name>`. A file in it is named by its
//! `tail`, like "mic.json" or "discord.parakeet.json". Zipped, they're all in `<out>.zip`, and
//! loose they're `<out>.mic.json` and so on. The names and what's in them are the same either way.
//!
//! What's already there stays as it is: the setting only decides about new transcripts. Hold
//! `checker::FILES` while changing anything.

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use crate::app::lock;
use crate::util::*;

/// Every file that can belong to a video.
pub const TAILS: [&str; 8] = [
    "mic.json", "mic.original.json", "mic.parakeet.json", "mic.srt",
    "discord.json", "discord.original.json", "discord.parakeet.json", "discord.srt",
];

pub fn zip_for(out: &str) -> PathBuf {
    PathBuf::from(format!("{out}.zip"))
}

pub fn loose_for(out: &str, tail: &str) -> PathBuf {
    PathBuf::from(format!("{out}.{tail}"))
}

fn inside(out: &str, tail: &str) -> String {
    format!("{}.{tail}", file_name(out))
}

type Files = Vec<(String, Vec<u8>)>;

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
    let how = zip::write::SimpleFileOptions::default();
    for (name, data) in files {
        z.start_file(name.as_str(), how).map_err(|e| e.to_string())?;
        z.write_all(data).map_err(|e| e.to_string())?;
    }
    Ok(z.finish().map_err(|e| e.to_string())?.into_inner())
}

/// One of a video's files, exactly as it was written. None if it isn't there.
pub fn read(out: &str, tail: &str) -> Option<Vec<u8>> {
    let p = zip_for(out);
    if p.is_file() {
        let name = inside(out, tail);
        if let Some((_, data)) = unzip(&p).ok()?.into_iter().find(|(n, _)| *n == name) {
            return Some(data);
        }
    }
    std::fs::read(loose_for(out, tail)).ok()
}

pub fn exists(out: &str, tail: &str) -> bool {
    let p = zip_for(out);
    loose_for(out, tail).is_file() || (p.is_file() && unzip(&p).is_ok_and(|f| f.iter().any(|(n, _)| *n == inside(out, tail))))
}

/// Is there anything at this place?
pub fn taken(out: &str) -> bool {
    zip_for(out).exists() || TAILS.iter().any(|t| loose_for(out, t).exists())
}

/// The file to show in Explorer for one of a video's files.
pub fn shown(out: &str, tail: &str) -> PathBuf {
    let (zip, loose) = (zip_for(out), loose_for(out, tail));
    if zip.is_file() && !loose.is_file() { zip } else { loose }
}

/// Writes and deletes (None) some of a video's files, in this order. In a zip that's all or nothing.
pub fn change(out: &str, changes: &[(&str, Option<&[u8]>)]) -> Result<(), String> {
    let p = zip_for(out);
    let failed = |p: &Path, e: String| format!("Couldn't save {}: {e}", p.display());
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| failed(dir, e.to_string()))?;
    }
    let zipped = p.is_file() || (!taken(out) && lock(&crate::app::st().cfg).tr_zip);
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
