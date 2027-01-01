//! The optional Postgres transcript database on the home server.
//!
//! This first part only connects, checks the schema and applies migrations. Clip storage
//! itself is added on top of this. Nothing here runs at startup; the server is only
//! contacted when the user tests or uses the transcript server.

use std::time::Duration;

use postgres::{Client, NoTls};
use serde_json::{json, Value};

/// The newest schema this version of the app understands.
pub const LATEST_SCHEMA: i32 = 1;

struct Migration {
    version: i32,
    name: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "clips",
    sql: include_str!("../sql/0001_clips.sql"),
}];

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

fn connect(c: &DbConfig) -> Result<Client, String> {
    let mut cfg = postgres::Config::new();
    cfg.host(c.host.trim())
        .port(c.port)
        .dbname(c.database.trim())
        .user(c.user.trim())
        .password(&c.password)
        .connect_timeout(Duration::from_secs(5))
        .application_name("clip-creator");
    cfg.connect(NoTls).map_err(|e| friendly_error(&e, c))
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
            return Err(format!(
                "The database is at schema version {v}, but this version of Clip Creator only understands {LATEST_SCHEMA}. Update Clip Creator before using it."
            ));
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

/// Connect, apply any pending schema changes and describe the database.
pub fn test_and_prepare(c: &DbConfig) -> Value {
    if let Err(msg) = c.validate() {
        return json!({ "ok": false, "msg": msg });
    }
    let mut client = match connect(c) {
        Ok(c) => c,
        Err(msg) => return json!({ "ok": false, "msg": msg }),
    };
    match status(&mut client, c) {
        Ok(s) => json!({
            "ok": true,
            "msg": format!("Connected to PostgreSQL {}. Database ready at schema version {}.", s.server_version, s.schema),
            "serverVersion": s.server_version,
            "database": s.database,
            "user": s.user,
            "schemaVersion": s.schema,
        }),
        Err(msg) => json!({ "ok": false, "msg": msg }),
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
