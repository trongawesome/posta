//! Scheduler rules, on simulated time with the mock provider.

mod common;

use std::time::Duration;

use common::*;
use posta_core::providers::mock::{MockBehavior, MockProvider};
use posta_core::*;

#[tokio::test]
async fn publishes_when_due_and_only_once() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e
        .schedule(&ch.id, "hello", t0() + chrono::Duration::minutes(5))
        .await;
    assert_eq!(p.status, PostStatus::Scheduled);

    assert_eq!(e.posta.tick().await.unwrap(), 0, "not due yet");
    assert_eq!(e.mock.attempts(), 0);

    e.advance_min(5);
    assert_eq!(e.posta.tick().await.unwrap(), 1);
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Published);
    assert_eq!(p.published_at, Some(t0() + chrono::Duration::minutes(5)));
    assert_eq!(
        p.release_url.as_deref(),
        Some("https://mock.invalid/post/1")
    );
    assert_eq!(e.mock.published()[0].content, "hello");

    e.advance_min(60);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.attempts(), 1, "a published post is never sent again");
    let log = e.posta.attempts(&p.id).await.unwrap();
    assert_eq!(log, vec![(1, "published".to_string(), None)]);
}

#[tokio::test]
async fn unknown_outcome_goes_to_review_and_is_never_retried() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "x", t0()).await;
    e.mock
        .fail_next(ProviderError::Unknown("connection reset".into()));
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::NeedsReview);
    let err = got.error.unwrap();
    assert!(err.contains("Check the account"), "{err}");
    assert!(err.contains("connection reset"), "{err}");

    for _ in 0..5 {
        e.advance_min(30);
        e.posta.tick().await.unwrap();
    }
    assert_eq!(e.mock.attempts(), 1);
    assert_eq!(e.posta.late_posts().await.unwrap().len(), 0);
}

#[tokio::test]
async fn timeout_is_unknown_outcome() {
    let e = env_with(
        MockProvider::new(),
        SchedulerConfig {
            publish_timeout: Duration::from_millis(100),
            ..Default::default()
        },
    );
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "x", t0()).await;
    e.mock.push(MockBehavior::Hang);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::NeedsReview);
    assert!(got.error.unwrap().contains("did not answer in time"));
    e.advance_min(10);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.attempts(), 1);
}

#[tokio::test]
async fn provider_panic_is_unknown_outcome() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "x", t0()).await;
    e.mock.push(MockBehavior::Panic);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::NeedsReview);
}

#[tokio::test]
async fn retryable_failures_retry_with_backoff_then_fail() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "x", t0()).await;
    for _ in 0..3 {
        e.mock.fail_next(ProviderError::Retryable("503".into()));
    }

    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Scheduled);
    assert!(got.error.unwrap().contains("Attempt 1 of 3"));

    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.attempts(), 1, "waits for the backoff");

    e.advance_min(2);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.attempts(), 2);
    e.advance_min(2);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.attempts(), 3);
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("gave up after 3 attempts"));

    e.advance_min(60);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.attempts(), 3);
}

#[tokio::test]
async fn retryable_then_success_publishes() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "x", t0()).await;
    e.mock.fail_next(ProviderError::Retryable("busy".into()));
    e.posta.tick().await.unwrap();
    e.advance_min(2);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Published);
    assert_eq!(got.error, None);
    assert_eq!(e.mock.published().len(), 1);
}

#[tokio::test]
async fn bad_body_fails_with_message() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "x", t0()).await;
    e.mock
        .fail_next(ProviderError::BadBody("text too long".into()));
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(got.error.as_deref(), Some("text too long"));
    e.advance_min(10);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.attempts(), 1);
    assert!(!e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
}

#[tokio::test]
async fn disconnected_fails_and_flags_channel() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "x", t0()).await;
    let q = e
        .schedule(&ch.id, "y", t0() + chrono::Duration::minutes(1))
        .await;
    e.mock
        .fail_next(ProviderError::Disconnected("account suspended".into()));
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert_eq!(got.error.as_deref(), Some("account suspended"));
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);

    // Later posts on the channel fail without calling the platform.
    e.advance_min(1);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&q.id).await.status, PostStatus::Failed);
    assert_eq!(e.mock.attempts(), 1);

    // Reconnecting clears the flag.
    let again = e.channel("A").await;
    assert_eq!(again.id, ch.id);
    assert!(!again.needs_reconnect);
}

#[tokio::test]
async fn refresh_token_refreshes_once_and_retries() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "x", t0()).await;
    e.mock.fail_next(ProviderError::RefreshToken);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(e.mock.refreshes(), 1);
    assert_eq!(e.mock.published()[0].token.as_deref(), Some("refreshed-1"));
}

