//! Publishing through the `mock-oauth` provider on simulated time: token
//! refresh with rotation, pending posts with polling and restart, media by
//! URL, settings validation, text conversion, platform-side scheduling and
//! tools.

mod common;

use std::time::Duration;

use chrono::Duration as D;
use common::platform::*;
use common::t0;
use posta_core::*;
use serde_json::json;

// ------------------------------------------------------------------ refresh

#[tokio::test]
async fn refused_token_is_refreshed_rotated_and_saved() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let p = e.schedule(&ch.id, "hello", t0()).await;
    e.platform.expire_access();
    e.posta.tick().await.unwrap();

    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(got.release_url.as_deref(), Some("https://mock.example/p1"));
    assert_eq!(e.platform.refreshes(), 1);
    let s = e.secrets(&ch.id);
    assert_eq!(s["accessToken"], json!("access-2"));
    assert_eq!(s["refreshToken"], json!("refresh-2"), "rotated token saved");
    let posts = e.platform.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].token, "access-2");
    // The refresh used the stored app credentials and the old refresh token.
    let form = e
        .platform
        .state
        .lock()
        .unwrap()
        .token_forms
        .last()
        .unwrap()
        .clone();
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(form["refresh_token"], "refresh-1");
    assert_eq!(form["client_id"], "cid");
}

