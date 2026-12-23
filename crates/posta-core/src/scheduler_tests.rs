//! Saving a send's result while other programs use the database
//! (`scheduler::finish`).

use super::*;
use std::sync::Arc;

use crate::providers::mock::MockProvider;
use crate::{FileSecretStore, MockClock, PostaOptions, ProviderRegistry};

/// A `Posta` with one mock channel and one post being sent under its claim
/// (attempt 1), as `process` leaves it before `finish`.
async fn claimed_post() -> (tempfile::TempDir, Posta, String) {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(MockProvider::new()));
    let p = Posta::open_with(
        dir.path(),
        PostaOptions {
            clock: Arc::new(MockClock::new(Utc::now())),
            secrets: Box::new(FileSecretStore::new(dir.path().join("secrets.json"))),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap();
    let mut f = crate::Fields::new();
    f.insert("name".into(), serde_json::json!("A"));
    let ch = p.add_channel("mock", f).await.unwrap();
    let post = p
        .create_post(crate::NewPost {
            channel_ids: vec![ch.id],
            content: "Hello".into(),
            publish_at: Some(Utc::now() + chrono::Duration::days(1)),
            mode: crate::PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    let owner = p.inner.owner.clone();
    p.db(|c| {
        c.execute(
            "UPDATE posts SET status = 'publishing', attempts = 1, claim_owner = ?2, \
             claimed_at = ?3 WHERE id = ?1",
            params![post.id, owner, ts(Utc::now())],
        )?;
        c.execute(
            "INSERT INTO jobs (post_id, attempt, started_at) VALUES (?1, 1, ?2)",
            params![post.id, ts(Utc::now())],
        )?;
        Ok(())
    })
    .unwrap();
    (dir, p, post.id)
}

fn published() -> Outcome {
    Outcome::Published(Release {
        id: "r1".into(),
        url: "https://example.com/r1".into(),
        meta: Value::Null,
    })
}

fn status(p: &Posta, id: &str) -> (String, Option<String>) {
    p.db(|c| {
        Ok(c.query_row(
            "SELECT status, release_id FROM posts WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    })
    .unwrap()
}

/// The fault behind `db::write_tx`: another program (here a second
/// connection) commits a write after `finish` read the claim and before it
/// writes the result. With a deferred transaction SQLite refused the write
/// at once ("database is locked") and the sent post's result was lost;
/// with `BEGIN IMMEDIATE` the other program waits (here it is refused, its
/// busy timeout being zero) and the result is saved at the first try.
#[tokio::test]
async fn a_result_is_saved_when_another_program_writes_meanwhile() {
    let (dir, p, id) = claimed_post().await;
    let other = db::open(&dir.path().join("posta.db")).unwrap();
    other.busy_timeout(std::time::Duration::ZERO).unwrap();
    let other_wrote = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = other_wrote.clone();
    db::set_test_point(Some(Box::new(move |point| {
        if point == "finish:read" {
            let r = other.execute(
                "INSERT INTO settings (key, value) VALUES ('other', 'x') \
                 ON CONFLICT(key) DO UPDATE SET value = value || 'x'",
                [],
            );
            log.lock().unwrap().push(r.is_ok());
        }
    })));
    // No waits between tries: the first try must succeed.
    let r = p.finish_with(&id, 1, published(), &[]);
    db::set_test_point(None);
    r.unwrap();
    assert_eq!(status(&p, &id), ("published".into(), Some("r1".into())));
    // The other program could not slip its write in between.
    assert_eq!(*other_wrote.lock().unwrap(), vec![false]);
}

/// A result that still can't be saved (the database stays locked past
/// every try) is kept: the post stays `publishing` under the claim, so it
/// is never sent again, and the next turn saves it.
#[tokio::test]
async fn a_result_the_database_refused_is_saved_at_the_next_turn() {
    let (dir, p, id) = claimed_post().await;
    p.db(|c| Ok(c.busy_timeout(std::time::Duration::ZERO)?))
        .unwrap();
    let other = db::open(&dir.path().join("posta.db")).unwrap();
    let lock = db::write_tx(&other).unwrap();
    let e = p
        .finish_with(&id, 1, published(), &[std::time::Duration::ZERO])
        .unwrap_err();
    assert!(e.is_busy(), "{e}");
    assert_eq!(status(&p, &id).0, "publishing");
    assert_eq!(p.inner.unsaved_results.lock().unwrap().len(), 1);
    // Still locked: kept again.
    p.save_unsaved_results();
    assert_eq!(p.inner.unsaved_results.lock().unwrap().len(), 1);
    lock.commit().unwrap();
    p.save_unsaved_results();
    assert!(p.inner.unsaved_results.lock().unwrap().is_empty());
    assert_eq!(status(&p, &id), ("published".into(), Some("r1".into())));
    let jobs: (String, i64) = p
        .db(|c| {
            Ok(c.query_row(
                "SELECT outcome, COUNT(*) FROM jobs WHERE post_id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(jobs, ("published".into(), 1));
}

/// A post being sent now is stopped to be saved as a draft. Until the draft
/// is saved nobody may take the post, which is past its time, and send it.
#[tokio::test]
async fn stopped_upload_is_nobodys_until_the_edit_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let clock = MockClock::new(Utc::now());
    let open = |dir: &std::path::Path, clock: &MockClock| {
        let mut registry = ProviderRegistry::new();
        registry.register(Arc::new(crate::providers::mock_upload::MockUpload));
        Posta::open_with(
            dir,
            PostaOptions {
                clock: Arc::new(clock.clone()),
                secrets: Box::new(FileSecretStore::new(dir.join("secrets.json"))),
                registry,
                config: SchedulerConfig::default(),
            },
        )
        .unwrap()
    };
    let p = open(dir.path(), &clock);
    let mut f = crate::Fields::new();
    f.insert("name".into(), serde_json::json!("A"));
    f.insert("pieces".into(), serde_json::json!("50"));
    let ch = p.add_channel("mock-upload", f).await.unwrap();
    let post = p
        .create_post(crate::NewPost {
            channel_ids: vec![ch.id],
            content: "Hello".into(),
            mode: crate::PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    for _ in 0..3 {
        p.tick().await.unwrap();
        clock.advance(chrono::Duration::seconds(2));
    }
    assert_eq!(
        p.get_post(&post.id).await.unwrap().status,
        PostStatus::Publishing
    );
    let (path, clock2) = (dir.path().to_path_buf(), clock.clone());
    db::set_test_point(Some(Box::new(move |point| {
        if point == "update:save" {
            let other = open(&path, &clock2);
            std::thread::spawn(move || {
                let rt = tokio::runtime::Runtime::new().unwrap();
                rt.block_on(other.tick()).unwrap();
            })
            .join()
            .unwrap();
        }
    })));
    let patch = crate::PostPatch {
        status: Some(PostStatus::Draft),
        ..Default::default()
    };
    let r = p.update_post(&post.id, patch).await;
    db::set_test_point(None);
    assert_eq!(r.unwrap().status, PostStatus::Draft);
    clock.advance(chrono::Duration::seconds(5));
    p.tick().await.unwrap();
    assert_eq!(
        p.get_post(&post.id).await.unwrap().status,
        PostStatus::Draft
    );
}
