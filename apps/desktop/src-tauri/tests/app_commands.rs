//! Appearance, notification and time zone commands (Additions 0.12) against
//! a real `Posta` on a temp data dir, and the notifier with a recording
//! sink: nothing is shown on this computer and no email is sent.

use std::sync::{Arc, Mutex};

use posta_core::{Notice, NoticeKind, Theme};
use posta_desktop_lib::app_commands::{
    ops, SetEmailSettingsArgs, SetNotificationSettingsArgs, SetThemeArgs, SetTimeZoneArgs,
    TestEmailArgs,
};
use posta_desktop_lib::commands::{ops as core_ops, AddChannelArgs};
use posta_desktop_lib::notifier::{self, NoticeSink, OpenTarget};
use serde_json::json;

#[derive(Default)]
struct Shown(Mutex<Vec<(Notice, OpenTarget)>>);

impl NoticeSink for Shown {
    fn show(&self, n: &Notice, t: OpenTarget) {
        self.0.lock().unwrap().push((n.clone(), t));
    }
}

#[tokio::test]
async fn settings_commands_take_the_frontend_json() {
    std::env::set_var("POSTA_SECRETS", "file");
    let dir = tempfile::tempdir().unwrap();
    let posta = posta_core::Posta::open(dir.path()).unwrap();

    // Time zone.
    let a: SetTimeZoneArgs = serde_json::from_value(json!({ "zone": "Europe/Berlin" })).unwrap();
    let s = ops::set_time_zone(&posta, a).unwrap();
    assert_eq!(s.effective, "Europe/Berlin");
    let v = serde_json::to_value(ops::time_zone(&posta).unwrap()).unwrap();
    assert_eq!(v["zone"], "Europe/Berlin");
    assert!(v["computer"].is_string());
    let a: SetTimeZoneArgs = serde_json::from_value(json!({ "zone": "Atlantis/Lost" })).unwrap();
    let err = ops::set_time_zone(&posta, a).unwrap_err();
    assert_eq!(err.code, "invalid");
    let a: SetTimeZoneArgs = serde_json::from_value(json!({ "zone": null })).unwrap();
    assert_eq!(ops::set_time_zone(&posta, a).unwrap().zone, None);
    assert!(ops::time_zones().contains(&"Pacific/Auckland"));

    // Theme.
    let a: SetThemeArgs = serde_json::from_value(json!({ "theme": "dark" })).unwrap();
    assert_eq!(ops::set_theme(&posta, a).unwrap(), Theme::Dark);
    assert_eq!(ops::theme(&posta).unwrap(), Theme::Dark);
    assert!(serde_json::from_value::<SetThemeArgs>(json!({ "theme": "sepia" })).is_err());

    // Notification choices.
    let a: SetNotificationSettingsArgs = serde_json::from_value(json!({
        "settings": { "desktop": { "failed": true, "published": true }, "email": {} }
    }))
    .unwrap();
    let s = ops::set_notification_settings(&posta, a).unwrap();
    assert!(s.desktop.failed && s.desktop.published && !s.desktop.reconnect);
    let v = serde_json::to_value(ops::notification_settings(&posta).unwrap()).unwrap();
    assert_eq!(v["desktop"]["attention"], false);
    assert_eq!(v["email"]["failed"], false);

    // Email: the password is never sent back.
    assert_eq!(ops::email_settings(&posta).unwrap(), None);
    let a: SetEmailSettingsArgs = serde_json::from_value(json!({
        "settings": {
            "host": "smtp.example.invalid", "port": 0, "security": "tls",
            "username": "me", "password": "secret-pw",
            "from": "me@example.invalid", "to": "me@example.invalid"
        }
    }))
    .unwrap();
    let saved = ops::set_email_settings(&posta, a).unwrap();
    let v = serde_json::to_value(&saved).unwrap();
    assert_eq!(v["port"], 465);
    assert_eq!(v["password"], "");
    assert_eq!(v["passwordSaved"], true);
    let a: TestEmailArgs = serde_json::from_value(json!({ "settings": { "host": "" } })).unwrap();
    let err = ops::send_test_email(&posta, a).await.unwrap_err();
    assert_eq!(err.code, "invalid");
    assert!(err.message.contains("mail server"), "{}", err.message);
    ops::clear_email_settings(&posta).unwrap();
    assert_eq!(ops::email_settings(&posta).unwrap(), None);
}

#[tokio::test]
async fn the_notifier_shows_each_event_once_and_only_kinds_turned_on() {
    std::env::set_var("POSTA_ENABLE_MOCK", "1");
    std::env::set_var("POSTA_SECRETS", "file");
    let dir = tempfile::tempdir().unwrap();
    let posta = posta_core::Posta::open(dir.path()).unwrap();
    let sink = Shown::default();
    // The first check only records where things stand.
    assert!(notifier::check_once(&posta, &sink).await.is_empty());

    let fields = json!({ "name": "Shop" }).as_object().unwrap().clone();
    let ch = core_ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();
    let post = posta
        .create_post(posta_core::NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "hello".into(),
            mode: posta_core::PostMode::Now,
            ..Default::default()
        })
        .await
        .unwrap()
        .remove(0);
    posta.tick().await.unwrap();

    // Everything off: nothing shown, but the event is used up.
    assert!(notifier::check_once(&posta, &sink).await.is_empty());

    let a: SetNotificationSettingsArgs =
        serde_json::from_value(json!({ "settings": { "desktop": { "published": true } } }))
            .unwrap();
    ops::set_notification_settings(&posta, a).unwrap();
    assert!(
        notifier::check_once(&posta, &sink).await.is_empty(),
        "turning a kind on does not replay old events"
    );

    let again = posta
        .copy_post(
            &post.id,
            posta_core::CopyPost {
                mode: posta_core::PostMode::Now,
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .remove(0);
    posta.tick().await.unwrap();
    let shown = notifier::check_once(&posta, &sink).await;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].kind, NoticeKind::Published);
    assert_eq!(shown[0].title, "Posted to Shop");
    let got = sink.0.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0].1,
        OpenTarget::Post {
            id: again.id.clone()
        }
    );
    assert!(
        notifier::check_once(&posta, &sink).await.is_empty(),
        "never twice"
    );

    // The click target as the frontend reads it.
    assert_eq!(
        serde_json::to_value(OpenTarget::Post { id: "p".into() }).unwrap(),
        json!({ "kind": "post", "id": "p" })
    );
    assert_eq!(
        serde_json::to_value(OpenTarget::Channels).unwrap(),
        json!({ "kind": "channels" })
    );
}

#[test]
fn click_targets_are_remembered() {
    let t = notifier::Targets::default();
    let a = t.add(OpenTarget::Calendar);
    let b = t.add(OpenTarget::Post { id: "x".into() });
    assert_ne!(a, b);
    assert_eq!(t.get(b), Some(OpenTarget::Post { id: "x".into() }));
    assert_eq!(t.get(999), None);
    let _ = Arc::new(t);
}
