//! Uploads in pieces, and posts a platform holds until their time
//! (`src/held.rs` and the scheduler), against `common::upload`.

mod common;

use common::upload::{PIECE, UEnv};
use posta_core::confirm::HeldBy;
use posta_core::providers::{HeldState, PendingCheck, ProviderError};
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

// ---------------------------------------------- posts the platform holds

/// A post the platform holds, due in `minutes`.
async fn held(e: &UEnv, minutes: i64) -> Post {
    let p = e.create("hello", Some(minutes)).await;
    e.tick().await;
    e.turns(8, 2).await;
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Scheduled);
    assert_eq!(e.mock.s().videos.len(), 1);
    p
}

fn at(t: chrono::DateTime<chrono::Utc>) -> PostPatch {
    PostPatch {
        publish_at: Some(t),
        ..Default::default()
    }
}

/// A picture in the library.
async fn picture(e: &UEnv, name: &str) -> Media {
    let path = e.dir.path().join(name);
    std::fs::copy(common::platform::png(e.dir.path()), &path).unwrap();
    e.posta.import_media(&path).await.unwrap()
}

#[tokio::test]
async fn edit_text_changes_the_platform_first() {
    let e = UEnv::new().await;
    let p = held(&e, 120).await;
    let saved = e.posta.update_post(&p.id, text("better")).await.unwrap();
    assert_eq!(saved.content, "better");
    assert_eq!(saved.status, PostStatus::Scheduled);
    assert_eq!(saved.send_from, SendFrom::Platform);
    assert_eq!(saved.publish_at, p.publish_at);
    assert_eq!(e.mock.s().videos["v0"].text, "better");
    e.turns(8, 2).await;
    assert_eq!(e.mock.opened(), 1, "not uploaded again");
}

#[tokio::test]
async fn move_changes_the_platform_time() {
    let e = UEnv::new().await;
    let p = held(&e, 120).await;
    let later = e.now() + chrono::Duration::minutes(300);
    let moved = e.posta.move_post(&p.id, Some(later)).await.unwrap();
    assert_eq!(moved.publish_at, Some(later));
    assert_eq!(e.mock.s().videos["v0"].publish_at, Some(later));
    // Also to a time too close to upload again.
    let soon = e.now() + chrono::Duration::minutes(5);
    let moved = e.posta.update_post(&p.id, at(soon)).await.unwrap();
    assert_eq!(moved.publish_at, Some(soon));
    assert_eq!(moved.send_from, SendFrom::Platform);
    assert_eq!(e.mock.s().videos["v0"].publish_at, Some(soon));
    assert_eq!(e.mock.opened(), 1);
}

#[tokio::test]
async fn post_now_makes_it_public() {
    let e = UEnv::new().await;
    let p = held(&e, 120).await;
    let now = e.now();
    let sent = e.posta.update_post(&p.id, at(now)).await.unwrap();
    assert_eq!(sent.status, PostStatus::Published);
    assert_eq!(sent.published_at, Some(now));
    assert!(e.mock.s().videos["v0"].public);
    e.turns(8, 2).await;
    assert_eq!(e.mock.opened(), 1);
}

#[tokio::test]
async fn new_file_reuploads() {
    let e = UEnv::new().await;
    let p = held(&e, 120).await;
    let m = picture(&e, "a.png").await;
    let patch = PostPatch {
        media: Some(vec![m.id.clone()]),
        ..Default::default()
    };
    let saved = e.posta.update_post(&p.id, patch.clone()).await.unwrap();
    assert_eq!(e.mock.s().cancelled, 1);
    assert_eq!(saved.release_url, None);
    e.tick().await;
    e.turns(8, 2).await;
    assert_eq!(e.mock.opened(), 2);
    assert_eq!(e.post(&p.id).await.status, PostStatus::Scheduled);
    assert_eq!(e.mock.s().videos.len(), 1);
    // The app sends the whole post back: the same file is no new file.
    e.posta.update_post(&p.id, patch).await.unwrap();
    assert_eq!(e.mock.s().cancelled, 1);
}

#[tokio::test]
async fn draft_or_unlisted_takes_it_back() {
    let e = UEnv::new().await;
    for patch in [
        PostPatch {
            status: Some(PostStatus::Draft),
            ..Default::default()
        },
        PostPatch {
            settings: Some(serde_json::json!({ "privacy": "private" })),
            ..Default::default()
        },
    ] {
        let p = e.create("hello", Some(120)).await;
        e.tick().await;
        e.turns(8, 2).await;
        assert_eq!(e.mock.s().videos.len(), 1);
        let saved = e.posta.update_post(&p.id, patch).await.unwrap();
        assert_eq!(saved.send_from, SendFrom::ThisComputer);
        assert_eq!(saved.release_url, None);
        assert!(e.mock.s().videos.is_empty());
        // It can be edited as any other post again.
        e.posta.update_post(&p.id, text("x")).await.unwrap();
        e.posta.delete_post(&p.id).await.unwrap();
    }
    assert_eq!(e.mock.s().cancelled, 2);
}

