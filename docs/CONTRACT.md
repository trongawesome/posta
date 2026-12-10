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
- Additions (not in the list above): `get_channel(id)`, `set_channel_disabled(id, bool)`, `get_media(id)`, `tick()` (sends every due post and waits; used by tests and `posta post create --now`), `dispatch_due()`, `recover_interrupted()`, `late_window_minutes()` / `set_late_window_minutes(n)` (the catch-up setting, default 10), `sign_in_page_url()` / `set_sign_in_page_url(Option<&str>)` (Posta's sign-in page for LinkedIn, Facebook and Instagram: saved value, else `POSTA_OAUTH_BOUNCE_URL`, else `https://posta.undivided.app/oauth/`; `Some("")` turns it off, `None` forgets the saved value), `attempts(post_id)` (the attempt log).
- Secrets: OS keychain by default. `POSTA_SECRETS=file` uses `<data_dir>/secrets.json` (mode 0600); `POSTA_SECRETS=memory` keeps them in memory only. The `mock` and `mock-oauth` providers are registered only when `POSTA_ENABLE_MOCK=1` (`mock-oauth` talks to `POSTA_MOCK_OAUTH_URL`).

### Additions (posta-core 0.2)

All additive: existing methods keep their signatures. New JSON fields have serde defaults, so older JSON still deserializes.

Type additions:

- `ProviderInfo` gains `editor` (`"normal" | "markdown" | "html" | "none"`), `settingsFields: [SettingField]`, `tools: [{name, description}]`, `platformScheduling: {minLeadMinutes, maxLeadMinutes} | null`, `needsMediaHost`, `accountSelection`, `oauth: {redirectUri, anyPort, scopes, usesSignInPage, signInPageMissing?, optionalScopes: [{key, label, hint, scopes}]} | null`. `optionalScopes` (addition, 0.4) lists setup-screen choices that add permissions to the sign-in; `scopes` is what is always asked for. Facebook and Instagram offer `comments` (thread replies as comments). `redirectUri` is the exact address to register (`http://127.0.0.1:*/callback/` for any-port loopback; the sign-in page address for `usesSignInPage` platforms). `signInPageMissing` is present, with a sentence to show, only when the sign-in page is turned off; connecting is then impossible. `authKind` is `"oauth"` for browser sign-in platforms.
- `FieldSpec` gains `defaultValue: string | null` (Bluesky's `service` defaults to `https://bsky.social`) and `required` (default true). An empty field with a default gets the default in `add_channel`.
- `SettingField { key, label, kind: "text" | "textarea" | "number" | "select" | "checkbox", required, hint, options: [{value, label}], optionsTool, defaultValue, maxLength }`.
- `ConnectStart { sessionId, authUrl, redirectUri }`; `ConnectOutcome` is `{status: "connected", channel}` or `{status: "chooseAccount", sessionId, accounts: [{id, name, username, avatarUrl}]}`; `AppCredentialStatus { provider, configured, fields }` (secret fields left out).
- `BucketConfig { endpoint, region, bucket, accessKeyId, secretAccessKey, publicBaseUrl?, virtualHostStyle? }`.
- `Error` gains `MediaHostRequired`, `Connect` and `SignInPageMissing`; `Error::code()` gives a stable code (`not_found`, `invalid`, `database`, `file`, `keychain`, `data`, `media_host_required`, `connect`, `sign_in_page_missing`, `provider_<kind>`). Messages are sentences starting with a capital letter (for example `Could not find post X. It may have been deleted.`). Error messages from a platform stored on a post are kept as the platform/provider wrote them.

Browser sign-in (OAuth):

- `begin_connect_with(provider, app_fields, options: [String]) -> ConnectStart` (addition, 0.4): `begin_connect` with the keys of the `optionalScopes` turned on; an unknown key is `invalid`. Facebook and Instagram keep the permissions granted at sign-in in the channel data as `grantedScopes`; a thread on a channel whose `grantedScopes` lacks the comment permission fails validation (`invalid`). Channels without `grantedScopes` are not checked. The desktop command `begin_connect` takes an optional `options` array.
- `begin_connect(provider, app_fields) -> ConnectStart`: checks the app credentials (saved ones are reused, fields given here replace them), opens a 127.0.0.1 listener, returns the address to open in the browser.
- `finish_connect(session_id) -> ConnectOutcome`: waits for the browser (10 min default, `set_connect_timeout(Duration)`), checks `state`, exchanges the code (PKCE), stores tokens, creates or updates the channel. `finish_connect_with_url(session_id, url)` does the same with an address the person pasted. `cancel_connect(session_id)` ends a waiting session.
- `choose_accounts(session_id, account_ids) -> Vec<Channel>` after `chooseAccount`.
- `oauth_app(provider) -> AppCredentialStatus`, `clear_oauth_app(provider)`.
- `run_provider_tool(channel_id, tool, args) -> JSON` (dynamic setting lists such as boards; refreshes the token once if needed).
- Tokens are refreshed when a platform says they expired and before a call when they expire within 5 minutes; one refresh per channel at a time; rotated refresh tokens are saved.

Media hosting (platforms that fetch media by URL):

- `media_bucket() -> Option<BucketConfig>` (secret blanked), `set_media_bucket(BucketConfig) -> BucketConfig` (an empty secret keeps the saved one), `test_media_bucket(Option<BucketConfig>) -> String` (uploads, fetches and deletes a small file; returns the host name it fetched from, never the presigned link, which is a credential while valid; error messages name the host only), `clear_media_bucket()`. `set_media_host(Option<Arc<dyn MediaHost>>)` replaces the host in-process (tests).
- Scheduling a post that needs a bucket (decided per post: Instagram media, TikTok photos) with no bucket fails with `media_host_required`.

Posts:

- `validate_post(&NewPost)`: the checks `create_post` runs (settings, platform rules, length after conversion), without saving.
- `predict_send_from(&NewPost) -> {channelId: sendFrom}`: `platform` when the platform will hold the post (Facebook-style platform scheduling and far enough ahead), else `this_computer`. `create_post` and `update_post` set `sendFrom` the same way.
- A post handed to the platform stays `scheduled` (with `releaseUrl`) until its time, then shows as `published`; it can no longer be edited here.
- Platforms that process posts (video): the post stays `publishing` while Posta checks its status every 20 s (90 checks at most); this survives restarts and never becomes `needs_review` because of a restart.
- Text is converted per platform with `posta-text` before validating and sending (stored content is unchanged).

Other:

- `change_seq() -> u64` (sync): increases on every write, including writes by another process on the same database (the scheduler daemon). Poll it to know when to refetch. Saving or clearing the bucket in another process (`posta bucket set|clear`) also moves it, and the running app uses the new bucket without a restart (a revision row in the settings table tells it to read the bucket again).
- Provider authors: see `docs/PROVIDER-GUIDE.md`.
- CLI: `posta channels connect <provider> [--field k=v] [--account id] [--paste] [--no-browser]`.

## Tauri commands

Same names as the core methods, snake_case, each taking one `args` object and returning the JSON type above: `providers`, `channels`, `add_channel`, `remove_channel`, `create_post`, `update_post`, `delete_post`, `get_post`, `list_posts`, `import_media`, `list_media`, `delete_media`, `scheduler_status`, `late_posts`, `resolve_late`. The desktop app starts `run_scheduler` on launch.

Frontend calls them only through `apps/desktop/src/lib/api.ts`, which has a mock implementation used when not running inside Tauri (plain `pnpm dev` in a browser).

## Additions 0.3

All additive; existing calls and JSON keep their shape.

Types (camelCase JSON):

- `Post.delayMinutes: u32` (replies: minutes after the post before; 0 for roots and old rows).
- `ProviderInfo.revokesAccess: bool` (removing a channel asks the platform to end Posta's access) and `ProviderInfo.countedAs: String` (how the platform counts characters, in words).
- `ThreadEdit {id?, content, media: [mediaId], delayMinutes?}`, `CharacterCount {count, max?, countedAs}`, `PostProblem {code, message, postIndex?}` (0 = first post, 1.. = replies), `ChannelCheck {channelId, problems}`, `PostFamily {thread: [Post], siblings: [Post]}`, `PostQuery {from?, to?, status?, channelId?, rootsOnly, limit?, offset}`, `Page<T> {items, total}`, `ChannelRemoval {revokeSupported, revoked, revokeError?}`.

Core (`Posta`):

- `save_thread(root_id, Vec<ThreadEdit>) -> Vec<Post>`: replaces a saved post's replies in one transaction. Items with an `id` keep that reply (edited and moved); items without one are added; replies not listed are deleted. Times are recomputed from the root and each delay. Refused (`invalid`) for a reply id as root, unknown or repeated ids, anything already publishing or published, posts handed to the platform, and platforms without threads or media. Replies of scheduled posts are checked like `create_post`.
- `post_family(id) -> PostFamily`: the thread in order, and the same post on other channels (same group).
- `query_posts(&PostQuery) -> Page<Post>`: `list_posts` with filters, `limit`/`offset` and a total.
- `list_media_page(limit, offset) -> Page<Media>`.
- `character_count(channel_id, text, settings, is_reply) -> CharacterCount`: the count the core validates with (after per-platform text conversion).
- `validate_post_all(&NewPost) -> Vec<ChannelCheck>`: every problem per channel and per post in the thread, instead of the first one. Drafts are checked as if scheduled.
- `disconnect_channel(id) -> ChannelRemoval`: asks the platform to revoke access where `revokesAccess` (TikTok only today), then removes the channel as before, whatever the platform answered. `remove_channel` now calls it.
- `Provider::length_rule()`, `Provider::supports_revoke()` (default false) and `Provider::revoke(ctx, secrets)` (default: not supported). Existing providers compile unchanged.

Tauri commands added: `save_thread {rootId, items}`, `post_family {id}`, `validate_post_all {post}`, `disconnect_channel {id}`, `sign_in_page_url {}`, `set_sign_in_page_url {url}` (`null` resets to the built-in page, `""` turns it off).

MCP: `list_posts` and `list_media` now page in the database (`query_posts`, `list_media_page`) with the same `limit`/`offset`/`total`; `get_post` shows reply `delayMinutes` and the other channels' copies; `update_post` takes `thread: [{id?, content, mediaIds?, delayMinutes?}]` on the first post of a thread (applied after the other changes, not in the same transaction); `validate_post` returns every problem; character counts come from the core.

CLI: `posta bucket show | set | test | clear`. `set` takes the secret from `--secret-from-stdin` or `POSTA_BUCKET_SECRET_ACCESS_KEY` (never a flag); nothing prints the secret.

## Additions 0.4

All additive; existing calls and JSON keep their shape.

- New provider `instagram-facebook`: Instagram professional accounts through Facebook Login (main Meta App ID and secret, Posta's sign-in page, account selection among the Instagram accounts linked to the person's Pages). `ProviderInfo.name` is "Instagram"; `instagram` stays as it was.
- `ProviderInfo.connectionMethod: {group, label, description, rank} | absent`: set when a provider is one of several ways to connect the same platform. Both Instagram providers have `group: "instagram"`; `instagram-facebook` is "Through Facebook" (rank 1), `instagram` "Through Instagram" (rank 2). The UI shows one entry per group and offers the methods, lowest rank first.
- `ProviderInfo.sharesAppWith: string | absent`: the provider whose saved app credentials sign-in falls back to when none are saved for this one (`instagram-facebook` -> `facebook`).
- `AppCredentialStatus.sharedFrom: string | absent`: when nothing is saved for the provider but its `sharesAppWith` provider has credentials saved, that provider's name; `fields` then holds their non-secret values and `configured` stays false. `begin_connect` uses them for fields left empty.
- `Provider::connection_method()` and `Provider::shares_app_with()` (default `None`). Existing providers compile unchanged.

## Additions 0.5: organizing channels

All additive; existing calls and JSON keep their shape. Ported from Postiz's channel menu (preferences, time slots, customers); `crates/posta-core/src/channel_org.rs` cites the Postiz files and says where Posta differs. Database migration: one self-contained step (`CHANNEL_ORGANIZATION` in `db.rs`), last in the list: table `customers`, and `channels.custom_name`, `custom_picture`, `time_slots`, `customer_id`.

Types (camelCase JSON):

- `Channel.name` and `Channel.avatarUrl` are now the values to show: the local name and picture when set, else the platform's. New fields: `platformName` (the name from the platform), `customName?`, `platformAvatarUrl?`, `customPicture: bool`, `customerId?`, `timeSlots: [u16]` (minutes after local midnight, sorted). All default when absent, so older JSON still reads.
- `Customer {id, name, channelCount, createdAt}`: a customer group. Names are unique ignoring case.
- `DEFAULT_TIME_SLOTS = [120, 400, 700]` (02:00, 06:40, 11:40, Postiz's defaults), used for a channel that has never set its slots.

Core (`Posta`):

- `set_channel_name(id, Option<&str>) -> Channel`: a name shown only in Posta (spaces collapsed, at most 100 characters). `None` or blank goes back to the platform's name. Reconnecting and token refreshes keep it.
- `set_channel_picture(id, Option<&Path>) -> Channel`: reads a JPEG, PNG, GIF or WebP file, crops it square to 192 px and stores it as a PNG data URL. `None` goes back to the platform's picture. Not a picture: `invalid`.
- `set_time_slots(id, Option<Vec<u16>>) -> Channel`: at most 96 times, each below 1440; repeats dropped. `Some(vec![])` means no slots; `None` the defaults.
- `next_free_slot(&[channel_id]) -> DateTime<Utc>` (this computer's time zone) and `next_free_slot_in(&[channel_id], &Tz)`: the earliest slot of the union of the channels' slots, strictly after now, at which none of those channels has a post (root posts with a time, any status), searching up to a year ahead. Empty ids: every channel that is turned on. No slots at all: the defaults. Slots keep their wall time across daylight-saving changes (a time in the spring gap moves forward an hour; a repeated time uses the first one).
- `channel_org::{slot_instant, first_free_slot, parse_slot, format_slot}`: the pure functions behind it.
- `customers() -> Vec<Customer>` (by name), `get_customer(id)`, `create_customer(name) -> Customer` (returns the existing group of that name, like Postiz), `rename_customer(id, name)` (`invalid` if another group has the name), `delete_customer(id)` (its channels stay, without a group), `set_channel_customer(channel_id, Option<customer_id>) -> Channel`.

Tauri commands added (in `channel_commands.rs`): `set_channel_name {id, name}`, `set_channel_picture {id, path}`, `set_time_slots {id, slots}`, `next_free_slot {channelIds}` (RFC 3339 string), `customers {}`, `create_customer {name}`, `rename_customer {id, name}`, `delete_customer {id}`, `set_channel_customer {id, customerId}`.

MCP: `list_channels` entries gain `timeSlots` (`"HH:MM"`), `platformName` when renamed, and `group` (its name) when grouped. New tools: `find_free_slot {channelIds?}` (read-only; returns `publishAt`, `local`, `timezone`), `set_time_slots {channelId, times}` (`null` = defaults), `rename_channel {channelId, name}`, `set_channel_group {channelId, group}` (by name, made if new; `null` takes the channel out). None needs `confirm`: they change only Posta's own settings.

CLI: `posta channels rename <id> <name> | --reset`, `posta channels picture <id> <file> | --reset`, `posta channels slots <id> [HH:MM ...] [--reset | --clear]`, `posta channels group <id> <name> | --none`, `posta channels next-slot [--channel <id> ...]`, `posta groups list | rename <id> <name> | delete <id>`.

Desktop: a "…" menu on each channel (rename, reset name, change or reset picture, edit time slots, group); channels listed by group, with a Groups section to rename or delete groups; a group picker at the top of the sidebar that narrows the sidebar, calendar and the composer's channel picker (kept in `localStorage` as `posta.groupFilter`); free time slots in the calendar's week view with the channels' pictures (click one to compose there with those channels); "Next free slot" beside the composer's date. `ComposerRequest.channelIds` starts the composer with given channels.
