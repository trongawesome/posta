# Multi-device sync through the relay: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One Posta workspace used on several computers, synced end-to-end encrypted through the person's own relay, with every post sent exactly once.

**Architecture:** A new `sync` module in `posta-core` stamps every write to a synced table (SQLite triggers into an outbox, hybrid-logical-clock stamps from a SQL function), encrypts records with a per-workspace sync key Cloudflare never sees, and pushes/pulls them through new signed `/v1/sync/*` endpoints on the existing `PostaRelay` Durable Object. One claim table at the relay decides who sends each post (the relay or one computer); the existing lease gains device owners. Joining is a pairing code that creates a new workspace.

**Tech Stack:** Rust (posta-core, rusqlite, tokio, reqwest), new crate `aes-gcm` 0.10; TypeScript relay Worker (`crates/posta-core/relay/worker.ts`, tests under Node with `node:test`); Tauri commands; React settings screen.

**Spec:** `docs/superpowers/specs/2026-12-17-multi-device-sync-design.md` (approved 2026-12-17; its section "Check against the code, 2026-12-22", points A to F, approved 2026-12-22). Read it before any task; section numbers below refer to it. This plan was updated for A to F on 2026-12-22.

## Global Constraints

- Nothing synced leaves the computer unencrypted: AES-256-GCM with the 32-byte sync key, random 12-byte nonce per blob. The relay sees only table/kind, record id, stamp, deleted flag (spec §3).
- The sync key is in the workspace's keychain service under the name `sync-key`; it is never sent to Cloudflare and never written to `posta.db` (spec §1).
- Every write transaction uses `db::write_tx` (`BEGIN IMMEDIATE`); no `unchecked_transaction` (CONTRACT.md rule, enforced by `clippy.toml` and `tests/write_tx_rule.rs`).
- Push at most once every 10 seconds while the outbox is non-empty; pull every minute and at start (spec §3).
- Conflicting local record loses to a newer one and is kept as a previous version for 30 days; restore is a new edit (spec §3).
- Sending state only moves forward: `scheduled → publishing → published | failed | needs_review`; only Retry/Reschedule moves it back, as a new edit (spec §3).
- Tombstones and unread results kept at the relay 90 days; a computer that last pulled more than 90 days ago does a full resync (spec §3).
- Sender: renews every minute; another running computer takes over after 3 minutes without renewal (spec §5).
- Media at `posta/sync/<sync id>/<sha-256 hex>` in the relay-bound R2 bucket, encrypted; unused 30 days → deleted (spec §4).
- Every new relay storage key carries the sync id (spec §10). Sync requires the new `RELAY_VERSION` (current + 1); older relays get "Update relay".
- Copy: "Changed on <computer name> at <time>", "See previous version", "Sending from <computer name>", "Waiting to sync N changes" (spec §3, §7). All user text goes through the i18n catalogue.
- Every automatic action (feed post, like rule, other account's action, comment reply, next copy of a series) takes a relay claim first. Refused = already done, skip. Unknown outcome = never repeated. No relay = no automatic action (spec A).
- Every record carries `format`; a computer that meets a newer one stops syncing and sending and says "Update Posta on this computer to keep syncing" (spec C).
- Assistant conversations (`assistant_threads`) stay local (spec D).
- Commits use the repo's configured email; end commit messages with the Co-Authored-By line the session gives.

## Review Focus

1. **Clock skew between computers** (one computer's clock 10 minutes fast): the HLC must still order edits causally (a pulled stamp advances the local clock), and the fast computer must not win every conflict forever. Test in Task 1.
2. **A post edited on B while A is mid-send of it**: B's edit must not reschedule it or produce a second send; it becomes a previous version with the notice. Test in Task 9.
3. **Sender computer sleeps with its claim on a computer-only post at its due time**: the claim must not block the post forever; after 3 minutes another computer takes the sender role, and the stale per-post claim of a send that never started (no `publishing` result) is released, while one that started becomes "needs review", never resent. Test in Task 8.
4. **Pull applies a channel deletion while the local computer has a scheduled post on that channel** (`ON DELETE CASCADE`): the post must be kept as a previous version, not vanish silently. Test in Task 4.
5. **Pairing code pasted on a computer whose clock or relay version is old / truncated code**: decoding fails with a clear message and creates no workspace. Test in Task 11.

---

## File structure

| File | Responsibility |
|---|---|
| `crates/posta-core/src/sync/mod.rs` | Public facade: `Posta::sync_*` methods, `SyncStatus`, the push/pull loop |
| `crates/posta-core/src/sync/clock.rs` | `Stamp` (HLC) and its SQL function |
| `crates/posta-core/src/sync/crypto.rs` | Sync key, seal/open of blobs and media |
| `crates/posta-core/src/sync/records.rs` | Registry of synced kinds; export/apply of a record; merge rules; previous versions |
| `crates/posta-core/src/sync/schema.rs` | `SYNC_MIGRATION` (tables + triggers) |
| `crates/posta-core/src/sync/media.rs` | Media upload/download/GC |
| `crates/posta-core/src/sync/claims.rs` | Sender role, per-post claims, background-work gate |
| `crates/posta-core/src/sync/pairing.rs` | Pairing code encode/decode, join, remove, key rotation |
| `crates/posta-core/relay/worker.ts` | New `/v1/sync/*`, `/v1/claims/*`, `/v1/devices/*` handlers in `PostaRelay` |
| `crates/posta-core/relay/test/sync.test.mjs` | Worker tests for the above |
| `crates/posta-core/tests/sync.rs` | Core tests (single core, fake relay) |
| `crates/posta-core/tests/sync_e2e.rs` | Two/three cores against the real Worker under Node |
| `apps/desktop/src-tauri/src/sync_commands.rs` | Tauri commands |
| `apps/desktop/src/screens/SyncSettings.tsx` | Settings → Sync |
| `docs/guides/sync.md`, `docs/guides/steps.json` | Setup and lost-computer guides |
| `docs/CONTRACT.md` | New section "Additions 0.27: sync" |

---

### Task 1: Stamps and the sync key

**Files:**
- Create: `crates/posta-core/src/sync/mod.rs`, `sync/clock.rs`, `sync/crypto.rs`
- Modify: `crates/posta-core/Cargo.toml` (add `aes-gcm = "0.10"`), `crates/posta-core/src/lib.rs` (`pub mod sync;`), `crates/posta-core/src/db.rs:422` (`register_functions` registers `posta_stamp`)
- Test: `crates/posta-core/tests/sync.rs`

**Interfaces:**
- Produces:
  - `pub struct Stamp { pub ms: i64, pub counter: u32, pub device: String }` with `Ord` (ms, counter, device), `Display`/`FromStr` as `"{ms:013}-{counter:06}-{device}"` (sorts as text).
  - `pub struct HybridClock` with `fn now(&self, wall_ms: i64) -> Stamp` and `fn observe(&self, remote: &Stamp, wall_ms: i64)`; held in `Posta` (shared, `Mutex`), device id from `settings` key `sync.device_id`.
  - SQL function `posta_stamp()` returning `Stamp::to_string()` from the shared clock (registered per connection by `register_functions` taking the clock).
  - `pub struct SyncKey([u8; 32])`; `fn seal(&self, plain: &[u8]) -> Vec<u8>` (nonce ‖ ciphertext), `fn open(&self, sealed: &[u8]) -> Result<Vec<u8>>`; `fn generate() -> SyncKey`; keychain name `sync-key`.

- [ ] **Step 1: Write the failing tests** in `tests/sync.rs`:
  - `stamps_order_by_time_then_counter_then_device`: two stamps same ms, counters 1 and 2 → 1 < 2; same ms+counter, devices "a" < "b".
  - `a_clock_never_goes_backwards`: `now(1000)`, then `now(900)` → second stamp > first.
  - `observing_a_remote_stamp_moves_the_clock_past_it` (Review Focus 1): `observe(Stamp{ms: 10_000_000, ..})` with wall 1000, then `now(1000).ms == 10_000_000` and counter greater.
  - `stamp_text_sorts_like_stamps`: for 50 random pairs, `a.to_string().cmp(&b.to_string()) == a.cmp(&b)`.
  - `sealed_data_opens_only_with_its_key`: `open(seal(b"x"))` == `b"x"`; with another key → `Err`; one flipped byte → `Err`; two seals of the same input differ.
- [ ] **Step 2:** Run `cargo test -p posta-core --test sync` → FAIL (module missing).
- [ ] **Step 3:** Implement the types above. HLC rule: `now` = max(wall, last.ms); counter resets to 0 when ms advances, else +1. Clamp `observe` so a remote more than 24 h ahead of wall is still accepted but logged (`tracing::warn!`).
- [ ] **Step 4:** Run the test → PASS. Run `cargo clippy -p posta-core -- -D warnings`.
- [ ] **Step 5:** Commit "Sync: hybrid clock stamps and the sync key".

### Task 2: Schema, outbox triggers and the record registry

**Files:**
- Create: `crates/posta-core/src/sync/schema.rs`, `sync/records.rs`
- Modify: `crates/posta-core/src/db.rs:34` (append `Migration::new("sync", crate::sync::schema::SYNC_MIGRATION)`)
- Test: `crates/posta-core/tests/sync.rs`, `tests/migrations.rs` (pin the new name)

**Interfaces:**
- Consumes: `posta_stamp()` (Task 1).
- Produces:
  - Tables: `sync_outbox(kind TEXT, id TEXT, stamp TEXT, PRIMARY KEY(kind,id))` (latest stamp wins on re-queue); `sync_versions(kind, id, stamp, deleted INTEGER, PRIMARY KEY(kind,id))` (the stamp each local record is at); `sync_previous(kind, id, stamp, device_name, body TEXT, kept_at TEXT)`; `sync_state(key TEXT PRIMARY KEY, value TEXT)` (pull position, sync id, enabled flag).
  - `pub enum Kind { Channel, PostContent, PostSending, Media, Setting, Template, Signature, Set, Tag, PostTag, Series, Customer, ShortLink, ChannelOrg, Secret, Feed, Webhook, PlugRule, ReplyRule, AutoAction }` with `as_str()` and the record id rule: posts are keyed by `group_id` (one content and one sending record per group, spec §3).
  - `pub const SYNCED_SETTINGS: &[&str]` and `pub const LOCAL_SETTINGS: &[&str]` (spec §2 rule: AI choice/keys, local API, theme, window, scheduler heartbeat, `sync.*` are local).
  - Triggers `AFTER INSERT/UPDATE/DELETE` on each synced table that upsert `(kind, id, posta_stamp())` into `sync_outbox` **unless** `(SELECT value FROM sync_state WHERE key='applying') = '1'`. Post triggers enqueue `PostContent` when content columns change and `PostSending` when status/result columns change (compare `OLD`/`NEW` column lists in the trigger's `WHEN`).
- [ ] **Step 1: Write the failing tests:**
  - `editing_a_post_queues_its_content_record` (insert channel + post via core API, outbox has `post_content:<group_id>`).
  - `publishing_queues_only_the_sending_record` (update status → outbox gains `post_sending`, not a newer `post_content`).
  - `local_settings_are_not_queued` (`set_setting("ai.provider", …)` → nothing queued; `set_setting("timezone", …)` → queued).
  - `writes_while_applying_are_not_queued` (set `applying=1`, write, outbox empty).
  - `jobs_and_mention_cache_are_never_queued`; `assistant_threads_are_never_queued`.
  - `automation_rules_are_queued_but_their_bookkeeping_is_not` (spec B): changing a feed's `template`, a webhook's `url`, a like rule's `likes` or a reply rule's `reply` queues a record; changing `feeds.etag`, `checked_at`, `next_check_at`, `failures`, `last_error`, or adding a `webhook_deliveries` row, queues nothing.
  - `a_finished_action_is_queued`: a new `feed_items` row, and `plug_watch`, `plug_jobs` and `reply_jobs` rows reaching a final state, each queue an `AutoAction` keyed by its claim key (Task 8).
  - `an_mcp_server_from_before_the_update_cannot_write_past_the_queue` (spec F): a connection without `posta_stamp()` fails its write and the row is unchanged; the core turns that error into "Restart your assistant" where it can.
  - In `tests/migrations.rs`: extend `shipped_migrations_keep_their_names_and_order` with `"sync"`.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Write `SYNC_MIGRATION` and `records.rs` registry. Builder chooses the exact column lists per table from `db.rs` using spec §2's rule; record them in a doc comment table at the top of `records.rs`.
- [ ] **Step 4:** Run `cargo test -p posta-core --test sync --test migrations` → PASS; full `cargo test -p posta-core` still passes (triggers must not break existing writes).
- [ ] **Step 5:** Commit "Sync: outbox triggers and the synced-record registry".

### Task 3: Export a record

**Files:** Modify `sync/records.rs`; Test `tests/sync.rs`

**Interfaces:**
- Produces: `pub fn export(conn: &Connection, kind: Kind, id: &str) -> Result<Option<serde_json::Value>>` (`None` = deleted). A `PostContent` record is the group's rows (all channels, thread order) with content columns only; `PostSending` is the same rows' status/result columns keyed by post id. `Secret` exports a keychain entry through `SecretStore` (value) — never via SQL. Every body carries `"format": SYNC_FORMAT` (`pub const SYNC_FORMAT: u32 = 1`), raised whenever a synced field is added.
- [ ] **Step 1: Tests:** `a_thread_exports_as_one_content_record` (group of 2 channels × 2 thread posts → 4 rows ordered by channel, thread_index); `content_export_has_no_status_fields`; `a_deleted_group_exports_as_none`; `a_channel_secret_exports_from_the_keychain` (memory `SecretStore`).
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit "Sync: export synced records".

### Task 4: Apply a record, with the merge rules

**Files:** Modify `sync/records.rs`; Test `tests/sync.rs`

**Interfaces:**
- Consumes: `export`, `sync_versions`, `sync_outbox`.
- Produces: `pub enum Applied { Taken, Stale, KeptLocalAsPrevious, RefusedSentPost, NewerFormat }` and `pub fn apply(tx: &Transaction, kind: Kind, id: &str, body: Option<&Value>, stamp: &Stamp, from_device_name: &str) -> Result<Applied>`. Sets `applying=1` for its writes. Rules (spec §3):
  - `stamp <= sync_versions.stamp` → `Stale`.
  - Local record is in `sync_outbox` (unpushed) and remote is newer → save local export into `sync_previous`, apply remote, drop it from the outbox → `KeptLocalAsPrevious`.
  - `PostContent` for a group whose any post status is `publishing`/`published` → save remote into `sync_previous`, do not apply → `RefusedSentPost`.
  - `PostSending`: per post, apply only forward moves (rank: scheduled 0, publishing 1, published/failed/needs_review 2); an explicit back-move carries `"reset": true` in the body and applies.
  - Deleting a channel: posts that would cascade are exported into `sync_previous` first.
  - `Secret` writes through `SecretStore`.
  - `format` above `SYNC_FORMAT` → write nothing, return `NewerFormat` (spec C).
  - `AutoAction` only adds or finishes the matching local row (`feed_items`, `plug_watch`, `plug_jobs`, `reply_jobs`); it never reopens one.
- Also: `pub fn previous_versions(conn, kind, id) -> Result<Vec<Previous>>`, `pub fn restore_previous(tx, previous_id) -> Result<()>` (writes as a normal edit, so it is queued), and cleanup `DELETE FROM sync_previous WHERE kept_at < now - 30 days` called from Task 6's loop.
- [ ] **Step 1: Tests:**
  - `a_newer_remote_edit_replaces_the_local_one`; `an_older_remote_edit_is_ignored`.
  - `an_unpushed_local_edit_is_kept_as_a_previous_version` (notice data: device name, time).
  - `a_stale_edit_never_reschedules_a_published_post` (Review Focus 2): local published; remote content stamp newer → `RefusedSentPost`, status still published, previous version saved.
  - `sending_state_only_moves_forward` (remote `scheduled` over local `published` → ignored; with `reset:true` → applied).
  - `deleting_a_channel_keeps_its_scheduled_posts_as_previous_versions` (Review Focus 4).
  - `restoring_a_previous_version_queues_it_as_a_new_edit`.
  - `applying_queues_nothing`; `a_newer_format_changes_nothing`; `a_finished_action_from_another_computer_is_never_done_again`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit "Sync: apply records with later-wins and forward-only sending".

### Task 5: The relay's change store and devices

**Files:** Modify `crates/posta-core/relay/worker.ts` (bump `VERSION`; new cases in `PostaRelay.fetch` switch at ~line 958), Create `crates/posta-core/relay/test/sync.test.mjs`; rebuild `relay/worker.js` with `node crates/posta-core/relay/build.mjs`; bump `relay::RELAY_VERSION` in `src/relay/mod.rs`.

**Interfaces (all signed `POST`, bodies JSON, every key prefixed `sync:<syncId>:`):**
- `/v1/devices/register {syncId, deviceId, name}` → `{devices: [{deviceId, name, lastSeen}]}`; `/v1/devices/forget {syncId, deviceId}`.
- `/v1/sync/push {syncId, deviceId, records: [{kind, id, stamp, deleted, blob}]}` → `{accepted: [{kind,id,seq}], stale: [{kind,id,stamp}]}`. Refuses a record whose stamp ≤ stored stamp. `seq` increases per sync id. Batch ≤ 200 records, ≤ 1 MB.
- `/v1/sync/pull {syncId, deviceId, after: seq}` → `{records: [...], next: seq, more: bool, resync: bool}` (≤ 200 per page; `resync: true` when `after` is older than the oldest kept tombstone).
- Tombstones: a `deleted` record keeps `{kind,id,stamp,seq}` 90 days, then is dropped by the alarm.
- [ ] **Step 1: Tests** in `sync.test.mjs` (reuse `FakeStorage`, `signedHeaders`, `tick` from `fakes.mjs`):
  - `push then pull returns the records in seq order`; `an older stamp is refused as stale`; `pull pages at 200`; `two sync ids never see each other's records`; `a tombstone older than 90 days asks for a resync`; `an unsigned request is refused 401` ; `register lists devices with lastSeen`.
- [ ] **Step 2:** Run `pnpm test` in `apps/desktop` (runs the relay tests) → FAIL.
- [ ] **Step 3:** Implement in `PostaRelay`; atomic writes with no `await` between read-compare and write (CONTRACT.md "Atomic writes").
- [ ] **Step 4:** Run → PASS; `node crates/posta-core/relay/build.mjs`; the Rust test that pins `RELAY_VERSION == VERSION` passes.
- [ ] **Step 5:** Commit "Relay: change store and device list for sync".

### Task 6: Push and pull from the core

**Files:** Modify `sync/mod.rs`, `src/scheduler.rs:~470` (spawn the sync loop beside the relay loop); Test `tests/sync_e2e.rs` (pattern: `tests/relay_e2e.rs`, `common::worker::start`)

**Interfaces:**
- Consumes: Tasks 1–5; `relay::client::call` and `RelayEndpoint`.
- Produces: `impl Posta { pub async fn sync_push(&self) -> Result<usize>; pub async fn sync_pull(&self) -> Result<PullReport>; pub async fn sync_status(&self) -> Result<SyncStatus> }`. `PullReport { applied: usize, conflicts: Vec<ConflictNote> }`; `SyncStatus { enabled, device_name, devices: Vec<Device>, last_pull_at, waiting: usize, problem: Option<String> }`. The loop: pull at start and every `SYNC_INTERVAL`, push when the outbox is non-empty at most every 10 s; `observe` every pulled stamp; full resync on `resync: true` (download all, local unpushed edits become previous versions). Emits `self.changed()` after applying.
- [ ] **Step 1: Tests** (`sync_e2e.rs`, skipped without Node like `relay_e2e.rs`):
  - `an_edit_on_one_computer_appears_on_the_other` (cores A and B, same sync id/key, two temp data dirs).
  - `offline_edits_on_both_keep_the_later_and_save_the_earlier` (both edit the same post with pushes blocked, then push A, push B, pull both: both show B's text; A has a previous version with B's device name).
  - `a_computer_away_longer_than_90_days_resyncs`.
  - `a_newer_posta_pauses_the_older_one` (spec C): after `NewerFormat` the pull position doesn't move, pushing and sending stop, and `SyncStatus.problem` holds the update message; after an update it carries on with nothing lost.
  - `nothing_readable_reaches_the_relay`: scan Worker storage for the post text → absent.
- [ ] **Step 2:** Run `cargo test -p posta-core --test sync_e2e` → FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5:** Commit "Sync: push and pull through the relay".

### Task 7: Media

**Files:** Create `sync/media.rs`; Modify `sync/records.rs` (`Media` export carries `sha256`, not the path); Test `tests/sync_e2e.rs`

**Interfaces:**
- Consumes: the relay-bound R2 bucket's `MediaHost` (`media_host.rs`, `upload_file`, `delete`), `SyncKey::seal`.
- Produces: `async fn sync_upload_media(&self, media_id: &str) -> Result<()>` (key `posta/sync/<sync id>/<sha256>`, skipped when already uploaded: `sync_state` key `media.<sha256>`), `async fn sync_fetch_media(&self, media_id: &str) -> Result<PathBuf>` (download, open, write into `media/`), `async fn sync_media_gc(&self) -> Result<usize>` (unused 30 days). Applying a `Media` record whose file is missing marks it `pending`; posts that are scheduled fetch eagerly in the pull loop; others on open (`media_path` resolution calls fetch). Publishing keeps using local files (existing `posta/relay/<planId>/` path untouched).
- [ ] **Step 1: Tests:** `a_picture_added_on_one_computer_opens_on_the_other`; `a_scheduled_posts_media_is_fetched_without_opening_it`; `the_same_file_twice_is_stored_once`; `media_in_the_bucket_is_not_readable` (bucket object ≠ file bytes); `unused_media_is_deleted_after_30_days`.
- [ ] **Step 2–4:** FAIL → implement (encrypt in streaming chunks for videos up to `media::MAX_VIDEO_BYTES`; chunked AES-GCM with a per-chunk nonce derived from a file nonce + index) → PASS.
- [ ] **Step 5:** Commit "Sync: media through the relay's bucket, encrypted".

### Task 8: One claim table and the sender

**Files:** Modify `worker.ts`, `relay/test/sync.test.mjs`; Create `sync/claims.rs`; Modify `src/scheduler.rs` (`dispatch_due` claims before sending when sync is on), `src/relay/sync.rs` (hand-over takes a claim)

**Interfaces:**
- Relay: `/v1/claims/take {syncId, groupId, version, holder}` → `{result: "ok" | "held", holder}`; `/v1/claims/release {syncId, groupId, version, holder, started: bool}`; `/v1/sender/renew {syncId, deviceId}` → `{sender: deviceId}` (granted when free or last renewal > 3 min ago); `/v1/claims/list {syncId}` for "Sending from". A `/v1/hold` for a synced workspace requires the claim held by `relay` for that version (take-and-hold in one handler: `hold` with `claim: {groupId, version}`).
- Automatic actions (spec A): `/v1/claims/auto {syncId, key, holder}` → `{result: "ok" | "held"}`. One claim per key, never handed on when the sender changes. Keys: `feed:<feed id>:<item key>`, `plug:<post id>:<plug>:<channel id>`, `reply:<comment id>`, `series:<series id>:<date>`. Kept 400 days, then dropped by the alarm; count the rows in the usage estimate. Item keys and comment ids are SHA-256 hashed so the relay can't read them.
- Core: `pub async fn sync_claim_auto(&self, key: &AutoKey) -> Result<bool>`, `true` at once when sync is off.
- Core: `pub async fn sync_is_sender(&self) -> bool`; `pub async fn sync_claim(&self, group_id: &str, version: &Stamp) -> Result<bool>`; `pub async fn sync_sending_from(&self) -> Result<HashMap<String, String>>` (group → computer name). Claims are taken only by the sender (computer sends) or at hand-over (relay sends). No relay reachable → no send (post follows the existing late rule).
- [ ] **Step 1: Tests:**
  - Worker: `an automatic claim is granted once, even after the sender changes`.
  - Worker: `a second claim for the same version is held`; `hold without the relay's claim is refused for a synced workspace`; `the sender role moves after 3 minutes without renewal`.
  - E2E: `a_post_goes_out_once_with_two_computers_running` (both schedulers ticking; platform fake counts 1 publish); `a_handed_over_post_is_not_sent_by_the_sender`; `a_sleeping_sender_is_replaced_and_its_unstarted_claim_released` (Review Focus 3: sender A claims, never sends, stops; after 3 min B becomes sender, claim released because `started=false`, B sends once); `a_claim_whose_send_started_becomes_needs_review_not_a_resend`; `offline_computer_sends_nothing`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit "Sync: one claim per post at the relay, and the sender role".

### Task 9: Results for every computer, and sender-only background work

**Files:** Modify `worker.ts` (`/v1/results` and `/v1/ack` take `deviceId`; per-device read positions; delete when all registered devices read, or 90 days), `src/relay/sync.rs` (results become `PostSending` records), `src/scheduler.rs` (gate), `relay/test/sync.test.mjs`, `tests/sync_e2e.rs`

**Interfaces:**
- Produces: `fn background_allowed(&self) -> bool` = sync off, or this computer is the sender. Gated: `run_feeds`, `run_plugs`, webhook/email/notification sends for publish events, `materialize_series`. `run_replies` keeps the one-answerer rule with `answerer = device:<id> | relay` (extend `reply_relay.answerer` values). Applying a result twice is a no-op (forward-only rule).
- Each gated action calls `sync_claim_auto` just before it acts (spec A). A computer that becomes a channel's comment answerer first marks existing comments as seen (clear `reply_channels.primed_at`).
- [ ] **Step 1: Tests:** Worker `results stay until every device has read them`; E2E `a_relay_result_reaches_both_computers`; `a_post_edited_on_b_while_a_sends_it_is_not_resent` (Review Focus 2, end to end); `only_the_sender_reads_feeds_and_fires_webhooks` (two cores, one feed item, one webhook call); `a_recurring_post_gets_one_next_occurrence`; `a_new_sender_does_not_repeat_what_the_old_one_did` (Spec A: A imports a feed item, reposts and answers a comment, then stops before pushing; B takes over after 3 minutes; the platform fake counts one of each).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit "Sync: results for every computer; background work on the sender only".

### Task 10: Leases with device owners, and synced secrets

**Files:** Modify `worker.ts` (`relay_leases` owner `relay | device:<id>`, `/v1/lease/take` takes `deviceId`), `src/relay/sync.rs` (lease checks use this device id), `sync/records.rs` (`Secret` kind for channel sign-ins, `oauth-app:<platform>`, webhook secrets, link-shortener key, email password; names from `secret-names.json`), tests.

**Interfaces:** Produces `pub async fn sync_take_lease(&self, channel_id: &str) -> Result<()>`; renewing writes the secret (queued as `Secret`); a computer without the lease never refreshes (existing `refreshed_secrets` path checks owner == this device).
- [ ] **Step 1: Tests:** `an_x_sign_in_renewed_on_a_works_on_b_without_reconnecting` (fake X rotating refresh tokens; B takes the lease, refreshes with A's rotated token: one valid chain, no `invalid_grant`); `two_computers_never_renew_the_same_channel` ; `secrets_reach_the_other_computer_encrypted` (relay storage has no token text).
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit "Sync: leases per device and synced sign-ins".

### Task 11: Turn on, pairing code, join

**Files:** Create `sync/pairing.rs`; Test `tests/sync.rs`, `tests/sync_e2e.rs`

**Interfaces:**
- Produces:
  - `pub struct PairingCode { relay_url, auth_key, cf_token, cf_account_id, sync_id, sync_key }`; `fn encode(&self) -> String` (`posta-sync-1:` + base64url of JSON + 4-char checksum); `fn decode(s: &str) -> Result<PairingCode>` (errors: wrong prefix, bad checksum, truncated, unknown version → distinct `Msg` texts).
  - `pub async fn sync_turn_on(&self) -> Result<PairingCode>` (requires relay at the sync version and a bound bucket, else `Error` naming what's missing; makes sync id (12 hex) and key; uploads everything as the first push).
  - `pub async fn sync_pairing_code(&self) -> Result<PairingCode>`.
  - Workspace-level: `workspace::join_synced(root: &Path, code: &PairingCode, device_name: &str) -> Result<WorkspaceId>` creates a **new** workspace folder, stores keys in its keychain service, registers the device, full pull. Never merges into an existing workspace.
- [ ] **Step 1: Tests:** `a_pairing_code_round_trips`; `a_truncated_or_mistyped_code_is_refused_clearly` (Review Focus 5); `a_code_for_a_newer_version_is_refused`; `turning_on_without_a_bound_bucket_names_the_missing_step`; E2E `joining_creates_a_new_workspace_with_everything`; `joining_never_touches_existing_workspaces`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit "Sync: turn on, pairing codes and joining".

### Task 12: Removing a computer, lost computers, and the token roll

**Files:** Modify `sync/pairing.rs`; `docs/guides/steps.json`, Create `docs/guides/sync.md`; Test `tests/sync_e2e.rs`

**Interfaces:**
- Produces: `pub async fn sync_remove_this_computer(&self) -> Result<()>` (forget at relay, delete workspace folder and keychain entries); `pub async fn sync_remove_lost(&self, device_id: &str) -> Result<LostComputerSteps>` (forget device; new relay auth key via the existing `relay_update` key path; new sync key; re-encrypt: pull all, push all with the new key under a new sync id generation; returns the guide state); `pub async fn sync_set_cloudflare_token(&self, token: &str) -> Result<PairingCode>` (verifies with the existing token check in `relay/cloudflare.rs`, saves, returns the new code).
- Guide `sync-lost-computer` in `steps.json`: open the token page (prefilled link from `relay::setup_guide().tokenUrl`), roll or delete the old token, create the new one from the template, paste; each step with a `check` per the guides-show-known-state rule (old token still valid? new token verified?).
- [ ] **Step 1: Tests:** `a_removed_computer_can_no_longer_pull` (old auth key → 401); `after_removing_a_lost_computer_the_others_rejoin_with_the_new_code`; `the_old_sync_key_opens_nothing_after_rotation`; `a_new_cloudflare_token_is_verified_before_it_is_saved`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit "Sync: remove computers, rotate keys, guided token roll".

### Task 13: Settings → Sync and the notices

**Files:** Create `apps/desktop/src-tauri/src/sync_commands.rs` (register in `lib.rs`), `apps/desktop/src/screens/SyncSettings.tsx` (link from `Settings.tsx`), Modify `screens/Composer.tsx`, `screens/Calendar.tsx` (or its card component) for notices, `lib/api.ts`, i18n catalogue; `relay/cloudflare.rs` usage estimate adds sync requests (pull 1/min per running device, push ≤ 6/min).

**Interfaces:** Commands `sync_status`, `sync_turn_on`, `sync_pairing_code`, `sync_join(code, name)`, `sync_remove_this_computer`, `sync_remove_lost(deviceId)`, `sync_set_cloudflare_token(token)`, `sync_previous_versions(kind, id)`, `sync_restore_previous(id)`, `sync_sending_from()`. Screen as sketched in spec §7; join entry also on `FirstRun.tsx` ("Join a synced workspace"). Pairing code shown with a QR image (builder picks a small QR library already compatible with the frontend's license) and the warning text from spec §1.
- [ ] **Step 1:** Add frontend tests in the existing test setup (`pnpm test` in `apps/desktop`): `SyncSettings shows devices and waiting count` (mocked `sync_status`); `a post changed elsewhere shows the notice and restores a previous version`; `a post another computer sends shows "Sending from"`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `pnpm typecheck` passes.
- [ ] **Step 5:** Verify in the running app (WebKit build, per the "verify in the real app" rule): two data dirs (`POSTA_DATA_DIR`) on one Mac, relay against the Node Worker, edit on one, see it on the other within a minute. Commit "Sync: settings screen and notices".

### Task 14: Contract and docs

**Files:** `docs/CONTRACT.md` (new "Additions 0.27: sync": endpoints, storage keys, merge rules, claim rules, tests named), `docs/STATUS.md`, `docs/FREE-AND-PAID.md` section 6 ("Free (planned)" → "Free"), `README.md` (multi-computer line).
- [ ] **Step 1:** Write the sections; every rule names its test as the existing sections do.
- [ ] **Step 2:** `cargo test --workspace` and `pnpm test` pass.
- [ ] **Step 3:** Commit "Docs: sync contract and status".

---

Not in this plan: the "simple trusted team" follow-up (spec section "Follow-up after sync"), hosted sync, export/import.