#[tokio::test]
async fn delete_cancels_then_deletes() {
    let e = UEnv::new().await;
    let p = held(&e, 120).await;
    e.posta.delete_post(&p.id).await.unwrap();
    assert_eq!(e.mock.s().cancelled, 1);
    assert!(e.mock.s().videos.is_empty());
    assert!(e.posta.get_post(&p.id).await.is_err());
}

#[tokio::test]
async fn delete_when_already_gone_works() {
    let e = UEnv::new().await;
    let p = held(&e, 120).await;
    e.mock.s().videos.clear();
    e.posta.delete_post(&p.id).await.unwrap();
    assert!(e.posta.get_post(&p.id).await.is_err());
}

#[tokio::test]
async fn delete_or_edit_when_already_public() {
    let e = UEnv::new().await;
    for edit in [false, true] {
        let p = e.create("hello", Some(120)).await;
        e.tick().await;
        e.turns(8, 2).await;
        let id = e.mock.s().videos.keys().last().unwrap().clone();
        e.mock.s().publish(&id);
        let err = if edit {
            e.posta.update_post(&p.id, text("x")).await.unwrap_err()
        } else {
            e.posta.delete_post(&p.id).await.unwrap_err()
        };
        assert!(err.to_string().contains("already public"), "{err}");
        let p = e.post(&p.id).await;
        assert_eq!(p.status, PostStatus::Published);
        assert_eq!(p.content, "hello");
        assert_eq!(p.published_at, Some(e.now()));
        assert!(e.mock.s().videos.contains_key(&id));
    }
}

#[tokio::test]
async fn refused_unclear_and_offline_changes_save_nothing() {
    let e = UEnv::new().await;
    let p = held(&e, 120).await;
    let before = serde_json::to_value(&p).unwrap();
    let same = async |e: &UEnv| {
        let now = serde_json::to_value(e.post(&p.id).await).unwrap();
        assert_eq!(now, before);
    };
    e.mock.s().refuse = Some("title not allowed".into());
    let err = e.posta.update_post(&p.id, text("x")).await.unwrap_err();
    assert!(err.to_string().contains("not allowed"), "{err}");
    same(&e).await;

    e.mock.s().unclear = true;
    let err = e.posta.update_post(&p.id, text("x")).await.unwrap_err();
    assert!(err.to_string().contains("did not say"), "{err}");
    same(&e).await;

    e.mock.s().offline = true;
    let err = e.posta.update_post(&p.id, text("x")).await.unwrap_err();
    assert!(err.to_string().contains("no connection"), "{err}");
    let err = e.posta.delete_post(&p.id).await.unwrap_err();
    assert!(err.to_string().contains("no connection"), "{err}");
    same(&e).await;

    // Nothing is left locked.
    e.mock.s().offline = false;
    e.posta.update_post(&p.id, text("x")).await.unwrap();
    assert_eq!(e.mock.s().videos["v0"].text, "x");
}

#[tokio::test]
async fn undo_after_scheduling_cancels() {
    let e = UEnv::new().await;
    let p = held(&e, 60).await;
    e.posta.delete_post(&p.id).await.unwrap();
    e.minutes(70).await;
    assert!(e.mock.s().videos.is_empty());
    assert_eq!(e.mock.opened(), 1);
}

#[tokio::test]
async fn upload_that_ends_while_stopping_is_changed_as_a_held_post() {
    let e = UEnv::new().await;
    let p = unclear_last_piece(&e, Some(120)).await;
    // The next check finds the video complete while the edit waits for it.
    let a = e.posta.clone();
    e.clock.advance(chrono::Duration::seconds(40));
    a.tick().await.unwrap();
    let saved = e.posta.update_post(&p.id, text("late edit")).await.unwrap();
    assert_eq!(saved.status, PostStatus::Scheduled);
    let s = e.mock.s();
    assert_eq!(
        s.videos
            .values()
            .map(|v| v.text.as_str())
            .collect::<Vec<_>>(),
        ["late edit"]
    );
}

