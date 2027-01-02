//! Settings: loading, saving and what the window is told about them.

use serde_json::{json, Value};

use crate::app::*;
use crate::tools::*;
use crate::util::*;

/// The Library's "Show" filters.
pub const LIB_FILTERS: [&str; 4] = ["all", "sections", "unprepared", "datecheck"];

#[derive(Clone, Debug)]
pub struct Cfg {
    pub game_names: Vec<String>,
    pub output_folder: String,
    pub source_folder: String,
    pub replace: bool,
    pub upload: bool,
    /// Save exports in the output folder. Off = "Immich only": the export is kept in a
    /// temporary file until Immich confirms the upload, then deleted.
    pub keep_local: bool,
    pub remux: bool,
    pub immich_url: String,
    pub immich_key: String, // encrypted (see platform::protect)
    pub immich_album: String,
    pub view: String,
    pub thumb_size: i64,
    pub shortcuts: Value,
    pub marker_before: f64,
    pub marker_after: f64,
    pub volume: f64,
    pub muted: bool,
    pub auto_next: bool,
    /// How many moments to suggest: off, few, normal or many.
    pub suggest: String,
    /// How many seconds before the peak a suggested moment is placed (5 to 10).
    pub suggest_before: f64,
    pub lib_sort: String,
    pub lib_filter: String,
    pub lib_scroll: f64,
    pub prep_bg: bool,
    /// Where a recording's date comes from, first to last (see naming::SOURCES).
    pub date_order: Vec<String>,
    pub name_template: String,
    /// IANA time zone, e.g. "Europe/London".
    pub time_zone: String,
    // transcripts (see transcribe.rs)
    /// Off = no transcripts at all: nothing about them shows, and nothing runs. What's there stays.
    pub tr_on: bool,
    /// Transcribe clips by themselves after they're saved.
    pub tr_auto: bool,
    /// What opens after a clip is exported, to check its transcript: "off", "window" or "side".
    pub tr_check: String,
    /// The transcript beside the video in the editor.
    pub tr_editor: bool,
    /// ... and whole recordings exported from the Library.
    pub tr_whole: bool,
    /// When the app opens, transcribe every video in `tr_open_folder` that has no transcript yet.
    pub tr_open: bool,
    /// Empty = the library folder.
    pub tr_open_folder: String,
    /// Look for the tracks with voices in each video (see tracks.rs), instead of using these two.
    pub tr_find: bool,
    /// Audio track numbers, counted from 1. 0 = not chosen. "discord" is any voice chat.
    pub tr_mic: i64,
    pub tr_discord: i64,
    pub tr_model: String,
    /// What's spoken, as Whisper calls it ("en"), or "auto".
    pub tr_language: String,
    /// The word list, and whether it's used.
    pub tr_words: String,
    pub tr_words_on: bool,
    pub tr_srt: bool,
    /// Also run Parakeet on each track, as a second opinion.
    pub tr_second: bool,
    /// How hard the graphics card works: "full", "balanced" or "light".
    pub tr_gpu: String,
    /// Where transcripts go. Empty = "Transcripts" next to the app.
    pub tr_folder: String,
    /// Keep a video's transcripts together in a zip, instead of as loose files.
    pub tr_zip: bool,
    /// Also write a readable caption SRT beside exported clips (for editors like DaVinci Resolve).
    pub tr_caption: bool,
    /// Delete a recording's own transcript after a clip has been cut from it.
    pub tr_drop_source: bool,
    /// Move transcripts over 30 days old to the Recycle Bin.
    pub tr_clear: bool,
    /// Programs that count as games, and ones that don't (see games.rs).
    pub tr_games: Vec<String>,
    pub tr_not_games: Vec<String>,
    /// Names to choose from in the transcript checker.
    pub tr_friends: Vec<String>,
    /// Say who's talking in the voice chat transcripts (see voices.rs).
    pub tr_voices: bool,
    /// The name for the microphone.
    pub tr_me: String,
    /// How sure it must be of a name, 0.5 to 0.99. Below that it's "unsure".
    pub tr_sure: f64,
    pub tr_voice_model: String,
    /// Optional transcript server on the home server (see transcriptdb.rs).
    pub tr_db_host: String,
    pub tr_db_port: i64,
    pub tr_db_name: String,
    pub tr_db_user: String,
    /// Encrypted password; never sent to the window or written to logs.
    pub tr_db_pass: String,
    /// Store clip transcripts on the server. Whole recordings stay local.
    pub tr_server: bool,
    /// Immich user id and name that own the clips sent to the server.
    pub tr_db_owner: String,
    pub tr_db_owner_name: String,
    /// Where the voices were last kept (see voices::root).
    pub voices_dir: String,
    /// Where Whisper was last installed (see whisper::root).
    pub whisper_dir: String,
}