#[tokio::test]
async fn concurrent_refusals_refresh_once() {
    let e = OEnv::with(|p| p.with_max_concurrent(4), SchedulerConfig::default()).await;
    let ch = e.connect().await;
    let mut ids = Vec::new();
    for i in 0..4 {
        ids.push(e.schedule(&ch.id, &format!("post {i}"), t0()).await.id);
    }
    e.platform.expire_access();
    e.posta.tick().await.unwrap();
    for id in &ids {
        let p = e.post(id).await;
        assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    }
    // Rotation: a second refresh with the old token would have been refused
    // (invalid_grant) and disconnected the channel.
    assert_eq!(e.platform.refreshes(), 1);
    assert!(!e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
}

/// A post's claim and job log, read straight from the database, for
/// assertion messages.
fn claim_and_jobs(dir: &std::path::Path, id: &str) -> String {
    let c = rusqlite::Connection::open(dir.join("posta.db")).unwrap();
    let claim: (String, Option<String>, Option<String>, i64) = c
        .query_row(
            "SELECT status, claim_owner, claimed_at, attempts FROM posts WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    let mut st = c
        .prepare(
            "SELECT attempt, started_at, finished_at, outcome, message FROM jobs \
             WHERE post_id = ?1 ORDER BY id",
        )
        .unwrap();
    let jobs: Vec<String> = st
        .query_map([id], |r| {
            Ok(format!(
                "attempt {} started {} finished {:?} outcome {:?} message {:?}",
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    format!(
        "status {}, claim owner {:?} at {:?}, attempts {}; jobs: {jobs:?}",
        claim.0, claim.1, claim.2, claim.3
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_processes_refresh_a_rotating_token_once() {
    // The app and `posta post create --now` (two `Posta`s on one folder,
    // each with its own in-process lock) both find the token refused. The
    // second refresh used to send the rotated-away refresh token, get
    // `invalid_grant` and disconnect the channel.
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let a = e.schedule(&ch.id, "from the app", t0()).await;
    let b = e.schedule(&ch.id, "from the CLI", t0()).await;
    let other = open_oauth(
        e.dir.path(),
        &e.clock,
        e.platform.provider(),
        SchedulerConfig::default(),
    );
    e.platform.state.lock().unwrap().refresh_delay_ms = 300;
    e.platform.expire_access();
    let (r1, r2) = tokio::join!(e.posta.tick(), other.tick());
    r1.unwrap();
    r2.unwrap();
    for id in [&a.id, &b.id] {
        let p = e.post(id).await;
        assert_eq!(
            p.status,
            PostStatus::Published,
            "error {:?}; {}",
            p.error,
            claim_and_jobs(e.dir.path(), id)
        );
    }
    assert_eq!(e.platform.refreshes(), 1);
    assert!(!e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
}

#[tokio::test]
async fn expiring_token_is_refreshed_before_the_call() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    // Token valid for an hour from t0; the post is two hours later.
    let p = e.schedule(&ch.id, "later", t0() + D::hours(2)).await;
    e.clock.advance(D::hours(2));
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(e.platform.refreshes(), 1);
    assert_eq!(e.platform.posts()[0].token, "access-2", "no 401 round trip");
    assert_eq!(
        e.secrets(&ch.id)["expiresAt"],
        json!((t0() + D::hours(2)).timestamp() + 3600)
    );
}

#[tokio::test]
async fn refused_refresh_disconnects_the_channel() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let p = e.schedule(&ch.id, "x", t0()).await;
    e.platform.expire_access();
    e.platform.state.lock().unwrap().refresh_ok = false;
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("reconnect"));
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
    assert!(e.platform.posts().is_empty());
}

// ------------------------------------------------------------------ pending

#[tokio::test]
async fn pending_post_is_polled_then_finalized() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Processing {
        checks: 2,
        finalize: true,
    });
    let p = e.schedule(&ch.id, "video", t0()).await;
    let seq0 = e.posta.change_seq();
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Publishing);
    assert_eq!(got.error, None);
    assert!(e.posta.change_seq() > seq0);

    // Not checked before the interval.
    e.posta.tick().await.unwrap();
    assert_eq!(e.platform.state.lock().unwrap().check_calls, 0);
    let st = e.posta.scheduler_status().await.unwrap();
    assert_eq!(st.next_post_at, None);

    for n in 1..=2 {
        e.advance_secs(20);
        e.posta.tick().await.unwrap();
        assert_eq!(e.platform.state.lock().unwrap().check_calls, n);
        assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    }
    e.advance_secs(20);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(got.release_url.as_deref(), Some("https://mock.example/p1"));
    assert_eq!(got.published_at, Some(t0() + D::seconds(60)));
    assert_eq!(e.platform.state.lock().unwrap().finalize_calls, 1);
    assert_eq!(e.platform.posts().len(), 1, "published once");
    let log = e.posta.attempts(&p.id).await.unwrap();
    assert_eq!(
        log,
        vec![
            (1, "pending".to_string(), None),
            (1, "published".to_string(), None)
        ]
    );
}

#[tokio::test]
async fn restart_during_pending_resumes_polling() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Processing {
        checks: 1,
        finalize: false,
    });
    let p = e.schedule(&ch.id, "video", t0()).await;
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);

    // The app quits and starts again.
    let dir = e.dir.path().to_path_buf();
    drop(e.posta);
    let posta = open_oauth(
        &dir,
        &e.clock,
        e.platform.provider(),
        SchedulerConfig::default(),
    );
    assert_eq!(posta.recover_interrupted().await.unwrap(), 0);
    let got = posta.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Publishing, "not needs_review");

    for _ in 0..2 {
        e.clock.advance(D::seconds(20));
        posta.tick().await.unwrap();
    }
    let got = posta.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(e.platform.posts().len(), 1, "never sent twice");
}