#[tokio::test]
async fn platform_that_cannot_change_held_posts_still_refuses() {
    let e = UEnv::new().await;
    let p = held(&e, 120).await;
    e.mock.s().unmanaged = true;
    let err = e.posta.update_post(&p.id, text("x")).await.unwrap_err();
    assert!(
        err.to_string()
            .contains("already scheduled on the platform"),
        "{err}"
    );
    // Deleting stays local, as for Facebook and Mastodon.
    e.posta.delete_post(&p.id).await.unwrap();
    assert_eq!(e.mock.s().cancelled, 0);
    assert_eq!(e.mock.s().videos.len(), 1);
}

#[tokio::test]
async fn saving_a_held_post_with_no_replies_is_not_refused() {
    let e = UEnv::new().await;
    let p = held(&e, 120).await;
    let r = e.posta.save_thread(&p.id, vec![]).await.unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(e.post(&p.id).await.send_from, SendFrom::Platform);
}

// ------------------------------------------------- asking at its time

fn mins(m: i64) -> chrono::Duration {
    chrono::Duration::minutes(m)
}

#[tokio::test]
async fn nothing_is_asked_before_the_time() {
    let e = UEnv::new().await;
    let p = held(&e, 60).await;
    e.closed_for(59 - 1);
    e.tick().await;
    assert_eq!(e.mock.s().asked, 0);
    e.minutes(3).await;
    assert_eq!(e.mock.s().asked, 1);
    let p2 = e.post(&p.id).await;
    assert_eq!(p2.status, PostStatus::Published);
    assert_eq!(p2.published_at, p.publish_at);
}

#[tokio::test]
async fn app_opened_a_day_later_asks_then_publishes() {
    let e = UEnv::new().await;
    let p = held(&e, 60).await;
    let real = p.publish_at.unwrap() + mins(2);
    e.mock.s().videos.get_mut("v0").unwrap().publish_at = Some(real);
    e.closed_for(24 * 60);
    e.tick().await;
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Published);
    assert_eq!(p.published_at, Some(real));
    assert!(e.posta.late_posts().await.unwrap().is_empty());
}

#[tokio::test]
async fn later_time_set_on_the_platform_moves_the_post() {
    let e = UEnv::new().await;
    let p = held(&e, 60).await;
    let later = p.publish_at.unwrap() + mins(180);
    e.mock.s().videos.get_mut("v0").unwrap().publish_at = Some(later);
    e.closed_for(61);
    e.tick().await;
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Scheduled);
    assert_eq!(p.publish_at, Some(later));
    let asked = e.mock.s().asked;
    e.minutes(30).await;
    assert_eq!(e.mock.s().asked, asked, "not asked again before then");
    e.closed_for(180);
    e.tick().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn platform_slow_to_publish_is_asked_again_each_minute() {
    let e = UEnv::new().await;
    let p = held(&e, 60).await;
    e.mock.s().says = Some(HeldState::Held(p.publish_at.unwrap()));
    e.closed_for(60);
    e.minutes(3).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Scheduled);
    let asked = e.mock.s().asked;
    assert!((3..=4).contains(&asked), "asked {asked} times in 3 minutes");
    e.mock.s().says = None;
    e.minutes(2).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn unscheduled_gone_and_rejected_videos_are_reported() {
    for (says, status, word) in [
        (
            HeldState::Unscheduled,
            PostStatus::NeedsReview,
            "no longer scheduled",
        ),
        (HeldState::Gone, PostStatus::Failed, "deleted on"),
        (
            HeldState::Rejected("duplicate".into()),
            PostStatus::Failed,
            "duplicate",
        ),
    ] {
        let e = UEnv::new().await;
        let p = held(&e, 60).await;
        e.mock.s().says = Some(says);
        e.closed_for(61);
        e.tick().await;
        let now = e.post(&p.id).await;
        assert_eq!(now.status, status);
        assert_eq!(now.publish_at, p.publish_at);
        assert_eq!(now.published_at, None);
        assert!(now.error.unwrap().to_lowercase().contains(word), "{word}");
        // It is Posta's again: it can be edited, and deleting asks nothing.
        let changes = e.mock.s().changes;
        e.posta.update_post(&p.id, text("x")).await.unwrap();
        assert_eq!(e.mock.s().changes, changes);
    }
}

