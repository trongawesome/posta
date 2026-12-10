//! Additions 0.12: the time zone setting (daylight-saving changes on the
//! mock clock with a named zone), notification events and email (a
//! recording sender: no mail server is contacted).

mod common;

use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration as D, TimeZone, Utc};
use common::*;
use posta_core::*;
use serde_json::json;

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn env_at(t: DateTime<Utc>) -> Env {
    let e = env();
    e.clock.set(t);
    e
}

fn daily(ch: &str, at: DateTime<Utc>) -> NewPost {
    NewPost {
        channel_ids: vec![ch.into()],
        content: "Good morning".into(),
        publish_at: Some(at),
        mode: PostMode::Schedule,
        ..Default::default()
    }
}

// ---------------------------------------------------------------- setting

#[tokio::test]
async fn the_setting_defaults_to_the_computer_and_takes_iana_names() {
    let e = env();
    let s = e.posta.time_zone().unwrap();
    assert_eq!(s.zone, None);
    assert_eq!(s.effective, s.computer);

    let s = e.posta.set_time_zone(Some("asia/tokyo")).unwrap();
    assert_eq!(
        s.zone.as_deref(),
        Some("Asia/Tokyo"),
        "stored as the IANA name"
    );
    assert_eq!(s.effective, "Asia/Tokyo");
    assert_eq!(e.posta.zone().name(), "Asia/Tokyo");

    let err = e.posta.set_time_zone(Some("Mars/Olympus")).unwrap_err();
    assert_eq!(err.code(), "invalid");
    assert!(err.to_string().contains("Unknown time zone"), "{err}");
    assert_eq!(
        e.posta.time_zone().unwrap().zone.as_deref(),
        Some("Asia/Tokyo")
    );

    let s = e.posta.set_time_zone(Some("  ")).unwrap();
    assert_eq!(s.zone, None, "blank follows the computer again");
    let s = e.posta.set_time_zone(Some("UTC")).unwrap();
    assert_eq!(s.effective, "UTC");
    let s = e.posta.set_time_zone(None).unwrap();
    assert_eq!(s.zone, None);
}

// ---------------------------------------------------------------- repeats

#[tokio::test]
async fn daily_repeats_keep_9am_when_the_clocks_go_forward() {
    // London moves from GMT to BST on Sunday 29 March 2026.
    let e = env_at(at("2026-03-27T12:00:00Z"));
    e.posta.set_time_zone(Some("Europe/London")).unwrap();
    let ch = e.channel("A").await;
    let made = e
        .posta
        .create_series(
            daily(&ch.id, at("2026-03-28T09:00:00Z")),
            Repeat::Days { every: 1 },
            vec![],
        )
        .await
        .unwrap();
    assert_eq!(
        made.series.upcoming[..3],
        [
            at("2026-03-29T08:00:00Z"), // 09:00 BST
            at("2026-03-30T08:00:00Z"),
            at("2026-03-31T08:00:00Z"),
        ]
    );
    // The scheduler creates the next occurrence at the same wall time.
    e.clock.set(at("2026-03-28T09:00:00Z"));
    e.posta.tick().await.unwrap();
    let next: Vec<_> = e
        .posta
        .list_posts(None, None, Some(PostStatus::Scheduled))
        .await
        .unwrap()
        .into_iter()
        .filter_map(|p| p.publish_at)
        .collect();
    assert_eq!(next, vec![at("2026-03-29T08:00:00Z")]);
}

#[tokio::test]
async fn daily_repeats_keep_9am_when_the_clocks_go_back() {
    // London moves from BST to GMT on Sunday 25 October 2026.
    let e = env_at(at("2026-10-23T12:00:00Z"));
    e.posta.set_time_zone(Some("Europe/London")).unwrap();
    let ch = e.channel("A").await;
    let made = e
        .posta
        .create_series(
            daily(&ch.id, at("2026-10-24T08:00:00Z")), // 09:00 BST
            Repeat::Weekly {
                weekdays: vec![5, 6, 0],
            }, // Saturday, Sunday, Monday
            vec![],
        )
        .await
        .unwrap();
    assert_eq!(
        made.series.upcoming[..2],
        [at("2026-10-25T09:00:00Z"), at("2026-10-26T09:00:00Z")],
        "09:00 GMT after the change"
    );
}

