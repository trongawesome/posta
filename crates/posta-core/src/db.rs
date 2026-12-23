//! SQLite storage with embedded migrations, recorded by name in the
//! `schema_migrations` table (see [`migrate`]).

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::types::{Channel, Media, MediaRef, Post, PostStatus, SendFrom};

/// One schema step. `name` is its identity for ever: once a step has
/// shipped, never rename, edit, reorder or remove it. To change the schema,
/// append a new step: `Migration::new("a_new_unique_name", SQL)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    pub name: &'static str,
    pub sql: &'static str,
}

impl Migration {
    pub const fn new(name: &'static str, sql: &'static str) -> Self {
        Self { name, sql }
    }
}

/// Every schema step, in the order they are applied. Applied steps are
/// recorded by name in `schema_migrations`; `PRAGMA user_version` is also
/// set to the number applied, for older tools. Append only (see
/// [`Migration`]); `shipped_migrations_keep_their_names_and_order` pins the
/// list.
pub(crate) const MIGRATIONS: &[Migration] = &[
    Migration::new("initial", INITIAL),
    Migration::new("pending_publishing", PENDING_PUBLISHING),
    Migration::new("pending_check_ramp", PENDING_CHECK_RAMP),
    Migration::new("mention_cache", MENTION_CACHE),
    Migration::new("series_library_tags", SERIES_LIBRARY_TAGS),
    Migration::new("channel_organization", CHANNEL_ORGANIZATION),
    Migration::new("media_names", MEDIA_NAMES),
    Migration::new("automation", crate::automation::AUTOMATION_MIGRATION),
    Migration::new("media_details_and_links", MEDIA_DETAILS_AND_LINKS),
    Migration::new("plugs", crate::plugs::PLUGS_MIGRATION),
    Migration::new("claim_owner", crate::scheduler::CLAIM_OWNER_MIGRATION),
    Migration::new(
        "release_resolution",
        crate::remote::RELEASE_RESOLUTION_MIGRATION,
    ),
    Migration::new("relay", crate::relay::RELAY_MIGRATION),
    Migration::new(
        "comment_replies",
        crate::comment_replies::COMMENT_REPLIES_MIGRATION,
    ),
    Migration::new("reply_relay", crate::relay::replies::REPLY_RELAY_MIGRATION),
    Migration::new("assistant", crate::assistant::ASSISTANT_MIGRATION),
    Migration::new("held_posts", crate::scheduler::HELD_POSTS_MIGRATION),
];

/// The first schema (0.1).
const INITIAL: &str = r#"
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
"#;

const PENDING_PUBLISHING: &str = r#"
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
"#;

const PENDING_CHECK_RAMP: &str = r#"
-- Pending posts are checked on a ramp (2, 3, 5 ... seconds, then the
-- interval). `pending_waited_ms` is the waiting scheduled so far, measured
-- against the time budget; a restart does not add to it. Posts already
-- pending were checked every 20 seconds.
ALTER TABLE posts ADD COLUMN pending_waited_ms INTEGER NOT NULL DEFAULT 0;
UPDATE posts SET pending_waited_ms = (pending_checks + 1) * 20000
 WHERE pending_data IS NOT NULL;
"#;

const MENTION_CACHE: &str = r#"
-- Accounts found by mention searches, per platform (provider id), offered
-- again for later searches whose text they contain (Postiz's `mentions`
-- table, integration.repository.ts getMentions / insertMentions).
CREATE TABLE IF NOT EXISTS mention_cache (
    platform   TEXT NOT NULL,
    id         TEXT NOT NULL,
    label      TEXT NOT NULL,
    handle     TEXT,
    avatar_url TEXT,
    found_at   TEXT NOT NULL,
    PRIMARY KEY (platform, id)
);
"#;

const SERIES_LIBRARY_TAGS: &str = r#"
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
"#;

/// Channel organization (`channel_org.rs`).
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

/// Media file names (additions 0.9, `calendar.rs`). Files imported before
/// it have no name (NULL).
pub(crate) const MEDIA_NAMES: &str = r#"
-- The file's name when it was imported (the stored copy is named by id).
ALTER TABLE media ADD COLUMN name TEXT;
"#;

