//! SQLite storage with embedded, versioned migrations (`PRAGMA user_version`).

use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::Value;

use crate::error::Result;
use crate::types::{Channel, Media, MediaRef, Post, PostStatus, SendFrom};

/// Each entry moves the schema up one version. Never edit a shipped entry.
pub(crate) const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE channels (
    id              TEXT PRIMARY KEY,
    provider        TEXT NOT NULL,
    external_id     TEXT NOT NULL,
    name            TEXT NOT NULL,
    username        TEXT,
    avatar_url      TEXT,
    disabled        INTEGER NOT NULL DEFAULT 0,
    needs_reconnect INTEGER NOT NULL DEFAULT 0,
    created_at      TEXT NOT NULL,
    UNIQUE (provider, external_id)
);

CREATE TABLE media (
    id         TEXT PRIMARY KEY,
    path       TEXT NOT NULL,
    mime       TEXT NOT NULL,
    size       INTEGER NOT NULL,
    width      INTEGER,
    height     INTEGER,
    alt        TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE posts (
    id            TEXT PRIMARY KEY,
    group_id      TEXT NOT NULL,
    channel_id    TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    parent_id     TEXT REFERENCES posts(id) ON DELETE CASCADE,
    thread_index  INTEGER NOT NULL DEFAULT 0,
    delay_minutes INTEGER NOT NULL DEFAULT 0,
    content       TEXT NOT NULL,
    media         TEXT NOT NULL DEFAULT '[]',
    settings      TEXT NOT NULL DEFAULT '{}',
    status        TEXT NOT NULL,
    publish_at    TEXT,
    published_at  TEXT,
    release_id    TEXT,
    release_url   TEXT,
    release_meta  TEXT,
    error         TEXT,
    send_from     TEXT NOT NULL DEFAULT 'this_computer',
    attempts      INTEGER NOT NULL DEFAULT 0,
    retry_at      TEXT,
    late_ok       INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);
CREATE INDEX posts_due ON posts(status, publish_at);
CREATE INDEX posts_parent ON posts(parent_id);
CREATE INDEX posts_group ON posts(group_id);

-- One row per publish attempt: the scheduler's audit log.
CREATE TABLE jobs (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    post_id     TEXT NOT NULL,
    attempt     INTEGER NOT NULL,
    started_at  TEXT NOT NULL,
    finished_at TEXT,
    outcome     TEXT,
    message     TEXT
);
CREATE INDEX jobs_post ON jobs(post_id);

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#,
    r#"
-- Asynchronous publishing: the platform accepted the post and is processing
-- it. `pending_data` is the provider's opaque state; the post stays
-- `publishing` and is polled until `pending_checks` reaches the cap.
ALTER TABLE posts ADD COLUMN pending_data TEXT;
ALTER TABLE posts ADD COLUMN pending_checks INTEGER NOT NULL DEFAULT 0;
ALTER TABLE posts ADD COLUMN pending_errors INTEGER NOT NULL DEFAULT 0;
ALTER TABLE posts ADD COLUMN pending_next_at TEXT;
-- Platform-side scheduling: when to hand the post to the platform, and
-- whether it has been (it then stays `scheduled` until its time).
ALTER TABLE posts ADD COLUMN handoff_at TEXT;
ALTER TABLE posts ADD COLUMN handed_off INTEGER NOT NULL DEFAULT 0;
CREATE INDEX posts_pending ON posts(status, pending_next_at);

-- Objects uploaded to the user's bucket, deleted once the post is final.
CREATE TABLE hosted_media (
    key        TEXT PRIMARY KEY,
    post_id    TEXT NOT NULL,
    created_at TEXT NOT NULL
);
"#,
    r#"
-- Pending posts are checked on a ramp (2, 3, 5 ... seconds, then the
-- interval). `pending_waited_ms` is the waiting scheduled so far, measured
-- against the time budget; a restart does not add to it. Posts already
-- pending were checked every 20 seconds.
ALTER TABLE posts ADD COLUMN pending_waited_ms INTEGER NOT NULL DEFAULT 0;
UPDATE posts SET pending_waited_ms = (pending_checks + 1) * 20000
 WHERE pending_data IS NOT NULL;
"#,
    CHANNEL_ORGANIZATION,
];

/// Migration 4: channel organization (`channel_org.rs`). Self-contained:
/// it only adds a table and nullable columns to `channels`, so it can be
/// renumbered when merged with other migrations.
pub(crate) const CHANNEL_ORGANIZATION: &str = r#"
-- Customer groups (Postiz "customers"): named groups of channels.
CREATE TABLE customers (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    created_at TEXT NOT NULL
);
-- A local name and picture, kept apart from the platform's own (`name`,
-- `avatar_url`), which reconnecting refreshes. NULL: use the platform's.
ALTER TABLE channels ADD COLUMN custom_name TEXT;
ALTER TABLE channels ADD COLUMN custom_picture TEXT;
-- Preferred posting times: JSON array of minutes after local midnight.
-- NULL: the defaults (`channel_org::DEFAULT_TIME_SLOTS`).
ALTER TABLE channels ADD COLUMN time_slots TEXT;
ALTER TABLE channels ADD COLUMN customer_id TEXT REFERENCES customers(id) ON DELETE SET NULL;
"#;

pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    migrate(&conn)?;
    Ok(conn)
}

pub fn migrate(conn: &Connection) -> Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}

pub fn schema_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// Fixed-width RFC 3339 so stored times sort as text.
pub fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn parse_ts(s: &str) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
        })
}

