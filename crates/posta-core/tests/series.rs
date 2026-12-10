//! Recurring posts: every case runs on the mock clock (no real waits, no
//! real platforms). Times are in June, away from daylight-saving changes,
//! so "every day" is 24 hours whatever the machine's timezone.

mod common;

use chrono::Duration as D;
use common::platform::OEnv;
use common::*;
use posta_core::*;
use serde_json::json;

fn daily(ch: &str, text: &str, at: chrono::DateTime<chrono::Utc>) -> NewPost {
    NewPost {
        channel_ids: vec![ch.into()],
        content: text.into(),
        publish_at: Some(at),
        mode: PostMode::Schedule,
        ..Default::default()
    }
}

async fn occurrences(e: &Env, series: &str) -> Vec<Post> {
    let mut v: Vec<Post> = e
        .posta
        .list_posts(None, None, None)
        .await
        .unwrap()
        .into_iter()
        .filter(|p| p.series_id.as_deref() == Some(series) && p.parent_id.is_none())
        .collect();
    v.sort_by_key(|p| p.publish_at);
    v
}

#[tokio::test]
async fn each_occurrence_is_published_once_and_the_next_is_created() {
    let e = env();
    let ch = e.channel("alice").await;
    let first = t0() + D::hours(1);
    let made = e
        .posta
        .create_series(
            daily(&ch.id, "daily tip", first),
            Repeat::Days { every: 1 },
            vec!["tips".into()],
        )
        .await
        .unwrap();
    assert_eq!(made.posts.len(), 1);
    let s = made.series;
    assert_eq!(s.starts_at, first);
    assert_eq!(s.upcoming[0], first + D::days(1));
    assert_eq!(made.posts[0].series_id.as_deref(), Some(s.id.as_str()));
    assert_eq!(made.posts[0].tags, vec!["tips"]);
    // Nothing exists ahead of time but the next occurrence.
    assert_eq!(occurrences(&e, &s.id).await.len(), 1);

    e.posta.tick().await.unwrap();
    assert!(e.mock.published().is_empty());

    e.clock.set(first);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published().len(), 1);
    let occ = occurrences(&e, &s.id).await;
    assert_eq!(occ.len(), 2);
    assert_eq!(occ[0].status, PostStatus::Published);
    assert_eq!(occ[1].status, PostStatus::Scheduled);
    assert_eq!(occ[1].publish_at, Some(first + D::days(1)));
    assert_eq!(occ[1].content, "daily tip");
    assert_eq!(occ[1].tags, vec!["tips"]);

    // Ticking again sends nothing more and creates nothing more.
    e.posta.tick().await.unwrap();
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published().len(), 1);
    assert_eq!(occurrences(&e, &s.id).await.len(), 2);

    e.clock.set(first + D::days(1));
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published().len(), 2);
    assert_eq!(occurrences(&e, &s.id).await.len(), 3);
}

#[tokio::test]
async fn repeat_needs_a_scheduled_post_and_a_valid_rule() {
    let e = env();
    let ch = e.channel("alice").await;
    let mut draft = daily(&ch.id, "x", t0() + D::hours(1));
    draft.mode = PostMode::Draft;
    let err = e
        .posta
        .create_series(draft, Repeat::Days { every: 1 }, vec![])
        .await
        .unwrap_err();
    assert!(err.to_string().contains("first time"), "{err}");
    let err = e
        .posta
        .create_series(
            daily(&ch.id, "x", t0() + D::hours(1)),
            Repeat::Weekly { weekdays: vec![] },
            vec![],
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("day of the week"), "{err}");
    assert!(e.posta.list_series().await.unwrap().is_empty());
}

