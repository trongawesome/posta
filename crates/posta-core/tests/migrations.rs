//! Schema steps recorded by name (review finding A): a database left by a
//! build that numbered its steps differently is repaired, a database from a
//! newer Posta is refused, and programs opening a new database at once all
//! succeed. Only temporary folders are used.
// Old and broken databases are made with plain connections, without the
// migrations `db::open` runs.
#![allow(clippy::disallowed_methods)]

use rusqlite::Connection;

fn columns(c: &Connection, table: &str) -> Vec<String> {
    c.prepare("SELECT name FROM pragma_table_info(?1)")
        .unwrap()
        .query_map([table], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

/// A full database turned into what a build without `schema_migrations`
/// and with another step order left: `user_version = 7`, every later table
/// there, but no `media.name`.
fn renumbered_database(path: &std::path::Path) {
    drop(posta_core::db::open(path).unwrap());
    let c = Connection::open(path).unwrap();
    c.execute_batch(
        "DROP TABLE IF EXISTS schema_migrations; \
         ALTER TABLE media DROP COLUMN name; \
         PRAGMA user_version = 7;",
    )
    .unwrap();
    assert!(!columns(&c, "media").contains(&"name".to_string()));
}

#[test]
fn a_database_from_a_renumbered_build_gets_its_missing_column() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("posta.db");
    renumbered_database(&path);
    let c = posta_core::db::open(&path).expect("opens and repairs");
    assert!(columns(&c, "media").contains(&"name".to_string()));
    assert!(columns(&c, "media").contains(&"thumbnail_id".to_string()));
    // And the media library works.
    drop(c);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let posta = posta_core::Posta::open_with(
        dir.path(),
        posta_core::PostaOptions {
            secrets: Box::new(posta_core::MemorySecretStore::default()),
            ..posta_core::PostaOptions::from_env(dir.path())
        },
    )
    .unwrap();
    assert!(rt.block_on(posta.list_media()).unwrap().is_empty());
}

#[test]
fn a_database_from_a_newer_posta_is_refused() {
    // Without the table: a version beyond this build's steps.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("posta.db");
    drop(posta_core::db::open(&path).unwrap());
    let c = Connection::open(&path).unwrap();
    c.execute_batch("DROP TABLE IF EXISTS schema_migrations; PRAGMA user_version = 99;")
        .unwrap();
    drop(c);
    let err = posta_core::db::open(&path)
        .map(|_| ())
        .expect_err("refused");
    assert_eq!(
        err.to_string(),
        "This data was last opened by a newer version of Posta. Update Posta to continue."
    );

    // With the table: a step name this build does not know.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("posta.db");
    drop(posta_core::db::open(&path).unwrap());
    let c = Connection::open(&path).unwrap();
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (name TEXT PRIMARY KEY, applied_at TEXT NOT NULL); \
         INSERT INTO schema_migrations (name, applied_at) VALUES ('from_the_future', 't');",
    )
    .unwrap();
    drop(c);
    let err = posta_core::db::open(&path)
        .map(|_| ())
        .expect_err("refused");
    assert!(err.to_string().contains("newer version of Posta"), "{err}");
    // Through the facade too, and nothing was changed.
    let err = posta_core::Posta::open(dir.path())
        .map(|_| ())
        .expect_err("refused");
    assert!(err.to_string().contains("newer version of Posta"), "{err}");
    let c = Connection::open(&path).unwrap();
    let n: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE name = 'from_the_future'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn eight_programs_opening_a_new_database_at_once_all_succeed() {
    for round in 0..10 {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("posta.db");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let path = path.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    posta_core::db::open(&path)
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                })
            })
            .collect();
        for h in handles {
            if let Err(e) = h.join().unwrap() {
                panic!("round {round}: {e}");
            }
        }
        let c = posta_core::db::open(&path).unwrap();
        assert!(columns(&c, "plug_rules").contains(&"likes".to_string()));
    }
}