fn opt_ts(s: Option<String>) -> rusqlite::Result<Option<DateTime<Utc>>> {
    s.as_deref().map(parse_ts).transpose()
}

/// `name` and `avatar_url` are what to show: the local ones when set, else
/// the platform's (see `channel_org.rs`).
pub const CHANNEL_COLS: &str = "id, provider, COALESCE(custom_name, name), username, \
     COALESCE(custom_picture, avatar_url), disabled, needs_reconnect, created_at, \
     name, custom_name, avatar_url, custom_picture IS NOT NULL, customer_id, time_slots";

pub fn channel_row(r: &Row) -> rusqlite::Result<Channel> {
    Ok(Channel {
        id: r.get(0)?,
        provider: r.get(1)?,
        name: r.get(2)?,
        username: r.get(3)?,
        avatar_url: r.get(4)?,
        disabled: r.get(5)?,
        needs_reconnect: r.get(6)?,
        created_at: parse_ts(&r.get::<_, String>(7)?)?,
        platform_name: r.get(8)?,
        custom_name: r.get(9)?,
        platform_avatar_url: r.get(10)?,
        custom_picture: r.get(11)?,
        customer_id: r.get(12)?,
        time_slots: crate::channel_org::parse_time_slots(
            r.get::<_, Option<String>>(13)?.as_deref(),
        ),
    })
}

pub const MEDIA_COLS: &str = "id, path, mime, size, width, height, alt, created_at";

pub fn media_row(r: &Row) -> rusqlite::Result<Media> {
    Ok(Media {
        id: r.get(0)?,
        path: r.get(1)?,
        mime: r.get(2)?,
        size: r.get::<_, i64>(3)? as u64,
        width: r.get(4)?,
        height: r.get(5)?,
        alt: r.get(6)?,
        created_at: parse_ts(&r.get::<_, String>(7)?)?,
    })
}

pub const POST_COLS: &str = "id, group_id, channel_id, parent_id, content, media, settings, status, \
     publish_at, published_at, release_url, error, send_from, created_at, updated_at, delay_minutes";

pub fn post_row(r: &Row) -> rusqlite::Result<Post> {
    let media: String = r.get(5)?;
    let settings: String = r.get(6)?;
    let status: String = r.get(7)?;
    Ok(Post {
        id: r.get(0)?,
        group_id: r.get(1)?,
        channel_id: r.get(2)?,
        parent_id: r.get(3)?,
        content: r.get(4)?,
        media: serde_json::from_str::<Vec<MediaRef>>(&media).unwrap_or_default(),
        settings: serde_json::from_str::<Value>(&settings)
            .unwrap_or(Value::Object(Default::default())),
        status: PostStatus::parse(&status).unwrap_or(PostStatus::Failed),
        publish_at: opt_ts(r.get(8)?)?,
        published_at: opt_ts(r.get(9)?)?,
        release_url: r.get(10)?,
        error: r.get(11)?,
        send_from: SendFrom::parse(&r.get::<_, String>(12)?),
        created_at: parse_ts(&r.get::<_, String>(13)?)?,
        updated_at: parse_ts(&r.get::<_, String>(14)?)?,
        delay_minutes: r.get::<_, i64>(15)?.max(0) as u32,
    })
}

pub fn get_post(conn: &Connection, id: &str) -> Result<Option<Post>> {
    Ok(conn
        .query_row(
            &format!("SELECT {POST_COLS} FROM posts WHERE id = ?1"),
            params![id],
            post_row,
        )
        .optional()?)
}

pub fn get_setting(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn delete_setting(conn: &Connection, key: &str) -> Result<()> {
    conn.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
    Ok(())
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO settings(key, value) VALUES (?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_apply_once() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.db");
        let c = open(&p).unwrap();
        assert_eq!(schema_version(&c).unwrap(), MIGRATIONS.len() as i64);
        drop(c);
        let c = open(&p).unwrap();
        assert_eq!(schema_version(&c).unwrap(), MIGRATIONS.len() as i64);
        set_setting(&c, "a", "1").unwrap();
        set_setting(&c, "a", "2").unwrap();
        assert_eq!(get_setting(&c, "a").unwrap().as_deref(), Some("2"));
    }

    #[test]
    fn posts_pending_before_the_ramp_keep_their_budget() {
        let c = Connection::open_in_memory().unwrap();
        for (i, sql) in MIGRATIONS.iter().take(2).enumerate() {
            c.execute_batch(sql).unwrap();
            c.pragma_update(None, "user_version", (i + 1) as i64)
                .unwrap();
        }
        c.execute_batch(
            "INSERT INTO channels (id, provider, external_id, name, created_at) \
               VALUES ('c', 'p', 'e', 'n', 't'); \
             INSERT INTO posts (id, group_id, channel_id, content, status, created_at, \
               updated_at, pending_data, pending_checks) \
               VALUES ('a', 'g', 'c', 'x', 'publishing', 't', 't', '{}', 4), \
                      ('b', 'g', 'c', 'x', 'published', 't', 't', NULL, 0);",
        )
        .unwrap();
        migrate(&c).unwrap();
        let waited = |id: &str| -> i64 {
            c.query_row(
                "SELECT pending_waited_ms FROM posts WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .unwrap()
        };
        // Four checks 20 s apart, the fifth already scheduled.
        assert_eq!(waited("a"), 100_000);
        assert_eq!(waited("b"), 0);
    }
}
