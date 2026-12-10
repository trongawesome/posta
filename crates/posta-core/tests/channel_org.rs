//! Channel organization (additions 0.5): time slots and the next free slot
//! on simulated time (with daylight-saving changes), a local name that
//! survives reconnecting and token refreshes, and customer groups.

mod common;

use std::collections::HashSet;

use chrono::offset::LocalResult;
use chrono::{
    DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc, Weekday,
};
use common::{env, t0};
use posta_core::channel_org::{first_free_slot, slot_instant};
use posta_core::*;

fn utc(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn ids(cs: &[&Channel]) -> Vec<String> {
    cs.iter().map(|c| c.id.clone()).collect()
}

/// Central European time (Europe/Berlin): UTC+1, and UTC+2 from the last
/// Sunday of March 01:00 UTC to the last Sunday of October 01:00 UTC.
#[derive(Debug, Clone, Copy)]
struct Berlin;

fn last_sunday(year: i32, month: u32) -> NaiveDate {
    let mut d = NaiveDate::from_ymd_opt(year, month + 1, 1).unwrap() - Duration::days(1);
    while d.weekday() != Weekday::Sun {
        d -= Duration::days(1);
    }
    d
}

fn summer(utc: &NaiveDateTime) -> bool {
    let start = last_sunday(utc.year(), 3).and_hms_opt(1, 0, 0).unwrap();
    let end = last_sunday(utc.year(), 10).and_hms_opt(1, 0, 0).unwrap();
    *utc >= start && *utc < end
}

fn off(h: i32) -> FixedOffset {
    FixedOffset::east_opt(h * 3600).unwrap()
}

impl TimeZone for Berlin {
    type Offset = FixedOffset;
    fn from_offset(_: &FixedOffset) -> Self {
        Berlin
    }
    fn offset_from_local_date(&self, local: &NaiveDate) -> LocalResult<FixedOffset> {
        self.offset_from_local_datetime(&local.and_hms_opt(12, 0, 0).unwrap())
    }
    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<FixedOffset> {
        let as_summer = summer(&(*local - Duration::hours(2)));
        let as_winter = !summer(&(*local - Duration::hours(1)));
        match (as_summer, as_winter) {
            (true, true) => LocalResult::Ambiguous(off(2), off(1)),
            (true, false) => LocalResult::Single(off(2)),
            (false, true) => LocalResult::Single(off(1)),
            (false, false) => LocalResult::None,
        }
    }
    fn offset_from_utc_date(&self, utc: &NaiveDate) -> FixedOffset {
        self.offset_from_utc_datetime(&utc.and_hms_opt(12, 0, 0).unwrap())
    }
    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> FixedOffset {
        if summer(utc) { off(2) } else { off(1) }
    }
}

// ------------------------------------------------------------------ slots

#[test]
fn slots_keep_their_wall_time_across_daylight_saving() {
    let d = |m, day| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
    // 10:00 is 09:00Z in winter and 08:00Z in summer.
    assert_eq!(
        slot_instant(&Berlin, d(3, 28), 600),
        Some(utc("2026-03-28T09:00:00Z"))
    );
    assert_eq!(
        slot_instant(&Berlin, d(3, 29), 600),
        Some(utc("2026-03-29T08:00:00Z"))
    );
    // 02:30 doesn't exist on 29 March: read with the winter offset, 03:30 CEST.
    assert_eq!(
        slot_instant(&Berlin, d(3, 29), 150),
        Some(utc("2026-03-29T01:30:00Z"))
    );
    // 02:30 happens twice on 25 October: the first one (still summer time).
    assert_eq!(
        slot_instant(&Berlin, d(10, 25), 150),
        Some(utc("2026-10-25T00:30:00Z"))
    );
    assert_eq!(
        slot_instant(&Berlin, d(10, 26), 600),
        Some(utc("2026-10-26T09:00:00Z"))
    );
}

#[test]
fn spring_forward_night_finds_the_slot_after_the_gap() {
    // Saturday 28 March, 23:30 CET.
    let now = utc("2026-03-28T22:30:00Z");
    let slots = [150, 600];
    let taken = HashSet::new();
    assert_eq!(
        first_free_slot(&Berlin, now, &slots, &taken),
        Some(utc("2026-03-29T01:30:00Z"))
    );
    // That one taken: 10:00 CEST, an hour earlier in UTC than the day before.
    let taken: HashSet<i64> = [utc("2026-03-29T01:30:00Z").timestamp() / 60].into();
    assert_eq!(
        first_free_slot(&Berlin, now, &slots, &taken),
        Some(utc("2026-03-29T08:00:00Z"))
    );
}

#[test]
fn fall_back_night_uses_the_repeated_hour_once() {
    let now = utc("2026-10-24T22:00:00Z"); // 00:00 CEST, 25 October
    let slots = [150];
    let first = utc("2026-10-25T00:30:00Z");
    assert_eq!(
        first_free_slot(&Berlin, now, &slots, &HashSet::new()),
        Some(first)
    );
    // Taken: the second 02:30 (CET) is not another slot; the next day's is.
    let taken: HashSet<i64> = [first.timestamp() / 60].into();
    assert_eq!(
        first_free_slot(&Berlin, now, &slots, &taken),
        Some(utc("2026-10-26T01:30:00Z"))
    );
}

#[tokio::test]
async fn next_free_slot_uses_postiz_defaults_and_skips_the_past() {
    let e = env();
    let a = e.channel("Alice").await;
    assert_eq!(a.time_slots, DEFAULT_TIME_SLOTS.to_vec());
    assert_eq!(DEFAULT_TIME_SLOTS, [120, 400, 700]);
    // It is 12:00 UTC: 02:00, 06:40 and 11:40 have passed today.
    let tz = FixedOffset::east_opt(0).unwrap();
    let got = e.posta.next_free_slot_in(&ids(&[&a]), &tz).await.unwrap();
    assert_eq!(got, utc("2026-06-02T02:00:00Z"));
    // Taken by a post of the channel: the next one.
    e.schedule(&a.id, "first", got).await;
    let got = e.posta.next_free_slot_in(&ids(&[&a]), &tz).await.unwrap();
    assert_eq!(got, utc("2026-06-02T06:40:00Z"));
    // A slot exactly now is not offered.
    e.clock.set(utc("2026-06-02T06:40:00Z"));
    let got = e.posta.next_free_slot_in(&ids(&[&a]), &tz).await.unwrap();
    assert_eq!(got, utc("2026-06-02T11:40:00Z"));
}

#[tokio::test]
async fn several_channels_with_different_slots() {
    let e = env();
    let a = e.channel("Alice").await;
    let b = e.channel("Bob").await;
    let c = e.channel("Carol").await;
    let a = e
        .posta
        .set_time_slots(&a.id, Some(vec![540]))
        .await
        .unwrap(); // 09:00
    let b = e
        .posta
        .set_time_slots(&b.id, Some(vec![1080, 780, 780])) // 18:00, 13:00
        .await
        .unwrap();
    assert_eq!(b.time_slots, vec![780, 1080], "sorted, repeats dropped");
    e.posta
        .set_time_slots(&c.id, Some(vec![900]))
        .await
        .unwrap(); // 15:00

    // UTC+2: it is 14:00 local. 09:00 and 13:00 have passed; 18:00 is next.
    let tz = FixedOffset::east_opt(2 * 3600).unwrap();
    let both = ids(&[&a, &b]);
    let got = e.posta.next_free_slot_in(&both, &tz).await.unwrap();
    assert_eq!(got, utc("2026-06-01T16:00:00Z"));

    // A post of either chosen channel takes the slot; one of another channel doesn't.
    e.schedule(&c.id, "carol", utc("2026-06-02T07:00:00Z"))
        .await;
    e.schedule(&b.id, "bob", utc("2026-06-01T16:00:00Z")).await;
    let got = e.posta.next_free_slot_in(&both, &tz).await.unwrap();
    assert_eq!(
        got,
        utc("2026-06-02T07:00:00Z"),
        "09:00 tomorrow, Carol's post doesn't count"
    );
    e.schedule(&a.id, "alice", utc("2026-06-02T07:00:00Z"))
        .await;
    let got = e.posta.next_free_slot_in(&both, &tz).await.unwrap();
    assert_eq!(got, utc("2026-06-02T11:00:00Z"), "13:00 tomorrow");

    // No channels named: every channel that is on, so Carol's 15:00 today.
    let got = e.posta.next_free_slot_in(&[], &tz).await.unwrap();
    assert_eq!(got, utc("2026-06-01T13:00:00Z"));
    e.posta.set_channel_disabled(&c.id, true).await.unwrap();
    let got = e.posta.next_free_slot_in(&[], &tz).await.unwrap();
    assert_eq!(got, utc("2026-06-02T11:00:00Z"));

    // Replies don't take a slot; drafts with a time do.
    let draft = e
        .posta
        .create_post(NewPost {
            channel_ids: vec![a.id.clone()],
            content: "draft".into(),
            publish_at: Some(utc("2026-06-02T11:00:00Z")),
            mode: PostMode::Draft,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(draft[0].status, PostStatus::Draft);
    let got = e.posta.next_free_slot_in(&both, &tz).await.unwrap();
    assert_eq!(got, utc("2026-06-02T16:00:00Z"));
}

#[tokio::test]
async fn next_free_slot_across_daylight_saving_with_the_clock() {
    let e = env();
    let a = e.channel("Alice").await;
    e.posta
        .set_time_slots(&a.id, Some(vec![600]))
        .await
        .unwrap(); // 10:00
    let one = ids(&[&a]);
    // Friday 27 March, 12:00 CET: tomorrow 10:00 CET = 09:00Z.
    e.clock.set(utc("2026-03-27T11:00:00Z"));
    let sat = e.posta.next_free_slot_in(&one, &Berlin).await.unwrap();
    assert_eq!(sat, utc("2026-03-28T09:00:00Z"));
    e.schedule(&a.id, "sat", sat).await;
    // Sunday is summer time: 10:00 CEST = 08:00Z, still 10:00 on the wall.
    let sun = e.posta.next_free_slot_in(&one, &Berlin).await.unwrap();
    assert_eq!(sun, utc("2026-03-29T08:00:00Z"));
    assert_eq!(
        sun.with_timezone(&Berlin).format("%H:%M").to_string(),
        "10:00"
    );
}

#[tokio::test]
async fn slots_are_checked_and_reset() {
    let e = env();
    let a = e.channel("Alice").await;
    let err = e
        .posta
        .set_time_slots(&a.id, Some(vec![1440]))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    let err = e
        .posta
        .set_time_slots(&a.id, Some((0..97).map(|i| i * 10).collect()))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    let none = e.posta.set_time_slots(&a.id, Some(vec![])).await.unwrap();
    assert!(none.time_slots.is_empty());
    // No slots anywhere: Postiz's defaults.
    let tz = FixedOffset::east_opt(0).unwrap();
    let got = e.posta.next_free_slot_in(&ids(&[&a]), &tz).await.unwrap();
    assert_eq!(got, utc("2026-06-02T02:00:00Z"));
    let back = e.posta.set_time_slots(&a.id, None).await.unwrap();
    assert_eq!(back.time_slots, DEFAULT_TIME_SLOTS.to_vec());
    let err = e.posta.set_time_slots("nope", None).await.unwrap_err();
    assert_eq!(err.code(), "not_found");
    let err = e
        .posta
        .next_free_slot_in(&["nope".to_string()], &tz)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "not_found");
    // The local-time-zone entry point gives a future time.
    assert!(e.posta.next_free_slot(&[]).await.unwrap() > t0());
}

// ------------------------------------------------------------------ name

#[tokio::test]
async fn local_name_survives_reconnect_and_resets() {
    let e = env();
    let a = e.channel("Alice").await;
    let r = e
        .posta
        .set_channel_name(&a.id, Some("  Alice   (brand) "))
        .await
        .unwrap();
    assert_eq!(r.name, "Alice (brand)");
    assert_eq!(r.custom_name.as_deref(), Some("Alice (brand)"));
    assert_eq!(r.platform_name, "Alice");

    // Reconnect (same account): the platform's name is refreshed, the local one stays.
    let again = e.channel("Alice").await;
    assert_eq!(again.id, a.id);
    assert_eq!(again.name, "Alice (brand)");
    assert_eq!(e.posta.channels().await.unwrap()[0].name, "Alice (brand)");

    let err = e
        .posta
        .set_channel_name(&a.id, Some(&"x".repeat(101)))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    let reset = e.posta.set_channel_name(&a.id, Some("  ")).await.unwrap();
    assert_eq!(reset.name, "Alice");
    assert_eq!(reset.custom_name, None);
    let err = e.posta.set_channel_name("nope", None).await.unwrap_err();
    assert_eq!(err.code(), "not_found");
}

#[tokio::test]
async fn local_name_and_slots_survive_a_token_refresh_and_browser_reconnect() {
    let e = common::platform::OEnv::new().await;
    let ch = e.connect().await;
    let platform_name = ch.name.clone();
    e.posta
        .set_channel_name(&ch.id, Some("Client feed"))
        .await
        .unwrap();
    e.posta
        .set_time_slots(&ch.id, Some(vec![555]))
        .await
        .unwrap();
    let g = e.posta.create_customer("Client").await.unwrap();
    e.posta
        .set_channel_customer(&ch.id, Some(&g.id))
        .await
        .unwrap();

    // The token expired: the scheduler refreshes it and posts.
    let p = e.schedule(&ch.id, "hello", t0()).await;
    e.platform.expire_access();
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&p.id).await.status, PostStatus::Published);
    assert_eq!(e.platform.refreshes(), 1);

    // Signing in to the same account again.
    let again = e.connect().await;
    assert_eq!(again.id, ch.id);
    for c in [again, e.posta.get_channel(&ch.id).await.unwrap()] {
        assert_eq!(c.name, "Client feed");
        assert_eq!(c.platform_name, platform_name);
        assert_eq!(c.time_slots, vec![555]);
        assert_eq!(c.customer_id.as_deref(), Some(g.id.as_str()));
    }
}

