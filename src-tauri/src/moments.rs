//! Moments: the markers put on a recording in the editor, saved beside it for other programs as
//! `<clip name>.moments.json`, in seconds from the start of the clip. A clip made from a marked
//! recording gets a file of its own, with the times moved to match the cuts.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::app::*;
use crate::util::*;

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// The clip a moments file was made for ("" = not one of ours).
fn owner(f: &Path) -> String {
    let v = read_json(f).unwrap_or(Value::Null);
    if v["moments"].is_array() { v["clip"].as_str().unwrap_or("").to_string() } else { String::new() }
}

/// `<clip name>.moments.json` in `dir`. If that's taken by another clip with the same name (a.mkv
/// next to a.mp4) or it isn't ours, the clip's ending stays in the name.
fn file_in(dir: &Path, clip: &str) -> PathBuf {
    let f = dir.join(format!("{}.moments.json", stem_of(clip)));
    if f.exists() {
        let o = owner(&f);
        if o != clip && (o.is_empty() || dir.join(&o).exists()) {
            return dir.join(format!("{clip}.moments.json"));
        }
    }
    f
}

fn beside(clip: &str) -> PathBuf {
    file_in(Path::new(clip).parent().unwrap_or(Path::new("")), &file_name(clip))
}

/// The moments saved beside a clip.
pub fn load(clip: &str) -> Vec<f64> {
    let f = beside(clip);
    if owner(&f) != file_name(clip) {
        return vec![];
    }
    let v = read_json(&f).unwrap_or(Value::Null);
    arr(&v["moments"]).iter().filter_map(|x| x.as_f64()).collect()
}

fn write(f: &Path, clip: &str, duration: f64, moments: &[f64]) -> std::io::Result<()> {
    let mut m: Vec<f64> = moments.iter().copied().map(round3).collect();
    m.sort_by(|a, b| a.total_cmp(b));
    let text = json!({ "clip": clip, "duration": round3(duration), "moments": m }).to_string();
    if std::fs::read_to_string(f).is_ok_and(|now| now == text) {
        return Ok(());
    }
    write_atomic(f, text.as_bytes())
}

/// Saves the moments beside a clip. Without any, the file goes away again.
pub fn save(clip: &str, duration: f64, moments: &[f64]) -> std::io::Result<()> {
    let f = beside(clip);
    if !moments.is_empty() {
        return write(&f, &file_name(clip), duration, moments);
    }
    if owner(&f) == file_name(clip) {
        std::fs::remove_file(f)?;
    }
    Ok(())
}

/// The moments file goes to the Recycle Bin along with its recording.
pub fn recycle_with(clip: &str) {
    let f = beside(clip);
    if !Path::new(clip).exists() && owner(&f) == file_name(clip) {
        let _ = crate::platform::recycle(&f);
    }
}

/// Where moments in a recording end up in a clip cut from it. `pieces` are the parts that were
/// kept (start, end), in order. Moments outside them are left out.
pub fn onto_clip(moments: &[f64], pieces: &[(f64, f64)]) -> Vec<f64> {
    let mut out = vec![];
    let mut before = 0.0;
    for (i, (start, end)) in pieces.iter().enumerate() {
        let last = i + 1 == pieces.len();
        out.extend(
            moments
                .iter()
                .filter(|m| **m >= *start && (**m < *end || last && **m <= *end))
                .map(|m| before + m - start),
        );
        before += end - start;
    }
    out
}

/// A recording or clip was saved: its moments go beside it. Clips that only go to Immich have no
/// place of their own, so theirs go into the transcripts folder. Without moments, `save` only
/// clears away what an older clip with the same name left behind.
pub fn after_export(jr: &crate::queue::JobRef) {
    let (moments, output, twin, name, local, length) = {
        let j = lock(jr);
        let m = if j.kind == "clip" { j.clip_moments.clone() } else { j.moments.clone() };
        (m, j.output.clone(), j.output2.clone(), j.out_name.clone(), j.local, j.length)
    };
    if moments.is_empty() && !local {
        return;
    }
    let length = if length > 0.0 { length } else { crate::media::probe(&output).map(|p| p.duration).unwrap_or(0.0) };
    let r = if local {
        [&output, &twin].into_iter().filter(|c| !c.is_empty()).try_for_each(|c| save(c, length, &moments))
    } else {
        // a new clip, so a file that's already there belongs to an older one with its name
        let dir = crate::transcribe::folder();
        std::fs::create_dir_all(&dir)
            .and_then(|_| write(&free_in(&dir, &stem_of(&name)), &name, length, &moments))
    };
    if let Err(e) = r {
        let mut j = lock(jr);
        if j.note.is_empty() {
            j.note = format!("Couldn't save the moments file: {e}");
        }
    }
}

fn free_in(dir: &Path, stem: &str) -> PathBuf {
    let mut f = dir.join(format!("{stem}.moments.json"));
    let mut n = 1;
    while f.exists() {
        f = dir.join(format!("{stem}-{n}.moments.json"));
        n += 1;
    }
    f
}

fn stem_of(name: &str) -> String {
    Path::new(name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_follow_the_cuts() {
        let pieces = [(10.0, 20.0), (50.0, 60.0)];
        // before, in the first piece, on its end, between, in the second, on the clip's end, after
        assert_eq!(onto_clip(&[5.0, 12.5, 20.0, 30.0, 51.0, 60.0, 61.0], &pieces), vec![2.5, 11.0, 20.0]);
        // two pieces that touch: the moment on the join is counted once
        assert_eq!(onto_clip(&[20.0], &[(10.0, 20.0), (20.0, 30.0)]), vec![10.0]);
    }

    #[test]
    fn saved_beside_the_clip() {
        let dir = std::env::temp_dir().join(format!("moments-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = |n: &str| dir.join(n).display().to_string();
        std::fs::write(at("a.mkv"), "").unwrap();
        std::fs::write(at("a.mp4"), "").unwrap();
        save(&at("a.mkv"), 60.0, &[12.3456, 3.0]).unwrap();
        assert_eq!(
            std::fs::read_to_string(at("a.moments.json")).unwrap(),
            r#"{"clip":"a.mkv","duration":60.0,"moments":[3.0,12.346]}"#
        );
        // the other clip with that name doesn't read, replace or delete it
        assert!(load(&at("a.mp4")).is_empty());
        save(&at("a.mp4"), 60.0, &[]).unwrap();
        save(&at("a.mp4"), 60.0, &[7.0]).unwrap();
        assert_eq!(load(&at("a.mkv")), vec![3.0, 12.346]);
        assert_eq!(load(&at("a.mp4")), vec![7.0]);
        save(&at("a.mkv"), 60.0, &[]).unwrap();
        assert!(!Path::new(&at("a.moments.json")).exists());
        // a file with that name from something else is left alone
        std::fs::write(at("b.moments.json"), "mine").unwrap();
        save(&at("b.mkv"), 60.0, &[1.0]).unwrap();
        save(&at("b.mkv"), 60.0, &[]).unwrap();
        assert_eq!(std::fs::read_to_string(at("b.moments.json")).unwrap(), "mine");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