#[tokio::test]
async fn the_zone_decides_the_wall_time_of_repeats() {
    let e = env_at(at("2026-06-01T00:00:00Z"));
    let ch = e.channel("A").await;
    // 09:00 in New York (EDT, UTC-4).
    e.posta.set_time_zone(Some("America/New_York")).unwrap();
    let made = e
        .posta
        .create_series(
            daily(&ch.id, at("2026-06-01T13:00:00Z")),
            Repeat::Monthly,
            vec![],
        )
        .await
        .unwrap();
    assert_eq!(made.series.upcoming[0], at("2026-07-01T13:00:00Z"));
    // In New York, 1 December 09:00 is EST (UTC-5): still 09:00 there.
    assert!(made.series.upcoming.contains(&at("2026-11-01T14:00:00Z")));
    // The same anchor read in Tokyo (UTC+9) is 22:00 there, and stays so.
    e.posta.set_time_zone(Some("Asia/Tokyo")).unwrap();
    let s = e.posta.get_series(&made.series.id).await.unwrap();
    assert!(s.upcoming.contains(&at("2026-11-01T13:00:00Z")));
}

// ---------------------------------------------------------------- slots

#[tokio::test]
async fn slots_in_the_spring_gap_move_an_hour_later() {
    let e = env_at(at("2026-03-29T00:10:00Z")); // 00:10 GMT
    e.posta.set_time_zone(Some("Europe/London")).unwrap();
    let ch = e.channel("A").await;
    e.posta
        .set_time_slots(&ch.id, Some(vec![90]))
        .await
        .unwrap(); // 01:30
    let got = e
        .posta
        .next_free_slot(std::slice::from_ref(&ch.id))
        .await
        .unwrap();
    // 01:30 does not exist that night: 02:30 BST, 01:30 UTC.
    assert_eq!(got, at("2026-03-29T01:30:00Z"));
}

#[tokio::test]
async fn slots_on_the_autumn_night_take_the_first_one() {
    let e = env_at(at("2026-10-25T00:00:00Z")); // 01:00 BST
    e.posta.set_time_zone(Some("Europe/London")).unwrap();
    let ch = e.channel("A").await;
    e.posta
        .set_time_slots(&ch.id, Some(vec![90]))
        .await
        .unwrap(); // 01:30
    let got = e
        .posta
        .next_free_slot(std::slice::from_ref(&ch.id))
        .await
        .unwrap();
    // 01:30 happens twice; the first (BST) is 00:30 UTC.
    assert_eq!(got, at("2026-10-25T00:30:00Z"));
    // Taken: the next is 01:30 on the 26th, GMT.
    e.schedule(&ch.id, "x", got).await;
    let got = e
        .posta
        .next_free_slot(std::slice::from_ref(&ch.id))
        .await
        .unwrap();
    assert_eq!(got, at("2026-10-26T01:30:00Z"));
}

#[tokio::test]
async fn slots_follow_the_chosen_zone() {
    let e = env_at(at("2026-06-01T00:00:00Z"));
    let ch = e.channel("A").await;
    e.posta
        .set_time_slots(&ch.id, Some(vec![540]))
        .await
        .unwrap(); // 09:00
    e.posta.set_time_zone(Some("America/New_York")).unwrap();
    let ny = e
        .posta
        .next_free_slot(std::slice::from_ref(&ch.id))
        .await
        .unwrap();
    assert_eq!(ny, at("2026-06-01T13:00:00Z"));
    e.posta.set_time_zone(Some("Asia/Tokyo")).unwrap();
    let tokyo = e
        .posta
        .next_free_slot(std::slice::from_ref(&ch.id))
        .await
        .unwrap();
    assert_eq!(tokyo, at("2026-06-02T00:00:00Z"));
    assert_eq!(
        tokyo
            .with_timezone(&chrono_tz::Asia::Tokyo)
            .format("%H:%M")
            .to_string(),
        "09:00"
    );
}

// ---------------------------------------------------------------- notices

const ALL: NoticeKinds = NoticeKinds {
    published: true,
    failed: true,
    attention: true,
    reconnect: true,
};

