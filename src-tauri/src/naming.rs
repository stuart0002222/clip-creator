//! Recording dates and output names.
//!
//! A recording's date comes from the first source in the order set in Settings that gives a
//! believable one: the file name, the date stored inside the file (read with ffprobe), the
//! file's Modified date or its Created date. Dates that are absolute (inside the file,
//! Modified, Created) are shown in the time zone set in Settings. The output name is built
//! from the name template.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use regex::{Captures, Regex};
use serde_json::Value;

use crate::app::*;
use crate::tools::*;
use crate::util::*;

/// Every date source, in the default order.
pub const SOURCES: [&str; 4] = ["name", "media", "modified", "created"];
/// Gives the same names as earlier versions: "Game 2024.12.19 - 15.30.00.mp4".
pub const DEFAULT_TEMPLATE: &str = "{game} {date} - {time}";
pub const DEFAULT_TZ: &str = "Europe/London";

/// What a name or date is worked out with (a copy of the settings, taken once).
#[derive(Clone)]
pub struct Rules {
    pub order: Vec<String>,
    pub template: String,
    pub tz: Tz,
}

pub fn rules() -> Rules {
    let c = lock(&st().cfg);
    Rules {
        order: c.date_order.clone(),
        template: c.name_template.clone(),
        tz: parse_tz(&c.time_zone),
    }
}

pub fn parse_tz(name: &str) -> Tz {
    name.parse::<Tz>()
        .unwrap_or_else(|_| DEFAULT_TZ.parse().unwrap())
}

/// The time zone set in Settings.
pub fn zone() -> Tz {
    parse_tz(&lock(&st().cfg).time_zone)
}

/// Keeps only known sources, each once. An empty list is allowed (Modified is the last resort).
pub fn clean_order(v: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for s in v {
        if SOURCES.contains(&s.as_str()) && !out.contains(s) {
            out.push(s.clone());
        }
    }
    out
}

pub struct Stamp {
    pub date: NaiveDateTime,
    /// name | media | modified | created | manual | now
    pub source: &'static str,
}

impl Stamp {
    /// Worth a second look before renaming: the date came from the file system, not the
    /// recording itself (a copied file gets a new Created date, an edited one a new Modified).
    pub fn check(&self) -> bool {
        needs_check(self.source)
    }
}

fn needs_check(source: &str) -> bool {
    matches!(source, "modified" | "created" | "now")
}

/// Dates before 2000 or more than a day ahead are treated as missing (empty QuickTime dates
/// read as 1904 or 1970, and a wrong camera clock can be years out).
fn believable(d: &NaiveDateTime) -> bool {
    let latest = chrono::Local::now().naive_local() + Duration::days(1);
    d.year() >= 2000 && *d <= latest
}

/// The recording's date, from the first source in `r.order` that has a believable one.
pub fn recording_stamp(path: &str, r: &Rules) -> Stamp {
    for s in &r.order {
        let found = match s.as_str() {
            "name" => date_from_name(&file_name(path)).map(|d| (d, "name")),
            "media" => media_date(path).map(|d| (d.with_timezone(&r.tz).naive_local(), "media")),
            "modified" => file_time(path, false).map(|d| (d.with_timezone(&r.tz).naive_local(), "modified")),
            "created" => file_time(path, true).map(|d| (d.with_timezone(&r.tz).naive_local(), "created")),
            _ => None,
        };
        if let Some((date, source)) = found.filter(|(d, _)| believable(d)) {
            return Stamp { date, source };
        }
    }
    // nothing ticked gave one: Modified always exists (unless the file is gone)
    match file_time(path, false) {
        Some(d) => Stamp {
            date: d.with_timezone(&r.tz).naive_local(),
            source: "modified",
        },
        None => Stamp {
            date: Utc::now().with_timezone(&r.tz).naive_local(),
            source: "now",
        },
    }
}

/// The date the person typed for this file, or the one worked out from it.
pub fn stamp_or_manual(path: &str, manual: Option<&str>, r: &Rules) -> Stamp {
    match manual.and_then(parse_date) {
        Some(date) => Stamp { date, source: "manual" },
        None => recording_stamp(path, r),
    }
}

