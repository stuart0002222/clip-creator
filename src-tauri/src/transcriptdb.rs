//! The optional Postgres transcript database on the home server.
//!
//! This first part only connects, checks the schema and applies migrations. Clip storage
//! itself is added on top of this. Nothing here runs at startup; the server is only
//! contacted when the user tests or uses the transcript server.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use postgres::{Client, NoTls};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use crate::app::*;
use crate::settings::Cfg;
use crate::util::*;

/// The newest schema this version of the app understands.
pub const LATEST_SCHEMA: i32 = 2;

struct Migration {
    version: i32,
    name: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration { version: 1, name: "clips", sql: include_str!("../sql/0001_clips.sql") },
    Migration { version: 2, name: "clip_paths", sql: include_str!("../sql/0002_clip_paths.sql") },
];

#[derive(Clone, Debug)]
pub struct DbConfig {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
}

impl DbConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.host.trim().is_empty() {
            return Err("Enter the database server address first.".into());
        }
        if self.port == 0 {
            return Err("Enter a port number between 1 and 65535.".into());
        }
        if self.database.trim().is_empty() {
            return Err("Enter the database name.".into());
        }
        if self.user.trim().is_empty() {
            return Err("Enter the database user.".into());
        }
        if self.password.is_empty() {
            return Err("Enter the database password.".into());
        }
        Ok(())
    }
}

fn err_text(e: &postgres::Error) -> String {
    let mut s = e.to_string();
    let mut src = std::error::Error::source(e);
    while let Some(x) = src {
        s = x.to_string();
        src = x.source();
    }
    s
}

fn friendly_error(e: &postgres::Error, c: &DbConfig) -> String {
    if let Some(db) = e.as_db_error() {
        match db.code().code() {
            "28P01" | "28000" => return "The database rejected the username or password.".into(),
            "3D000" => return format!("The database \"{}\" does not exist. Create it first or check its name.", c.database),
            "42501" => return "The database user is not allowed to do that.".into(),
            "42P01" | "42703" => {
                // The database was replaced or its tables are missing. Let the worker prepare it again.
                SCHEMA_READY.store(false, Ordering::SeqCst);
                return "The transcript database tables are not ready yet. They will be prepared again shortly.".into();
            }
            _ => return format!("The database answered: {}", db.message()),
        }
    }
    let text = err_text(e);
    if text.to_lowercase().contains("timed out") {
        format!("The database at {}:{} didn't answer in time. Check the address, port and firewall.", c.host, c.port)
    } else {
        format!("Couldn't reach the database at {}:{}: {text}", c.host, c.port)
    }
}

fn raw_connect(c: &DbConfig) -> Result<Client, String> {
    let mut cfg = postgres::Config::new();
    cfg.host(c.host.trim())
        .port(c.port)
        .dbname(c.database.trim())
        .user(c.user.trim())
        .password(&c.password)
        .connect_timeout(Duration::from_secs(3))
        .options("-c statement_timeout=10000")
        .application_name("clip-creator");
    cfg.connect(NoTls).map_err(|e| friendly_error(&e, c))
}

/// A failed database is not retried on every probe for a few seconds. This keeps an outage from
/// adding a connect timeout to every clip, export or list refresh.
static DOWN_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);
static SCHEMA_BLOCK: Mutex<Option<String>> = Mutex::new(None);
static SCHEMA_READY: AtomicBool = AtomicBool::new(false);

fn mark_down() {
    *lock(&DOWN_UNTIL) = Some(Instant::now() + Duration::from_secs(5));
    SCHEMA_READY.store(false, Ordering::SeqCst);
}

fn connect(c: &DbConfig) -> Result<Client, String> {
    if let Some(msg) = lock(&SCHEMA_BLOCK).clone() {
        return Err(msg);
    }
    if !SCHEMA_READY.load(Ordering::SeqCst) {
        return Err("The transcript server is not ready yet. It will be checked again shortly.".into());
    }
    if let Some(until) = *lock(&DOWN_UNTIL) {
        if Instant::now() < until {
            return Err("The transcript server is unavailable. It will be tried again shortly.".into());
        }
    }
    match raw_connect(c) {
        Ok(client) => {
            *lock(&DOWN_UNTIL) = None;
            Ok(client)
        }
        Err(e) => {
            mark_down();
            Err(e)
        }
    }
}

struct Status {
    server_version: String,
    database: String,
    user: String,
    schema: i32,
}