#[tokio::test]
async fn refresh_token_that_cannot_refresh_needs_reconnect() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "x", t0()).await;
    e.mock.set_refresh_ok(false);
    e.mock.fail_next(ProviderError::RefreshToken);
    e.posta.tick().await.unwrap();
    let got = e.post(&p.id).await;
    assert_eq!(got.status, PostStatus::Failed);
    assert!(got.error.unwrap().contains("reconnect"));
    assert!(e.posta.get_channel(&ch.id).await.unwrap().needs_reconnect);
}

async fn thread(e: &Env, ch: &str, delay: u32) -> Vec<Post> {
    e.posta
        .create_post(NewPost {
            channel_ids: vec![ch.into()],
            content: "root".into(),
            thread: vec![
                ThreadItem {
                    content: "one".into(),
                    delay_minutes: Some(delay),
                    ..Default::default()
                },
                ThreadItem {
                    content: "two".into(),
                    delay_minutes: Some(delay),
                    ..Default::default()
                },
            ],
            publish_at: Some(t0()),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn thread_replies_follow_root_with_delay() {
    let e = env();
    let ch = e.channel("A").await;
    let posts = thread(&e, &ch.id, 5).await;
    assert_eq!(posts.len(), 3);
    assert_eq!(posts[1].parent_id.as_deref(), Some(posts[0].id.as_str()));
    assert_eq!(posts[2].parent_id.as_deref(), Some(posts[1].id.as_str()));

    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&posts[0].id).await.status, PostStatus::Published);
    assert_eq!(e.post(&posts[1].id).await.status, PostStatus::Scheduled);
    assert_eq!(
        e.post(&posts[1].id).await.publish_at,
        Some(t0() + chrono::Duration::minutes(5))
    );

    e.advance_min(4);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published().len(), 1, "delay not over");

    e.advance_min(1);
    e.posta.tick().await.unwrap();
    e.advance_min(5);
    e.posta.tick().await.unwrap();

    let calls = e.mock.published();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0].content, "root");
    assert_eq!(calls[0].reply_to, None);
    assert_eq!(calls[1].content, "one");
    assert_eq!(calls[1].reply_to.as_deref(), Some("mock-1"));
    assert_eq!(calls[1].thread_root.as_deref(), Some("mock-1"));
    assert_eq!(calls[2].content, "two");
    assert_eq!(calls[2].reply_to.as_deref(), Some("mock-2"));
    assert_eq!(calls[2].thread_root.as_deref(), Some("mock-1"));
    for p in &posts {
        assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    }
}

#[tokio::test]
async fn thread_without_delay_runs_in_consecutive_ticks() {
    let e = env();
    let ch = e.channel("A").await;
    let posts = thread(&e, &ch.id, 0).await;
    for _ in 0..3 {
        e.posta.tick().await.unwrap();
    }
    for p in &posts {
        assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    }
}

#[tokio::test]
async fn failed_reply_keeps_earlier_posts_published() {
    let e = env();
    let ch = e.channel("A").await;
    let posts = thread(&e, &ch.id, 0).await;
    e.posta.tick().await.unwrap();
    e.mock
        .fail_next(ProviderError::BadBody("reply rejected".into()));
    e.posta.tick().await.unwrap();
    e.posta.tick().await.unwrap();

    assert_eq!(e.post(&posts[0].id).await.status, PostStatus::Published);
    let one = e.post(&posts[1].id).await;
    assert_eq!(one.status, PostStatus::Failed);
    assert_eq!(one.error.as_deref(), Some("reply rejected"));
    let two = e.post(&posts[2].id).await;
    assert_eq!(two.status, PostStatus::Failed);
    assert!(two.error.unwrap().contains("earlier post"));
    assert_eq!(e.mock.attempts(), 2);
}

#[tokio::test]
async fn catch_up_within_window_sends() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "x", t0()).await;
    e.advance_min(10); // asleep for exactly the window
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn late_beyond_window_waits_for_user() {
    let e = env();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "send me", t0()).await;
    let q = e.schedule(&ch.id, "skip me", t0()).await;
    e.advance_min(11);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.attempts(), 0);

    let late = e.posta.late_posts().await.unwrap();
    assert_eq!(late.len(), 2);
    assert_eq!(e.posta.scheduler_status().await.unwrap().late_count, 2);

    e.posta.resolve_late(&p.id, LateAction::Send).await.unwrap();
    e.posta.resolve_late(&q.id, LateAction::Skip).await.unwrap();
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(e.post(&q.id).await.status, PostStatus::Draft);
    assert_eq!(e.mock.published().len(), 1);
    assert_eq!(e.posta.late_posts().await.unwrap().len(), 0);
}