// File name

/// The last date and time in a file name. Two shapes are recognised:
/// "2024-12-19 15-30-00" (any of . _ - or space between the parts; OBS, ShadowPlay, Game Bar)
/// and "20241219_153000" (phones and many cameras: VID_, IMG_, PXL_ ...).
pub fn date_from_name(name: &str) -> Option<NaiveDateTime> {
    static SEP: OnceLock<Regex> = OnceLock::new();
    static COMPACT: OnceLock<Regex> = OnceLock::new();
    let sep = SEP.get_or_init(|| {
        Regex::new(r"^.*(\d{4})[._ -]+(\d{2})[._ -]+(\d{2})[._ T-]+(\d{2})[._ -]+(\d{2})[._ -]+(\d{2})")
            .unwrap()
    });
    let compact = COMPACT.get_or_init(|| {
        Regex::new(r"^.*(?:^|\D)(\d{4})(\d{2})(\d{2})[_ T-]?(\d{2})(\d{2})(\d{2})").unwrap()
    });
    let to_date = |c: &Captures| -> Option<(usize, NaiveDateTime)> {
        let n = |i: usize| c.get(i).unwrap().as_str().parse::<u32>().ok();
        let d = NaiveDate::from_ymd_opt(n(1)? as i32, n(2)?, n(3)?)?.and_hms_opt(n(4)?, n(5)?, n(6)?)?;
        Some((c.get(1).unwrap().start(), d))
    };
    let a = sep.captures(name).and_then(|c| to_date(&c));
    let b = compact.captures(name).and_then(|c| to_date(&c));
    // whichever comes later in the name
    match (a, b) {
        (Some(x), Some(y)) => Some(if y.0 > x.0 { y.1 } else { x.1 }),
        (x, y) => x.or(y).map(|v| v.1),
    }
}

// Date inside the file

/// The recording date stored in the file (MP4 / MOV / MKV), as an absolute time. Cached per
/// file (path, size, modified time), since this starts ffprobe.
pub fn media_date(path: &str) -> Option<DateTime<Utc>> {
    let key = media_key(path)?;
    let cache = media_cache();
    if let Some(v) = lock(cache).get(&key) {
        return *v;
    }
    let v = read_media_date(path);
    let mut c = lock(cache);
    if c.len() > 5000 {
        c.clear();
    }
    c.insert(key, v);
    v
}

/// Whether a recording's date needs a second look (see `Stamp::check`), without starting
/// ffprobe: `None` when that depends on a date inside the file that hasn't been read yet.
/// Those files are read in the background, so a later call gives the answer.
pub fn date_check_quick(path: &str, r: &Rules) -> Option<bool> {
    for s in &r.order {
        let found = match s.as_str() {
            "name" => date_from_name(&file_name(path)).map(|d| (d, "name")),
            "media" => match media_date_cached(path) {
                Some(v) => v.map(|d| (d.with_timezone(&r.tz).naive_local(), "media")),
                None => {
                    warm_media_date(path);
                    return None;
                }
            },
            "modified" => file_time(path, false).map(|d| (d.with_timezone(&r.tz).naive_local(), "modified")),
            "created" => file_time(path, true).map(|d| (d.with_timezone(&r.tz).naive_local(), "created")),
            _ => None,
        };
        if let Some((_, source)) = found.filter(|(d, _)| believable(d)) {
            return Some(needs_check(source));
        }
    }
    // the fallback in recording_stamp: Modified, or today's date
    Some(true)
}

fn media_cache() -> &'static Mutex<HashMap<String, Option<DateTime<Utc>>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<DateTime<Utc>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn media_key(path: &str) -> Option<String> {
    let m = std::fs::metadata(path).ok()?;
    Some(format!("{path}|{}|{}", m.len(), ticks(m.modified().ok()?)))
}

/// The cached date inside the file: `None` when it hasn't been read yet.
fn media_date_cached(path: &str) -> Option<Option<DateTime<Utc>>> {
    let key = media_key(path)?;
    lock(media_cache()).get(&key).copied()
}