#[tokio::test]
async fn the_first_collect_only_records_where_things_stand() {
    let e = env();
    let ch = e.channel("A").await;
    e.schedule(&ch.id, "old news", t0()).await;
    e.posta.tick().await.unwrap();
    assert!(e.posta.collect_notice_events().await.unwrap().is_empty());
    assert!(e.posta.collect_notice_events().await.unwrap().is_empty());
}

#[tokio::test]
async fn each_scheduler_event_is_reported_once() {
    let e = env();
    let ch = e.channel("Shop").await;
    e.posta.collect_notice_events().await.unwrap();

    let p = e
        .schedule(&ch.id, "<p>Big <b>sale</b> today</p>", t0())
        .await;
    e.posta.tick().await.unwrap();
    let ev = e.posta.collect_notice_events().await.unwrap();
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].kind, NoticeKind::Published);
    assert_eq!(ev[0].post_id.as_deref(), Some(p.id.as_str()));
    assert_eq!(ev[0].channel_name, "Shop");
    assert_eq!(ev[0].preview, "Big sale today");
    assert!(
        e.posta.collect_notice_events().await.unwrap().is_empty(),
        "never twice"
    );

    // A failure that can't be retried.
    let f = e.schedule(&ch.id, "no", t0()).await;
    e.mock
        .fail_next(ProviderError::BadBody("Too long for the platform".into()));
    e.posta.tick().await.unwrap();
    let ev = e.posta.collect_notice_events().await.unwrap();
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].kind, NoticeKind::Failed);
    assert_eq!(ev[0].post_id.as_deref(), Some(f.id.as_str()));
    assert!(ev[0].detail.as_deref().unwrap().contains("Too long"));

    // An unknown outcome needs a look.
    let r = e.schedule(&ch.id, "maybe", t0()).await;
    e.mock
        .fail_next(ProviderError::Unknown("connection reset".into()));
    e.posta.tick().await.unwrap();
    let ev = e.posta.collect_notice_events().await.unwrap();
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].kind, NoticeKind::Attention);
    assert_eq!(ev[0].post_id.as_deref(), Some(r.id.as_str()));
    assert!(e.posta.collect_notice_events().await.unwrap().is_empty());
}

#[tokio::test]
async fn many_posts_at_once_are_one_notice() {
    let e = env();
    e.posta.collect_notice_events().await.unwrap();
    for i in 0..4 {
        let ch = e.channel(&format!("C{i}")).await;
        e.schedule(&ch.id, "launch", t0()).await;
    }
    e.posta.tick().await.unwrap();
    let ev = e.posta.collect_notice_events().await.unwrap();
    assert_eq!(ev.len(), 4);
    let n = group_notices(&ev, &ALL);
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].title, "4 posts published");
    assert_eq!(n[0].body, "Posted to C0, C1, C2 and 1 more.");
    // Turned off: nothing to show.
    assert!(
        group_notices(
            &ev,
            &NoticeKinds {
                failed: true,
                ..Default::default()
            }
        )
        .is_empty()
    );
}

#[tokio::test]
async fn late_posts_and_reconnects_are_reported_once() {
    let e = env();
    let ch = e.channel("Shop").await;
    e.posta.collect_notice_events().await.unwrap();
    // Due while Posta was not running.
    let p = e.schedule(&ch.id, "late one", t0() + D::minutes(5)).await;
    e.advance_min(60);
    let ev = e.posta.collect_notice_events().await.unwrap();
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].kind, NoticeKind::Attention);
    assert_eq!(ev[0].post_id.as_deref(), Some(p.id.as_str()));
    assert!(ev[0].detail.as_deref().unwrap().contains("wasn’t running"));
    assert!(e.posta.collect_notice_events().await.unwrap().is_empty());

    // The sign-in expires.
    let q = e.schedule(&ch.id, "x", e.clock.now()).await;
    e.posta.resolve_late(&p.id, LateAction::Skip).await.unwrap();
    e.mock
        .fail_next(ProviderError::Disconnected("token revoked".into()));
    e.posta.tick().await.unwrap();
    assert_eq!(e.post(&q.id).await.status, PostStatus::Failed);
    let ev = e.posta.collect_notice_events().await.unwrap();
    let kinds: Vec<_> = ev.iter().map(|x| x.kind).collect();
    assert_eq!(kinds, vec![NoticeKind::Failed, NoticeKind::Reconnect]);
    assert_eq!(ev[1].channel_id.as_deref(), Some(ch.id.as_str()));
    assert!(e.posta.collect_notice_events().await.unwrap().is_empty());
}