// ------------------------------------------------------------------ customers

#[tokio::test]
async fn customer_groups() {
    let e = env();
    let a = e.channel("Alice").await;
    let b = e.channel("Bob").await;
    assert!(e.posta.customers().await.unwrap().is_empty());

    let acme = e.posta.create_customer("  Acme  ").await.unwrap();
    assert_eq!(acme.name, "Acme");
    assert_eq!(acme.channel_count, 0);
    // The same name, any case: the same group (Postiz finds by name).
    assert_eq!(e.posta.create_customer("acme").await.unwrap().id, acme.id);
    let beta = e.posta.create_customer("Beta").await.unwrap();
    assert_eq!(
        e.posta.create_customer("").await.unwrap_err().code(),
        "invalid"
    );

    let a = e
        .posta
        .set_channel_customer(&a.id, Some(&acme.id))
        .await
        .unwrap();
    assert_eq!(a.customer_id.as_deref(), Some(acme.id.as_str()));
    e.posta
        .set_channel_customer(&b.id, Some(&acme.id))
        .await
        .unwrap();
    let list = e.posta.customers().await.unwrap();
    assert_eq!(
        list.iter()
            .map(|g| (g.name.as_str(), g.channel_count))
            .collect::<Vec<_>>(),
        [("Acme", 2), ("Beta", 0)]
    );
    let err = e
        .posta
        .set_channel_customer(&b.id, Some("nope"))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "not_found");

    // Rename: a clash with another group is refused, a new case is fine.
    let err = e.posta.rename_customer(&beta.id, "ACME").await.unwrap_err();
    assert_eq!(err.code(), "invalid");
    assert_eq!(
        e.posta
            .rename_customer(&acme.id, "ACME Corp")
            .await
            .unwrap()
            .name,
        "ACME Corp"
    );

    // Out of a group, then delete the group: its channels stay, ungrouped.
    let b = e.posta.set_channel_customer(&b.id, None).await.unwrap();
    assert_eq!(b.customer_id, None);
    e.posta.delete_customer(&acme.id).await.unwrap();
    assert_eq!(e.posta.channels().await.unwrap().len(), 2);
    assert!(
        e.posta
            .channels()
            .await
            .unwrap()
            .iter()
            .all(|c| c.customer_id.is_none())
    );
    assert_eq!(
        e.posta.delete_customer(&acme.id).await.unwrap_err().code(),
        "not_found"
    );
    assert_eq!(e.posta.customers().await.unwrap().len(), 1);
}

#[tokio::test]
async fn channel_json_has_the_new_fields_and_old_json_still_reads() {
    let e = env();
    let a = e.channel("Alice").await;
    let v = serde_json::to_value(&a).unwrap();
    for k in [
        "platformName",
        "customName",
        "platformAvatarUrl",
        "customPicture",
        "customerId",
        "timeSlots",
    ] {
        assert!(v.get(k).is_some(), "{k} in {v}");
    }
    let old = serde_json::json!({
        "id": "c", "provider": "mock", "name": "n", "username": null, "avatarUrl": null,
        "disabled": false, "needsReconnect": false, "createdAt": "2026-01-01T00:00:00Z"
    });
    let c: Channel = serde_json::from_value(old).unwrap();
    assert!(c.time_slots.is_empty() && !c.custom_picture);
}