fn prepare_schema(client: &mut Client, c: &DbConfig) -> Result<i32, String> {
    let mut tx = client.transaction().map_err(|e| friendly_error(&e, c))?;
    tx.batch_execute("SELECT pg_advisory_xact_lock(7216301)").map_err(|e| friendly_error(&e, c))?;
    tx.batch_execute("CREATE TABLE IF NOT EXISTS schema_migrations (version integer PRIMARY KEY, name text NOT NULL, applied_at timestamptz NOT NULL DEFAULT now())")
        .map_err(|e| friendly_error(&e, c))?;
    let rows = tx
        .query("SELECT version, name FROM schema_migrations ORDER BY version", &[])
        .map_err(|e| friendly_error(&e, c))?;
    let applied: Vec<(i32, String)> = rows.iter().map(|r| (r.get(0), r.get(1))).collect();
    if let Some((v, _)) = applied.last() {
        if *v > LATEST_SCHEMA {
            let msg = format!(
                "The database is at schema version {v}, but this version of Clip Creator only understands {LATEST_SCHEMA}. Update Clip Creator before using it."
            );
            *lock(&SCHEMA_BLOCK) = Some(msg.clone());
            return Err(msg);
        }
    }
    for m in MIGRATIONS {
        if applied.iter().any(|(v, _)| *v == m.version) {
            continue;
        }
        tx.batch_execute(m.sql).map_err(|e| friendly_error(&e, c))?;
        tx.execute("INSERT INTO schema_migrations (version, name) VALUES ($1, $2)", &[&m.version, &m.name])
            .map_err(|e| friendly_error(&e, c))?;
    }
    tx.commit().map_err(|e| friendly_error(&e, c))?;
    *lock(&SCHEMA_BLOCK) = None;
    Ok(LATEST_SCHEMA)
}

fn status(client: &mut Client, c: &DbConfig) -> Result<Status, String> {
    let row = client
        .query_one("SELECT current_setting('server_version'), current_database()::text, current_user::text", &[])
        .map_err(|e| friendly_error(&e, c))?;
    let schema = prepare_schema(client, c)?;
    Ok(Status {
        server_version: row.get(0),
        database: row.get(1),
        user: row.get(2),
        schema,
    })
}