#[tokio::test]
async fn restart_with_a_claimed_check_resumes_it() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Processing {
        checks: 0,
        finalize: false,
    });
    let p = e.schedule(&ch.id, "video", t0()).await;
    e.posta.tick().await.unwrap();
    // Simulate a crash in the middle of a check: the claim cleared the time.
    rusqlite::Connection::open(e.dir.path().join("posta.db"))
        .unwrap()
        .execute(
            "UPDATE posts SET pending_next_at = NULL WHERE id = ?1",
            [&p.id],
        )
        .unwrap();
    e.posta.recover_interrupted().await.unwrap();
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn pending_gives_up_after_the_check_cap() {
    // Budget: 3 × 20 s = 60 s of waiting. The ramp waits 2, 3, 5, 8, 13,
    // then 20 s: the checks come after 2, 5, 10, 18, 31, 51 and 71 s of
    // waiting, and the one at 71 s is the last.
    let e = OEnv::with(
        |p| p,
        SchedulerConfig {
            max_pending_checks: 3,
            ..Default::default()
        },
    )
    .await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Never);
    let p = e.schedule(&ch.id, "video", t0()).await;
    e.posta.tick().await.unwrap();
    for n in 1..=6 {
        e.advance_secs(20);
        e.posta.tick().await.unwrap();
        assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing, "{n}");
    }
    for _ in 0..4 {
        e.advance_secs(20);
        e.posta.tick().await.unwrap();
    }
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::NeedsReview);
    let err = got.error.unwrap();
    assert!(err.contains("after 7 status checks"), "{err}");
    assert!(err.contains("Check the account"), "{err}");
    assert_eq!(e.platform.state.lock().unwrap().check_calls, 7);
    assert_eq!(e.platform.posts().len(), 1, "sent once");
}

#[tokio::test]
async fn default_cap_is_ninety_checks_twenty_seconds_apart() {
    let c = SchedulerConfig::default();
    assert_eq!(c.max_pending_checks, 90);
    assert_eq!(c.pending_interval, D::seconds(20));
    assert_eq!(c.max_pending_errors, 5);
    assert_eq!(
        c.pending_ramp,
        [2, 3, 5, 8, 13].map(D::seconds).to_vec(),
        "the first checks come sooner"
    );
}

/// `pending_next_at` and `pending_waited_ms` of a post, from the database.
fn pending_row(dir: &std::path::Path, id: &str) -> (Option<chrono::DateTime<chrono::Utc>>, i64) {
    let c = rusqlite::Connection::open(dir.join("posta.db")).unwrap();
    let (at, waited): (Option<String>, i64) = c
        .query_row(
            "SELECT pending_next_at, pending_waited_ms FROM posts WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let at = at.map(|s| {
        chrono::DateTime::parse_from_rfc3339(&s)
            .unwrap()
            .with_timezone(&chrono::Utc)
    });
    (at, waited)
}

fn checks(p: &Platform) -> u32 {
    p.state.lock().unwrap().check_calls
}

#[tokio::test]
async fn ready_post_is_published_after_two_seconds() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Processing {
        checks: 0,
        finalize: true,
    });
    let p = e.schedule(&ch.id, "text", t0()).await;
    e.posta.tick().await.unwrap();
    assert_eq!(
        pending_row(e.dir.path(), &p.id).0,
        Some(t0() + D::seconds(2))
    );
    e.advance_secs(1);
    e.posta.tick().await.unwrap();
    assert_eq!(checks(&e.platform), 0, "not before 2 s");
    e.advance_secs(1);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(got.published_at, Some(t0() + D::seconds(2)));
    assert_eq!(e.platform.state.lock().unwrap().finalize_calls, 1);
    assert_eq!(e.platform.posts().len(), 1, "published once");
}

#[tokio::test]
async fn checks_ramp_up_to_the_interval() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Never);
    let p = e.schedule(&ch.id, "video", t0()).await;
    e.posta.tick().await.unwrap();
    let mut at = t0();
    let mut waited = 0;
    for (n, wait) in [2, 3, 5, 8, 13, 20, 20, 20].into_iter().enumerate() {
        at += D::seconds(wait);
        waited += wait * 1000;
        assert_eq!(
            pending_row(e.dir.path(), &p.id),
            (Some(at), waited),
            "wait {n}"
        );
        // Nothing a second early, one check on time.
        e.clock.set(at - D::seconds(1));
        e.posta.tick().await.unwrap();
        assert_eq!(checks(&e.platform), n as u32, "early {n}");
        e.clock.set(at);
        e.posta.tick().await.unwrap();
        assert_eq!(checks(&e.platform), n as u32 + 1, "on time {n}");
        assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    }
}

