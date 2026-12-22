//! Uploads in pieces, and posts a platform holds until their time
//! (`src/held.rs` and the scheduler), against `common::upload`.

mod common;

use common::upload::{PIECE, UEnv};
use posta_core::*;

// ------------------------------------------------------ uploads in stages

#[tokio::test]
async fn held_upload_that_finishes_early_stays_scheduled() {
    let e = UEnv::new().await;
    let p = e.create("hello", Some(120)).await;
    assert_eq!(p.send_from, SendFrom::Platform);
    e.tick().await;
    e.turns(8, 2).await;
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Scheduled);
    assert_eq!(p.send_from, SendFrom::Platform);
    assert_eq!(p.published_at, None);
    assert!(p.release_url.is_some());
    assert_eq!(e.mock.s().videos["v0"].publish_at, p.publish_at);
}

#[tokio::test]
async fn upload_now_that_finishes_is_published() {
    let e = UEnv::new().await;
    let p = e.create("hello", None).await;
    e.tick().await;
    e.turns(8, 2).await;
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Published);
    assert!(p.upload.is_none());
}

#[tokio::test]
async fn post_shows_its_progress() {
    let e = UEnv::new().await;
    let p = e.create("hello", None).await;
    e.tick().await; // accepted
    e.turns(2, 2).await; // opened, one piece
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Publishing);
    assert_eq!(
        p.upload,
        Some(UploadView {
            sent: PIECE,
            total: 20_000_000
        })
    );
}

#[tokio::test]
async fn held_upload_survives_an_hour_offline() {
    let e = UEnv::new().await;
    let p = e.create("hello", Some(180)).await;
    e.tick().await;
    e.turns(2, 2).await;
    e.mock.s().offline = true;
    e.minutes(60).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    e.mock.s().offline = false;
    e.minutes(3).await;
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Scheduled, "{:?}", p.error);
    assert_eq!(e.mock.opened(), 1);
    assert_eq!(e.mock.s().videos.len(), 1);
}

#[tokio::test]
async fn upload_now_fails_after_30_min_without_progress() {
    let e = UEnv::new().await;
    let p = e.create("hello", None).await;
    e.tick().await;
    e.turns(2, 2).await;
    e.mock.s().offline = true;
    e.minutes(29).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    e.minutes(2).await;
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Failed, "{:?}", p.error);
    assert_eq!(p.upload, None);
}

#[tokio::test]
async fn progress_restarts_the_30_minutes() {
    let e = UEnv::new().await;
    let p = e.create("hello", None).await;
    e.tick().await;
    e.turns(1, 2).await;
    e.mock.s().offline = true;
    e.minutes(25).await;
    e.mock.s().offline = false;
    e.turns(1, 30).await; // one piece
    e.mock.s().offline = true;
    e.minutes(25).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
}

#[tokio::test]
async fn upload_now_whose_last_piece_was_unclear_needs_review() {
    let e = UEnv::new().await;
    let p = e.create("hello", None).await;
    e.tick().await;
    e.turns(3, 2).await; // opened, two of three pieces
    e.mock.s().lose_answer = true;
    e.turns(1, 2).await; // the last piece lands; its answer is lost
    e.mock.s().offline = true;
    e.minutes(31).await;
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::NeedsReview, "{:?}", p.error);
}

#[tokio::test]
async fn unclear_last_piece_is_settled_by_asking() {
    let e = UEnv::new().await;
    let p = e.create("hello", None).await;
    e.tick().await;
    e.turns(3, 2).await;
    e.mock.s().lose_answer = true;
    e.turns(1, 2).await;
    e.minutes(2).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(e.mock.s().videos.len(), 1);
}

#[tokio::test]
async fn overdue_upload_asks_first() {
    let e = UEnv::new().await;
    e.posta.set_late_window_minutes(60).await.unwrap();
    let p = e.create("hello", Some(30)).await;
    e.tick().await;
    e.turns(2, 2).await;
    let before = e.mock.s().pieces;
    e.closed_for(30 + 120);
    e.minutes(2).await;
    assert_eq!(e.mock.s().pieces, before, "nothing more was sent");
    let late = e.posta.late_posts().await.unwrap();
    assert_eq!(late.iter().map(|x| &x.id).collect::<Vec<_>>(), [&p.id]);
    // "Send now" sends it from this computer.
    e.posta.resolve_late(&p.id, LateAction::Send).await.unwrap();
    e.minutes(4).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(e.mock.s().videos.len(), 1);
}

#[tokio::test]
async fn overdue_upload_that_had_landed_is_not_late() {
    let e = UEnv::new().await;
    e.posta.set_late_window_minutes(60).await.unwrap();
    let p = e.create("hello", Some(30)).await;
    e.tick().await;
    e.turns(3, 2).await;
    e.mock.s().lose_answer = true;
    e.turns(1, 2).await;
    e.closed_for(30 + 120);
    e.minutes(2).await;
    assert!(e.posta.late_posts().await.unwrap().is_empty());
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(e.mock.opened(), 1);
}

#[tokio::test]
async fn slightly_overdue_upload_goes_on() {
    let e = UEnv::new().await;
    e.posta.set_late_window_minutes(60).await.unwrap();
    let p = e.create("hello", Some(30)).await;
    e.tick().await;
    e.turns(2, 2).await;
    e.closed_for(30 + 10);
    e.minutes(3).await;
    assert_eq!(e.mock.s().videos.len(), 1);
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn held_upload_waits_for_a_new_sign_in() {
    let e = UEnv::new().await;
    let p = e.create("hello", Some(180)).await;
    e.tick().await;
    e.turns(2, 2).await;
    e.mock.s().signed_out = true;
    e.minutes(20).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    let ch = e.posta.get_channel(&e.channel).await.unwrap();
    assert!(ch.needs_reconnect);
    e.mock.s().signed_out = false;
    e.minutes(3).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Scheduled);
}

#[tokio::test]
async fn restart_goes_on_with_the_same_upload() {
    let e = UEnv::new().await;
    let p = e.create("hello", Some(180)).await;
    e.tick().await;
    e.turns(2, 2).await;
    let again: Posta = common::upload::open(e.dir.path(), &e.clock, &e.mock);
    e.closed_for(10);
    for _ in 0..5 {
        e.clock.advance(chrono::Duration::seconds(5));
        again.recover_interrupted().await.unwrap();
        again.tick().await.unwrap();
    }
    assert_eq!(e.post(&p.id).await.status, PostStatus::Scheduled);
    assert_eq!(e.mock.opened(), 1);
}
