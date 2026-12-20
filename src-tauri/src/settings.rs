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
    pub lib_sort: String,
    pub lib_filter: String,
    pub lib_scroll: f64,
    pub prep_bg: bool,
    /// Where a recording's date comes from, first to last (see naming::SOURCES).
    pub date_order: Vec<String>,
    pub name_template: String,
    /// IANA time zone, e.g. "Europe/London".
    pub time_zone: String,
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
        c
    }
    fn to_json(&self) -> Value {
        json!({
            "GameNames": self.game_names, "OutputFolder": self.output_folder, "SourceFolder": self.source_folder,
            "Replace": self.replace, "Upload": self.upload, "KeepLocal": self.keep_local, "Remux": self.remux,
            "ImmichUrl": self.immich_url, "ImmichKey": self.immich_key, "ImmichAlbum": self.immich_album,
            "View": self.view, "ThumbSize": self.thumb_size, "Shortcuts": self.shortcuts,
            "MarkerBefore": self.marker_before, "MarkerAfter": self.marker_after,
            "Volume": self.volume, "Muted": self.muted, "AutoNext": self.auto_next,
            "LibSort": self.lib_sort, "LibFilter": self.lib_filter, "LibScroll": self.lib_scroll, "PrepBg": self.prep_bg,
            "DateOrder": self.date_order, "NameTemplate": self.name_template, "TimeZone": self.time_zone,
        })
    }
    pub fn save(&self) {
        if let Ok(t) = serde_json::to_string_pretty(&self.to_json()) {
            let _ = write_atomic(&paths().settings, t.as_bytes());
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
        "gameNames": c.game_names, "lastGame": c.game_names.first().cloned().unwrap_or_default(),
        "outputFolder": c.output_folder, "sourceFolder": c.source_folder,
        "replace": c.replace, "upload": c.upload, "keepLocal": c.keep_local, "remux": c.remux,
        "view": c.view, "thumbSize": c.thumb_size,
        "shortcuts": c.shortcuts, "markerBefore": c.marker_before, "markerAfter": c.marker_after,
        "volume": c.volume, "muted": c.muted, "autoNext": c.auto_next,
        "libSort": c.lib_sort, "libFilter": c.lib_filter, "libScroll": c.lib_scroll, "prepBg": c.prep_bg,
        "immichUrl": c.immich_url, "immichAlbum": c.immich_album, "immichHasKey": !c.immich_key.is_empty(),
        "immichConfigured": !c.immich_url.is_empty() && !c.immich_key.is_empty(),
        "toolsOk": tools_ok(),
        "dateOrder": c.date_order, "nameTemplate": c.name_template, "timeZone": c.time_zone,
    })
}
