# Testing Posta

How the verification plan in `docs/PLAN.md` section 8 maps to what is in the repository, and what is still missing. Written 2026-12-10; `posta-core` and the desktop app were being changed at the time, so test counts below are approximate.

## Running the tests

```sh
cargo test --workspace                                  # every Rust test, no network, no real accounts
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cd apps/desktop && pnpm exec tsc -b                     # frontend type-check
```

or `make test` and `make lint`. CI (`.github/workflows/ci.yml`) runs the same on macOS, Windows and Linux.

All tests use a temporary data folder, `POSTA_SECRETS=file` or an in-memory secret store, and the `mock` provider or a local [wiremock](https://docs.rs/wiremock) server. None talk to a real platform.

## Plan section 8, layer by layer

| Layer (PLAN §8) | Target | What exists today | Status |
|---|---|---|---|
| Text conversion, character limits, mentions, link handling | Exactly like Postiz | `crates/posta-text`: Postiz's text helpers ported to Rust. `tests/parity.rs` replays about 2,750 calls recorded from the original TypeScript (`tests/fixtures/cases.jsonl`, written by `record.mjs`) and fails on any difference. | **In place** for `stripHtmlValidation`, `convertMention`, `convertToAscii`, `convertImages`, `stripLinks`, `hasLinks`, `isPlainText`, `countLength`, `weightedLength`, `textSlicer`. Recorded with a custom Node harness rather than Rust Anything's gate. Being wired into `posta-core` at the time of writing. |
| What each platform is sent for a given post | Exactly like Postiz | `crates/posta-core/tests/bluesky.rs`, `mastodon.rs`, `http.rs`: each provider runs against a wiremock server that checks the requests (endpoints, bodies, auth, media upload, threads) and returns canned responses; `http.rs` covers the shared HTTP client's retry and error rules. | **Partial.** The expected requests were written by hand from Postiz's provider code, not recorded from a running Postiz. There is no Docker recording harness, and no recorded parity cases for any platform. |
| Scheduler and failure handling | Same rules as Postiz, new engine | `crates/posta-core/tests/scheduler.rs` (about 18 tests) on a simulated clock with the mock provider: publish once when due, unknown outcome goes to review and is never retried, timeout and provider panic count as unknown outcome, bounded retry with backoff, bad request fails with the message, disconnected channel, token refresh once, threads with delays and partial failure, catch-up inside the late window and waiting outside it, late-window setting, a post left `publishing` at startup becomes `needs_review`, per-provider concurrency, and one real-time run of the scheduler loop. | **Mostly in place.** Missing: the written specification the tests are meant to follow (PLAN calls for one, derived from Postiz's post workflow); rate limits are tested in the HTTP client (`http.rs`: 429 and rate-limit text retried) and for Bluesky, but not as a scheduler-level case; real sleep and wake of the machine (simulated only as a clock jump); two schedulers on the same data folder (app and `posta daemon` at once). |
| Sign-in, media hosting, storage | Different from Postiz on purpose; live tests | Facade tests (`crates/posta-core/tests/facade.rs`) cover the local side: channels, post creation and validation, media import (type sniffing, size, allow-list), removing a channel and its secrets, JSON shape. `src/secrets.rs` has unit tests for the memory and file stores. | **Not started** for live tests. No test signs in to a real platform, uploads to a storage bucket, or uses a real OS keychain. |
| Everything, ongoing: nightly run on private test accounts | n/a | Nothing. | **Not started.** Needs test accounts, stored credentials as CI secrets, and a scheduled workflow. |

## The fronts

PLAN section 8 is about the core; the three fronts have their own tests:

| Front | Tests | What they cover |
|---|---|---|
| CLI (`crates/posta-cli/tests/e2e.rs`) | 2 | Runs the built `posta` binary: connect a mock channel, schedule, `posta daemon` publishes; `--now`, media, drafts, delete, error output. |
| MCP server (`crates/posta-mcp/tests/stdio.rs`, `src/config.rs`) | 1 integration, about 5 unit | Spawns `posta-mcp` and speaks MCP over stdio: initialise, list tools, a draft post round trip. `--print-config` output for Claude Code, Codex and Cursor. |
| Desktop commands (`apps/desktop/src-tauri/tests/commands.rs`) | 3 | The Tauri command layer without a window: post now and publish on tick, drafts, patches, late window, the status-change watcher. |
| Desktop interface (`apps/desktop/src`) | 0 | Only the TypeScript type-check and build run in CI. `apps/desktop/screenshots/` holds screenshots of the screens; they are not compared automatically. |

## What is missing, in priority order

1. **Request parity with Postiz for each platform.** A harness that runs Postiz (Docker) with the fixed case set from PLAN §8 (text only, one image, carousel, video, thread, first comment, each platform setting), records the outgoing HTTP requests, and a Rust test that replays the same cases through each Posta provider and compares. Start with Bluesky and Mastodon, which already exist, so the harness is proven before the five priority platforms.
2. **A written scheduler specification** from Postiz's post workflow, with each rule linked to the test that checks it, plus the missing cases listed above (rate limits at scheduler level, two schedulers, real sleep and wake).
3. **Live tests** behind an explicit opt-in (for example an environment variable and an ignored-by-default test), so `cargo test` stays offline: sign in, post, delete, for each platform with private test accounts.
4. **The nightly run** as a scheduled GitHub Actions workflow using those live tests and repository secrets.
5. **Frontend tests**: at least component tests for the composer (character counting, per-channel edits, validation messages) and one end-to-end run of the app against the mock provider.
6. **Installer smoke tests**: install each release artifact on a clean machine or VM, launch, and check the app starts and finds its data folder. Today this is a manual step in `docs/RELEASING.md`.
7. **Linux credential persistence**: the Linux keychain back end in use (kernel keyring) is cleared on reboot; a test should catch any change that leaves credentials non-persistent once this is fixed.
