//! Desktop and email notifications (Additions 0.12).
//!
//! A background loop asks the core for new events every few seconds
//! ([`posta_core::Posta::collect_notice_events`], which reports each event
//! once), groups them per kind ([`posta_core::group_notices`]) and hands
//! the desktop ones to a [`NoticeSink`] and the email ones to the core's
//! mail sender. Events are collected even with everything turned off, so
//! turning a kind on later does not replay old events.
//!
//! The sink in the app shows a system notification and remembers what a
//! click on it should open; [`OPEN_EVENT`] tells the window.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use posta_core::{group_notices, Notice, NoticeKind, Posta};
use serde::Serialize;
use tokio::sync::watch;

/// The event the frontend listens for to open what a notification is about.
pub const OPEN_EVENT: &str = "posta://open";

/// How often the loop looks for new events.
pub const CHECK_EVERY: Duration = Duration::from_secs(5);

/// What a click on a notification opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum OpenTarget {
    /// The post in the composer.
    Post { id: String },
    /// The channels page (a channel to reconnect).
    Channels,
    /// The calendar (several posts).
    Calendar,
    /// Another workspace than the one shown (Additions 0.17): the page
    /// offers to switch to it.
    Workspace { id: String },
}

impl OpenTarget {
    pub fn for_notice(n: &Notice) -> OpenTarget {
        match (&n.post_id, n.kind) {
            (Some(id), _) => OpenTarget::Post { id: id.clone() },
            (None, NoticeKind::Reconnect) => OpenTarget::Channels,
            (None, _) => OpenTarget::Calendar,
        }
    }
}

/// Where desktop notifications go.
pub trait NoticeSink: Send + Sync {
    fn show(&self, notice: &Notice, target: OpenTarget);
}

/// Shows and emails what happened since the last call. Returns the
/// desktop notifications shown, for tests.
pub async fn check_once(posta: &Posta, sink: &dyn NoticeSink) -> Vec<Notice> {
    let events = match posta.collect_notice_events().await {
        Ok(e) => e,
        Err(e) => {
            eprintln!("posta: could not check for notifications: {e}");
            return Vec::new();
        }
    };
    if events.is_empty() {
        return Vec::new();
    }
    let settings = posta.notification_settings().unwrap_or_default();
    let desktop = group_notices(&events, &settings.desktop);
    for n in &desktop {
        sink.show(n, OpenTarget::for_notice(n));
    }
    let email = group_notices(&events, &settings.email);
    if !email.is_empty() {
        if let Err(e) = posta.send_notice_email(&email).await {
            eprintln!("posta: could not send the notification email: {e}");
        }
    }
    desktop
}

/// Checks every `every` until `stop` turns true.
pub async fn run(
    posta: Posta,
    mut stop: watch::Receiver<bool>,
    every: Duration,
    sink: Arc<dyn NoticeSink>,
) {
    loop {
        tokio::select! {
            _ = stop.wait_for(|v| *v) => break,
            _ = tokio::time::sleep(every) => {}
        }
        check_once(&posta, sink.as_ref()).await;
    }
}

/// Notification ids and what each opens, kept for clicks.
#[derive(Default)]
pub struct Targets {
    next: AtomicI32,
    map: Mutex<HashMap<i32, OpenTarget>>,
}

/// At most this many clicks are remembered.
const KEEP_TARGETS: usize = 200;

impl Targets {
    pub fn add(&self, t: OpenTarget) -> i32 {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let mut m = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if m.len() >= KEEP_TARGETS {
            if let Some(oldest) = m.keys().min().copied() {
                m.remove(&oldest);
            }
        }
        m.insert(id, t);
        id
    }

    pub fn get(&self, id: i32) -> Option<OpenTarget> {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .cloned()
    }
}

/// The app's sink: a system notification through the notification plugin.
pub struct SystemSink<R: tauri::Runtime> {
    pub app: tauri::AppHandle<R>,
    pub targets: Arc<Targets>,
}

impl<R: tauri::Runtime> NoticeSink for SystemSink<R> {
    fn show(&self, notice: &Notice, target: OpenTarget) {
        use tauri_plugin_notification::NotificationExt;
        let id = self.targets.add(target);
        let shown = self
            .app
            .notification()
            .builder()
            .id(id)
            .title(crate::lang::core(&notice.title))
            .body(crate::lang::core(&notice.body))
            .show();
        if let Err(e) = shown {
            eprintln!("posta: could not show a notification: {e}");
        }
    }
}

/// Registers the click handler: a click opens the window on the target.
pub fn on_click<R: tauri::Runtime>(app: &tauri::AppHandle<R>, targets: Arc<Targets>) {
    use tauri::{Emitter, Manager};
    use tauri_plugin_notification::NotificationExt;
    let handle = app.clone();
    let _ = app.notification().on_action(move |action| {
        if action.action_id() != "tap" {
            return;
        }
        let target = action
            .notification()
            .and_then(|n| targets.get(n.id()))
            .unwrap_or(OpenTarget::Calendar);
        if let Some(w) = handle.get_webview_window("main") {
            let _ = w.show();
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
        let _ = handle.emit(OPEN_EVENT, target);
    });
}