#[tokio::test]
async fn times_missed_while_off_become_late_posts_and_nothing_is_sent() {
    let e = env();
    let ch = e.channel("alice").await;
    let first = t0() + D::hours(1);
    let s = e
        .posta
        .create_series(
            daily(&ch.id, "standup", first),
            Repeat::Days { every: 1 },
            vec![],
        )
        .await
        .unwrap()
        .series;
    drop(e.posta);

    // The computer was off for three and a half days.
    e.clock.set(first + D::days(3) + D::hours(12));
    let posta = open_at(
        e.dir.path(),
        e.clock.clone(),
        e.mock.clone(),
        SchedulerConfig::default(),
    );
    posta.tick().await.unwrap();
    assert!(e.mock.published().is_empty(), "no backlog is sent");
    let late = posta.late_posts().await.unwrap();
    // The first one and the three missed days are late; the next waits.
    assert_eq!(late.len(), 4);
    assert!(
        late.iter()
            .all(|p| p.series_id.as_deref() == Some(s.id.as_str()))
    );
    let all: Vec<Post> = posta
        .list_posts(None, None, Some(PostStatus::Scheduled))
        .await
        .unwrap();
    assert_eq!(all.len(), 5);
    let next = all.iter().map(|p| p.publish_at.unwrap()).max().unwrap();
    assert_eq!(next, first + D::days(4));

    // The user sends one and skips the others.
    posta
        .resolve_late(&late[3].id, LateAction::Send)
        .await
        .unwrap();
    for p in &late[..3] {
        posta.resolve_late(&p.id, LateAction::Skip).await.unwrap();
    }
    posta.tick().await.unwrap();
    assert_eq!(e.mock.published().len(), 1);
    // Restarting again changes nothing.
    drop(posta);
    let posta = open_at(
        e.dir.path(),
        e.clock.clone(),
        e.mock.clone(),
        SchedulerConfig::default(),
    );
    posta.tick().await.unwrap();
    assert_eq!(e.mock.published().len(), 1);
    assert_eq!(
        posta
            .list_posts(None, None, None)
            .await
            .unwrap()
            .iter()
            .filter(|p| p.series_id.is_some())
            .count(),
        5
    );
}

#[tokio::test]
async fn a_long_absence_keeps_only_the_latest_missed_times() {
    let e = env();
    let ch = e.channel("alice").await;
    let first = t0() + D::hours(1);
    let s = e
        .posta
        .create_series(daily(&ch.id, "x", first), Repeat::Days { every: 1 }, vec![])
        .await
        .unwrap()
        .series;
    e.clock.set(first + D::days(40) + D::minutes(30));
    e.posta.materialize_series().await.unwrap();
    let occ = occurrences(&e, &s.id).await;
    // The first, the ten latest missed and the next one.
    assert_eq!(occ.len(), 1 + series::MAX_MISSED + 1);
    assert_eq!(occ.last().unwrap().publish_at, Some(first + D::days(41)));
    e.posta.tick().await.unwrap();
    assert!(e.mock.published().is_empty());
}

#[tokio::test]
async fn the_clock_going_back_or_jumping_ahead_never_sends_twice() {
    let e = env();
    let ch = e.channel("alice").await;
    let first = t0() + D::hours(1);
    let s = e
        .posta
        .create_series(daily(&ch.id, "x", first), Repeat::Days { every: 1 }, vec![])
        .await
        .unwrap()
        .series;
    e.clock.set(first);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published().len(), 1);

    // Back a day: the first occurrence is already published; nothing new.
    e.clock.set(first - D::days(1));
    e.posta.tick().await.unwrap();
    e.clock.set(first + D::minutes(1));
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published().len(), 1);
    assert_eq!(occurrences(&e, &s.id).await.len(), 2);

    // Forward two days at once: the skipped day is late, not sent.
    e.clock.set(first + D::days(2) + D::hours(2));
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published().len(), 1);
    let late = e.posta.late_posts().await.unwrap();
    assert_eq!(late.len(), 2);
    assert_eq!(occurrences(&e, &s.id).await.len(), 4);
}

#[tokio::test]
async fn a_clock_that_was_ahead_does_not_stall_the_series() {
    let e = env();
    let ch = e.channel("alice").await;
    let first = t0() + D::hours(1);
    let s = e
        .posta
        .create_series(daily(&ch.id, "x", first), Repeat::Days { every: 1 }, vec![])
        .await
        .unwrap()
        .series;
    // The clock is a month ahead for a moment: the series moves on to then.
    e.clock.set(first + D::days(30) + D::minutes(5));
    e.posta.materialize_series().await.unwrap();
    // Put right: the next day's occurrence is created, not a month later.
    e.clock.set(first + D::minutes(5));
    e.posta.tick().await.unwrap();
    let scheduled: Vec<_> = occurrences(&e, &s.id)
        .await
        .into_iter()
        .filter(|p| p.status == PostStatus::Scheduled)
        .filter_map(|p| p.publish_at)
        .collect();
    assert!(scheduled.contains(&(first + D::days(1))), "{scheduled:?}");
    let before = occurrences(&e, &s.id).await.len();
    e.posta.tick().await.unwrap();
    assert_eq!(occurrences(&e, &s.id).await.len(), before, "created once");
    e.clock.set(first + D::days(1));
    e.posta.tick().await.unwrap();
    assert_eq!(
        e.mock
            .published()
            .iter()
            .filter(|c| c.content == "x")
            .count(),
        2,
        "the first time and the next day, each once"
    );
}