#[derive(Default)]
struct Waiting {
    queue: std::collections::VecDeque<String>,
    known: std::collections::HashSet<String>,
    running: bool,
}

/// Reads the date inside these files one at a time on a background thread.
fn warm_media_date(path: &str) {
    static WAITING: OnceLock<Mutex<Waiting>> = OnceLock::new();
    let w = WAITING.get_or_init(Default::default);
    let mut g = lock(w);
    if !g.known.insert(path.to_string()) {
        return;
    }
    g.queue.push_back(path.to_string());
    if g.running {
        return;
    }
    g.running = true;
    drop(g);
    std::thread::spawn(move || loop {
        let next = {
            let mut g = lock(w);
            match g.queue.pop_front() {
                Some(p) => p,
                None => {
                    g.running = false;
                    return;
                }
            }
        };
        let _ = media_date(&next);
        lock(w).known.remove(&next);
    });
}

fn read_media_date(path: &str) -> Option<DateTime<Utc>> {
    let args = vec![
        s("-v"),
        s("error"),
        s("-show_entries"),
        s("format_tags=creation_time,com.apple.quicktime.creationdate:stream_tags=creation_time"),
        s("-of"),
        s("json"),
        s(path),
    ];
    let r = run_tool(&ffprobe().ok()?, &args, None, None).ok()?;
    if r.code != 0 {
        return None;
    }
    let j: Value = serde_json::from_str(&r.out).ok()?;
    let tags = &j["format"]["tags"];
    // Apple's own tag carries the phone's real UTC offset, so it is trusted first
    let mut found: Vec<&str> = vec![];
    for k in ["com.apple.quicktime.creationdate", "creation_time"] {
        if let Some(v) = tags[k].as_str() {
            found.push(v);
        }
    }
    if let Some(streams) = j["streams"].as_array() {
        found.extend(streams.iter().filter_map(|x| x["tags"]["creation_time"].as_str()));
    }
    found
        .into_iter()
        .filter_map(parse_media_time)
        .find(|d| d.year() >= 2000)
}

/// "2024-12-19T15:30:00.000000Z", "2024-12-19T15:30:00+0000", or with no zone at all
/// (then it is UTC, as the MP4 and MKV formats say).
pub fn parse_media_time(v: &str) -> Option<DateTime<Utc>> {
    let v = v.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(v) {
        return Some(d.with_timezone(&Utc));
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f%z", "%Y-%m-%d %H:%M:%S%.f%z"] {
        if let Ok(d) = DateTime::parse_from_str(v, f) {
            return Some(d.with_timezone(&Utc));
        }
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(v, f) {
            return Some(Utc.from_utc_datetime(&d));
        }
    }
    None
}

// File system dates

fn file_time(path: &str, created: bool) -> Option<DateTime<Utc>> {
    let m = std::fs::metadata(path).ok()?;
    let t: SystemTime = if created { m.created().ok()? } else { m.modified().ok()? };
    Some(t.into())
}

/// The moment a date in the chosen time zone stands for. A time skipped when the clocks go
/// forward is read as an hour later; one that happens twice uses the first.
pub fn zoned(d: &NaiveDateTime, tz: &Tz) -> DateTime<Tz> {
    tz.from_local_datetime(d)
        .earliest()
        .or_else(|| tz.from_local_datetime(&(*d + Duration::hours(1))).earliest())
        .unwrap_or_else(|| tz.from_utc_datetime(d))
}

// Names