#[tokio::test]
async fn default_budget_is_still_thirty_minutes() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Never);
    let p = e.schedule(&ch.id, "video", t0()).await;
    e.posta.tick().await.unwrap();
    let mut last = t0();
    while let (Some(at), _) = pending_row(e.dir.path(), &p.id) {
        assert!(checks(&e.platform) < 200, "runaway polling");
        last = at;
        e.clock.set(at);
        e.posta.tick().await.unwrap();
    }
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::NeedsReview);
    // Before: 90 checks, the last after 30 minutes. Now: five ramp checks
    // (31 s), then every 20 s until 30 minutes of waiting are used up.
    assert!(last - t0() >= D::minutes(30), "{}", last - t0());
    assert_eq!(last, t0() + D::seconds(1811));
    assert_eq!(checks(&e.platform), 94);
    let err = got.error.unwrap();
    assert!(err.contains("after 94 status checks"), "{err}");
    assert_eq!(e.platform.posts().len(), 1, "sent once");
}

#[tokio::test]
async fn provider_can_ask_for_its_own_wait() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Processing {
        checks: 2,
        finalize: false,
    });
    e.platform.state.lock().unwrap().check_after = Some(7);
    let p = e.schedule(&ch.id, "video", t0()).await;
    e.posta.tick().await.unwrap();
    // The publish answer asked for 7 s instead of the ramp's 2 s.
    assert_eq!(
        pending_row(e.dir.path(), &p.id),
        (Some(t0() + D::seconds(7)), 7000)
    );
    e.advance_secs(2);
    e.posta.tick().await.unwrap();
    assert_eq!(checks(&e.platform), 0);
    e.advance_secs(5);
    e.posta.tick().await.unwrap();
    assert_eq!(checks(&e.platform), 1);
    assert_eq!(
        pending_row(e.dir.path(), &p.id),
        (Some(t0() + D::seconds(14)), 14000)
    );
    // Without a wish the ramp continues at its step (the third wait: 5 s).
    e.platform.state.lock().unwrap().check_after = None;
    e.advance_secs(7);
    e.posta.tick().await.unwrap();
    assert_eq!(checks(&e.platform), 2);
    assert_eq!(
        pending_row(e.dir.path(), &p.id),
        (Some(t0() + D::seconds(19)), 19000)
    );
    e.advance_secs(5);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(e.platform.posts().len(), 1);
}

#[tokio::test]
async fn provider_wish_is_kept_within_bounds() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Never);
    e.platform.state.lock().unwrap().check_after = Some(0);
    let p = e.schedule(&ch.id, "video", t0()).await;
    e.posta.tick().await.unwrap();
    assert_eq!(
        pending_row(e.dir.path(), &p.id).0,
        Some(t0() + D::seconds(1))
    );
    e.platform.state.lock().unwrap().check_after = Some(3600);
    e.advance_secs(1);
    e.posta.tick().await.unwrap();
    assert_eq!(
        pending_row(e.dir.path(), &p.id).0,
        Some(t0() + D::seconds(1) + D::minutes(5))
    );
}

#[tokio::test]
async fn restart_mid_ramp_resumes_at_the_same_step() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Processing {
        checks: 3,
        finalize: true,
    });
    let p = e.schedule(&ch.id, "video", t0()).await;
    e.posta.tick().await.unwrap();
    e.advance_secs(2);
    e.posta.tick().await.unwrap();
    e.advance_secs(3);
    e.posta.tick().await.unwrap();
    assert_eq!(checks(&e.platform), 2);
    let before = pending_row(e.dir.path(), &p.id);
    assert_eq!(before, (Some(t0() + D::seconds(10)), 10_000));

    // The app quits and starts again, a minute later.
    let dir = e.dir.path().to_path_buf();
    drop(e.posta);
    e.clock.advance(D::seconds(60));
    let posta = open_oauth(
        &dir,
        &e.clock,
        e.platform.provider(),
        SchedulerConfig::default(),
    );
    assert_eq!(posta.recover_interrupted().await.unwrap(), 0);
    assert_eq!(
        posta.get_post(&p.id).await.unwrap().status,
        PostStatus::Publishing,
        "not needs_review"
    );
    assert_eq!(pending_row(&dir, &p.id), before, "same step, same budget");

    // The overdue check runs at once; the next waits the ramp's 8 s.
    posta.tick().await.unwrap();
    assert_eq!(checks(&e.platform), 3);
    let now = t0() + D::seconds(65);
    assert_eq!(
        pending_row(&dir, &p.id),
        (Some(now + D::seconds(8)), 18_000)
    );
    e.clock.advance(D::seconds(7));
    posta.tick().await.unwrap();
    assert_eq!(checks(&e.platform), 3);
    e.clock.advance(D::seconds(1));
    posta.tick().await.unwrap();
    let got = posta.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(e.platform.state.lock().unwrap().finalize_calls, 1);
    assert_eq!(e.platform.posts().len(), 1, "never sent twice");
}

