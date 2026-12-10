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
    r#"
-- Accounts found by mention searches, per platform (provider id), offered
-- again for later searches whose text they contain (Postiz's `mentions`
-- table, integration.repository.ts getMentions / insertMentions).
-- Self-contained: touches no other table, so it can move to any position.
CREATE TABLE IF NOT EXISTS mention_cache (
    platform   TEXT NOT NULL,
    id         TEXT NOT NULL,
    label      TEXT NOT NULL,
    handle     TEXT,
    avatar_url TEXT,
    found_at   TEXT NOT NULL,
    PRIMARY KEY (platform, id)
);
"#,
    r#"
-- Recurring posts. A series keeps the post to repeat (`template`, a NewPost
-- as JSON), the rule (`rule`, a Repeat as JSON) and its first time
-- (`anchor`). Occurrences are real posts, created one at a time:
-- `last_at` is the time of the newest occurrence created, and only ever
-- moves forward (compare-and-set), so a restart, a second process or a
-- clock change never creates one twice.
CREATE TABLE series (
    id         TEXT PRIMARY KEY,
    rule       TEXT NOT NULL,
    template   TEXT NOT NULL,
    tags       TEXT NOT NULL DEFAULT '[]',
    anchor     TEXT NOT NULL,
    last_at    TEXT NOT NULL,
    stopped_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
ALTER TABLE posts ADD COLUMN series_id TEXT;
ALTER TABLE posts ADD COLUMN occurrence_at TEXT;
-- 1 once this occurrence was edited on its own: series edits leave it be.
ALTER TABLE posts ADD COLUMN series_detached INTEGER NOT NULL DEFAULT 0;
-- Republish / duplicate: the post this one was copied from.
ALTER TABLE posts ADD COLUMN source_post_id TEXT;
ALTER TABLE posts ADD COLUMN source_kind TEXT;
CREATE INDEX posts_series ON posts(series_id);
CREATE UNIQUE INDEX posts_one_occurrence
    ON posts(series_id, channel_id, occurrence_at)
    WHERE series_id IS NOT NULL AND parent_id IS NULL;

-- Saved bodies to start a post from.
CREATE TABLE templates (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    content    TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- Signatures: global (channel_id NULL) or for one channel. At most one
-- auto-added signature per scope.
CREATE TABLE signatures (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    content    TEXT NOT NULL,
    channel_id TEXT REFERENCES channels(id) ON DELETE CASCADE,
    auto_add   INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- Sets: a saved channel selection with content and settings (JSON).
CREATE TABLE sets (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    content    TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- Tags, attached to a post group (the same post on every channel).
CREATE TABLE tags (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    color      TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE post_tags (
    group_id TEXT NOT NULL,
    tag_id   TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, tag_id)
);
CREATE INDEX post_tags_tag ON post_tags(tag_id);
"#,
    CHANNEL_ORGANIZATION,
    MEDIA_NAMES,
    crate::automation::AUTOMATION_MIGRATION,
    MEDIA_DETAILS_AND_LINKS,
    crate::plugs::PLUGS_MIGRATION,
    crate::scheduler::CLAIM_OWNER_MIGRATION,
];

/// Migration 6: channel organization (`channel_org.rs`). Self-contained:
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

/// Media file names (additions 0.9, `calendar.rs`). Self-contained: one
/// nullable column, so it can be renumbered when merged with other
/// migrations. Files imported before it have no name (NULL).
pub(crate) const MEDIA_NAMES: &str = r#"
-- The file's name when it was imported (the stored copy is named by id).
ALTER TABLE media ADD COLUMN name TEXT;
"#;

/// Media details and links (additions 0.13, `media_details.rs`,
/// `links/`). Self-contained: two nullable columns and a new table, so it
/// can be renumbered when merged with other migrations.
pub(crate) const MEDIA_DETAILS_AND_LINKS: &str = r#"
-- A video's cover: an image from the library, or a frame (milliseconds).
ALTER TABLE media ADD COLUMN thumbnail_id TEXT;
ALTER TABLE media ADD COLUMN thumbnail_ms INTEGER;
-- Short links made for a post, kept so a retry reuses them.
CREATE TABLE IF NOT EXISTS short_links (
    post_id    TEXT NOT NULL,
    original   TEXT NOT NULL,
    short      TEXT NOT NULL,
    service    TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (post_id, original)
);
"#;

pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    register_functions(&conn)?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    migrate(&conn)?;
    Ok(conn)
}

/// SQL functions for search (additions 0.9). `posta_text(html)`: a post's
/// text as shown (tags removed, entities decoded), lower-cased.
/// `posta_lower(text)`: lower-cased with Unicode rules (SQLite's `lower`
/// and `LIKE` fold ASCII only). Both give NULL for NULL.
pub fn register_functions(conn: &Connection) -> Result<()> {
    use rusqlite::functions::FunctionFlags;
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    conn.create_scalar_function("posta_text", 1, flags, |ctx| {
        Ok(ctx
            .get::<Option<String>>(0)?
            .map(|s| posta_text::to_preview_text(&s).to_lowercase()))
    })?;
    conn.create_scalar_function("posta_lower", 1, flags, |ctx| {
        Ok(ctx.get::<Option<String>>(0)?.map(|s| s.to_lowercase()))
    })?;
    Ok(())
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

pub const MEDIA_COLS: &str =
    "id, path, mime, size, width, height, alt, created_at, name, thumbnail_id, thumbnail_ms";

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
        name: r.get(8)?,
        thumbnail_id: r.get(9)?,
        thumbnail_ms: r.get::<_, Option<i64>>(10)?.map(|n| n.max(0) as u64),
    })
}