/// Fills in the name template. Unknown {words} are left as typed, so they show in the preview.
pub fn render_name(template: &str, game: &str, d: &NaiveDateTime, source_path: &str, ext: &str) -> String {
    let original = Path::new(source_path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let fill = |t: &str| {
        t.replace("{game}", game)
            .replace("{date}", &d.format("%Y.%m.%d").to_string())
            .replace("{time}", &d.format("%H.%M.%S").to_string())
            .replace("{year}", &d.format("%Y").to_string())
            .replace("{month}", &d.format("%m").to_string())
            .replace("{day}", &d.format("%d").to_string())
            .replace("{hour}", &d.format("%H").to_string())
            .replace("{minute}", &d.format("%M").to_string())
            .replace("{second}", &d.format("%S").to_string())
            .replace("{original}", &original)
    };
    let tidy = |n: String| {
        let n = clean_game_name(&n);
        let n: String = n.split_whitespace().collect::<Vec<_>>().join(" ");
        n.trim_end_matches(['.', ' ']).to_string()
    };
    let mut name = tidy(fill(template));
    if name.is_empty() {
        name = tidy(fill(DEFAULT_TEMPLATE));
    }
    format!("{name}{ext}")
}

pub fn source_label(source: &str) -> &'static str {
    match source {
        "name" => "from the file name",
        "media" => "from the date inside the file",
        "modified" => "from the Modified date",
        "created" => "from the Created date",
        "manual" => "set by you",
        _ => "no date found, so today's is used",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    #[test]
    fn names() {
        assert_eq!(date_from_name("2024-12-19 15-30-00.mkv"), Some(d("2024-12-19 15:30:00")));
        assert_eq!(date_from_name("Game 2024.12.19 - 15.30.00.01.mp4"), Some(d("2024-12-19 15:30:00")));
        assert_eq!(date_from_name("VID_20241219_153000.mp4"), Some(d("2024-12-19 15:30:00")));
        assert_eq!(date_from_name("PXL_20241219_153000123.mp4"), Some(d("2024-12-19 15:30:00")));
        assert_eq!(date_from_name("20241219153000.mp4"), Some(d("2024-12-19 15:30:00")));
        // the last one wins, whichever shape
        assert_eq!(
            date_from_name("Game 2023-01-02 03-04-05 VID_20241219_153000.mp4"),
            Some(d("2024-12-19 15:30:00"))
        );
        assert_eq!(
            date_from_name("VID_20230102_030405 2024-12-19 15-30-00.mp4"),
            Some(d("2024-12-19 15:30:00"))
        );
        assert_eq!(date_from_name("my clip 2.mp4"), None);
        assert_eq!(date_from_name("2024-13-45 99-99-99.mp4"), None);
    }

    #[test]
    fn media_times() {
        let want = Utc.with_ymd_and_hms(2024, 12, 19, 15, 30, 0).unwrap();
        assert_eq!(parse_media_time("2024-12-19T15:30:00.000000Z"), Some(want));
        assert_eq!(parse_media_time("2024-12-19T16:30:00+0100"), Some(want));
        assert_eq!(parse_media_time("2024-12-19 15:30:00"), Some(want));
        assert_eq!(parse_media_time("nonsense"), None);
    }

    #[test]
    fn zones() {
        let london: Tz = "Europe/London".parse().unwrap();
        let summer = Utc.with_ymd_and_hms(2024, 7, 1, 12, 0, 0).unwrap();
        let winter = Utc.with_ymd_and_hms(2024, 12, 1, 12, 0, 0).unwrap();
        assert_eq!(summer.with_timezone(&london).naive_local(), d("2024-07-01 13:00:00"));
        assert_eq!(winter.with_timezone(&london).naive_local(), d("2024-12-01 12:00:00"));
        // 01:30 doesn't exist on 31 March 2024 in the UK
        assert_eq!(zoned(&d("2024-03-31 01:30:00"), &london).naive_local(), d("2024-03-31 02:30:00"));
    }

    #[test]
    fn templates() {
        let t = d("2024-12-19 15:30:00");
        assert_eq!(render_name(DEFAULT_TEMPLATE, "Halo", &t, "x.mkv", ".mp4"), "Halo 2024.12.19 - 15.30.00.mp4");
        assert_eq!(
            render_name("{year}-{month}-{day} {game} ({original})", "Halo", &t, "C:/a/clip one.mkv", ".mkv"),
            "2024-12-19 Halo (clip one).mkv"
        );
        assert_eq!(render_name("{game}: {date}?", "Halo", &t, "x", ".mp4"), "Halo 2024.12.19.mp4");
        assert_eq!(render_name("", "Halo", &t, "x", ".mp4"), "Halo 2024.12.19 - 15.30.00.mp4");
    }
}