pub const TR_GPU: [&str; 3] = ["full", "balanced", "light"];

fn strings(v: &Value) -> Vec<String> {
    arr(v).iter().filter_map(vstr).filter(|s| !s.trim().is_empty()).collect()
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg {
            game_names: vec![],
            output_folder: String::new(),
            source_folder: dirs::video_dir()
                .map(|d| d.display().to_string())
                .unwrap_or_default(),
            replace: true,
            upload: false,
            keep_local: true,
            remux: true,
            immich_url: String::new(),
            immich_key: String::new(),
            immich_album: String::new(),
            view: "grid".into(),
            thumb_size: 360,
            shortcuts: Value::Null,
            marker_before: 10.0,
            marker_after: 5.0,
            volume: 1.0,
            muted: false,
            auto_next: false,
            suggest: "normal".into(),
            suggest_before: 8.0,
            lib_sort: "new".into(),
            lib_filter: "all".into(),
            lib_scroll: 0.0,
            prep_bg: true,
            date_order: crate::naming::SOURCES
                .iter()
                .map(|s| s.to_string())
                .collect(),
            name_template: crate::naming::DEFAULT_TEMPLATE.into(),
            time_zone: crate::naming::DEFAULT_TZ.into(),
            tr_on: true,
            tr_auto: false,
            tr_whole: false,
            tr_check: "window".into(),
            tr_editor: true,
            tr_open: false,
            tr_open_folder: String::new(),
            tr_second: false,
            tr_voices: true,
            tr_me: "Me".into(),
            tr_sure: 0.9,
            tr_voice_model: crate::voices::MODELS[0].id.into(),
            voices_dir: String::new(),
            tr_find: true,
            tr_mic: 0,
            tr_discord: 0,
            tr_model: crate::whisper::MODELS[0].into(),
            tr_language: "auto".into(),
            tr_words: String::new(),
            tr_words_on: true,
            tr_srt: false,
            tr_gpu: "balanced".into(),
            tr_zip: true,
            tr_caption: true,
            tr_drop_source: false,
            tr_clear: true,
            tr_folder: String::new(),
            tr_games: vec![],
            tr_not_games: vec![],
            tr_friends: vec![],
            tr_db_host: String::new(),
            tr_db_port: 5433,
            tr_db_name: "clipcreator".into(),
            tr_db_user: "clipcreator".into(),
            tr_db_pass: String::new(),
            tr_server: false,
            tr_db_owner: String::new(),
            tr_db_owner_name: String::new(),
            whisper_dir: String::new(),
        }
    }
}

pub fn vstr(v: &Value) -> Option<String> {
    v.as_str().map(|s| s.to_string())
}

pub fn vbool(v: &Value) -> Option<bool> {
    v.as_bool()
}