#[tokio::test]
async fn time_the_app_was_closed_does_not_use_the_budget() {
    // Budget: 3 × 20 s = 60 s of waiting.
    let config = SchedulerConfig {
        max_pending_checks: 3,
        ..Default::default()
    };
    let e = OEnv::with(|p| p, config.clone()).await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Never);
    let p = e.schedule(&ch.id, "video", t0()).await;
    e.posta.tick().await.unwrap();
    e.advance_secs(2);
    e.posta.tick().await.unwrap();
    assert_eq!(checks(&e.platform), 1);

    // Closed for three hours.
    let dir = e.dir.path().to_path_buf();
    drop(e.posta);
    e.clock.advance(D::hours(3));
    let posta = open_oauth(&dir, &e.clock, e.platform.provider(), config);
    assert_eq!(posta.recover_interrupted().await.unwrap(), 0);
    posta.tick().await.unwrap();
    assert_eq!(checks(&e.platform), 2);
    assert_eq!(
        posta.get_post(&p.id).await.unwrap().status,
        PostStatus::Publishing,
        "still polling after the restart"
    );
    assert_eq!(pending_row(&dir, &p.id).1, 10_000);
}

#[tokio::test]
async fn platform_failure_while_pending_fails_the_post() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Fails);
    let p = e.schedule(&ch.id, "video", t0()).await;
    e.posta.tick().await.unwrap();
    e.advance_secs(20);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(got.error.as_deref(), Some("video too short"));
}

#[tokio::test]
async fn failing_status_checks_end_in_review_after_five() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::StatusDown);
    let p = e.schedule(&ch.id, "video", t0()).await;
    e.posta.tick().await.unwrap();
    for n in 1..=4 {
        e.advance_secs(20);
        e.posta.tick().await.unwrap();
        assert_eq!(
            e.post(&p.id).await.status,
            PostStatus::Publishing,
            "check {n}"
        );
    }
    e.advance_secs(20);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::NeedsReview);
    assert!(got.error.unwrap().contains("kept failing"));
}

#[tokio::test]
async fn refused_token_during_checks_is_refreshed() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.set_mode(PublishMode::Processing {
        checks: 0,
        finalize: true,
    });
    let p = e.schedule(&ch.id, "video", t0()).await;
    e.posta.tick().await.unwrap();
    e.platform.expire_access();
    e.advance_secs(20);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(e.platform.refreshes(), 1);
}

// -------------------------------------------------------------------- media

#[tokio::test]
async fn media_goes_through_the_host_and_is_deleted_after() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let m = e.posta.import_media(png(e.dir.path())).await.unwrap();
    e.platform.set_mode(PublishMode::Processing {
        checks: 0,
        finalize: false,
    });
    let p = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "pic".into(),
            media: vec![m.id.clone()],
            per_channel: [(
                ch.id.clone(),
                ChannelOverride {
                    content: None,
                    settings: Some(json!({"visibility": "public"})),
                },
            )]
            .into(),
            mode: PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    e.posta.tick().await.unwrap();
    let uploads = e.host.uploads.lock().unwrap().clone();
    assert_eq!(uploads.len(), 1);
    let (key, ct, size) = &uploads[0];
    assert!(
        key.starts_with(&format!("posta/{}/", p.id)) && key.ends_with(".png"),
        "{key}"
    );
    assert_eq!(ct, "image/png");
    assert!(*size > 0);
    assert_eq!(
        e.platform.posts()[0].body["media_urls"],
        json!([format!("https://fake.host/{key}")])
    );
    // Still pending: the platform may still fetch it.
    assert!(e.host.deletes.lock().unwrap().is_empty());
    e.advance_secs(20);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(e.host.deletes.lock().unwrap().clone(), vec![key.clone()]);
}

