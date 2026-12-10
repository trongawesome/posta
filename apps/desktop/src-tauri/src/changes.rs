//! Tells the UI when posts may have changed behind its back (the scheduler
//! sent, retried or failed a post, or marked a channel for reconnecting).
//!
//! posta-core has no change feed, so this polls: every few seconds it hashes
//! what the calendar and the status line show and calls `on_change` when the
//! hash differs from the last one.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Duration;

use posta_core::Posta;
use tokio::sync::watch;

/// The event the frontend listens for.
pub const CHANGED_EVENT: &str = "posta://changed";

/// How often the watcher looks.
pub const POLL_EVERY: Duration = Duration::from_secs(2);

/// A hash of post statuses, channel flags and the scheduler status.
pub async fn fingerprint(posta: &Posta) -> posta_core::Result<u64> {
    let mut h = DefaultHasher::new();
    let status = posta.scheduler_status().await?;
    status.running.hash(&mut h);
    status
        .next_post_at
        .map(|t| t.timestamp_millis())
        .hash(&mut h);
    status.late_count.hash(&mut h);
    for p in posta.list_posts(None, None, None).await? {
        p.id.hash(&mut h);
        p.status.as_str().hash(&mut h);
        p.updated_at.timestamp_millis().hash(&mut h);
        p.publish_at.map(|t| t.timestamp_millis()).hash(&mut h);
        p.error.hash(&mut h);
    }
    for c in posta.channels().await? {
        c.id.hash(&mut h);
        c.needs_reconnect.hash(&mut h);
        c.disabled.hash(&mut h);
    }
    Ok(h.finish())
}

/// Polls until `stop` turns true, calling `on_change` whenever the
/// fingerprint differs from the previous one.
pub async fn watch_changes(
    posta: Posta,
    mut stop: watch::Receiver<bool>,
    every: Duration,
    on_change: impl Fn() + Send,
) {
    let mut last = fingerprint(&posta).await.ok();
    loop {
        tokio::select! {
            _ = stop.wait_for(|v| *v) => break,
            _ = tokio::time::sleep(every) => {}
        }
        match fingerprint(&posta).await {
            Ok(f) if last != Some(f) => {
                last = Some(f);
                on_change();
            }
            Ok(_) => {}
            Err(e) => eprintln!("posta: change watcher: {e}"),
        }
    }
}