/// Connect, apply any pending schema changes and describe the database. A manual test bypasses
/// the short offline cache so it always tries the real server.
pub fn test_and_prepare(c: &DbConfig) -> Value {
    if let Err(msg) = c.validate() {
        return json!({ "ok": false, "msg": msg });
    }
    let mut client = match raw_connect(c) {
        Ok(c) => c,
        Err(msg) => {
            mark_down();
            return json!({ "ok": false, "msg": msg });
        }
    };
    match status(&mut client, c) {
        Ok(s) => {
            *lock(&DOWN_UNTIL) = None;
            SCHEMA_READY.store(true, Ordering::SeqCst);
            json!({
                "ok": true,
                "msg": format!("Connected to PostgreSQL {}. Database ready at schema version {}.", s.server_version, s.schema),
                "serverVersion": s.server_version,
                "database": s.database,
                "user": s.user,
                "schemaVersion": s.schema,
            })
        }
        Err(msg) => {
            SCHEMA_READY.store(false, Ordering::SeqCst);
            json!({ "ok": false, "msg": msg })
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The clip transcript store on the server
// ---------------------------------------------------------------------------------------------

pub fn db_config(c: &Cfg) -> DbConfig {
    DbConfig {
        host: c.tr_db_host.trim().to_string(),
        port: c.tr_db_port.clamp(1, 65535) as u16,
        database: c.tr_db_name.trim().to_string(),
        user: c.tr_db_user.trim().to_string(),
        password: crate::platform::unprotect(&c.tr_db_pass),
    }
}

/// Server storage is switched on and has a server address. An owner id or password may still
/// be missing or unreadable; callers report that instead of silently using local storage.
pub fn server_on() -> bool {
    #[cfg(test)]
    {
        return false;
    }
    #[cfg(not(test))]
    {
        let c = lock(&st().cfg).clone();
        c.tr_server && !c.tr_db_host.trim().is_empty()
    }
}

/// Was a transcript server ever set up, even if it is switched off now?
pub fn configured() -> bool {
    #[cfg(test)]
    {
        return false;
    }
    #[cfg(not(test))]
    {
        let c = lock(&st().cfg).clone();
        !c.tr_db_host.trim().is_empty()
    }
}

/// The server is switched on with an owner and connection details. A missing or unreadable
/// password still counts as switched on, so the app reports the failure rather than silently
/// falling back to local storage.
pub fn active() -> Option<(DbConfig, String)> {
    // Unit tests must never touch a real server saved in the user's settings.
    #[cfg(test)]
    {
        return None;
    }
    #[cfg(not(test))]
    {
        let c = lock(&st().cfg).clone();
        if !c.tr_server || c.tr_db_owner.trim().is_empty() || c.tr_db_host.trim().is_empty() {
            return None;
        }
        let db = db_config(&c);
        Some((db, c.tr_db_owner.trim().to_string()))
    }
}

pub fn missing_owner_message() -> String {
    "The transcript server is switched on, but its Immich account owner is missing. Open Settings > Transcripts and save it again.".into()
}

#[allow(dead_code)]
#[derive(Clone)]
pub struct RemoteClip {
    pub out: String,
    pub name: String,
    pub local_path: String,
    pub duration: f64,
    pub doubts: i32,
    pub unsure: i32,
    pub line_count: i32,
    pub corrected: bool,
    pub second_opinion: bool,
    pub updated_ms: i64,
    pub checked: bool,
    pub to_check_at_ms: Option<i64>,
    pub model: String,
    pub language: String,
    pub immich_asset_id: String,
}

#[allow(dead_code)]
pub struct RemoteLine {
    pub out: String,
    pub role: String,
    pub start: f64,
    pub end: f64,
    pub speaker: String,
    pub text: String,
}

pub struct RemoteState {
    pub clips: Vec<RemoteClip>,
    pub lines: Vec<RemoteLine>,
    pub names: Vec<String>,
}

/// True when this transcript place belongs to a clip stored on the server.
/// Whole recordings stay local, including ones in older folders.
pub fn is_server_clip_out(out: &str) -> bool {
    if out.trim().is_empty() || !server_on() {
        return false;
    }
    !crate::shelf::place_is_whole(out)
}

fn active_id(tx: &mut postgres::Transaction<'_>, owner: &str, out: &str) -> Result<Option<String>, postgres::Error> {
    let row = tx.query_opt(
        "SELECT id FROM clips WHERE owner_id = $1 AND lower(out_path) = lower($2) AND deleted_at IS NULL FOR UPDATE",
        &[&owner, &out],
    )?;
    Ok(row.map(|r| r.get(0)))
}

/// Both the artifacts and the easy-to-list details of one clip. Returns None if no row exists.
pub fn clip_files(out: &str) -> Result<Option<HashMap<String, Vec<u8>>>, String> {
    if !server_on() {
        return Ok(None);
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    let row = client
        .query_opt(
            "SELECT id FROM clips WHERE owner_id = $1 AND lower(out_path) = lower($2) AND deleted_at IS NULL",
            &[&owner, &out],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    let Some(row) = row else { return Ok(None) };
    let id: String = row.get(0);
    let rows = client
        .query("SELECT tail, data FROM clip_files WHERE clip_id = $1", &[&id])
        .map_err(|e| friendly_error(&e, &db))?;
    let mut files = HashMap::new();
    for r in rows {
        files.insert(r.get::<_, String>(0), r.get::<_, Vec<u8>>(1));
    }
    Ok(Some(files))
}

pub fn read_clip_file(out: &str, tail: &str) -> Result<Option<Vec<u8>>, String> {
    if !server_on() {
        return Ok(None);
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    let row = client
        .query_opt(
            "SELECT f.data FROM clips c JOIN clip_files f ON f.clip_id = c.id WHERE c.owner_id = $1 AND lower(c.out_path) = lower($2) AND c.deleted_at IS NULL AND f.tail = $3",
            &[&owner, &out, &tail],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    Ok(row.map(|r| r.get(0)))
}

pub fn has_clip_file(out: &str, tail: &str) -> Result<bool, String> {
    if !server_on() {
        return Ok(false);
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    let row = client
        .query_opt(
            "SELECT 1 FROM clips c JOIN clip_files f ON f.clip_id = c.id WHERE c.owner_id = $1 AND lower(c.out_path) = lower($2) AND c.deleted_at IS NULL AND f.tail = $3 LIMIT 1",
            &[&owner, &out, &tail],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    Ok(row.is_some())
}

/// Is there an active row for this clip on the server?
pub fn clip_exists(out: &str) -> Result<bool, String> {
    if !server_on() {
        return Ok(false);
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    let row = client
        .query_opt(
            "SELECT 1 FROM clips WHERE owner_id = $1 AND lower(out_path) = lower($2) AND deleted_at IS NULL LIMIT 1",
            &[&owner, &out],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    Ok(row.is_some())
}

pub fn has_any_clip_files(out: &str) -> Result<bool, String> {
    if !server_on() {
        return Ok(false);
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    let row = client
        .query_opt(
            "SELECT 1 FROM clips c JOIN clip_files f ON f.clip_id = c.id WHERE c.owner_id = $1 AND lower(c.out_path) = lower($2) AND c.deleted_at IS NULL LIMIT 1",
            &[&owner, &out],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    Ok(row.is_some())
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

fn main_meta(files: &HashMap<String, Vec<u8>>) -> (String, String) {
    for role in crate::transcribe::ROLES {
        if let Some(b) = files.get(&format!("{role}.json")) {
            if let Ok(v) = serde_json::from_slice::<Value>(b) {
                let model = v["model"].as_str().unwrap_or("").to_string();
                let language = v["language"].as_str().unwrap_or("").to_string();
                if !model.is_empty() || !language.is_empty() {
                    return (model, language);
                }
            }
        }
    }
    (String::new(), String::new())
}

/// Write every artifact, line and summary of one clip to the server. True when the clip was new.
pub fn save_clip_files(out: &str, files: &HashMap<String, Vec<u8>>) -> Result<bool, String> {
    let Some((db, owner)) = active() else {
        return Err("The transcript server is switched off".into());
    };
    let mut client = connect(&db)?;
    let mut tx = client.transaction().map_err(|e| friendly_error(&e, &db))?;
    let gist = crate::checker::digest(files, true);
    let (model, language) = main_meta(files);
    let name = gist.as_ref().map(|g| g.clip.trim().to_string()).unwrap_or_default();
    let duration = gist.as_ref().map_or(0.0, |g| g.duration);
    let doubts = gist.as_ref().map_or(0, |g| g.doubts as i32);
    let unsure = gist.as_ref().map_or(0, |g| g.unsure as i32);
    let line_count = gist.as_ref().map_or(0, |g| g.lines.len() as i32);
    let corrected = gist.as_ref().is_some_and(|g| g.corrected);
    let second = files.keys().any(|k| k.ends_with(".parakeet.json"));
    let fallback = file_name(out);
    let (clip_id, was_new) = match active_id(&mut tx, &owner, out).map_err(|e| friendly_error(&e, &db))? {
        Some(id) => {
            tx.execute(
                "UPDATE clips SET name = CASE WHEN $2 <> '' THEN $2 ELSE name END, duration = $3, doubts = $4, unsure = $5, line_count = $6, corrected = $7, second_opinion = $8, transcript_model = $9, transcript_language = $10, revision = revision + 1, updated_at = now() WHERE id = $1",
                &[&id, &name, &duration, &doubts, &unsure, &line_count, &corrected, &second, &model, &language],
            )
            .map_err(|e| friendly_error(&e, &db))?;
            (id, false)
        }
        None => {
            let insert_name = if name.is_empty() { &fallback } else { &name };
            let row = tx
                .query_one(
                    "INSERT INTO clips (owner_id, name, out_path, duration, doubts, unsure, line_count, corrected, second_opinion, transcript_model, transcript_language) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING id",
                    &[&owner, insert_name, &out, &duration, &doubts, &unsure, &line_count, &corrected, &second, &model, &language],
                )
                .map_err(|e| friendly_error(&e, &db))?;
            (row.get(0), true)
        }
    };
    tx.execute("DELETE FROM clip_files WHERE clip_id = $1", &[&clip_id]).map_err(|e| friendly_error(&e, &db))?;
    for (tail, data) in files {
        let hash = sha256_hex(data);
        tx.execute(
            "INSERT INTO clip_files (clip_id, tail, data, sha256) VALUES ($1, $2, $3, $4)",
            &[&clip_id, tail, &data.as_slice(), &hash],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    }
    tx.execute("DELETE FROM clip_lines WHERE clip_id = $1", &[&clip_id]).map_err(|e| friendly_error(&e, &db))?;
    if let Some(g) = &gist {
        for (i, line) in g.lines.iter().enumerate() {
            let role: &str = line.role;
            let n = i as i32;
            tx.execute(
                "INSERT INTO clip_lines (clip_id, role, line_no, start_sec, end_sec, speaker, text) VALUES ($1, $2, $3, $4, $5, $6, $7)",
                &[&clip_id, &role, &n, &line.start, &line.end, &line.speaker, &line.text],
            )
            .map_err(|e| friendly_error(&e, &db))?;
        }
    }
    tx.commit().map_err(|e| friendly_error(&e, &db))?;
    Ok(was_new)
}

pub fn remote_state(include_lines: bool) -> Result<Option<RemoteState>, String> {
    if !server_on() {
        return Ok(None);
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    let rows = client
        .query(
            "SELECT out_path, name, local_path, duration, doubts, unsure, line_count, corrected, second_opinion, (extract(epoch from updated_at) * 1000)::bigint, checked_at IS NOT NULL, (extract(epoch from to_check_at) * 1000)::bigint, transcript_model, transcript_language, immich_asset_id FROM clips WHERE owner_id = $1 AND deleted_at IS NULL ORDER BY updated_at DESC",
            &[&owner],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    let mut clips = Vec::with_capacity(rows.len());
    for r in &rows {
        clips.push(RemoteClip {
            out: r.get(0),
            name: r.get(1),
            local_path: r.get(2),
            duration: r.get(3),
            doubts: r.get(4),
            unsure: r.get(5),
            line_count: r.get(6),
            corrected: r.get(7),
            second_opinion: r.get(8),
            updated_ms: r.get(9),
            checked: r.get(10),
            to_check_at_ms: r.get(11),
            model: r.get(12),
            language: r.get(13),
            immich_asset_id: r.get(14),
        });
    }
    let (lines, names) = if include_lines {
        let lrows = client
            .query(
                "SELECT c.out_path, l.role, l.start_sec, l.end_sec, l.speaker, l.text FROM clip_lines l JOIN clips c ON c.id = l.clip_id WHERE c.owner_id = $1 AND c.deleted_at IS NULL ORDER BY c.out_path, l.start_sec",
                &[&owner],
            )
            .map_err(|e| friendly_error(&e, &db))?;
        let mut lines = Vec::with_capacity(lrows.len());
        let mut names: HashSet<String> = HashSet::new();
        for r in &lrows {
            let role: String = r.get(1);
            let speaker: String = r.get(4);
            if role == crate::transcribe::ROLES[1] && !speaker.is_empty() {
                names.insert(speaker.clone());
            }
            lines.push(RemoteLine { out: r.get(0), role, start: r.get(2), end: r.get(3), speaker, text: r.get(5) });
        }
        let mut names: Vec<String> = names.into_iter().collect();
        names.sort();
        (lines, names)
    } else {
        // The list only needs speaker names, not every line. Loading all lines on every poll was
        // expensive for large libraries.
        let nrows = client
            .query(
                "SELECT DISTINCT l.speaker FROM clip_lines l JOIN clips c ON c.id = l.clip_id WHERE c.owner_id = $1 AND c.deleted_at IS NULL AND l.role = $2 AND l.speaker <> '' ORDER BY l.speaker",
                &[&owner, &crate::transcribe::ROLES[1]],
            )
            .map_err(|e| friendly_error(&e, &db))?;
        (Vec::new(), nrows.iter().map(|r| r.get::<_, String>(0)).collect())
    };
    Ok(Some(RemoteState { clips, lines, names }))
}

pub fn mark_clips(outs: &[String], checked: bool) -> Result<(), String> {
    if !server_on() {
        return Ok(());
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    let mut tx = client.transaction().map_err(|e| friendly_error(&e, &db))?;
    for out in outs {
        let Some(id) = active_id(&mut tx, &owner, out).map_err(|e| friendly_error(&e, &db))? else { continue };
        if checked {
            tx.execute("UPDATE clips SET checked_at = now(), to_check_at = NULL WHERE id = $1", &[&id])
                .map_err(|e| friendly_error(&e, &db))?;
        } else {
            tx.execute("UPDATE clips SET checked_at = NULL, to_check_at = now() WHERE id = $1", &[&id])
                .map_err(|e| friendly_error(&e, &db))?;
        }
    }
    tx.commit().map_err(|e| friendly_error(&e, &db))?;
    Ok(())
}

/// Make the server's checked state match local marks without moving an existing To check
/// position or refreshing an existing checked time.
pub fn sync_clip_mark(out: &str, checked: bool, to_check: bool) -> Result<(), String> {
    if !server_on() {
        return Ok(());
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    let mut tx = client.transaction().map_err(|e| friendly_error(&e, &db))?;
    if let Some(id) = active_id(&mut tx, &owner, out).map_err(|e| friendly_error(&e, &db))? {
        if checked {
            tx.execute(
                "UPDATE clips SET checked_at = COALESCE(checked_at, now()), to_check_at = NULL WHERE id = $1 AND (checked_at IS NULL OR to_check_at IS NOT NULL)",
                &[&id],
            )
            .map_err(|e| friendly_error(&e, &db))?;
        } else if to_check {
            tx.execute(
                "UPDATE clips SET checked_at = NULL, to_check_at = COALESCE(to_check_at, now()) WHERE id = $1 AND (checked_at IS NOT NULL OR to_check_at IS NULL)",
                &[&id],
            )
            .map_err(|e| friendly_error(&e, &db))?;
        }
    }
    tx.commit().map_err(|e| friendly_error(&e, &db))?;
    Ok(())
}

pub fn waiting_count() -> Result<usize, String> {
    if !server_on() {
        return Ok(0);
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    let row = client
        .query_one(
            "SELECT count(*) FROM clips WHERE owner_id = $1 AND deleted_at IS NULL AND to_check_at IS NOT NULL",
            &[&owner],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    let n: i64 = row.get(0);
    Ok(n.max(0) as usize)
}

pub fn clip_checked(out: &str) -> Result<Option<bool>, String> {
    if !server_on() {
        return Ok(None);
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    let row = client
        .query_opt(
            "SELECT checked_at IS NOT NULL FROM clips WHERE owner_id = $1 AND lower(out_path) = lower($2) AND deleted_at IS NULL",
            &[&owner, &out],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    Ok(row.map(|r| r.get(0)))
}

/// True if a row was deleted.
pub fn delete_clip(out: &str) -> Result<bool, String> {
    if !server_on() {
        return Ok(false);
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    let mut tx = client.transaction().map_err(|e| friendly_error(&e, &db))?;
    let Some(id) = active_id(&mut tx, &owner, out).map_err(|e| friendly_error(&e, &db))? else {
        tx.commit().map_err(|e| friendly_error(&e, &db))?;
        return Ok(false);
    };
    tx.execute("UPDATE clips SET deleted_at = now(), updated_at = now() WHERE id = $1", &[&id])
        .map_err(|e| friendly_error(&e, &db))?;
    tx.commit().map_err(|e| friendly_error(&e, &db))?;
    Ok(true)
}

/// Undo a soft delete. True if a deleted row was put back.
pub fn restore_clip(out: &str) -> Result<bool, String> {
    if !server_on() {
        return Ok(false);
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    let mut tx = client.transaction().map_err(|e| friendly_error(&e, &db))?;
    let active = tx
        .query_opt(
            "SELECT id FROM clips WHERE owner_id = $1 AND lower(out_path) = lower($2) AND deleted_at IS NULL LIMIT 1",
            &[&owner, &out],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    if active.is_some() {
        tx.commit().map_err(|e| friendly_error(&e, &db))?;
        return Ok(true);
    }
    let row = tx
        .query_opt(
            "SELECT id FROM clips WHERE owner_id = $1 AND lower(out_path) = lower($2) AND deleted_at IS NOT NULL ORDER BY deleted_at DESC LIMIT 1 FOR UPDATE",
            &[&owner, &out],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    let Some(row) = row else {
        tx.commit().map_err(|e| friendly_error(&e, &db))?;
        return Ok(false);
    };
    let id: String = row.get(0);
    tx.execute("UPDATE clips SET deleted_at = NULL, updated_at = now() WHERE id = $1", &[&id])
        .map_err(|e| friendly_error(&e, &db))?;
    tx.commit().map_err(|e| friendly_error(&e, &db))?;
    Ok(true)
}

pub fn ensure_editing() -> Result<(), String> {
    if !server_on() {
        return Ok(());
    }
    let Some((db, _)) = active() else {
        return Err(missing_owner_message());
    };
    if !SCHEMA_READY.load(Ordering::SeqCst) {
        let out = test_and_prepare(&db);
        if out["ok"].as_bool() != Some(true) {
            return Err(format!(
                "The transcript server can't be reached, so clip transcripts can't be changed right now. {}",
                out["msg"].as_str().unwrap_or("")
            ));
        }
    }
    let mut client = connect(&db)
        .map_err(|e| format!("The transcript server can't be reached, so clip transcripts can't be changed right now. {e}"))?;
    match client.query_opt("SELECT 1 FROM schema_migrations LIMIT 1", &[]) {
        Ok(_) => Ok(()),
        Err(e) => {
            SCHEMA_READY.store(false, Ordering::SeqCst);
            let fallback = friendly_error(&e, &db);
            let out = test_and_prepare(&db);
            if out["ok"].as_bool() == Some(true) {
                Ok(())
            } else {
                let msg = out["msg"].as_str().unwrap_or(&fallback);
                Err(format!("The transcript server can't be reached, so clip transcripts can't be changed right now. {msg}"))
            }
        }
    }
}

pub fn set_clip_video(out: &str, clip: &str) -> Result<(), String> {
    if !server_on() || clip.trim().is_empty() {
        return Ok(());
    }
    let Some((db, owner)) = active() else { return Err(missing_owner_message()) };
    let mut client = connect(&db)?;
    client
        .execute(
            "UPDATE clips SET local_path = $3, updated_at = now() WHERE owner_id = $1 AND lower(out_path) = lower($2) AND deleted_at IS NULL",
            &[&owner, &out, &clip],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    Ok(())
}

pub fn video_for_out(out: &str) -> Option<String> {
    let (db, owner) = active()?;
    let mut client = connect(&db).ok()?;
    let row = client
        .query_opt(
            "SELECT local_path FROM clips WHERE owner_id = $1 AND lower(out_path) = lower($2) AND deleted_at IS NULL",
            &[&owner, &out],
        )
        .ok()??;
    let path: String = row.get(0);
    (!path.is_empty()).then_some(path)
}

pub fn out_for_clip_result(clip: &str) -> Result<Option<String>, String> {
    if !server_on() {
        return Ok(None);
    }
    let Some((db, owner)) = active() else {
        return Err(missing_owner_message());
    };
    let mut client = connect(&db)?;
    let row = client
        .query_opt(
            "SELECT out_path FROM clips WHERE owner_id = $1 AND lower(local_path) = lower($2) AND deleted_at IS NULL LIMIT 1",
            &[&owner, &clip],
        )
        .map_err(|e| friendly_error(&e, &db))?;
    Ok(row.map(|r| r.get::<_, String>(0)).filter(|o| !o.is_empty()))
}

/// Put the server's files back on the PC when a mirror was cleared. A local copy is left alone.
pub fn ensure_mirror(out: &str) -> Result<bool, String> {
    if !is_server_clip_out(out) {
        return Ok(false);
    }
    if !crate::store::gather_local(out).is_empty() {
        return Ok(true);
    }
    if active().is_none() {
        return Err(missing_owner_message());
    }
    let files = clip_files(out)
        .map_err(|e| format!("This transcript isn't stored on this PC and the transcript server couldn't be reached. {e}"))?
        .unwrap_or_default();
    if files.is_empty() {
        return Ok(false);
    }
    crate::store::write_fresh_mirror(out, &files)?;
    Ok(true)
}

// ---------------------------------------------------------------------------------------------
// Writes waiting for the server
// ---------------------------------------------------------------------------------------------

pub type Changes = HashMap<String, Option<Vec<u8>>>;

#[derive(Clone)]
pub struct PendingClip {
    pub out: String,
    pub owner: String,
    pub rev: u64,
    pub changes: Changes,
}

#[derive(Default, Clone)]
struct PendingState {
    clips: HashMap<String, PendingClip>,
    legacy: Vec<String>,
}

pub enum PendingEntry {
    Changes(PendingClip),
    Legacy,
}

static PENDING: Mutex<Option<PendingState>> = Mutex::new(None);

fn pending_file() -> PathBuf {
    paths().transcripts.with_file_name("ClipCreator.db-pending.json")
}

fn decode_changes(v: &Value) -> Changes {
    let mut out = Changes::new();
    if let Some(map) = v.as_object() {
        for (tail, data) in map {
            if data.is_null() {
                out.insert(tail.clone(), None);
            } else if let Some(d) = data.as_str() {
                if let Ok(bytes) = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, d) {
                    out.insert(tail.clone(), Some(bytes));
                }
            }
        }
    }
    out
}

fn encode_changes(changes: &Changes) -> Value {
    let mut map = serde_json::Map::new();
    for (tail, data) in changes {
        let v = match data {
            Some(b) => json!(base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b)),
            None => Value::Null,
        };
        map.insert(tail.clone(), v);
    }
    Value::Object(map)
}

fn read_pending_file() -> PendingState {
    let v = read_json(&pending_file()).unwrap_or(Value::Null);
    let mut state = PendingState::default();
    if let Some(map) = v["clips"].as_object() {
        for (k, entry) in map {
            let out = entry["out"].as_str().unwrap_or(k).to_string();
            let owner = entry["owner"].as_str().unwrap_or("").to_string();
            let rev = entry["rev"].as_u64().unwrap_or(1).max(1);
            let changes = decode_changes(&entry["changes"]);
            state.clips.insert(out.to_lowercase(), PendingClip { out, owner, rev, changes });
        }
    }
    // Entries from before changes were stored separately. They uploaded the complete local mirror.
    for x in arr(&v["outs"]) {
        if let Some(out) = x.as_str() {
            if !state.clips.contains_key(&out.to_lowercase()) && !state.legacy.iter().any(|o| o.eq_ignore_ascii_case(out)) {
                state.legacy.push(out.to_string());
            }
        }
    }
    state
}

fn write_pending_file(state: &PendingState) {
    let mut clips = serde_json::Map::new();
    for (k, p) in &state.clips {
        clips.insert(k.clone(), json!({ "out": p.out, "owner": p.owner, "rev": p.rev, "changes": encode_changes(&p.changes) }));
    }
    let v = json!({ "clips": clips, "outs": state.legacy });
    let _ = write_atomic(&pending_file(), v.to_string().as_bytes());
}

fn pending_state() -> PendingState {
    let mut g = lock(&PENDING);
    if g.is_none() {
        *g = Some(read_pending_file());
    }
    g.as_ref().cloned().unwrap_or_default()
}

fn update_pending<R>(f: impl FnOnce(&mut PendingState) -> R) -> R {
    let mut g = lock(&PENDING);
    if g.is_none() {
        *g = Some(read_pending_file());
    }
    let mut state = g.take().unwrap_or_default();
    let r = f(&mut state);
    write_pending_file(&state);
    *g = Some(state);
    r
}

fn find_entry(state: &PendingState, out: &str) -> Option<PendingEntry> {
    if let Some(p) = state.clips.get(&out.to_lowercase()) {
        return Some(PendingEntry::Changes(p.clone()));
    }
    if state.legacy.iter().any(|o| o.eq_ignore_ascii_case(out)) {
        return Some(PendingEntry::Legacy);
    }
    None
}

pub fn pending_entry(out: &str) -> Option<PendingEntry> {
    find_entry(&pending_state(), out)
}

pub fn pending_count() -> usize {
    let s = pending_state();
    s.clips.len() + s.legacy.len()
}

/// Remember only what changed while the server was away. The rest of the clip comes from the
/// database when it returns, so a missing or partial local mirror cannot erase other files.
pub fn record_pending_changes(out: &str, changes: &[(&str, Option<&[u8]>)]) {
    let owner = active().map(|(_, o)| o).unwrap_or_default();
    update_pending(|state| {
        if state.legacy.iter().any(|o| o.eq_ignore_ascii_case(out)) {
            return; // the old format already uploads the complete local mirror
        }
        let key = out.to_lowercase();
        let p = state.clips.entry(key).or_insert_with(|| PendingClip {
            out: out.to_string(),
            owner: owner.clone(),
            rev: 1,
            changes: Changes::new(),
        });
        p.out = out.to_string();
        if p.owner.is_empty() {
            p.owner = owner.clone();
        }
        p.rev = p.rev.saturating_add(1);
        for (tail, data) in changes {
            p.changes.insert((*tail).to_string(), data.map(|b| b.to_vec()));
        }
    });
}

pub fn clear_pending(out: &str) {
    update_pending(|state| {
        state.clips.remove(&out.to_lowercase());
        state.legacy.retain(|o| !o.eq_ignore_ascii_case(out));
    });
}

pub fn clear_pending_rev(out: &str, rev: u64) {
    update_pending(|state| {
        let key = out.to_lowercase();
        if state.clips.get(&key).is_some_and(|p| p.rev == rev) {
            state.clips.remove(&key);
        }
        state.legacy.retain(|o| !o.eq_ignore_ascii_case(out));
    });
}

fn apply_changes(base: &mut HashMap<String, Vec<u8>>, changes: &Changes) {
    for (tail, data) in changes {
        match data {
            Some(b) => {
                base.insert(tail.clone(), b.clone());
            }
            None => {
                base.remove(tail);
            }
        }
    }
}

/// Upload saved pending clips. Entries that fail stay queued for next time.
pub fn flush_pending() {
    if active().is_none() || !SCHEMA_READY.load(Ordering::SeqCst) {
        return;
    }
    let state = pending_state();
    let Some((_, owner)) = active() else { return };
    let mut outs: Vec<String> = state.clips.values().map(|p| p.out.clone()).collect();
    outs.extend(state.legacy.iter().cloned());
    for out in outs {
        if stopping() {
            return;
        }
        if active().is_none() {
            return;
        }
        let entry = find_entry(&state, &out);
        let pending_rev = match &entry {
            Some(PendingEntry::Changes(p)) => Some(p.rev),
            _ => None,
        };
        let _files = lock(&crate::checker::FILES);
        let result = match &entry {
            Some(PendingEntry::Changes(p)) => {
                if !p.owner.is_empty() && p.owner != owner {
                    continue; // waiting for its own Immich account
                }
                match clip_files(&out) {
                    Ok(files) => {
                        let mut base = files.unwrap_or_default();
                        apply_changes(&mut base, &p.changes);
                        if base.is_empty() {
                            Err("no transcript files were stored for this clip".to_string())
                        } else {
                            save_clip_files(&out, &base).map(|_| ())
                        }
                    }
                    Err(e) => Err(e),
                }
            }
            Some(PendingEntry::Legacy) => {
                let files = crate::store::gather_local(&out);
                if files.is_empty() {
                    Err("the pending transcript files are missing from this PC".to_string())
                } else {
                    save_clip_files(&out, &files).map(|_| ())
                }
            }
            None => Ok(()),
        };
        match result {
            Ok(()) => {
                if let Some(rev) = pending_rev {
                    clear_pending_rev(&out, rev);
                } else {
                    clear_pending(&out);
                }
                crate::said::sync_mark_from_local(&out);
            }
            Err(e) => {
                log_error(&format!("transcript pending upload for {out} failed: {e}"));
            }
        }
    }
}

pub fn sync_worker() {
    while !stopping() {
        // If the server was replaced, emptied or missed at startup, prepare it as soon as it is back.
        if let Some((db, _)) = active() {
            if !SCHEMA_READY.load(Ordering::SeqCst) {
                let _ = test_and_prepare(&db);
            }
        }
        if pending_count() > 0 {
            flush_pending();
        }
        for _ in 0..40 {
            if stopping() {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> DbConfig {
        DbConfig { host: "127.0.0.1".into(), port: 5433, database: "clipcreator".into(), user: "clipcreator".into(), password: "x".into() }
    }

    #[test]
    fn migrations_are_in_order_and_end_at_the_latest_schema() {
        let mut expected = 1;
        for m in MIGRATIONS {
            assert_eq!(m.version, expected);
            assert!(!m.name.is_empty() && !m.sql.trim().is_empty());
            expected += 1;
        }
        assert_eq!(LATEST_SCHEMA, MIGRATIONS.last().unwrap().version);
    }

    #[test]
    fn pending_changes_are_deltas_over_the_server_copy() {
        let base = HashMap::from([
            ("mic.json".to_string(), b"old mic".to_vec()),
            ("discord.json".to_string(), b"old discord".to_vec()),
            ("mic.original.json".to_string(), b"kept mic".to_vec()),
            ("mic.parakeet.json".to_string(), b"parakeet".to_vec()),
        ]);
        let changes = Changes::from([
            ("discord.json".to_string(), Some(b"new discord".to_vec())),
            ("mic.original.json".to_string(), None),
        ]);
        let round = decode_changes(&encode_changes(&changes));
        assert_eq!(round.len(), 2);
        assert_eq!(round.get("discord.json").and_then(|x| x.as_deref()), Some(&b"new discord"[..]));
        assert!(matches!(round.get("mic.original.json"), Some(None)));
        let mut after = base;
        apply_changes(&mut after, &round);
        assert_eq!(after.get("mic.json").map(Vec::as_slice), Some(&b"old mic"[..]));
        assert_eq!(after.get("discord.json").map(Vec::as_slice), Some(&b"new discord"[..]));
        assert_eq!(after.get("mic.parakeet.json").map(Vec::as_slice), Some(&b"parakeet"[..]));
        assert!(!after.contains_key("mic.original.json"));
    }

    #[test]
    fn connection_details_are_checked_before_connecting() {
        assert!(cfg().validate().is_ok());
        let changes: Vec<(Box<dyn Fn(&mut DbConfig)>, &str)> = vec![
            (Box::new(|c: &mut DbConfig| c.host.clear()), "server address"),
            (Box::new(|c: &mut DbConfig| c.port = 0), "port"),
            (Box::new(|c: &mut DbConfig| c.database.clear()), "database name"),
            (Box::new(|c: &mut DbConfig| c.user.clear()), "database user"),
            (Box::new(|c: &mut DbConfig| c.password.clear()), "password"),
        ];
        for (change, hint) in changes {
            let mut c = cfg();
            change(&mut c);
            assert!(c.validate().unwrap_err().contains(hint));
        }
    }
}