#[tokio::test]
async fn events_survive_reopening_and_are_still_reported_once() {
    let e = env();
    let ch = e.channel("A").await;
    e.posta.collect_notice_events().await.unwrap();
    e.schedule(&ch.id, "x", t0()).await;
    e.posta.tick().await.unwrap();
    // Another Posta on the same data (a restart).
    let again = open_at(
        e.dir.path(),
        e.clock.clone(),
        e.mock.clone(),
        SchedulerConfig::default(),
    );
    assert_eq!(again.collect_notice_events().await.unwrap().len(), 1);
    assert!(e.posta.collect_notice_events().await.unwrap().is_empty());
}

#[tokio::test]
async fn notification_settings_are_saved() {
    let e = env();
    assert_eq!(
        e.posta.notification_settings().unwrap(),
        NotificationSettings::default()
    );
    let s = NotificationSettings {
        desktop: NoticeKinds {
            failed: true,
            attention: true,
            ..Default::default()
        },
        email: NoticeKinds {
            reconnect: true,
            ..Default::default()
        },
    };
    e.posta.set_notification_settings(s).unwrap();
    assert_eq!(e.posta.notification_settings().unwrap(), s);
}

// ---------------------------------------------------------------- email

#[derive(Default)]
struct Outbox(Mutex<Vec<(EmailSettings, String, String)>>);

#[async_trait::async_trait]
impl MailSender for Outbox {
    async fn send(&self, s: &EmailSettings, subject: &str, body: &str) -> posta_core::Result<()> {
        self.0
            .lock()
            .unwrap()
            .push((s.clone(), subject.into(), body.into()));
        Ok(())
    }
}

fn smtp() -> EmailSettings {
    EmailSettings {
        host: "smtp.example.invalid".into(),
        security: SmtpSecurity::Starttls,
        username: "me".into(),
        password: "app-password".into(),
        from: "Posta <me@example.invalid>".into(),
        to: "me@example.invalid".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn email_settings_keep_the_password_in_the_secret_store() {
    let e = env();
    assert_eq!(e.posta.email_settings().unwrap(), None);
    let saved = e.posta.set_email_settings(smtp()).unwrap();
    assert_eq!(saved.port, 587, "the port follows the security");
    assert_eq!(saved.password, "", "never returned");
    assert!(saved.password_saved);
    let db = std::fs::read(e.dir.path().join("posta.db")).unwrap();
    assert!(
        !db.windows(12).any(|w| w == b"app-password"),
        "the password is not in the database"
    );
    // An empty password keeps the saved one for the same server...
    let mut again = smtp();
    again.password.clear();
    again.from = "Me <me@example.invalid>".into();
    let saved = e.posta.set_email_settings(again.clone()).unwrap();
    assert!(saved.password_saved);
    assert_eq!(saved.port, 587);
    // ...and another port needs it typed again.
    again.port = 2525;
    let err = e.posta.set_email_settings(again.clone()).unwrap_err();
    assert!(err.to_string().contains("password again"), "{err}");
    again.password = "app-password".into();
    let saved = e.posta.set_email_settings(again).unwrap();
    assert!(saved.password_saved);
    assert_eq!(saved.port, 2525);

    let mut bad = smtp();
    bad.to = "not an address".into();
    assert_eq!(
        e.posta.set_email_settings(bad).unwrap_err().code(),
        "invalid"
    );
    let mut bad = smtp();
    bad.host = "https://smtp.example.invalid".into();
    assert_eq!(
        e.posta.set_email_settings(bad).unwrap_err().code(),
        "invalid"
    );

    e.posta.clear_email_settings().unwrap();
    assert_eq!(e.posta.email_settings().unwrap(), None);
}

#[tokio::test]
async fn test_and_notice_emails_go_through_the_sender() {
    let e = env();
    let out = Arc::new(Outbox::default());
    e.posta.set_mail_sender(Some(out.clone()));
    // Nothing set up: notices are not emailed, the test asks for settings.
    e.posta
        .send_notice_email(&group_notices(&[], &ALL))
        .await
        .unwrap();
    assert!(e.posta.send_test_email(None).await.is_err());

    e.posta.set_email_settings(smtp()).unwrap();
    let to = e.posta.send_test_email(None).await.unwrap();
    assert_eq!(to, "me@example.invalid");
    {
        let sent = out.0.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1, "Posta: test email");
        assert_eq!(
            sent[0].0.password, "app-password",
            "the saved password is used"
        );
    }

    let ch = e.channel("Shop").await;
    e.posta.collect_notice_events().await.unwrap();
    e.schedule(&ch.id, "hello", t0()).await;
    e.posta.tick().await.unwrap();
    let ev = e.posta.collect_notice_events().await.unwrap();
    e.posta
        .send_notice_email(&group_notices(&ev, &ALL))
        .await
        .unwrap();
    let sent = out.0.lock().unwrap();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].1, "Posta: Posted to Shop");
    assert!(
        sent[1].2.contains("Your post is live on Mock"),
        "{}",
        sent[1].2
    );
}