#[tokio::test]
async fn late_window_is_a_setting() {
    let e = env();
    assert_eq!(e.posta.late_window_minutes().await.unwrap(), 10);
    e.posta.set_late_window_minutes(60).await.unwrap();
    let ch = e.channel("A").await;
    let p = e.schedule(&ch.id, "x", t0()).await;
    e.advance_min(45);
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn publishing_at_startup_becomes_needs_review() {
    let dir = tempfile::tempdir().unwrap();
    let clock = MockClock::new(t0());
    let first_mock = std::sync::Arc::new(MockProvider::new());
    let first = open_at(
        dir.path(),
        clock.clone(),
        first_mock.clone(),
        SchedulerConfig::default(),
    );
    let mut f = Fields::new();
    f.insert("name".into(), serde_json::json!("A"));
    let ch = first.add_channel("mock", f).await.unwrap();
    let p = first
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "x".into(),
            publish_at: Some(t0()),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);

    // The first process hangs mid-send and then "crashes" (is abandoned).
    first_mock.push(MockBehavior::Hang);
    let handles = first.dispatch_due().await.unwrap();
    for _ in 0..100 {
        if first.get_post(&p.id).await.unwrap().status == PostStatus::Publishing {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        first.get_post(&p.id).await.unwrap().status,
        PostStatus::Publishing
    );
    for h in handles {
        h.abort();
    }

    // A new process starts the scheduler on the same data, once the first
    // one has stopped confirming its claim.
    clock.advance(chrono::Duration::from_std(posta_core::scheduler::CLAIM_STALE).unwrap());
    clock.advance(chrono::Duration::seconds(1));
    let second_mock = std::sync::Arc::new(MockProvider::new());
    let second = open_at(
        dir.path(),
        clock,
        second_mock.clone(),
        SchedulerConfig::default(),
    );
    second
        .run_scheduler(tokio::time::sleep(Duration::from_millis(300)))
        .await
        .unwrap();
    let got = second.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::NeedsReview);
    assert!(got.error.unwrap().contains("stopped while sending"));
    assert_eq!(second_mock.attempts(), 0, "never re-sent");
}

