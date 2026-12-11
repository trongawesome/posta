//! Posta Relay: publishing while the computer is off, from a Worker in the
//! person's own Cloudflare account (`docs/CONTRACT.md`, "Posta Relay").

pub mod client;
pub mod cloudflare;
pub mod plan;
pub mod replies;
pub mod sync;

pub use cloudflare::{RelayCheck, RelayForget, RelayStatus, SetupGuide, setup_guide, token_url};
pub use replies::ReplyRelay;
pub use sync::SyncReport;

/// Who holds a post and the relay's sign-in leases (addition 0.19):
/// `posts.handed_off` 2 means the relay holds it; `relay_state` is
/// `handing`, `held` or `taking`; `relay_plan` names the plan.
pub(crate) const RELAY_MIGRATION: &str = "ALTER TABLE posts ADD COLUMN relay_state TEXT;
ALTER TABLE posts ADD COLUMN relay_plan TEXT;
ALTER TABLE posts ADD COLUMN relay_handed_at TEXT;
ALTER TABLE posts ADD COLUMN relay_note TEXT;
CREATE INDEX IF NOT EXISTS posts_relay_plan ON posts(relay_plan);
CREATE TABLE IF NOT EXISTS relay_leases (
    channel_id TEXT PRIMARY KEY,
    owner      TEXT NOT NULL,
    gen        INTEGER NOT NULL,
    updated_at TEXT NOT NULL
);";

/// The Worker's version; `VERSION` in `relay/worker.ts` (a Worker test
/// checks they match).
pub const RELAY_VERSION: u32 = 5;

/// The Worker Posta deploys: `relay/worker.ts` without its types, built by
/// `node crates/posta-core/relay/build.mjs` (a Worker test checks it is
/// current).
pub const WORKER_JS: &str = include_str!("../../relay/worker.js");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_worker_names_its_version() {
        assert!(WORKER_JS.contains(&format!("export const VERSION = {RELAY_VERSION};")));
        assert!(WORKER_JS.contains("export class PostaRelay"));
        assert!(!WORKER_JS.contains(": string"), "types were stripped");
    }

    /// The deployed Worker has the same bytes whatever system built Posta
    /// (`.gitattributes` keeps `relay/` at LF line endings).
    #[test]
    fn the_embedded_worker_has_unix_line_endings() {
        assert!(
            !WORKER_JS.contains('\r'),
            "relay/worker.js has CR line endings: check .gitattributes"
        );
    }
}