#[tokio::test]
async fn media_without_a_bucket_is_refused_early_and_late() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let m = e.posta.import_media(png(e.dir.path())).await.unwrap();
    e.posta.set_media_host(None);
    let mut new = NewPost {
        channel_ids: vec![ch.id.clone()],
        content: "pic".into(),
        media: vec![m.id.clone()],
        per_channel: [(
            ch.id.clone(),
            ChannelOverride {
                content: None,
                settings: Some(json!({"visibility": "public"})),
            },
        )]
        .into(),
        mode: PostMode::Now,
        ..Default::default()
    };
    let err = e.posta.create_post(new.clone()).await.unwrap_err();
    assert_eq!(err.code(), "media_host_required");
    assert!(
        err.to_string().contains("Connect a storage bucket"),
        "{err}"
    );
    // Drafts are fine.
    new.mode = PostMode::Draft;
    e.posta.create_post(new.clone()).await.unwrap();

    // Scheduled while a bucket existed, sent after it was removed.
    let host = std::sync::Arc::new(FakeHost::default());
    e.posta.set_media_host(Some(host));
    new.mode = PostMode::Now;
    let p = e.posta.create_post(new).await.unwrap().remove(0);
    e.posta.set_media_host(None);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(
        got.error
            .unwrap()
            .starts_with("Mock OAuth (testing) fetches media")
    );
    assert!(e.platform.posts().is_empty());
}

// ----------------------------------------------------- settings and text

#[tokio::test]
async fn settings_are_validated_before_scheduling() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let base = NewPost {
        channel_ids: vec![ch.id.clone()],
        content: "x".into(),
        mode: PostMode::Now,
        ..Default::default()
    };
    let with = |s: serde_json::Value| {
        let mut n = base.clone();
        n.per_channel.insert(
            ch.id.clone(),
            ChannelOverride {
                content: None,
                settings: Some(s),
            },
        );
        n
    };
    let msg = |r: Result<Vec<Post>>| r.unwrap_err().to_string();
    assert_eq!(
        msg(e.posta.create_post(base.clone()).await),
        "Mock OAuth (testing): Visibility is required"
    );
    assert_eq!(
        msg(e
            .posta
            .create_post(with(json!({"visibility": "friends"})))
            .await),
        "Mock OAuth (testing): Visibility has an unknown choice `friends`"
    );
    assert_eq!(
        msg(e
            .posta
            .create_post(with(
                json!({"visibility": "public", "title": "t".repeat(51)})
            ))
            .await),
        "Mock OAuth (testing): Title can be at most 50 characters"
    );
    // validate_post runs the same checks without saving.
    assert!(e.posta.validate_post(&base).await.is_err());
    assert!(
        e.posta
            .validate_post(&with(json!({"visibility": "private"})))
            .await
            .is_ok()
    );
    assert!(
        e.posta
            .list_posts(None, None, None)
            .await
            .unwrap()
            .is_empty()
    );
    // Drafts are not checked.
    let mut draft = base.clone();
    draft.mode = PostMode::Draft;
    assert!(e.posta.create_post(draft).await.is_ok());

    // Scheduling a draft later runs the checks too.
    let d = e
        .posta
        .list_posts(None, None, None)
        .await
        .unwrap()
        .remove(0);
    let err = e
        .posta
        .update_post(
            &d.id,
            PostPatch {
                status: Some(PostStatus::Scheduled),
                publish_at: Some(t0()),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Visibility is required"), "{err}");
}

#[tokio::test]
async fn weighted_length_counts_like_x() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let post = |text: String| NewPost {
        channel_ids: vec![ch.id.clone()],
        content: text,
        per_channel: [(
            ch.id.clone(),
            ChannelOverride {
                content: None,
                settings: Some(json!({"visibility": "public"})),
            },
        )]
        .into(),
        mode: PostMode::Now,
        ..Default::default()
    };
    // CJK counts double: 140 fit, 141 do not.
    assert!(e.posta.validate_post(&post("日".repeat(140))).await.is_ok());
    let err = e
        .posta
        .validate_post(&post("日".repeat(141)))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("this one has 282"), "{err}");
    // A link counts 23 whatever its length.
    let long = format!(
        "{} https://example.com/{}",
        "a".repeat(256),
        "x".repeat(200)
    );
    assert!(e.posta.validate_post(&post(long)).await.is_ok());
    // The composer's HTML is converted before counting.
    let html = format!("<p>{}</p>", "b".repeat(280));
    assert!(e.posta.validate_post(&post(html)).await.is_ok());
}

