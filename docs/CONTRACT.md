# Posta internal contract

All logic lives in `crates/posta-core`. The CLI, MCP server and Tauri app are thin fronts over it and must not contain business logic.

## Core public API (`posta_core`)

`Posta::open(data_dir) -> Posta` opens (and migrates) the SQLite database at `<data_dir>/posta.db` and the media folder `<data_dir>/media/`. Default data dir comes from `posta_core::default_data_dir()` (platform app-data dir, overridable with env `POSTA_DATA_DIR`).

Types (all `serde` Serialize/Deserialize, camelCase in JSON, ids are UUID strings, times are RFC 3339 UTC):

- `Channel { id, provider, name, username, avatarUrl, disabled, needsReconnect, createdAt }`
- `ProviderInfo { id, name, authKind: "fields" | "oauth", fields: [FieldSpec], maxLength, supportsThreads, supportsMedia }`
- `FieldSpec { key, label, kind: "text" | "password", hint }`
- `Post { id, groupId, channelId, parentId, content, media: [MediaRef], settings (JSON object), status, publishAt, publishedAt, releaseUrl, error, sendFrom, createdAt, updatedAt }`
- `status`: `draft | scheduled | publishing | published | failed | needs_review`
- `sendFrom`: `this_computer | platform | cloud`
- `Media { id, path, mime, size, width, height, alt, createdAt }`
- `NewPost { channelIds: [id], content, perChannel: {channelId: {content?, settings?}}, thread: [{content, media}], media: [mediaId], publishAt: Option, mode: "draft" | "schedule" | "now" }`

Methods on `Posta` (async):

- `providers() -> Vec<ProviderInfo>`
- `channels()`, `add_channel(provider, fields: Map) -> Channel`, `remove_channel(id)`
- `create_post(NewPost) -> Vec<Post>` (one root post per channel, sharing `groupId`)
- `update_post(id, patch)`, `delete_post(id)`, `get_post(id)`, `list_posts(from, to, status?) -> Vec<Post>`
- `import_media(path) -> Media`, `list_media()`, `delete_media(id)`
- `scheduler_status() -> { running, nextPostAt, lateCount }`
- `run_scheduler(shutdown_signal)`: the long-running loop
- `late_posts()`, `resolve_late(id, action: "send" | "skip")`

### As implemented (posta-core 0.1)

Rust signatures, where they add detail to or differ from the list above. Everything returns `posta_core::Result<T>`; `posta_core::Error` serializes as its message string, so it can be a Tauri command error directly.

- `Posta::open(data_dir) -> Result<Posta>` is **sync** (not async). `Posta` is `Clone` (shared `Arc`), so the app can hand a clone to `run_scheduler`. `Posta::open_with(data_dir, PostaOptions { clock, secrets, registry, config })` injects clock, secret store, providers and scheduler settings (tests).
- `providers()` returns `Vec<ProviderInfo>` with no `Result`.
- `add_channel(provider, fields)`: connecting an account that is already a channel (same provider + platform account) updates that channel and clears `needsReconnect`. This is the reconnect flow.
- `remove_channel(id)` deletes the channel's posts and its stored credentials too.
- `MediaRef { id, path, mime, alt }` (not defined above).
- `NewPost.thread[]` items accept an optional `delayMinutes` (a wait after the previous post in the thread is published). This is an addition.
- `update_post(id, PostPatch)`, where `PostPatch { content?, settings?, media?: [mediaId], publishAt?, status?: "draft" | "scheduled" }`. Setting `status: "scheduled"` on a `failed` or `needs_review` post queues it again; the status change applies to the unsent rest of its thread. Posts that are `publishing` or `published` can't be edited.
- `list_posts(from: Option, to: Option, status: Option)`: both bounds are optional (deviation: they were not marked optional). A post's time is `publishAt`, or `createdAt` for undated drafts.
- `resolve_late(id, LateAction)`, where `LateAction` is `"send" | "skip"`. `skip` turns the post and the rest of its thread back into drafts.
- `run_scheduler(shutdown: impl Future<Output = ()>)`.
- Additions (not in the list above): `get_channel(id)`, `set_channel_disabled(id, bool)`, `get_media(id)`, `tick()` (sends every due post and waits; used by tests and `posta post create --now`), `dispatch_due()`, `recover_interrupted()`, `late_window_minutes()` / `set_late_window_minutes(n)` (the catch-up setting, default 10), `attempts(post_id)` (the attempt log).
- Secrets: OS keychain by default. `POSTA_SECRETS=file` uses `<data_dir>/secrets.json` (mode 0600); `POSTA_SECRETS=memory` keeps them in memory only. The `mock` provider is registered only when `POSTA_ENABLE_MOCK=1`.

## Tauri commands

Same names as the core methods, snake_case, each taking one `args` object and returning the JSON type above: `providers`, `channels`, `add_channel`, `remove_channel`, `create_post`, `update_post`, `delete_post`, `get_post`, `list_posts`, `import_media`, `list_media`, `delete_media`, `scheduler_status`, `late_posts`, `resolve_late`. The desktop app starts `run_scheduler` on launch.

Frontend calls them only through `apps/desktop/src/lib/api.ts`, which has a mock implementation used when not running inside Tauri (plain `pnpm dev` in a browser).