/// Review finding: an empty password means "keep the saved one", and the
/// saved one went to whatever server was given next.
#[tokio::test]
async fn the_saved_mail_password_goes_only_to_its_server() {
    let e = env();
    let out = Arc::new(Outbox::default());
    e.posta.set_mail_sender(Some(out.clone()));
    e.posta.set_email_settings(smtp()).unwrap();

    // A test with another server and no password typed.
    for (host, security) in [
        ("127.0.0.1", SmtpSecurity::None),
        ("smtp.evil.invalid", SmtpSecurity::Starttls),
    ] {
        let mut other = smtp();
        other.host = host.into();
        other.security = security;
        other.port = 2525;
        other.password.clear();
        let err = e
            .posta
            .send_test_email(Some(other.clone()))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("password again"), "{host}: {err}");
        let err = e.posta.set_email_settings(other).unwrap_err();
        assert!(err.to_string().contains("password again"), "{host}: {err}");
    }
    assert!(out.0.lock().unwrap().is_empty(), "nothing was sent");

    // Signing in without encryption only to this computer or network.
    let mut plain = smtp();
    plain.security = SmtpSecurity::None;
    let err = e.posta.set_email_settings(plain.clone()).unwrap_err();
    assert!(err.to_string().contains("without encryption"), "{err}");
    plain.host = "127.0.0.1".into();
    e.posta.send_test_email(Some(plain.clone())).await.unwrap();
    plain.username.clear();
    plain.password.clear();
    plain.host = "smtp.example.invalid".into();
    e.posta.send_test_email(Some(plain)).await.unwrap();

    // Honest use: the saved server still gets its password.
    let mut same = smtp();
    same.password.clear();
    e.posta.send_test_email(Some(same)).await.unwrap();
    assert_eq!(
        out.0.lock().unwrap().last().unwrap().0.password,
        "app-password"
    );
}

/// A password saved before the server was recorded is bound to the server
/// saved at the time.
#[tokio::test]
async fn an_old_mail_password_is_bound_to_the_saved_server() {
    let e = env();
    e.posta.set_email_settings(smtp()).unwrap();
    // As an older Posta saved it: the password alone.
    let store = FileSecretStore::new(e.dir.path().join("secrets.json"));
    let mut m = serde_json::Map::new();
    m.insert("password".into(), json!("app-password"));
    store
        .set(posta_core::email::EMAIL_PASSWORD_KEY, &m)
        .unwrap();

    let out = Arc::new(Outbox::default());
    e.posta.set_mail_sender(Some(out.clone()));
    e.posta.send_test_email(None).await.unwrap();
    assert_eq!(out.0.lock().unwrap()[0].0.password, "app-password");
    let bound = store
        .get(posta_core::email::EMAIL_PASSWORD_KEY)
        .unwrap()
        .unwrap();
    assert_eq!(bound["host"], "smtp.example.invalid");
    assert_eq!(bound["port"], 587);
    let mut other = smtp();
    other.host = "smtp.evil.invalid".into();
    other.password.clear();
    assert!(e.posta.send_test_email(Some(other)).await.is_err());
}

#[tokio::test]
async fn the_theme_is_saved() {
    let e = env();
    assert_eq!(e.posta.theme().unwrap(), Theme::System);
    e.posta.set_theme(Theme::Dark).unwrap();
    assert_eq!(e.posta.theme().unwrap(), Theme::Dark);
    let _ = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0);
}