#[tokio::test]
async fn composer_html_is_converted_before_sending() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.schedule(
        &ch.id,
        "<p>Hello <strong>bold</strong></p><p>second &amp; last</p>",
        t0(),
    )
    .await;
    // No tag at all: sent exactly as typed (`a < b` is not a tag).
    e.schedule(&ch.id, "plain: a < b & c > d", t0()).await;
    e.posta.tick().await.unwrap();
    let mut texts: Vec<String> = e
        .platform
        .posts()
        .iter()
        .map(|p| p.body["text"].as_str().unwrap().to_string())
        .collect();
    texts.sort();
    assert_eq!(texts, ["Hello 𝗯𝗼𝗹𝗱\nsecond & last", "plain: a < b & c > d"]);
    // Stored content is unchanged.
    let stored: Vec<String> = e
        .posta
        .list_posts(None, None, None)
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.content)
        .collect();
    assert!(stored.iter().any(|c| c.starts_with("<p>Hello")));
}

// ------------------------------------------------- platform-side scheduling

#[tokio::test]
async fn platform_holds_far_enough_posts() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let at = t0() + D::hours(2);
    let draft = NewPost {
        channel_ids: vec![ch.id.clone()],
        content: "x".into(),
        publish_at: Some(at),
        mode: PostMode::Schedule,
        ..Default::default()
    };
    assert_eq!(
        e.posta.predict_send_from(&draft).await.unwrap()[&ch.id],
        SendFrom::Platform
    );
    let mut soon = draft.clone();
    soon.publish_at = Some(t0() + D::minutes(5));
    assert_eq!(
        e.posta.predict_send_from(&soon).await.unwrap()[&ch.id],
        SendFrom::ThisComputer
    );
    let mut threaded = draft.clone();
    threaded.thread.push(ThreadItem {
        content: "reply".into(),
        ..Default::default()
    });
    assert_eq!(
        e.posta.predict_send_from(&threaded).await.unwrap()[&ch.id],
        SendFrom::ThisComputer
    );

    let p = e.schedule(&ch.id, "held", at).await;
    assert_eq!(p.send_from, SendFrom::Platform);
    // Handed over at once, with the publish time.
    e.posta.tick().await.unwrap();
    let posts = e.platform.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].body["scheduled_at"], json!(at.timestamp()));
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Scheduled);
    assert_eq!(got.release_url.as_deref(), Some("https://mock.example/p1"));
    assert_eq!(e.posta.scheduler_status().await.unwrap().next_post_at, None);
    // It can't be edited here any more.
    let err = e
        .posta
        .update_post(
            &p.id,
            PostPatch {
                content: Some("y".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("already scheduled on the platform")
    );
    // Never sent again; published at its time.
    e.clock.advance(D::hours(1));
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Scheduled);
    e.clock.advance(D::hours(1));
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published);
    assert_eq!(got.published_at, Some(at));
    assert_eq!(e.platform.posts().len(), 1);
}