/// Media details and links (additions 0.13, `media_details.rs`,
/// `links/`).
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

/// How long a statement waits for another program's write lock before
/// SQLite answers "database is locked".
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(10);

/// Opens the database the way every connection to it must be opened: the
/// only place a connection is made (the app, `posta`, the MCP server and
/// the local API all go through [`crate::Posta::open`]). Several programs
/// use the same file at once, so: WAL (readers never wait for the writer),
/// [`BUSY_TIMEOUT`], `synchronous = FULL` (a committed result, such as a
/// sent post's address, survives a power cut), foreign keys, and the SQL
/// functions. Transactions that write start with [`write_tx`].
#[allow(clippy::disallowed_methods)] // the one place a connection is opened
pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    register_functions(&conn)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    // SQLite answers "busy" without waiting in a few cases (switching a new
    // file to WAL while another program does the same, WAL recovery), so
    // the setup is tried again for a while; `migrate` rolls back on error.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let setup = (|| -> Result<()> {
            conn.pragma_update(None, "journal_mode", "WAL")?;
            conn.pragma_update(None, "synchronous", "FULL")?;
            conn.pragma_update(None, "foreign_keys", "ON")?;
            migrate(&conn)
        })();
        match setup {
            Err(Error::Db(e)) if is_busy(&e) && std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            other => return other.map(|()| conn),
        }
    }
}

/// Starts a transaction that writes: `BEGIN IMMEDIATE`, which takes the
/// write lock at once (waiting up to [`BUSY_TIMEOUT`] for another program's
/// write to end).
///
/// Every transaction in Posta starts here; the others are not allowed
/// (`clippy.toml`, and the test `tests/write_tx_rule.rs`). A deferred
/// transaction (`unchecked_transaction`, `transaction`, plain `BEGIN`) that
/// reads before it writes cannot wait: when another program commits after
/// its read, SQLite refuses its first write at once with "database is
/// locked" (the snapshot it read is out of date), whatever the busy
/// timeout. That lost the result of a sent post. A transaction that only
/// reads needs none: each statement reads a consistent snapshot by itself.
#[allow(clippy::disallowed_methods)] // the one place a transaction starts
pub fn write_tx(conn: &Connection) -> rusqlite::Result<rusqlite::Transaction<'_>> {
    rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate) // write-tx-rule: the helper
}

/// The waits between tries of a write that records what was already done
/// outside (see [`retry_busy`]): each try itself waits up to
/// [`BUSY_TIMEOUT`], so the last one ends about 45 seconds after the first.
pub(crate) const RECORD_RETRY_WAITS: [Duration; 3] = [
    Duration::from_millis(250),
    Duration::from_secs(1),
    Duration::from_secs(4),
];

/// Runs `f` and, while it fails because the database stays locked (another
/// program held the write lock longer than [`BUSY_TIMEOUT`]), runs it again
/// after each of `waits`. `on_busy(n, error)` is called before the `n`th
/// wait (from 0). `f` must be safe to run again after a busy error: a
/// statement or a [`write_tx`] transaction that hit one changed nothing.
pub(crate) fn retry_busy<T>(
    waits: &[Duration],
    mut f: impl FnMut() -> Result<T>,
    mut on_busy: impl FnMut(usize, &Error),
) -> Result<T> {
    let mut n = 0;
    loop {
        match f() {
            Err(e) if e.is_busy() && n < waits.len() => {
                on_busy(n, &e);
                std::thread::sleep(waits[n]);
                n += 1;
            }
            other => return other,
        }
    }
}

/// A test's hook (see [`test_point`]).
#[cfg(test)]
pub(crate) type TestHook = Box<dyn FnMut(&str)>;

#[cfg(test)]
thread_local! {
    static TEST_POINT: std::cell::RefCell<Option<TestHook>> =
        const { std::cell::RefCell::new(None) };
}

/// Unit tests only: runs the hook set with [`set_test_point`] on this
/// thread, so a test can act at a given step of a transaction (another
/// connection committing between a read and a write).
#[cfg(test)]
pub(crate) fn test_point(point: &str) {
    TEST_POINT.with(|h| {
        if let Some(f) = h.borrow_mut().as_mut() {
            f(point)
        }
    })
}