#[tokio::test]
async fn two_processes_create_each_occurrence_once() {
    let e = env();
    let ch = e.channel("alice").await;
    let first = t0() + D::hours(1);
    let s = e
        .posta
        .create_series(daily(&ch.id, "x", first), Repeat::Days { every: 1 }, vec![])
        .await
        .unwrap()
        .series;
    let other = open_at(
        e.dir.path(),
        e.clock.clone(),
        e.mock.clone(),
        SchedulerConfig::default(),
    );
    e.clock.set(first + D::days(2) + D::hours(1));
    let (a, b) = tokio::join!(e.posta.materialize_series(), other.materialize_series());
    a.unwrap();
    b.unwrap();
    // first, two missed days and the next one: once each.
    assert_eq!(occurrences(&e, &s.id).await.len(), 4);
}

#[tokio::test]
async fn editing_one_occurrence_keeps_it_out_of_series_edits() {
    let e = env();
    let ch = e.channel("alice").await;
    let first = t0() + D::hours(1);
    let s = e
        .posta
        .create_series(
            daily(&ch.id, "old", first),
            Repeat::Days { every: 1 },
            vec![],
        )
        .await
        .unwrap();
    let only = &s.posts[0];
    e.posta
        .update_post(
            &only.id,
            PostPatch {
                content: Some("just this one".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let change = e
        .posta
        .update_series(
            &s.series.id,
            SeriesPatch {
                post: Some(daily(&ch.id, "new", t0() - D::hours(1))),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    // A publishAt that is not in the future is refused.
    assert!(change.to_string().contains("future"), "{change}");
    let mut post = daily(&ch.id, "new", first);
    post.publish_at = None;
    let change = e
        .posta
        .update_series(
            &s.series.id,
            SeriesPatch {
                post: Some(post),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(change.replaced, 0);
    assert_eq!(change.kept_edited.len(), 1);
    assert_eq!(e.post(&only.id).await.content, "just this one");
    // Later occurrences use the new text.
    e.clock.set(first);
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published()[0].content, "just this one");
    let occ = occurrences(&e, &s.series.id).await;
    assert_eq!(occ.len(), 2);
    assert_eq!(occ[1].content, "new");
}

#[tokio::test]
async fn series_edits_replace_upcoming_occurrences_and_change_the_rule() {
    let e = env();
    let ch = e.channel("alice").await;
    let first = t0() + D::hours(1);
    let s = e
        .posta
        .create_series(daily(&ch.id, "a", first), Repeat::Days { every: 1 }, vec![])
        .await
        .unwrap()
        .series;
    e.clock.set(first);
    e.posta.tick().await.unwrap();
    let mut post = daily(&ch.id, "b", first);
    post.publish_at = None;
    let change = e
        .posta
        .update_series(
            &s.id,
            SeriesPatch {
                post: Some(post),
                repeat: Some(Repeat::Days { every: 2 }),
                tags: Some(vec!["weekly".into()]),
            },
        )
        .await
        .unwrap();
    assert_eq!(change.replaced, 1);
    assert_eq!(change.series.repeat, Repeat::Days { every: 2 });
    let occ = occurrences(&e, &s.id).await;
    assert_eq!(occ.len(), 2);
    assert_eq!(occ[0].status, PostStatus::Published);
    assert_eq!(occ[0].content, "a");
    assert_eq!(occ[1].content, "b");
    assert_eq!(occ[1].publish_at, Some(first + D::days(2)));
    assert_eq!(occ[1].tags, vec!["weekly"]);

    // Moving the next time.
    let mut post = daily(&ch.id, "c", first + D::days(1) + D::hours(3));
    post.mode = PostMode::Schedule;
    let change = e
        .posta
        .update_series(
            &s.id,
            SeriesPatch {
                post: Some(post),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(change.series.starts_at, first + D::days(1) + D::hours(3));
    let occ = occurrences(&e, &s.id).await;
    assert_eq!(occ.len(), 2);
    assert_eq!(occ[1].publish_at, Some(first + D::days(1) + D::hours(3)));
    assert_eq!(occ[1].content, "c");
}

#[tokio::test]
async fn deleting_one_occurrence_skips_it_and_the_series_goes_on() {
    let e = env();
    let ch = e.channel("alice").await;
    let first = t0() + D::hours(1);
    let s = e
        .posta
        .create_series(daily(&ch.id, "x", first), Repeat::Days { every: 1 }, vec![])
        .await
        .unwrap();
    e.posta.delete_post(&s.posts[0].id).await.unwrap();
    e.clock.set(first);
    e.posta.tick().await.unwrap();
    assert!(e.mock.published().is_empty());
    let occ = occurrences(&e, &s.series.id).await;
    assert_eq!(occ.len(), 1);
    assert_eq!(occ[0].publish_at, Some(first + D::days(1)));
    // Not created again later.
    e.clock.set(first + D::days(1));
    e.posta.tick().await.unwrap();
    assert_eq!(e.mock.published().len(), 1);
    assert_eq!(occurrences(&e, &s.series.id).await.len(), 2);
}

#[tokio::test]
async fn stopping_removes_unsent_occurrences_and_keeps_history() {
    let e = env();
    let ch = e.channel("alice").await;
    let first = t0() + D::hours(1);
    let s = e
        .posta
        .create_series(daily(&ch.id, "x", first), Repeat::Days { every: 1 }, vec![])
        .await
        .unwrap()
        .series;
    e.clock.set(first);
    e.posta.tick().await.unwrap();
    let change = e.posta.stop_series(&s.id).await.unwrap();
    assert_eq!(change.replaced, 1);
    assert!(change.series.stopped_at.is_some());
    assert!(change.series.upcoming.is_empty());
    let occ = occurrences(&e, &s.id).await;
    assert_eq!(occ.len(), 1);
    assert_eq!(occ[0].status, PostStatus::Published);
    e.clock.set(first + D::days(3));
    e.posta.tick().await.unwrap();
    assert_eq!(occurrences(&e, &s.id).await.len(), 1);
    assert!(
        e.posta
            .update_series(&s.id, SeriesPatch::default())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn removed_channels_drop_out_and_a_series_without_any_stops() {
    let e = env();
    let ch = e.channel("alice").await;
    let other = e.channel("bob").await;
    let first = t0() + D::hours(1);
    let mut new = daily(&ch.id, "x", first);
    new.channel_ids.push(other.id.clone());
    let s = e
        .posta
        .create_series(new, Repeat::Days { every: 1 }, vec![])
        .await
        .unwrap()
        .series;
    // One channel is removed: its occurrences stop, the other goes on.
    e.posta.remove_channel(&other.id).await.unwrap();
    e.clock.set(first);
    e.posta.tick().await.unwrap();
    let occ = occurrences(&e, &s.id).await;
    assert_eq!(occ.iter().filter(|p| p.channel_id == other.id).count(), 0);
    assert_eq!(occ.len(), 2);
    // Every channel removed: the series stops.
    e.posta.remove_channel(&ch.id).await.unwrap();
    e.clock.set(first + D::days(1));
    e.posta.tick().await.unwrap();
    assert!(
        e.posta
            .get_series(&s.id)
            .await
            .unwrap()
            .stopped_at
            .is_some()
    );
}

#[tokio::test]
async fn occurrences_far_enough_ahead_are_held_by_the_platform() {
    let e = OEnv::new().await;
    let ch = e.connect().await;
    let first = t0() + D::hours(2);
    let new = NewPost {
        channel_ids: vec![ch.id.clone()],
        content: "weekly".into(),
        per_channel: [(
            ch.id.clone(),
            ChannelOverride {
                content: None,
                settings: Some(json!({"visibility": "public"})),
            },
        )]
        .into(),
        publish_at: Some(first),
        mode: PostMode::Schedule,
        ..Default::default()
    };
    let s = e
        .posta
        .create_series(new, Repeat::Days { every: 1 }, vec![])
        .await
        .unwrap();
    assert_eq!(s.posts[0].send_from, SendFrom::Platform);
    e.posta.tick().await.unwrap();
    assert_eq!(e.platform.posts().len(), 1, "handed over");

    // At its time it counts as published and the next one is handed over.
    e.clock.set(first);
    e.posta.tick().await.unwrap();
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&s.posts[0].id).await.status, PostStatus::Published);
    let posts = e.platform.posts();
    assert_eq!(posts.len(), 2);
    assert_eq!(
        posts[1].body["scheduled_at"],
        json!((first + D::days(1)).timestamp())
    );

    // A series edit can't change the handed-over one: it is reported.
    let mut post = s.series.post.clone();
    post.content = "changed".into();
    let change = e
        .posta
        .update_series(
            &s.series.id,
            SeriesPatch {
                post: Some(post),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(change.replaced, 0);
    assert_eq!(change.on_platform.len(), 1);
    // Stopping reports it too, and leaves it to be deleted on the platform.
    let stop = e.posta.stop_series(&s.series.id).await.unwrap();
    assert_eq!(stop.on_platform.len(), 1);
    assert_eq!(e.platform.posts().len(), 2);
}