#[tokio::test]
async fn far_future_post_is_handed_over_inside_the_window() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let at = t0() + D::days(40);
    let p = e.schedule(&ch.id, "far", at).await;
    assert_eq!(p.send_from, SendFrom::Platform);
    e.posta.tick().await.unwrap();
    assert!(e.platform.posts().is_empty(), "not yet: outside 30 days");
    let next = e
        .posta
        .scheduler_status()
        .await
        .unwrap()
        .next_post_at
        .unwrap();
    assert_eq!(next, at - D::days(30) + D::minutes(10));
    e.clock.set(next);
    e.posta.tick().await.unwrap();
    assert_eq!(e.platform.posts().len(), 1);
}

#[tokio::test]
async fn late_hand_off_falls_back_to_this_computer() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let at = t0() + D::hours(2);
    let p = e.schedule(&ch.id, "x", at).await;
    // The computer was off until 5 minutes before the post.
    e.clock.set(at - D::minutes(5));
    e.posta.tick().await.unwrap();
    assert!(e.platform.posts().is_empty());
    let got = e.post(&p.id).await;
    assert_eq!(got.send_from, SendFrom::ThisComputer);
    assert_eq!(got.status, PostStatus::Scheduled);
    e.clock.set(at);
    e.posta.tick().await.unwrap();
    let posts = e.platform.posts();
    assert_eq!(posts.len(), 1);
    assert!(posts[0].body.get("scheduled_at").is_none());
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn now_posts_and_threads_are_sent_from_this_computer() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let posts = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "root".into(),
            per_channel: [(
                ch.id.clone(),
                ChannelOverride {
                    content: None,
                    settings: Some(json!({"visibility": "public"})),
                },
            )]
            .into(),
            thread: vec![ThreadItem {
                content: "reply".into(),
                ..Default::default()
            }],
            publish_at: Some(t0() + D::hours(1)),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(posts.iter().all(|p| p.send_from == SendFrom::ThisComputer));
    e.clock.advance(D::hours(1));
    e.posta.tick().await.unwrap();
    e.posta.tick().await.unwrap();
    let sent = e.platform.posts();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].body["reply_to"], json!("p1"));
}

// -------------------------------------------------------------------- tools

#[tokio::test]
async fn tools_return_dynamic_lists_and_refresh() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    e.platform.expire_access();
    let v = e
        .posta
        .run_provider_tool(&ch.id, "boards", json!({}))
        .await
        .unwrap();
    assert_eq!(
        v,
        json!([{"value": "b1", "label": "Recipes"}, {"value": "b2", "label": "Travel"}])
    );
    assert_eq!(e.platform.refreshes(), 1);
    let err = e
        .posta
        .run_provider_tool(&ch.id, "nope", json!({}))
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "Mock OAuth (testing) has no tool `nope`");
}

#[tokio::test]
async fn provider_description_has_the_additions() {
    let e = OEnv::new().await;
    let info = e.posta.providers().await.remove(0);
    assert_eq!(info.auth_kind, AuthKind::Oauth);
    assert_eq!(info.editor, "normal");
    assert!(info.needs_media_host);
    assert!(info.account_selection);
    assert_eq!(
        info.platform_scheduling,
        Some(PlatformScheduling {
            min_lead_minutes: 10,
            max_lead_minutes: 43200
        })
    );
    assert_eq!(info.tools[0].name, "boards");
    let v = serde_json::to_value(&info).unwrap();
    assert_eq!(v["oauth"]["anyPort"], json!(true));
    assert_eq!(
        v["oauth"]["redirectUri"],
        json!("http://127.0.0.1:*/callback")
    );
    assert_eq!(v["settingsFields"][0]["key"], json!("visibility"));
    assert_eq!(v["settingsFields"][0]["required"], json!(true));
    assert_eq!(v["settingsFields"][2]["optionsTool"], json!("boards"));
    assert_eq!(v["fields"][1]["required"], json!(false));
    let _ = Duration::ZERO;
}