#[cfg(not(test))]
#[inline(always)]
pub(crate) fn test_point(_: &str) {}

#[cfg(test)]
pub(crate) fn set_test_point(f: Option<TestHook>) {
    TEST_POINT.with(|h| *h.borrow_mut() = f);
}

pub(crate) fn is_busy(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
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

/// Brings the schema up to date.
///
/// Applied steps are recorded by name in `schema_migrations`, so a step is
/// never skipped or run twice whatever its position. A name this build does
/// not know means a newer Posta wrote the data: opening is refused
/// ([`Error::NewerData`]).
///
/// A database from before the table (only `PRAGMA user_version = N`) is
/// taken as "the first N steps of [`MIGRATIONS`] are applied", but checked:
/// a step counts as applied only if every table, column and index it
/// creates exists. A step with something missing (a database opened by a
/// build that numbered its steps differently) is applied again, creating
/// only what is missing, and logged. Steps after N are applied the same
/// careful way.
///
/// Runs under `BEGIN IMMEDIATE` and reads the state again inside it, so
/// programs opening the same database at once wait for each other.
pub fn migrate(conn: &Connection) -> Result<()> {
    // Fast path, without the write lock: everything known is applied.
    if table_exists(conn, "schema_migrations")? {
        let applied = applied_names(conn)?;
        check_known(&applied)?;
        if MIGRATIONS.iter().all(|m| applied.contains(m.name)) {
            return Ok(());
        }
    } else if user_version(conn)? > MIGRATIONS.len() as i64 {
        return Err(Error::NewerData);
    }
    conn.execute_batch("BEGIN IMMEDIATE")?;
    match migrate_locked(conn) {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

fn migrate_locked(conn: &Connection) -> Result<()> {
    let now = ts(Utc::now());
    let record = |name: &str| -> Result<()> {
        conn.execute(
            "INSERT OR IGNORE INTO schema_migrations (name, applied_at) VALUES (?1, ?2)",
            params![name, now],
        )?;
        Ok(())
    };
    if table_exists(conn, "schema_migrations")? {
        let applied = applied_names(conn)?;
        check_known(&applied)?;
        for m in MIGRATIONS.iter().filter(|m| !applied.contains(m.name)) {
            conn.execute_batch(m.sql)?;
            record(m.name)?;
        }
    } else {
        let version = user_version(conn)?;
        if version > MIGRATIONS.len() as i64 {
            return Err(Error::NewerData);
        }
        let assumed = version.max(0) as usize;
        conn.execute_batch(SCHEMA_MIGRATIONS_TABLE)?;
        for (i, m) in MIGRATIONS.iter().enumerate() {
            if assumed == 0 {
                // A new database: nothing to check.
                conn.execute_batch(m.sql)?;
            } else {
                let missing = apply_missing(conn, m, i < assumed)?;
                if i < assumed && !missing.is_empty() {
                    tracing::warn!(
                        "database schema repaired: step {} ({}) was recorded as applied but {} missing; created now",
                        m.name,
                        i + 1,
                        missing.join(", ")
                    );
                }
            }
            record(m.name)?;
        }
    }
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))?;
    conn.pragma_update(None, "user_version", n)?;
    Ok(())
}

const SCHEMA_MIGRATIONS_TABLE: &str = "CREATE TABLE IF NOT EXISTS schema_migrations (
    name       TEXT PRIMARY KEY,
    applied_at TEXT NOT NULL
);";

fn user_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

fn applied_names(conn: &Connection) -> Result<std::collections::HashSet<String>> {
    let mut stmt = conn.prepare("SELECT name FROM schema_migrations")?;
    let names = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(names)
}