#[tokio::test]
async fn unreachable_platform_leaves_it_scheduled() {
    let e = UEnv::new().await;
    let p = held(&e, 60).await;
    e.mock.s().offline = true;
    e.closed_for(60);
    e.minutes(11).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Scheduled);
    let asked = e.mock.s().asked;
    assert!(
        (2..=3).contains(&asked),
        "asked {asked} times in 11 minutes"
    );
    assert!(e.posta.late_posts().await.unwrap().is_empty());
    e.mock.s().offline = false;
    e.minutes(6).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn expired_sign_in_waits_for_reconnect() {
    let e = UEnv::new().await;
    let p = held(&e, 60).await;
    e.mock.s().signed_out = true;
    e.closed_for(61);
    e.tick().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Scheduled);
    assert!(
        e.posta
            .get_channel(&e.channel)
            .await
            .unwrap()
            .needs_reconnect
    );
    e.mock.s().signed_out = false;
    e.minutes(6).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
}

#[tokio::test]
async fn platform_that_cannot_be_asked_is_marked_as_before() {
    let e = UEnv::new().await;
    let p = held(&e, 60).await;
    e.mock.s().unmanaged = true;
    e.mock.s().offline = true;
    e.closed_for(61);
    e.tick().await;
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Published);
    assert_eq!(p.published_at, p.publish_at);
    assert_eq!(e.mock.s().asked, 0);
}

#[tokio::test]
async fn webhook_is_sent_once_by_two_programs() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let hook = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&hook)
        .await;
    let e = UEnv::new().await;
    e.posta
        .save_webhook(WebhookInput {
            id: None,
            name: "hook".into(),
            url: hook.uri(),
            events: vec![WebhookEvent::PostPublished],
            channel_ids: vec![],
            enabled: Some(true),
            secret: None,
        })
        .await
        .unwrap();
    let p = held(&e, 60).await;
    let b = common::upload::open(e.dir.path(), &e.clock, &e.mock);
    e.closed_for(61);
    let (x, y) = tokio::join!(e.posta.tick(), b.tick());
    x.unwrap();
    y.unwrap();
    e.posta.flush_webhooks().await;
    b.flush_webhooks().await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(hook.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn who_holds_a_post_is_told() {
    let e = UEnv::new().await;
    let p = held(&e, 60).await;
    let waits = e.create("not yet", Some(60)).await;
    assert_eq!(e.posta.held_by(&waits.id).await.unwrap(), HeldBy::Nobody);
    let name = "Upload mock".to_string();
    let by = e.posta.held_by(&p.id).await.unwrap();
    assert_eq!(by, HeldBy::PlatformCancels(name.clone()));
    e.mock.s().unmanaged = true;
    let by = e.posta.held_by(&p.id).await.unwrap();
    assert_eq!(by, HeldBy::PlatformKeeps(name));
}

/// Removing a channel leaves what its platform holds: it says how much.
#[tokio::test]
async fn removing_a_channel_counts_held_posts() {
    let e = UEnv::new().await;
    held(&e, 60).await;
    e.create("not handed over", Some(400 * 24 * 60)).await;
    assert_eq!(e.posta.held_count(&e.channel).await.unwrap(), 1);
    let r = e.posta.remove_channel(&e.channel).await.unwrap();
    assert_eq!(r.still_held, 1);
    assert_eq!(e.mock.s().videos.len(), 1, "the platform still has it");
}

// ------------------------------------------- trouble once it may be there

fn refused() -> Result<PendingCheck, ProviderError> {
    Err(ProviderError::BadBody("daily limit".into()))
}

/// A refused question says nothing about the video, which may be there.
#[tokio::test]
async fn refused_check_after_the_last_piece_is_asked_again() {
    let e = UEnv::new().await;
    let p = unclear_last_piece(&e, Some(120)).await;
    e.mock.s().check_says = Some(refused);
    e.minutes(40).await;
    let now = e.post(&p.id).await;
    assert_eq!(now.status, PostStatus::Publishing, "{:?}", now.error);
    e.mock.s().check_says = None;
    e.minutes(2).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Scheduled);
    assert_eq!(e.mock.opened(), 1);
    assert_eq!(e.mock.s().videos.len(), 1);
}

#[tokio::test]
async fn checks_refused_for_good_need_review() {
    // Sent now: after 30 minutes. Held: when its time has passed.
    for (minutes, waits) in [(None, 32), (Some(30), 95)] {
        let e = UEnv::new().await;
        e.posta.set_late_window_minutes(60).await.unwrap();
        let p = unclear_last_piece(&e, minutes).await;
        e.mock.s().check_says = Some(refused);
        e.minutes(20).await;
        assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
        e.minutes(waits - 20).await;
        let p = e.post(&p.id).await;
        assert_eq!(p.status, PostStatus::NeedsReview, "{:?}", p.error);
        assert!(p.error.unwrap().contains("daily limit"));
    }
}

#[tokio::test]
async fn refused_check_before_the_last_piece_fails() {
    let e = UEnv::new().await;
    let p = uploading(&e, Some(120)).await;
    e.mock.s().check_says = Some(refused);
    e.minutes(1).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Failed);
}