pub fn vnum(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

impl Cfg {
    fn from_json(v: &Value) -> Cfg {
        let mut c = Cfg::default();
        let names: Vec<String> = arr(&v["GameNames"])
            .iter()
            .filter_map(vstr)
            .filter(|s| !s.is_empty())
            .collect();
        c.game_names = names;
        if let Some(x) = vstr(&v["OutputFolder"]) {
            c.output_folder = x;
        }
        if let Some(x) = vstr(&v["SourceFolder"]).filter(|x| !x.is_empty()) {
            c.source_folder = x;
        }
        if let Some(x) = vbool(&v["Replace"]) {
            c.replace = x;
        }
        if let Some(x) = vbool(&v["Upload"]) {
            c.upload = x;
        }
        if let Some(x) = vbool(&v["KeepLocal"]) {
            c.keep_local = x;
        }
        if let Some(x) = vbool(&v["Remux"]) {
            c.remux = x;
        }
        if let Some(x) = vstr(&v["ImmichUrl"]) {
            c.immich_url = x;
        }
        if let Some(x) = vstr(&v["ImmichKey"]) {
            c.immich_key = x;
        }
        if let Some(x) = vstr(&v["ImmichAlbum"]) {
            c.immich_album = x;
        }
        if let Some(x) = vstr(&v["View"]) {
            c.view = x;
        }
        if let Some(x) = vnum(&v["ThumbSize"]) {
            c.thumb_size = x as i64;
        }
        if v["Shortcuts"].is_object() {
            c.shortcuts = v["Shortcuts"].clone();
        }
        if let Some(x) = vnum(&v["MarkerBefore"]) {
            c.marker_before = x;
        }
        if let Some(x) = vnum(&v["MarkerAfter"]) {
            c.marker_after = x;
        }
        if let Some(x) = vnum(&v["Volume"]) {
            c.volume = x.clamp(0.0, 1.0);
        }
        if let Some(x) = vbool(&v["Muted"]) {
            c.muted = x;
        }
        if let Some(x) = vbool(&v["AutoNext"]) {
            c.auto_next = x;
        }
        if let Some(x) = vstr(&v["Suggest"]) {
            c.suggest = x;
        }
        if let Some(x) = vnum(&v["SuggestBefore"]) {
            c.suggest_before = x.clamp(5.0, 10.0);
        }
        if let Some(x) = vstr(&v["LibSort"]) {
            c.lib_sort = x;
        }
        // filters from earlier versions ("todo", "notup") were removed: back to All
        if let Some(x) = vstr(&v["LibFilter"]).filter(|x| LIB_FILTERS.contains(&x.as_str())) {
            c.lib_filter = x;
        }
        if let Some(x) = vbool(&v["PrepBg"]) {
            c.prep_bg = x;
        }
        if let Some(x) = vnum(&v["LibScroll"]) {
            c.lib_scroll = x.max(0.0);
        }
        if v["DateOrder"].is_array() {
            let o: Vec<String> = arr(&v["DateOrder"]).iter().filter_map(vstr).collect();
            c.date_order = crate::naming::clean_order(&o);
        }
        if let Some(x) = vstr(&v["NameTemplate"]).filter(|x| !x.trim().is_empty()) {
            c.name_template = x;
        }
        if let Some(x) = vstr(&v["TimeZone"]).filter(|x| x.parse::<chrono_tz::Tz>().is_ok()) {
            c.time_zone = x;
        }
        c.read_transcripts(&v["Transcripts"]);
        // from before these two were settings: the tracks that were chosen, and English
        if v["Transcripts"].is_object() {
            if !v["Transcripts"]["find"].is_boolean() {
                c.tr_find = c.tr_mic == 0 && c.tr_discord == 0;
            }
            if !v["Transcripts"]["language"].is_string() {
                c.tr_language = "en".into();
            }
        }
        // the first version with transcripts had large-v3 as the default
        if vnum(&v["TranscriptDefaults"]).is_none() {
            c.tr_model = crate::whisper::MODELS[0].into();
        }
        if let Some(x) = vstr(&v["WhisperDir"]) {
            c.whisper_dir = x;
        }
        if let Some(x) = vstr(&v["VoicesDir"]) {
            c.voices_dir = x;
        }
        if let Some(x) = vstr(&v["TranscriptsDbPass"]) {
            c.tr_db_pass = x;
        }
        if let Some(x) = vstr(&v["TranscriptsDbOwner"]) {
            c.tr_db_owner = x;
        }
        if let Some(x) = vstr(&v["TranscriptsDbOwnerName"]) {
            c.tr_db_owner_name = x;
        }
        c
    }
    /// The transcript settings, from the settings file or the window. What's missing stays.
    pub fn read_transcripts(&mut self, v: &Value) {
        for (k, to) in [
            ("on", &mut self.tr_on),
            ("find", &mut self.tr_find),
            ("auto", &mut self.tr_auto),
            ("whole", &mut self.tr_whole),
            ("onOpen", &mut self.tr_open),
            ("wordsOn", &mut self.tr_words_on),
            ("editor", &mut self.tr_editor),
            ("srt", &mut self.tr_srt),
            ("second", &mut self.tr_second),
            ("zip", &mut self.tr_zip),
            ("caption", &mut self.tr_caption),
            ("dropSource", &mut self.tr_drop_source),
            ("clearOld", &mut self.tr_clear),
            ("voices", &mut self.tr_voices),
            ("server", &mut self.tr_server),
        ] {
            if let Some(x) = vbool(&v[k]) {
                *to = x;
            }
        }
        for (k, to) in [("mic", &mut self.tr_mic), ("discord", &mut self.tr_discord)] {
            if let Some(x) = vnum(&v[k]) {
                *to = (x as i64).clamp(0, 32);
            }
        }
        if let Some(x) = vstr(&v["model"]).filter(|x| crate::whisper::MODELS.contains(&x.as_str())) {
            self.tr_model = x;
        }
        if let Some(x) = vstr(&v["language"]).filter(|x| x == "auto" || (2..=3).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_lowercase())) {
            self.tr_language = x;
        }
        if let Some(x) = vstr(&v["gpu"]).filter(|x| TR_GPU.contains(&x.as_str())) {
            self.tr_gpu = x;
        }
        if let Some(x) = vstr(&v["check"]).filter(|x| ["off", "window", "side"].contains(&x.as_str())) {
            self.tr_check = x;
        }
        if let Some(x) = vstr(&v["me"]).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()) {
            self.tr_me = x;
        }
        if let Some(x) = vnum(&v["sure"]) {
            self.tr_sure = x.clamp(0.5, 0.99);
        }
        if let Some(x) = vstr(&v["voiceModel"]).filter(|x| crate::voices::MODELS.iter().any(|m| m.id == x)) {
            self.tr_voice_model = x;
        }
        if let Some(x) = vstr(&v["words"]) {
            self.tr_words = x;
        }
        if let Some(x) = vstr(&v["folder"]) {
            self.tr_folder = x;
        }
        if let Some(x) = vstr(&v["openFolder"]) {
            self.tr_open_folder = x;
        }
        if let Some(x) = vstr(&v["dbHost"]) {
            self.tr_db_host = x.trim().to_string();
        }
        if let Some(x) = vnum(&v["dbPort"]) {
            self.tr_db_port = (x as i64).clamp(1, 65535);
        }
        if let Some(x) = vstr(&v["dbName"]).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()) {
            self.tr_db_name = x;
        }
        if let Some(x) = vstr(&v["dbUser"]).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()) {
            self.tr_db_user = x;
        }
        if v["games"].is_array() {
            self.tr_games = strings(&v["games"]);
        }
        if v["notGames"].is_array() {
            self.tr_not_games = strings(&v["notGames"]);
        }
        if v["friends"].is_array() {
            self.tr_friends = strings(&v["friends"]);
        }
    }
    pub fn transcripts(&self) -> Value {
        json!({
            "on": self.tr_on, "find": self.tr_find, "language": self.tr_language,
            "auto": self.tr_auto, "check": self.tr_check, "editor": self.tr_editor, "whole": self.tr_whole, "onOpen": self.tr_open, "openFolder": self.tr_open_folder, "second": self.tr_second, "mic": self.tr_mic, "discord": self.tr_discord,
            "model": self.tr_model, "words": self.tr_words, "wordsOn": self.tr_words_on, "srt": self.tr_srt,
            "gpu": self.tr_gpu, "folder": self.tr_folder, "zip": self.tr_zip, "caption": self.tr_caption, "dropSource": self.tr_drop_source, "clearOld": self.tr_clear,
            "games": self.tr_games, "notGames": self.tr_not_games, "friends": self.tr_friends,
            "voices": self.tr_voices, "me": self.tr_me, "sure": self.tr_sure, "voiceModel": self.tr_voice_model,
            "dbHost": self.tr_db_host, "dbPort": self.tr_db_port, "dbName": self.tr_db_name, "dbUser": self.tr_db_user,
            "dbHasPass": !self.tr_db_pass.is_empty(), "server": self.tr_server,
            "dbOwner": self.tr_db_owner, "dbOwnerName": self.tr_db_owner_name,
        })
    }
    fn to_json(&self) -> Value {
        json!({
            "GameNames": self.game_names, "OutputFolder": self.output_folder, "SourceFolder": self.source_folder,
            "Replace": self.replace, "Upload": self.upload, "KeepLocal": self.keep_local, "Remux": self.remux,
            "ImmichUrl": self.immich_url, "ImmichKey": self.immich_key, "ImmichAlbum": self.immich_album,
            "View": self.view, "ThumbSize": self.thumb_size, "Shortcuts": self.shortcuts,
            "MarkerBefore": self.marker_before, "MarkerAfter": self.marker_after,
            "Volume": self.volume, "Muted": self.muted, "AutoNext": self.auto_next, "Suggest": self.suggest, "SuggestBefore": self.suggest_before,
            "LibSort": self.lib_sort, "LibFilter": self.lib_filter, "LibScroll": self.lib_scroll, "PrepBg": self.prep_bg,
            "DateOrder": self.date_order, "NameTemplate": self.name_template, "TimeZone": self.time_zone,
            "Transcripts": self.transcripts(), "TranscriptsDbPass": self.tr_db_pass,
            "TranscriptsDbOwner": self.tr_db_owner, "TranscriptsDbOwnerName": self.tr_db_owner_name,
            "TranscriptDefaults": 2, "WhisperDir": self.whisper_dir, "VoicesDir": self.voices_dir,
        })
    }
    pub fn save(&self) {
        if let Ok(t) = serde_json::to_string_pretty(&self.to_json()) {
            if let Err(e) = write_atomic(&paths().settings, t.as_bytes()) {
                log_error(&format!("couldn't save settings: {e}"));
            }
        }
    }
    pub fn remember_game(&mut self, game: &str) {
        let mut v = vec![game.to_string()];
        v.extend(
            self.game_names
                .iter()
                .filter(|g| *g != game && !g.is_empty())
                .cloned(),
        );
        v.truncate(20);
        self.game_names = v;
    }
}

