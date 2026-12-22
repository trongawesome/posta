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

// ----------------------------------------------------- stopping an upload

fn text(s: &str) -> PostPatch {
    PostPatch {
        content: Some(s.into()),
        ..Default::default()
    }
}

/// An upload with one of three pieces sent.
async fn uploading(e: &UEnv, minutes: Option<i64>) -> Post {
    let p = e.create("hello", minutes).await;
    e.tick().await;
    e.turns(2, 2).await;
    p
}

/// The last of the three pieces was sent and its answer lost; the platform
/// can't be reached since.
async fn unclear_last_piece(e: &UEnv, minutes: Option<i64>) -> Post {
    let p = uploading(e, minutes).await;
    e.turns(1, 2).await;
    e.mock.s().lose_answer = true;
    e.turns(1, 2).await;
    p
}

#[tokio::test]
async fn delete_during_upload_stops_then_deletes() {
    let e = UEnv::new().await;
    let p = uploading(&e, Some(120)).await;
    e.posta.delete_post(&p.id).await.unwrap();
    assert!(matches!(
        e.posta.get_post(&p.id).await,
        Err(Error::NotFound(_))
    ));
    assert_eq!(e.mock.s().abandoned, 1);
    let before = e.mock.s().pieces;
    e.minutes(2).await;
    assert_eq!(e.mock.s().pieces, before);
    assert!(e.mock.s().videos.is_empty());
}

#[tokio::test]
async fn edit_during_upload_restarts_with_the_new_text() {
    let e = UEnv::new().await;
    let p = uploading(&e, Some(120)).await;
    let saved = e.posta.update_post(&p.id, text("better")).await.unwrap();
    assert_eq!(saved.content, "better");
    assert_eq!(saved.status, PostStatus::Scheduled);
    assert_eq!(saved.send_from, SendFrom::Platform);
    e.tick().await;
    e.turns(8, 2).await;
    assert_eq!(e.mock.opened(), 2);
    let videos: Vec<String> = e.mock.s().videos.values().map(|v| v.text.clone()).collect();
    assert_eq!(videos, ["better"]);
    assert_eq!(e.post(&p.id).await.status, PostStatus::Scheduled);
}

#[tokio::test]
async fn edit_of_an_upload_sent_now_goes_out_at_once_again() {
    let e = UEnv::new().await;
    let p = uploading(&e, None).await;
    e.minutes(0).await;
    e.mock.s().offline = true;
    e.minutes(20).await; // longer than the late window
    e.mock.s().offline = false;
    e.posta.update_post(&p.id, text("better")).await.unwrap();
    e.tick().await;
    e.turns(8, 2).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(e.mock.s().videos["v0"].text, "better");
}

#[tokio::test]
async fn move_during_upload_restarts_at_the_new_time() {
    let e = UEnv::new().await;
    let p = uploading(&e, Some(120)).await;
    let at = e.now() + chrono::Duration::minutes(300);
    e.posta.move_post(&p.id, Some(at)).await.unwrap();
    e.tick().await;
    e.turns(8, 2).await;
    let s = e.mock.s();
    assert_eq!(
        s.videos.values().map(|v| v.publish_at).collect::<Vec<_>>(),
        [Some(at)]
    );
}

#[tokio::test]
async fn delete_offline_before_the_last_piece_works() {
    let e = UEnv::new().await;
    let p = uploading(&e, Some(120)).await;
    e.mock.s().offline = true;
    e.posta.delete_post(&p.id).await.unwrap();
    assert!(e.posta.get_post(&p.id).await.is_err());
}

#[tokio::test]
async fn delete_offline_after_the_last_piece_is_refused() {
    let e = UEnv::new().await;
    let p = unclear_last_piece(&e, Some(120)).await;
    e.mock.s().offline = true;
    let err = e.posta.delete_post(&p.id).await.unwrap_err();
    assert!(err.to_string().contains("no connection"), "{err}");
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    // The upload goes on.
    e.mock.s().offline = false;
    e.minutes(2).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Scheduled);
    assert_eq!(e.mock.s().videos.len(), 1);
}

#[tokio::test]
async fn delete_after_the_last_piece_landed_removes_the_video() {
    let e = UEnv::new().await;
    let p = unclear_last_piece(&e, Some(120)).await;
    assert_eq!(e.mock.s().videos.len(), 1);
    e.posta.delete_post(&p.id).await.unwrap();
    assert!(e.mock.s().videos.is_empty());
}

#[tokio::test]
async fn delete_when_the_video_went_public() {
    let e = UEnv::new().await;
    let p = unclear_last_piece(&e, None).await;
    let err = e.posta.delete_post(&p.id).await.unwrap_err();
    assert!(err.to_string().contains("already public"), "{err}");
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Published);
    assert!(p.release_url.is_some());
    assert_eq!(e.mock.s().videos.len(), 1);
}

#[tokio::test]
async fn invalid_edit_does_not_stop_the_upload() {
    let e = UEnv::new().await;
    let p = uploading(&e, Some(120)).await;
    let long = "x".repeat(501);
    assert!(e.posta.update_post(&p.id, text(&long)).await.is_err());
    assert_eq!(e.mock.s().abandoned, 0);
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
}

#[tokio::test]
async fn second_program_waits_for_the_sender() {
    let e = UEnv::new().await;
    let p = uploading(&e, Some(120)).await;
    e.mock.s().slow = Some(std::time::Duration::from_millis(400));
    let before = e.mock.s().pieces;
    e.clock.advance(chrono::Duration::seconds(2));
    let a = e.posta.clone();
    let sending = tokio::spawn(async move { a.tick().await.unwrap() });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let b = common::upload::open(e.dir.path(), &e.clock, &e.mock);
    b.update_post(&p.id, text("from b")).await.unwrap();
    sending.await.unwrap();
    // The sender saw the request and sent nothing more.
    assert_eq!(e.mock.s().pieces, before);
    e.mock.s().slow = None;
    e.tick().await;
    e.turns(8, 2).await;
    let s = e.mock.s();
    assert_eq!(
        s.videos
            .values()
            .map(|v| v.text.as_str())
            .collect::<Vec<_>>(),
        ["from b"]
    );
}

#[tokio::test]
async fn a_forgotten_stop_request_does_not_hold_the_upload_for_ever() {
    let e = UEnv::new().await;
    let p = uploading(&e, Some(120)).await;
    // A program asked to stop it, then crashed.
    let c = posta_core::db::open(&e.dir.path().join("posta.db")).unwrap();
    c.execute(
        "UPDATE posts SET stop_requested = ?1",
        [e.now().timestamp()],
    )
    .unwrap();
    let before = e.mock.s().pieces;
    e.minutes(1).await;
    assert_eq!(e.mock.s().pieces, before);
    e.minutes(4).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Scheduled);
}

#[tokio::test]
async fn plain_publishing_post_is_still_refused() {
    let e = common::env();
    let ch = e.channel("a").await;
    let p = e.schedule(&ch.id, "hi", common::t0()).await;
    e.mock.push(providers::mock::MockBehavior::Delay(
        std::time::Duration::from_millis(400),
    ));
    let a = e.posta.clone();
    let sending = tokio::spawn(async move { a.tick().await.unwrap() });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let err = e.posta.delete_post(&p.id).await.unwrap_err();
    assert!(err.to_string().contains("being sent right now"), "{err}");
    assert!(e.posta.update_post(&p.id, text("x")).await.is_err());
    sending.await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}
