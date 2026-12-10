//! Posta Relay: publishing while the computer is off, from a Worker in the
//! person's own Cloudflare account (`docs/CONTRACT.md`, "Posta Relay").

pub mod plan;

/// The Worker's version; `VERSION` in `relay/worker.ts` (a Worker test
/// checks they match).
pub const RELAY_VERSION: u32 = 1;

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
}