#[tokio::test]
async fn a_send_in_progress_elsewhere_is_not_taken_for_interrupted() {
    // `posta post create --now` (one process) is sending when the app's
    // scheduler (another) starts: the app used to mark the post
    // needs_review, and the sender then overwrote that with its result.
    let dir = tempfile::tempdir().unwrap();
    let clock = MockClock::new(t0());
    let sender_mock = std::sync::Arc::new(MockProvider::new());
    let sender = open_at(
        dir.path(),
        clock.clone(),
        sender_mock.clone(),
        SchedulerConfig::default(),
    );
    let mut f = Fields::new();
    f.insert("name".into(), serde_json::json!("A"));
    let ch = sender.add_channel("mock", f).await.unwrap();
    let p = sender
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "x".into(),
            publish_at: Some(t0()),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    sender_mock.push(MockBehavior::Delay(Duration::from_millis(3000)));
    let handles = sender.dispatch_due().await.unwrap();
    for _ in 0..100 {
        if sender.get_post(&p.id).await.unwrap().status == PostStatus::Publishing {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let app_mock = std::sync::Arc::new(MockProvider::new());
    let app = open_at(
        dir.path(),
        clock.clone(),
        app_mock.clone(),
        SchedulerConfig::default(),
    );
    app.run_scheduler(tokio::time::sleep(Duration::from_millis(200)))
        .await
        .unwrap();
    assert_eq!(
        app.get_post(&p.id).await.unwrap().status,
        PostStatus::Publishing,
        "a fresh claim of a live process is left alone"
    );
    for h in handles {
        h.await.unwrap();
    }
    let got = app.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published, "{:?}", got.error);
    assert_eq!(sender_mock.attempts() + app_mock.attempts(), 1);
}

#[tokio::test]
async fn a_result_after_a_takeover_does_not_overwrite_it() {
    // The sender stopped confirming its claim (it hung for longer than
    // CLAIM_STALE); another scheduler marked the post for review. A late
    // answer of the sender must not turn it back into something else.
    let dir = tempfile::tempdir().unwrap();
    let clock = MockClock::new(t0());
    let sender_mock = std::sync::Arc::new(MockProvider::new());
    let sender = open_at(
        dir.path(),
        clock.clone(),
        sender_mock.clone(),
        SchedulerConfig::default(),
    );
    let mut f = Fields::new();
    f.insert("name".into(), serde_json::json!("A"));
    let ch = sender.add_channel("mock", f).await.unwrap();
    let p = sender
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "x".into(),
            publish_at: Some(t0()),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    sender_mock.push(MockBehavior::Delay(Duration::from_millis(2000)));
    let handles = sender.dispatch_due().await.unwrap();
    for _ in 0..100 {
        if sender.get_post(&p.id).await.unwrap().status == PostStatus::Publishing {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    clock.advance(chrono::Duration::from_std(posta_core::scheduler::CLAIM_STALE).unwrap());
    clock.advance(chrono::Duration::seconds(1));
    let other = open_at(
        dir.path(),
        clock.clone(),
        std::sync::Arc::new(MockProvider::new()),
        SchedulerConfig::default(),
    );
    assert_eq!(other.recover_interrupted().await.unwrap(), 1);
    for h in handles {
        h.await.unwrap();
    }
    let got = other.get_post(&p.id).await.unwrap();
    assert_eq!(got.status, PostStatus::NeedsReview, "{:?}", got.error);
}

// Unix: a lock file is deleted while open and a new one made at its path.
// On Windows the deleted file stays "delete pending" until closed, so no
// second file (and no second scheduler) can appear while it is held.
#[cfg(unix)]
#[tokio::test]
async fn scheduler_stops_when_its_lock_file_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let e = open_at(
        dir.path(),
        MockClock::new(t0()),
        std::sync::Arc::new(MockProvider::new()),
        SchedulerConfig::default(),
    );
    let lock = e.scheduler_lock().unwrap().unwrap();
    assert!(lock.still_held());
    let run = e.run_scheduler_locked(
        lock,
        tokio::time::sleep(Duration::from_secs(20)),
        Duration::from_millis(50),
    );
    let remove = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        std::fs::remove_file(dir.path().join("scheduler.lock")).unwrap();
        // Without the check a second scheduler could lock a new file now.
        assert!(e.scheduler_lock().unwrap().is_some());
    };
    let (r, ()) = tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(run, remove) })
        .await
        .expect("stopped well before its shutdown");
    let err = r.unwrap_err().to_string();
    assert!(err.contains("lock file"), "{err}");
    // Recorded for the fronts (the app's banner, `posta workspaces list`).
    let problem = posta_core::scheduler_state::scheduler_problem(dir.path()).unwrap();
    assert!(problem.reason.contains("lock file"), "{problem:?}");
    // A scheduler that starts clears it.
    let lock = e.scheduler_lock().unwrap().unwrap();
    e.run_scheduler_locked(lock, async {}, Duration::from_secs(1))
        .await
        .unwrap();
    assert!(posta_core::scheduler_state::scheduler_problem(dir.path()).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn per_provider_concurrency_limit() {
    let mock = MockProvider::with_id("mock", 2);
    mock.set_default_delay(Some(Duration::from_millis(150)));
    let e = env_with(mock, SchedulerConfig::default());
    let ch = e.channel("A").await;
    for i in 0..5 {
        e.schedule(&ch.id, &format!("p{i}"), t0()).await;
    }
    assert_eq!(e.posta.tick().await.unwrap(), 5);
    assert_eq!(e.mock.published().len(), 5);
    assert_eq!(e.mock.max_in_flight(), 2);
}

#[tokio::test]
async fn run_scheduler_publishes_on_real_time() {
    let dir = tempfile::tempdir().unwrap();
    let mock = std::sync::Arc::new(MockProvider::new());
    let mut registry = ProviderRegistry::new();
    registry.register(mock.clone());
    let posta = Posta::open_with(
        dir.path(),
        PostaOptions {
            clock: std::sync::Arc::new(SystemClock),
            secrets: Box::new(MemorySecretStore::default()),
            registry,
            config: SchedulerConfig {
                poll_interval: Duration::from_millis(200),
                ..Default::default()
            },
        },
    )
    .unwrap();
    let mut f = Fields::new();
    f.insert("name".into(), serde_json::json!("A"));
    let ch = posta.add_channel("mock", f).await.unwrap();
    let at = chrono::Utc::now() + chrono::Duration::milliseconds(300);
    let p = posta
        .create_post(NewPost {
            channel_ids: vec![ch.id],
            content: "x".into(),
            publish_at: Some(at),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    let bg = posta.clone();
    let task = tokio::spawn(async move {
        bg.run_scheduler(tokio::time::sleep(Duration::from_secs(2)))
            .await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(posta.scheduler_status().await.unwrap().running);
    task.await.unwrap().unwrap();
    assert_eq!(
        posta.get_post(&p.id).await.unwrap().status,
        PostStatus::Published
    );
    assert!(!posta.scheduler_status().await.unwrap().running);
}