fn check_known(applied: &std::collections::HashSet<String>) -> Result<()> {
    match applied
        .iter()
        .find(|n| !MIGRATIONS.iter().any(|m| m.name == n.as_str()))
    {
        Some(unknown) => {
            tracing::error!("database has schema step {unknown:?}, unknown to this build");
            Err(Error::NewerData)
        }
        None => Ok(()),
    }
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![name],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn index_exists(conn: &Connection, name: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1",
            params![name],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2",
            params![table, column],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// What one statement of a step creates.
#[derive(Debug, PartialEq, Eq)]
enum Creates {
    Table(String),
    Column(String, String),
    Index(String),
    /// A statement that creates nothing (it changes data).
    Nothing,
}

/// Reads the object a statement creates: `CREATE TABLE [IF NOT EXISTS] t`,
/// `CREATE [UNIQUE] INDEX [IF NOT EXISTS] i`, `ALTER TABLE t ADD [COLUMN] c`.
fn creates(stmt: &str) -> Creates {
    let words: Vec<String> = stmt
        .split(|c: char| c.is_whitespace() || c == '(')
        .filter(|w| !w.is_empty())
        .take(8)
        .map(|w| w.trim_matches('"').to_string())
        .collect();
    let up: Vec<String> = words.iter().map(|w| w.to_ascii_uppercase()).collect();
    let at = |i: usize| up.get(i).map(String::as_str).unwrap_or("");
    let skip_if_not_exists = |i: usize| {
        if at(i) == "IF" && at(i + 1) == "NOT" && at(i + 2) == "EXISTS" {
            i + 3
        } else {
            i
        }
    };
    let word = |i: usize| words.get(i).cloned().unwrap_or_default();
    match (at(0), at(1)) {
        ("CREATE", "TABLE") => Creates::Table(word(skip_if_not_exists(2))),
        ("CREATE", "INDEX") => Creates::Index(word(skip_if_not_exists(2))),
        ("CREATE", "UNIQUE") if at(2) == "INDEX" => Creates::Index(word(skip_if_not_exists(3))),
        ("ALTER", "TABLE") if at(3) == "ADD" => {
            let c = if at(4) == "COLUMN" { 5 } else { 4 };
            Creates::Column(word(2), word(c))
        }
        _ => Creates::Nothing,
    }
}

/// Splits SQL into statements at `;`, leaving out `--` comments. Quotes
/// are respected. (Enough for migration scripts: no triggers.)
fn statements(sql: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = sql.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                cur.push(c);
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    cur.push(c);
                }
                '-' if chars.peek() == Some(&'-') => {
                    for n in chars.by_ref() {
                        if n == '\n' {
                            cur.push('\n');
                            break;
                        }
                    }
                }
                ';' => {
                    if !cur.trim().is_empty() {
                        out.push(cur.trim().to_string());
                    }
                    cur.clear();
                }
                _ => cur.push(c),
            },
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// Applies the parts of step `m` that are missing from the database and
/// returns what was missing. Statements that create nothing (data changes)
/// run only when something was missing, or, for a step that creates
/// nothing at all, when it is not `assumed` applied.
fn apply_missing(conn: &Connection, m: &Migration, assumed: bool) -> Result<Vec<String>> {
    let stmts = statements(m.sql);
    let mut missing = Vec::new();
    let mut creates_any = false;
    for s in &stmts {
        let absent = match creates(s) {
            Creates::Table(t) => (!table_exists(conn, &t)?).then(|| format!("table {t}")),
            Creates::Index(i) => (!index_exists(conn, &i)?).then(|| format!("index {i}")),
            Creates::Column(t, c) => {
                (!column_exists(conn, &t, &c)?).then(|| format!("column {t}.{c}"))
            }
            Creates::Nothing => continue,
        };
        creates_any = true;
        if let Some(what) = absent {
            conn.execute_batch(s)?;
            missing.push(what);
        }
    }
    let run_data = if creates_any {
        !missing.is_empty()
    } else {
        !assumed
    };
    if run_data {
        for s in stmts.iter().filter(|s| creates(s) == Creates::Nothing) {
            conn.execute_batch(s)?;
        }
    }
    Ok(missing)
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
       WHERE pt.group_id = posts.group_id), relay_state, relay_note, \
     CASE WHEN status = 'publishing' THEN upload_sent END, upload_total, \
     json_extract(release_meta, '$.note')";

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
        error_coded: crate::messages::recognise_opt(r.get::<_, Option<String>>(11)?.as_deref()),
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
        relay_state: r.get(20)?,
        relay_note: r.get(21)?,
        upload: match (r.get::<_, Option<i64>>(22)?, r.get::<_, Option<i64>>(23)?) {
            (Some(sent), Some(total)) => Some(crate::types::UploadView {
                sent: sent.max(0) as u64,
                total: total.max(0) as u64,
            }),
            _ => None,
        },
        note_coded: crate::messages::recognise_opt(r.get::<_, Option<String>>(24)?.as_deref()),
        note: r.get(24)?,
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

    /// Two programs on one database: `a` reads, `b` commits a write, then
    /// `a` writes in the same transaction. `deferred` picks the kind `a`
    /// starts.
    fn read_then_write(deferred: bool) -> (rusqlite::Result<usize>, rusqlite::Result<usize>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let a = open(&path).unwrap();
        let b = open(&path).unwrap();
        b.busy_timeout(Duration::ZERO).unwrap();
        #[allow(clippy::disallowed_methods)]
        let tx = if deferred {
            a.unchecked_transaction().unwrap() // write-tx-rule: the fault, shown on purpose
        } else {
            write_tx(&a).unwrap()
        };
        let _: Option<String> = tx
            .query_row("SELECT value FROM settings WHERE key = 'k'", [], |r| {
                r.get(0)
            })
            .optional()
            .unwrap();
        let other = b.execute("INSERT INTO settings (key, value) VALUES ('b', '1')", []);
        let mine = tx.execute("INSERT INTO settings (key, value) VALUES ('k', 'a')", []);
        if mine.is_ok() {
            tx.commit().unwrap();
        }
        (other, mine)
    }

    #[test]
    fn a_deferred_transaction_that_read_cannot_wait_for_another_write() {
        let started = std::time::Instant::now();
        let (other, mine) = read_then_write(true);
        assert!(other.is_ok());
        let e = mine.unwrap_err();
        assert!(is_busy(&e), "{e}");
        // Refused at once: the busy timeout (10 s) did not apply.
        assert!(started.elapsed() < BUSY_TIMEOUT / 2);
    }

    #[test]
    fn write_tx_holds_the_write_lock_from_the_start() {
        let (other, mine) = read_then_write(false);
        // The other program has to wait (refused here: no timeout) ...
        assert!(is_busy(&other.unwrap_err()));
        // ... and the transaction's own write goes through.
        assert_eq!(mine.unwrap(), 1);
    }

    #[test]
    fn retry_busy_tries_again_until_the_lock_is_free() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let a = open(&path).unwrap();
        let b = open(&path).unwrap();
        b.busy_timeout(Duration::ZERO).unwrap();
        let held = std::cell::RefCell::new(Some(write_tx(&a).unwrap()));
        let mut busy = 0;
        let n = retry_busy(
            &[Duration::ZERO; 3],
            || Ok(b.execute("INSERT INTO settings (key, value) VALUES ('k', 'v')", [])?),
            |n, e| {
                assert!(e.is_busy());
                busy += 1;
                if n == 1 {
                    held.borrow_mut().take().unwrap().commit().unwrap();
                }
            },
        )
        .unwrap();
        assert_eq!((n, busy), (1, 2));

        // Locked for good: busy after the last wait.
        let _held = write_tx(&a).unwrap();
        let mut busy = 0;
        let e = retry_busy(
            &[Duration::ZERO; 2],
            || Ok(b.execute("UPDATE settings SET value = 'w'", [])?),
            |_, _| busy += 1,
        )
        .unwrap_err();
        assert!(e.is_busy());
        assert_eq!(busy, 2);
    }

    #[test]
    fn every_connection_gets_the_same_settings() {
        let dir = tempfile::tempdir().unwrap();
        let c = open(&dir.path().join("t.db")).unwrap();
        let mode: String = c
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        let sync: i64 = c.query_row("PRAGMA synchronous", [], |r| r.get(0)).unwrap();
        let fk: i64 = c
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        let busy: i64 = c
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            (mode.as_str(), sync, fk, busy),
            ("wal", 2, 1, BUSY_TIMEOUT.as_millis() as i64)
        );
    }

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
        for (i, m) in MIGRATIONS.iter().take(3).enumerate() {
            c.execute_batch(m.sql).unwrap();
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
        for (i, m) in MIGRATIONS.iter().take(2).enumerate() {
            c.execute_batch(m.sql).unwrap();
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
    /// from every earlier step, keeps its data, and can run again.
    #[test]
    fn automation_tables_join_an_existing_database() {
        let c = Connection::open_in_memory().unwrap();
        let pos = MIGRATIONS
            .iter()
            .position(|m| m.sql == crate::automation::AUTOMATION_MIGRATION)
            .unwrap();
        for (i, m) in MIGRATIONS.iter().take(pos).enumerate() {
            c.execute_batch(m.sql).unwrap();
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
            .position(|m| m.sql == MEDIA_DETAILS_AND_LINKS)
            .unwrap();
        for (i, m) in MIGRATIONS.iter().take(pos).enumerate() {
            c.execute_batch(m.sql).unwrap();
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
            .position(|m| m.sql == crate::plugs::PLUGS_MIGRATION)
            .unwrap();
        for (i, m) in MIGRATIONS.iter().take(pos).enumerate() {
            c.execute_batch(m.sql).unwrap();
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
        for (i, m) in MIGRATIONS.iter().take(3).enumerate() {
            c.execute_batch(m.sql).unwrap();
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
            .find(|m| m.name == "mention_cache")
            .unwrap()
            .sql;
        // Running it again changes nothing.
        c.execute_batch(mention_sql).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM mention_cache", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    /// The names and order of every shipped step. A step that ships is
    /// added here; reordering, renaming or removing one fails this test.
    #[test]
    fn shipped_migrations_keep_their_names_and_order() {
        let names: Vec<&str> = MIGRATIONS.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            [
                "initial",
                "pending_publishing",
                "pending_check_ramp",
                "mention_cache",
                "series_library_tags",
                "channel_organization",
                "media_names",
                "automation",
                "media_details_and_links",
                "plugs",
                "claim_owner",
                "release_resolution",
                "relay",
                "comment_replies",
                "reply_relay",
                "assistant",
                "held_posts",
            ]
        );
        let unique: std::collections::HashSet<_> = names.iter().collect();
        assert_eq!(unique.len(), names.len(), "names are unique");
    }

    /// Every table, column and index of the schema, to compare.
    fn schema(c: &Connection) -> Vec<String> {
        let mut out = Vec::new();
        let mut objs = c
            .prepare(
                "SELECT type, name, tbl_name FROM sqlite_master \
                 WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name",
            )
            .unwrap();
        let rows: Vec<(String, String, String)> = objs
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        for (kind, name, table) in rows {
            out.push(format!("{kind} {name}"));
            if kind == "table" {
                let mut cols = c.prepare("SELECT name FROM pragma_table_info(?1)").unwrap();
                let mut cols: Vec<String> = cols
                    .query_map(params![table], |r| r.get(0))
                    .unwrap()
                    .map(|r| r.unwrap())
                    .collect();
                cols.sort();
                out.push(format!("  {name}: {}", cols.join(",")));
            }
        }
        out
    }

    fn fresh_schema() -> Vec<String> {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        schema(&c)
    }

    /// A database made from the first `n` steps the way builds before
    /// `schema_migrations` did (only `user_version`).
    fn legacy_db(n: usize) -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for (i, m) in MIGRATIONS.iter().take(n).enumerate() {
            c.execute_batch(m.sql).unwrap();
            c.pragma_update(None, "user_version", (i + 1) as i64)
                .unwrap();
        }
        c
    }

    #[test]
    fn a_fresh_database_records_every_step_by_name() {
        let c = Connection::open_in_memory().unwrap();
        migrate(&c).unwrap();
        let names = applied_names(&c).unwrap();
        assert_eq!(names.len(), MIGRATIONS.len());
        assert!(MIGRATIONS.iter().all(|m| names.contains(m.name)));
        assert_eq!(schema_version(&c).unwrap(), MIGRATIONS.len() as i64);
        // Opening again changes nothing.
        let before = schema(&c);
        migrate(&c).unwrap();
        assert_eq!(schema(&c), before);
    }

    /// Every database an earlier build can have left (user_version 1..N)
    /// ends with exactly the full schema.
    #[test]
    fn every_historical_prefix_upgrades_to_the_full_schema() {
        let full = fresh_schema();
        for n in 1..=MIGRATIONS.len() {
            let c = legacy_db(n);
            migrate(&c).unwrap();
            assert_eq!(schema(&c), full, "from user_version {n}");
            assert_eq!(applied_names(&c).unwrap().len(), MIGRATIONS.len());
            assert_eq!(schema_version(&c).unwrap(), MIGRATIONS.len() as i64);
        }
    }

    /// Review finding: a build whose list had the automation step at
    /// position 7 and no media names left `user_version = 7` without
    /// `media.name`; the positional code then skipped it for good.
    #[test]
    fn a_renumbered_database_gets_its_missing_column() {
        let c = Connection::open_in_memory().unwrap();
        let order = [
            "initial",
            "pending_publishing",
            "pending_check_ramp",
            "mention_cache",
            "series_library_tags",
            "channel_organization",
            "automation",
        ];
        for (i, name) in order.iter().enumerate() {
            let m = MIGRATIONS.iter().find(|m| m.name == *name).unwrap();
            c.execute_batch(m.sql).unwrap();
            c.pragma_update(None, "user_version", (i + 1) as i64)
                .unwrap();
        }
        assert!(!column_exists(&c, "media", "name").unwrap());
        c.execute_batch(
            "INSERT INTO feeds (id, url, template, created_at, updated_at) VALUES ('f', 'u', 't', 'x', 'x')",
        )
        .unwrap();
        migrate(&c).unwrap();
        assert!(column_exists(&c, "media", "name").unwrap());
        assert_eq!(schema(&c), fresh_schema());
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM feeds", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "data of the step it already had is kept");
    }

    /// The data change of a step runs only when the step is applied: a
    /// step whose objects all exist is recorded without running it.
    #[test]
    fn repair_does_not_rerun_data_changes() {
        let c = legacy_db(3);
        c.execute_batch(
            "INSERT INTO channels (id, provider, external_id, name, created_at) VALUES ('c', 'p', 'e', 'n', 't'); \
             INSERT INTO posts (id, group_id, channel_id, content, status, created_at, updated_at, \
               pending_data, pending_checks, pending_waited_ms) \
               VALUES ('a', 'g', 'c', 'x', 'publishing', 't', 't', '{}', 4, 7);",
        )
        .unwrap();
        // As if a build had numbered differently: user_version 1, yet the
        // ramp column is there.
        c.pragma_update(None, "user_version", 1i64).unwrap();
        migrate(&c).unwrap();
        let waited: i64 = c
            .query_row("SELECT pending_waited_ms FROM posts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(waited, 7);
    }

    #[test]
    fn statements_and_what_they_create() {
        let s = statements(
            "-- a; comment\nCREATE TABLE IF NOT EXISTS t (x TEXT DEFAULT ';');\nALTER TABLE t ADD COLUMN y INTEGER; UPDATE t SET x = 'a--b';",
        );
        assert_eq!(s.len(), 3, "{s:?}");
        assert_eq!(creates(&s[0]), Creates::Table("t".into()));
        assert_eq!(creates(&s[1]), Creates::Column("t".into(), "y".into()));
        assert_eq!(creates(&s[2]), Creates::Nothing);
        assert!(s[2].contains("'a--b'"));
        assert_eq!(
            creates("CREATE UNIQUE INDEX IF NOT EXISTS i ON t(x)"),
            Creates::Index("i".into())
        );
        // Every step's statements parse into something sensible.
        for m in MIGRATIONS {
            for st in statements(m.sql) {
                match creates(&st) {
                    Creates::Table(n) | Creates::Index(n) => assert!(!n.is_empty(), "{st}"),
                    Creates::Column(t, c) => assert!(!t.is_empty() && !c.is_empty(), "{st}"),
                    Creates::Nothing => {
                        assert!(st.to_ascii_uppercase().starts_with("UPDATE"), "{st}")
                    }
                }
            }
        }
    }
}