/// Loads settings. The first time, settings and history are taken over from the earlier
/// PowerShell version if its files are put next to the app.
pub fn load_cfg() -> Cfg {
    let p = paths();
    if let Ok(v) = read_json(&p.settings) {
        return Cfg::from_json(&v);
    }
    let old = p.exe_dir.join("ClipCreator.settings.json");
    let c = match read_json(&old) {
        Ok(v) => Cfg::from_json(&v),
        Err(_) => Cfg::default(),
    };
    let old_hist = p.exe_dir.join("ClipCreator.history.jsonl");
    if !p.history.exists() && old_hist.is_file() {
        let _ = std::fs::copy(&old_hist, &p.history);
    }
    c.save();
    c
}

pub fn update_creds() {
    let c = lock(&st().cfg).clone();
    *lock(&st().creds) = Creds {
        url: c.immich_url.clone(),
        key: crate::platform::unprotect(&c.immich_key),
        album: c.immich_album.clone(),
    };
}

pub fn get_state() -> Value {
    let c = lock(&st().cfg).clone();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "gameNames": c.game_names, "lastGame": c.game_names.first().cloned().unwrap_or_default(),
        "outputFolder": c.output_folder, "sourceFolder": c.source_folder,
        "replace": c.replace, "upload": c.upload, "keepLocal": c.keep_local, "remux": c.remux,
        "view": c.view, "thumbSize": c.thumb_size,
        "shortcuts": c.shortcuts, "markerBefore": c.marker_before, "markerAfter": c.marker_after,
        "volume": c.volume, "muted": c.muted, "autoNext": c.auto_next, "suggest": c.suggest, "suggestBefore": c.suggest_before,
        "libSort": c.lib_sort, "libFilter": c.lib_filter, "libScroll": c.lib_scroll, "prepBg": c.prep_bg,
        "immichUrl": c.immich_url, "immichAlbum": c.immich_album, "immichHasKey": !c.immich_key.is_empty(),
        "immichConfigured": !c.immich_url.is_empty() && !c.immich_key.is_empty(),
        "toolsOk": tools_ok(),
        "dateOrder": c.date_order, "nameTemplate": c.name_template, "timeZone": c.time_zone,
        "transcripts": c.transcripts(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setup_from_before_stays_as_it_was() {
        let c = Cfg::from_json(&json!({ "Transcripts": { "auto": true, "mic": 2, "discord": 3, "me": "Sam" } }));
        assert_eq!((c.tr_on, c.tr_find, c.tr_mic, c.tr_discord), (true, false, 2, 3));
        assert_eq!((c.tr_language.as_str(), c.tr_me.as_str()), ("en", "Sam"));
        // nothing was chosen yet
        assert!(Cfg::from_json(&json!({ "Transcripts": { "mic": 0, "discord": 0 } })).tr_find);
        // new
        let mut c = Cfg::from_json(&json!({}));
        assert_eq!((c.tr_on, c.tr_find, c.tr_language.as_str(), c.tr_me.as_str()), (true, true, "auto", "Me"));
        // and what's saved comes back
        c.read_transcripts(&json!({ "on": false, "find": false, "language": "de" }));
        let c = Cfg::from_json(&c.to_json());
        assert_eq!((c.tr_on, c.tr_find, c.tr_language.as_str()), (false, false, "de"));
        let mut c = c;
        c.read_transcripts(&json!({ "language": "--help" }));
        assert_eq!(c.tr_language, "de");
    }

    #[test]
    fn transcript_server_settings_are_kept_without_exposing_the_password() {
        let mut c = Cfg::from_json(&json!({}));
        c.read_transcripts(&json!({ "dbHost": " 192.168.1.50 ", "dbPort": 5434, "dbName": "cc", "dbUser": "me" }));
        c.tr_db_pass = "cipher-text".into();
        let j = c.to_json();
        assert_eq!(j["Transcripts"]["dbHost"], "192.168.1.50");
        assert_eq!(j["Transcripts"]["dbPort"], 5434);
        assert_eq!(j["Transcripts"]["dbName"], "cc");
        assert_eq!(j["Transcripts"]["dbUser"], "me");
        assert_eq!(j["Transcripts"]["dbHasPass"], true);
        assert!(j["Transcripts"].get("dbPass").is_none());
        assert_eq!(j["TranscriptsDbPass"], "cipher-text");
        let back = Cfg::from_json(&j);
        assert_eq!((back.tr_db_host.as_str(), back.tr_db_port, back.tr_db_name.as_str(), back.tr_db_user.as_str()), ("192.168.1.50", 5434, "cc", "me"));
        assert_eq!(back.tr_db_pass, "cipher-text");
        // a missing port stays usable, and values outside the valid range are corrected
        assert_eq!(Cfg::from_json(&json!({})).tr_db_port, 5433);
        assert_eq!(Cfg::from_json(&json!({ "Transcripts": { "dbPort": 70000 } })).tr_db_port, 65535);
    }

    #[test]
    fn transcript_server_switch_and_owner_survive_a_round_trip() {
        let mut c = Cfg::from_json(&json!({ "Transcripts": { "server": true } }));
        assert!(c.tr_server);
        c.tr_db_owner = "user-id".into();
        c.tr_db_owner_name = "Sam".into();
        let j = c.to_json();
        assert_eq!(j["Transcripts"]["server"], true);
        assert_eq!(j["TranscriptsDbOwner"], "user-id");
        assert_eq!(j["TranscriptsDbOwnerName"], "Sam");
        let back = Cfg::from_json(&j);
        assert!(back.tr_server);
        assert_eq!((back.tr_db_owner.as_str(), back.tr_db_owner_name.as_str()), ("user-id", "Sam"));
        // the window's saved transcript settings cannot set or change the owner
        let mut c2 = Cfg::from_json(&j);
        c2.read_transcripts(&json!({ "server": false, "dbOwner": "someone-else" }));
        assert!(!c2.tr_server);
        assert_eq!(c2.tr_db_owner, "user-id");
    }
}