pub const POST_COLS: &str = "id, group_id, channel_id, parent_id, content, media, settings, status, \
     publish_at, published_at, release_url, error, send_from, created_at, updated_at, delay_minutes, \
     series_id, source_post_id, source_kind, \
     (SELECT json_group_array(t.name) FROM post_tags pt JOIN tags t ON t.id = pt.tag_id \
       WHERE pt.group_id = posts.group_id)";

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
        series_id: r.get(16)?,
        source_post_id: r.get(17)?,
        source_kind: r.get(18)?,
        tags: {
            let mut t = r
                .get::<_, Option<String>>(19)?
                .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                .unwrap_or_default();
            t.sort_by_key(|s| s.to_lowercase());
            t
        },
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
    fn library_and_series_tables_join_an_existing_database() {
        let c = Connection::open_in_memory().unwrap();
        for (i, sql) in MIGRATIONS.iter().take(3).enumerate() {
            c.execute_batch(sql).unwrap();
            c.pragma_update(None, "user_version", (i + 1) as i64)
                .unwrap();
        }
        c.execute_batch(
            "INSERT INTO channels (id, provider, external_id, name, created_at) \
               VALUES ('c', 'p', 'e', 'n', '2026-01-01T00:00:00Z'); \
             INSERT INTO posts (id, group_id, channel_id, content, status, created_at, updated_at) \
               VALUES ('a', 'g', 'c', 'x', 'published', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
        )
        .unwrap();
        migrate(&c).unwrap();
        assert_eq!(schema_version(&c).unwrap(), MIGRATIONS.len() as i64);
        let p = get_post(&c, "a").unwrap().unwrap();
        assert_eq!(p.series_id, None);
        assert_eq!(p.source_post_id, None);
        assert!(p.tags.is_empty());
        c.execute_batch(
            "INSERT INTO tags (id, name, color, created_at) VALUES ('t1', 'Launch', '#f00', 'x'), ('t2', 'blog', '#0f0', 'x'); \
             INSERT INTO post_tags (group_id, tag_id) VALUES ('g', 't1'), ('g', 't2'); \
             INSERT INTO templates (id, name, content, created_at, updated_at) VALUES ('tp', 'n', 'c', 'x', 'x'); \
             INSERT INTO signatures (id, name, content, channel_id, auto_add, created_at, updated_at) VALUES ('s', 'n', 'c', 'c', 1, 'x', 'x'); \
             INSERT INTO sets (id, name, content, created_at, updated_at) VALUES ('st', 'n', '{}', 'x', 'x');",
        )
        .unwrap();
        assert_eq!(
            get_post(&c, "a").unwrap().unwrap().tags,
            vec!["blog", "Launch"]
        );
        // Tag names are unique whatever their case.
        assert!(
            c.execute_batch("INSERT INTO tags (id, name, color, created_at) VALUES ('t3', 'LAUNCH', '#f00', 'x')")
                .is_err()
        );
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

    /// The automation migration (feeds, webhooks) upgrades a database built
    /// from every earlier step, keeps its data, and can run again (as when
    /// it is renumbered at a merge).
    #[test]
    fn automation_tables_join_an_existing_database() {
        let c = Connection::open_in_memory().unwrap();
        let pos = MIGRATIONS
            .iter()
            .position(|s| *s == crate::automation::AUTOMATION_MIGRATION)
            .unwrap();
        for (i, sql) in MIGRATIONS.iter().take(pos).enumerate() {
            c.execute_batch(sql).unwrap();
            c.pragma_update(None, "user_version", (i + 1) as i64)
                .unwrap();
        }
        c.execute_batch(
            "INSERT INTO channels (id, provider, external_id, name, created_at) \
               VALUES ('c', 'p', 'e', 'n', '2026-01-01T00:00:00Z'); \
             INSERT INTO posts (id, group_id, channel_id, content, status, created_at, updated_at) \
               VALUES ('a', 'g', 'c', 'x', 'draft', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
        )
        .unwrap();
        assert!(c.execute_batch("SELECT 1 FROM feeds").is_err());
        migrate(&c).unwrap();
        assert_eq!(schema_version(&c).unwrap(), MIGRATIONS.len() as i64);
        assert!(get_post(&c, "a").unwrap().is_some());
        c.execute_batch(
            "INSERT INTO feeds (id, url, template, created_at, updated_at) VALUES ('f', 'u', 't', 'x', 'x'); \
             INSERT INTO feed_items (feed_id, item_key, seen_at) VALUES ('f', 'k', 'x'); \
             INSERT INTO webhooks (id, name, url, created_at, updated_at) VALUES ('w', 'n', 'u', 'x', 'x'); \
             INSERT INTO webhook_deliveries (webhook_id, delivery_id, event, outcome, created_at) \
               VALUES ('w', 'd', 'test', 'delivered', 'x');",
        )
        .unwrap();
        // One item per key and feed.
        assert!(
            c.execute_batch(
                "INSERT INTO feed_items (feed_id, item_key, seen_at) VALUES ('f', 'k', 'y')"
            )
            .is_err()
        );
        c.execute_batch(crate::automation::AUTOMATION_MIGRATION)
            .unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM feed_items", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    /// The media details and links migration (0.13) upgrades a database
    /// built from every earlier step and keeps its media and posts.
    #[test]
    fn media_details_and_links_join_an_existing_database() {
        let c = Connection::open_in_memory().unwrap();
        let pos = MIGRATIONS
            .iter()
            .position(|s| *s == MEDIA_DETAILS_AND_LINKS)
            .unwrap();
        for (i, sql) in MIGRATIONS.iter().take(pos).enumerate() {
            c.execute_batch(sql).unwrap();
            c.pragma_update(None, "user_version", (i + 1) as i64)
                .unwrap();
        }
        c.execute_batch(
            "INSERT INTO media (id, path, mime, size, alt, created_at, name) \
               VALUES ('m', '/x.mp4', 'video/mp4', 3, 'old alt', '2026-01-01T00:00:00Z', 'x.mp4');",
        )
        .unwrap();
        migrate(&c).unwrap();
        assert_eq!(schema_version(&c).unwrap(), MIGRATIONS.len() as i64);
        let m = c
            .query_row(
                &format!("SELECT {MEDIA_COLS} FROM media WHERE id = 'm'"),
                [],
                media_row,
            )
            .unwrap();
        assert_eq!(m.alt.as_deref(), Some("old alt"));
        assert_eq!(m.thumbnail_id, None);
        assert_eq!(m.thumbnail_ms, None);
        c.execute_batch(
            "UPDATE media SET thumbnail_ms = 1200 WHERE id = 'm'; \
             INSERT INTO short_links (post_id, original, short, service, created_at) \
               VALUES ('p', 'https://a.com', 'https://dub.sh/x', 'Dub', 't');",
        )
        .unwrap();
        // One short link per post and link.
        assert!(
            c.execute_batch(
                "INSERT INTO short_links (post_id, original, short, service, created_at) \
                 VALUES ('p', 'https://a.com', 'https://dub.sh/y', 'Dub', 't')"
            )
            .is_err()
        );
    }

    /// The plugs migration (0.16) upgrades a database built from every
    /// earlier step, keeps its posts, and can run again unchanged.
    #[test]
    fn plugs_join_an_existing_database() {
        let c = Connection::open_in_memory().unwrap();
        let pos = MIGRATIONS
            .iter()
            .position(|s| *s == crate::plugs::PLUGS_MIGRATION)
            .unwrap();
        for (i, sql) in MIGRATIONS.iter().take(pos).enumerate() {
            c.execute_batch(sql).unwrap();
            c.pragma_update(None, "user_version", (i + 1) as i64)
                .unwrap();
        }
        c.execute_batch(
            "INSERT INTO channels (id, provider, external_id, name, created_at) \
               VALUES ('c', 'x', '1', 'Ada', 't'); \
             INSERT INTO posts (id, group_id, channel_id, content, status, created_at, updated_at) \
               VALUES ('p', 'g', 'c', 'hi', 'published', 't', 't');",
        )
        .unwrap();
        migrate(&c).unwrap();
        assert_eq!(schema_version(&c).unwrap(), MIGRATIONS.len() as i64);
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM posts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        c.execute_batch(
            "INSERT INTO plug_watch (id, rule_id, post_id, plug, channel_id, state, created_at, updated_at) \
               VALUES ('w', 'r', 'p', 'repost', 'c', 'watching', 't', 't');",
        )
        .unwrap();
        // One action per post: a second repost row for the post is refused.
        assert!(
            c.execute_batch(
                "INSERT INTO plug_watch (id, rule_id, post_id, plug, channel_id, state, created_at, updated_at) \
                 VALUES ('w2', 'r2', 'p', 'repost', 'c', 'watching', 't', 't')"
            )
            .is_err()
        );
        c.execute_batch(crate::plugs::PLUGS_MIGRATION).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM plug_watch", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    /// The mention cache migration builds on a database at version 3 and
    /// does not depend on what any other later migration adds.
    #[test]
    fn mention_cache_migrates_from_version_three() {
        let c = Connection::open_in_memory().unwrap();
        for (i, sql) in MIGRATIONS.iter().take(3).enumerate() {
            c.execute_batch(sql).unwrap();
            c.pragma_update(None, "user_version", (i + 1) as i64)
                .unwrap();
        }
        migrate(&c).unwrap();
        assert_eq!(schema_version(&c).unwrap(), MIGRATIONS.len() as i64);
        c.execute(
            "INSERT INTO mention_cache (platform, id, label, found_at) \
             VALUES ('x', '1', 'Ada', 't')",
            [],
        )
        .unwrap();
        let mention_sql = MIGRATIONS
            .iter()
            .find(|s| s.contains("mention_cache"))
            .unwrap();
        // Running it again (as when renumbered at a merge) changes nothing.
        c.execute_batch(mention_sql).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM mention_cache", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }
}