#[tokio::test]
async fn upload_the_platform_turned_down_fails() {
    let e = UEnv::new().await;
    let p = unclear_last_piece(&e, Some(120)).await;
    e.mock.s().check_says = Some(|| Ok(PendingCheck::Failed("not a video".into())));
    e.minutes(1).await;
    let p = e.post(&p.id).await;
    assert_eq!(p.status, PostStatus::Failed);
    assert_eq!(p.error.as_deref(), Some("not a video"));
}

// -------------------------------------- an edit or delete meets the upload

/// The upload's last check is under way (0.3 s) when the test goes on.
async fn ending(e: &UEnv) -> (Post, tokio::task::JoinHandle<usize>) {
    let p = unclear_last_piece(e, None).await;
    e.mock.s().slow_check = Some(std::time::Duration::from_millis(300));
    e.clock.advance(chrono::Duration::seconds(40));
    let a = e.posta.clone();
    let tick = tokio::spawn(async move { a.tick().await.unwrap() });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    (p, tick)
}

#[tokio::test]
async fn upload_that_went_public_meanwhile_is_not_changed_or_deleted() {
    for edit in [false, true] {
        let e = UEnv::new().await;
        let (p, tick) = ending(&e).await;
        let err = if edit {
            e.posta.update_post(&p.id, text("x")).await.unwrap_err()
        } else {
            e.posta.delete_post(&p.id).await.unwrap_err()
        };
        tick.await.unwrap();
        assert!(err.to_string().contains("already public"), "{err}");
        let p = e.post(&p.id).await;
        assert_eq!(p.status, PostStatus::Published);
        assert_eq!(p.content, "hello");
    }
}

/// It ended without a clear result: sending it again could post it twice, so
/// the person looks first.
#[tokio::test]
async fn upload_that_ended_unclear_meanwhile_is_not_queued_again() {
    for edit in [false, true] {
        let e = UEnv::new().await;
        let (p, tick) = ending(&e).await;
        e.mock.s().check_says = Some(|| Err(ProviderError::Unknown("no answer".into())));
        let err = if edit {
            let patch = PostPatch {
                status: Some(PostStatus::Scheduled),
                ..text("x")
            };
            e.posta.update_post(&p.id, patch).await.unwrap_err()
        } else {
            e.posta.delete_post(&p.id).await.unwrap_err()
        };
        tick.await.unwrap();
        assert!(err.to_string().contains("othing was changed"), "{err}");
        let p = e.post(&p.id).await;
        assert_eq!(p.status, PostStatus::NeedsReview);
        assert_eq!(p.content, "hello");
    }
}

/// Stopping can take longer than a request to stop is good for.
#[tokio::test]
async fn nothing_is_sent_while_a_slow_stop_is_under_way() {
    let e = UEnv::new().await;
    let p = uploading(&e, Some(120)).await;
    let before = e.mock.s().pieces;
    e.mock.s().slow_abandon = Some(std::time::Duration::from_millis(300));
    let (b, id) = (e.posta.clone(), p.id.clone());
    let deleting = tokio::spawn(async move { b.delete_post(&id).await });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    e.closed_for(3);
    e.tick().await;
    assert_eq!(e.mock.s().pieces, before);
    deleting.await.unwrap().unwrap();
    assert!(e.posta.get_post(&p.id).await.is_err());
}

/// The relay's posts are Posta's own: deleting one stops it.
#[tokio::test]
async fn post_at_the_relay_is_not_held_by_the_platform() {
    let e = UEnv::new().await;
    let p = e.create("hello", Some(120)).await;
    let c = posta_core::db::open(&e.dir.path().join("posta.db")).unwrap();
    c.execute("UPDATE posts SET handed_off = 2", []).unwrap();
    for unmanaged in [false, true] {
        e.mock.s().unmanaged = unmanaged;
        assert_eq!(e.posta.held_by(&p.id).await.unwrap(), HeldBy::Nobody);
    }
}

#[tokio::test]
async fn removing_a_channel_counts_uploads_that_may_be_there() {
    let e = UEnv::new().await;
    uploading(&e, Some(120)).await;
    assert_eq!(e.posta.held_count(&e.channel).await.unwrap(), 0);
    let e = UEnv::new().await;
    let p = unclear_last_piece(&e, Some(120)).await;
    assert_eq!(e.post(&p.id).await.status, PostStatus::Publishing);
    let r = e.posta.remove_channel(&e.channel).await.unwrap();
    assert_eq!(r.still_held, 1);
}
