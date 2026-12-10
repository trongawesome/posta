//! Tells the UI when stored data may have changed behind its back (the
//! scheduler sent, retried or failed a post, a token refresh marked a channel
//! for reconnecting, or another process such as the CLI wrote to the same
//! database).
//!
//! posta-core keeps a change counter, [`Posta::change_seq`], that grows on
//! every write, including writes by other processes. This polls it every few
//! seconds (a cheap read) and calls `on_change` when it moved.

use std::time::Duration;

use posta_core::Posta;
use tokio::sync::watch;

/// The event the frontend listens for.
pub const CHANGED_EVENT: &str = "posta://changed";

/// How often the watcher looks.
pub const POLL_EVERY: Duration = Duration::from_secs(2);

/// Polls until `stop` turns true, calling `on_change` whenever the change
/// counter differs from the previous reading.
pub async fn watch_changes(
    posta: Posta,
    mut stop: watch::Receiver<bool>,
    every: Duration,
    on_change: impl Fn() + Send,
) {
    let mut last = posta.change_seq();
    loop {
        tokio::select! {
            _ = stop.wait_for(|v| *v) => break,
            _ = tokio::time::sleep(every) => {}
        }
        let now = posta.change_seq();
        if now != last {
            last = now;
            on_change();
        }
    }
}
