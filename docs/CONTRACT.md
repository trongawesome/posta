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
- `disconnect_channel(id) -> ChannelRemoval`: asks the platform to revoke access where `revokesAccess` (TikTok only today), then removes the channel as before, whatever the platform answered. `remove_channel` now calls it and returns the same `ChannelRemoval`; `posta channels remove` prints it (`--json`: `{removed, revokeSupported, revoked, revokeError}`) and, when the platform did not confirm, a warning on stderr naming the platform and the reason. The local API and the MCP server have no channel removal.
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

## Additions 0.5: series and library

All additive; existing calls and JSON keep their shape. Database migration 4 adds the tables `series`, `templates`, `signatures`, `sets`, `tags`, `post_tags` and the post columns `series_id`, `occurrence_at`, `series_detached`, `source_post_id`, `source_kind` (with a unique index on series, channel and occurrence time). Existing databases upgrade in place.

Types (camelCase JSON):

- `Post` gains `seriesId?`, `sourcePostId?`, `sourceKind?` (`"republish"` | `"duplicate"`) and `tags: [name]` (tags belong to the post's group, so every channel of it). All default when absent.
- `PostQuery.tag?`: only posts carrying that tag (name, case ignored).
- `Repeat`: `{kind: "days", every: 1..365}` | `{kind: "weekly", weekdays: [0..6]}` (0 = Monday) | `{kind: "monthly"}` (same day each month; the last day for shorter months). Times keep the first occurrence's wall-clock time in the computer's time zone.
- `Series {id, repeat, post: NewPost, tags, startsAt, lastAt, upcoming: [time] (next five), stoppedAt?, createdAt, updatedAt}`, `SeriesCreated {series, posts}`, `SeriesPatch {post?, repeat?, tags?}`, `SeriesChange {series, replaced, onPlatform: [Post], keptEdited: [Post]}`.
- `Tag {id, name, color, posts}`, `TagInput {id?, name, color?}`; `Template {id, name, content, createdAt, updatedAt}`, `TemplateInput {id?, name, content}`; `Signature {id, name, content, channelId? (null = every channel), autoAdd, createdAt, updatedAt}`, `SignatureInput`; `PostSet {id, name, post: SetPost, ...}`, `SetPost {channelIds, content, perChannel, thread, media, tags}`, `PostSetInput {id?, name, post}`.
- `CopyPost {kind: "republish" | "duplicate" (default), mode (default draft), publishAt?, allChannels}`.

Core (`Posta`):

- `create_series(new, repeat, tags) -> SeriesCreated`: `new` must be `schedule` with `publishAt` (the first time); it is checked like `create_post`. Each occurrence is a real post with `seriesId`, published once under the scheduler's usual rules. Only the next occurrence exists ahead of time; the scheduler creates the one after it when its time comes (`series.last_at` moves forward only by compare-and-set in the insert transaction, plus the unique index, so restarts, a second process or the clock going back never create one twice). Times missed while Posta was not running become ordinary late posts (at most `series::MAX_MISSED` = 10, the most recent): none is sent on its own. An occurrence that no longer passes the checks is created `failed` with the reason. Channels removed later drop out of the series; with none left it stops.
- `get_series`, `list_series`.
- `update_series(id, SeriesPatch) -> SeriesChange`: replaces the upcoming occurrences not edited on their own and not handed to the platform (`replaced`); those are listed in `keptEdited` and `onPlatform`. A `publishAt` in `post` moves the next occurrence. Editing one occurrence (`update_post`, `save_thread`) detaches it from later series edits; deleting one is final and the series goes on.
- `stop_series(id) -> SeriesChange`: no more occurrences; unsent ones are deleted except `keptEdited` and `onPlatform`; sent ones stay.
- `copy_post(id, CopyPost) -> Vec<Post>`: a new linked post (`sourcePostId`, `sourceKind`) with the text, per-channel settings, media, thread with its delays and tags. `republish` only for published, failed or needs-review posts; `duplicate` for any. A draft by default; never part of a series.
- Tags: `list_tags`, `save_tag(TagInput)` (create, rename, recolour; names are unique ignoring case), `delete_tag`, `set_post_tags(post_id, names)` (the complete list; missing names are created).
- Templates, signatures, sets: `list_*`, `save_*` (create or update by `id`), `delete_*`. Saving a signature with `autoAdd` turns it off on the other signature of the same scope (one channel, or every channel). A signature for a channel is deleted with the channel.
- `series::{check_repeat, describe, next_slot, upcoming}`.

Tauri commands added: `create_series {post, repeat, tags}`, `get_series {id}`, `list_series {}`, `update_series {id, patch}`, `stop_series {id}`, `copy_post {id, copy}`, `set_post_tags {id, tags}`, `list_tags {}`, `save_tag {tag}`, `delete_tag {id}`, `list_templates {}`, `save_template {template}`, `delete_template {id}`, `list_signatures {}`, `save_signature {signature}`, `delete_signature {id}`, `list_sets {}`, `save_set {set}`, `delete_set {id}`. `list_posts` takes an optional `tag`.

UI: the composer has Templates, Signatures and Sets menus above the text, "Save as set", a tags field, a repeat choice next to the time (presets as Postiz's repeat menu, plus days of the week and monthly), Duplicate and Publish again on saved posts, and a note with "Stop repeating" on occurrences. New posts start with the auto-add signature. The calendar filters by tag and marks occurrences and tags on cards. Settings has "Recurring posts" (edit or stop) and "Library" (tags, templates, signatures, sets).

MCP: `create_post` takes `repeat` and `tags`; `list_posts` takes `tag`; post views show `tags`, `recurringPostId`, `copiedFrom`. New tools: `list_recurring_posts`, `update_recurring_post`, `stop_recurring_post` (needs a confirmation token, see Security notes), `copy_post`, `set_post_tags`, `list_library`.

CLI: `posta post create --repeat daily|every:<days>|weekly|biweekly|monthly|weekly:mon,thu --tag <name>`, `posta post list --tag`, `posta post copy <id> [--republish] [--all-channels] [--at|--now]`, `posta post tag <id> --tag ...`, `posta series list | update <id> [--text] [--repeat] [--tag] | stop <id>`, `posta tags list | delete`, `posta templates list | add | delete`, `posta signatures list | add [--channel] [--auto-add] | delete`, `posta sets list | delete`.

Differences from Postiz, on purpose: Postiz re-publishes the same post row on each repeat and shows virtual future copies in the calendar; here each occurrence is a real post and the series lists its next times. Postiz's "month" is 30 days; here it is the same calendar day. Weekly-on-chosen-days, per-channel signatures, the tag filter and templates are additions. Postiz's duplicate opens a prefilled composer and its republish reschedules the same row; here both make a new linked draft so the original stays in the history.

## Additions 0.6: mentions

All additive; existing calls and JSON keep their shape. Ported from Postiz's mention search (`integrations.controller.ts` `POST /integrations/mentions`, the providers' `mention` methods, `mention.component.tsx`).

Types (camelCase JSON):

- `ProviderInfo.mentionSearch: bool`: the composer can search accounts to mention on this platform.
- `ProviderInfo.mentionHint: string | absent`: one plain sentence shown when the person types `@` (for example why a platform has no search).
- `ProviderInfo.mentionFormat: "handle" | "linkedin" | "discord" | absent`: how a mention is written in the text sent (`@id`, `@[Name](urn:li:organization:id)`, Discord's format); absent means the mention's text (`@Name`).
- `MentionCandidate {id, label, handle?, avatarUrl?}`: `id` is what the platform needs to write the mention (the handle on X and Bluesky) and goes into `data-mention-id`; `label` is the display name.
- `MentionSearch {items: [MentionCandidate], message?}`: `message` is one plain sentence when the platform could not be asked (rate limit, expired sign-in, network); `items` then holds only accounts found before.

Core (`Posta`):

- `search_mentions(channel_id, query) -> MentionSearch`. The query is trimmed and one leading `@` dropped; under `MIN_MENTION_QUERY` (2) characters the answer is empty and the platform is not asked. Accounts found before on the same platform whose name or handle contains the query come first, then the live answer, without duplicate ids, at most `MAX_MENTION_RESULTS` (10). What the platform returns is kept in the `mention_cache` table for later searches. A 401 renews the sign-in once and retries; if renewal fails, the channel is marked `needsReconnect` and `message` says to reconnect it. Fails (`invalid`, with the platform's `mentionHint`) only for a platform without search, and for an unknown channel.
- Mention spans in content may carry `data-mention-platform="<provider id>"`. On any other platform the span is sent as its text (`@Name`) before formatting (`text::foreign_mentions_as_text`), since an X handle means nothing on LinkedIn. Spans without the attribute (Postiz, older versions) are converted as before.
- `Provider::searches_mentions()` (default false), `Provider::mention_hint()` (default `None`) and `Provider::search_mentions(ctx, secrets, query) -> Vec<MentionCandidate>` (default empty). Existing providers compile unchanged.
- `HttpClient::send_once(build)`: one request, no retries, for lookups a person waits on; only a transport failure is an error. `http::search_error(platform, status, body)` maps a failed status: 429 or a rate-limit body is `Retryable` with a "wait a minute" sentence, 401 is `RefreshToken`, 403 and other 4xx are `BadBody` with the platform's message, 5xx is `Retryable`.
- Migration: one self-contained entry creating `mention_cache (platform, id, label, handle, avatar_url, found_at)` with `CREATE TABLE IF NOT EXISTS`. It is the 4th entry in this branch; the runner is positional (`user_version` = array length), so it takes the next free position when merged after other migrations.

Platforms: X searches by exact username (`GET /2/users/by/username/{username}`); Bluesky searches names and handles (`app.bsky.actor.searchActors`, limit 10) and now sends mention facets (handles resolved with `resolveHandle`). LinkedIn, Threads and Mastodon have a hint and no search. Others have neither.

Tauri command added: `search_mentions {channelId, query} -> MentionSearch`.

MCP: read-only tool `search_mentions {channelId, query}` returning accounts with `id`, `name`, `handle` and a ready `span` (with `data-mention-platform`) to put in that channel's `perChannel` content; `message` when the platform could not be asked. The per-platform rules in `list_channels` gain `mentions`: how to mention on a platform with search, or its hint otherwise.
## Additions 0.7: organizing channels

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

## Additions 0.8: analytics

All additive; existing calls and JSON keep their shape. Nothing new in the database.

Types (`posta_core::analytics`, camelCase JSON):

- `AnalyticsPoint {date, total}`, `Aggregation` (`sum` | `average` | `latest`), `AnalyticsBreakdown {label, parts: [{label, total, percent?}]}`, `PreviousPeriod {total, from, to}`.
- `AnalyticsMetric {label, data: [AnalyticsPoint], aggregation, percent, breakdowns, total, previous?}`: `total` is the period's sum, average or latest value, as Postiz `withPeriodTotals`; `previous` only when the platform gives the period before.
- `AnalyticsStatus`: `ok` | `notAvailable` | `needsPermission` | `needsReconnect` | `tryLater`. `PermissionHint {option, label, permissions}` names the sign-in choice and the permissions to add.
- `ChannelAnalytics {channelId, provider, days, status, reason?, permission?, metrics, from, to, fetchedAt, comparesPrevious}` and `PostAnalytics {postId, channelId, provider, status, reason?, permission?, metrics, fetchedAt}`.
- `AnalyticsSupport {days, previousPeriod, posts, permissions, option}`; `ProviderInfo.analytics: AnalyticsSupport | absent`.

Core (`Posta`):

- `channel_analytics(channel_id, days, refresh) -> ChannelAnalytics` and `post_analytics(post_id, refresh) -> PostAnalytics`. Only a channel or post that does not exist, or a `days` the platform does not offer, is an error (`invalid`); everything else is a status with a `reason`. Answers are kept in memory for an hour unless `refresh`. A post that is not published, a thread reply, or a post with no platform id answers `notAvailable`.
- `forget_analytics(channel_id)`: drops the kept answers; called when a channel is reconnected.
- `Provider::analytics()` (default `None`), `Provider::analytics_missing(secrets, needed)` (default: the permissions missing from `grantedScopes`), `Provider::channel_analytics(ctx, secrets, days, offset)` and `Provider::post_analytics(ctx, secrets, release)` (default: not available). Existing providers compile unchanged.
- Statistics requests use `HttpClient::send_once` (0.6): one request, no retries, so a rate limit answers "try later" instead of waiting.

Tauri commands added: `channel_analytics {channelId, days, refresh?}`, `post_analytics {postId, refresh?}`.

MCP: `get_channel_analytics {channelId, days?: 7, refresh?}` and `get_post_analytics {id, refresh?}`, both read only. `list_platforms` shows `analyticsDays` and `postAnalytics` where a platform has statistics.

CLI: `posta analytics channel <id> [--days 7] [--refresh]` and `posta analytics post <id> [--refresh]`, with `--json` as elsewhere.

Sign-in choice `analytics` ("Also read statistics (Analytics)") on `facebook`, `instagram`, `instagram-facebook` and `tiktok` (and `threads` from 0.14); guide steps for it carry `"option": "analytics"` in `docs/guides/steps.json`.

Desktop: the Analytics screen, and a Statistics entry on a published first post in the composer, open the post statistics dialog. The route `#/channels/add/<provider>/<channel id>/with/<choice,...>` opens the sign-in screen with those sign-in choices turned on (the Analytics screen's Reconnect button uses it with `analytics`). A dialog opened over another (`Modal`) now takes Escape and Tab only while it is on top.

## Additions 0.9: calendar views and search

All additive; existing calls and JSON keep their shape. `crates/posta-core/src/calendar.rs` cites the Postiz files (posts repository `searchPosts`, `getPostsList`, `changeDate`; the frontend calendar's day view, list view and drop handler) and says where Posta differs. Database migration: one self-contained step (`MEDIA_NAMES` in `db.rs`), last in the list: `media.name TEXT`. Two SQLite functions are registered on every connection: `posta_text(html)` (the post's plain preview text, tags stripped and entities decoded, lowercased) and `posta_lower(text)` (Unicode lowercase).

Types (camelCase JSON):

- `PostQuery` gains `search?: string` (whitespace-separated words, every word must match, case ignored), `needsAttention: bool` (failed and needs-review posts, plus late posts as `late_posts` defines them) and `newestFirst: bool` (otherwise oldest first). All default when absent.
- `Media.name?: string`: the file's original name, stored by `import_media` (and the browser import). Media added before 0.9 have none.

Core (`Posta`):

- `query_posts(&PostQuery)` now honours `search`: a post matches when each word is in its text, the text of any post of its thread on the same channel, its channel's shown name (the local name when set) or one of its tags. `calendar::search_words(Option<&str>)` splits the words; blank means no search. `list_posts` keeps its signature; fronts that search call `query_posts`.
- `search_media(search: Option<&str>, limit, offset) -> Page<Media>`: newest first, matching the file name or the description; `list_media_page` is `search_media(None, ..)`.
- `move_post(id, at: Option<DateTime<Utc>>) -> Post`: reschedules a thread's first post. Only drafts and scheduled posts move; replies move with their thread (`invalid`), and so do published, failed, needs-review and sending posts (`invalid`, with a sentence saying why). A scheduled post can't lose its time or move to a time that has passed. It goes through `update_post`, so every edit rule holds (handed-off posts refused, a repeating post's occurrence detached). Unsent replies shift by the same amount; a draft moved to no time takes its replies' times away, and a draft given a time sets its replies from their delays.

Tauri commands: `list_posts` gains `search`; added (in `calendar_commands.rs`) `query_posts {query}` (`Page<Post>`), `move_post {id, at}` (`at` RFC 3339 or `null`), `search_media {search, limit, offset}` (`Page<Media>`).

MCP: `list_posts` gains `search`; `list_media` gains `search` and each item gains `name`. No new tools.

CLI: `posta post list --search <words>` (combines with the other filters), `posta media list --search <words>` (lists the file name, or the path when there is none).

Desktop: the calendar has Day, Week, Month and List views (kept in `localStorage` as `posta.calendarView`). The day view is the week grid with one wide column, with free time slots. The list view has tabs All, Scheduled (soonest first), Drafts, Published and Failed or late (newest first), grouped by day, 50 more per "Show more". A search box (Cmd/Ctrl+F, Esc clears) searches in every view; in a calendar view a bar counts the matches there and offers "See every match". Drafts and scheduled posts can be dragged to another hour (keeping their minutes) or, in the month view, another day (keeping their time); a toast says where they went with Undo. Each card and list row has a "…" menu with Open and "Move to…" (a date and time dialog), which says why a post can't move. Media has a search box for file names.

Differences from Postiz: Postiz searches post text only; Posta also searches replies, channel names and tags. Postiz's list view has no failed tab and lists only upcoming posts for the non-published tabs; Posta lists every post and adds Failed or late. Postiz's `changeDate` moves a published post (to post it again); Posta refuses and points to "Publish again", and moves a thread's replies with it. Drag uses the HTML drag events of the browser, so Undo and "Move to…" are the keyboard and touch paths.

## Additions 0.10: AI writing

All additive; no database migration. The person's own AI key does the work: Posta calls the AI service directly from this computer, and only when a button or command asks for it. `crates/posta-core/src/ai.rs` has the code and the prompts.

Storage: the settings (provider, model per provider, addresses, image service) are one JSON value in the `settings` table under `ai_settings`. The keys are one secret-store entry `ai-keys` (`{anthropic, openai, image}`), so in the system keychain. Keys never come back from any call, CLI output or error message: error text from the AI service is passed through `ai::scrub`, which removes the key and anything shaped like a key.

Services:

- Anthropic (default). `POST {base}/v1/messages` with `x-api-key`, `anthropic-version: 2026-10-21` and `content-type: application/json`; body `{model, max_tokens: 16000, system, messages: [{role: "user", content}]}`, plus `output_config: {effort: "low"}` for the four models Posta lists. No sampling parameters. Only `text` blocks of the answer are used (thinking blocks are skipped); `stop_reason: "refusal"` is `ai_refused`. Models offered: `claude-sonnet-5-5` (default), `claude-opus-5-5`, `claude-haiku-5-5`, `claude-fable-5-2`; any other id can be typed in the CLI.
- OpenAI-compatible (OpenAI, Ollama, LM Studio...). `POST {base}/chat/completions` with `Authorization: Bearer <key>` (left out when there is no key, for a model on this computer); `choices[0].message.content`.
- Pictures: `POST {base}/images/generations {model, prompt, n: 1, size}`, reading `data[0].b64_json` or `data[0].url`. The image test is `GET {base}/models` (no picture made). Anthropic has no image endpoint.

Error codes (`Error::Ai {code, message}`; `message` is a plain sentence that names the service and says what to do): `ai_no_key` (not set up; points to Settings → AI), `ai_wrong_key` (401), `ai_not_allowed` (403), `ai_no_credit` (402, `billing_error`, `insufficient_quota`, credit-balance messages), `ai_rate_limited` (429, with the wait when `retry-after` is given), `ai_model_not_found` (404, `not_found_error`, `model_not_found`), `ai_busy` (503, 529), `ai_offline` (no connection), `ai_refused` (the model declined), `ai_bad_answer` (an answer Posta can't read), `ai_failed` (anything else). Input problems are `invalid`.

Types (camelCase JSON): `AiProvider` (`"anthropic" | "openai"`), `AiSettings {provider, model, baseUrl?, hasKey, ready, models: [{id, label}], image: {baseUrl?, model?, hasKey, ready}}`, `AiSettingsInput {provider, model?, baseUrl?, apiKey?}` (an empty key keeps the key saved for the same address; see Security notes), `ImageAiInput {baseUrl, model, apiKey?}`, `AiTestResult {message, model}`, `RewriteAction` (`improve | shorten | lengthen | fix | tone | translate`), `AiRewrite {text, action, tone?, language?, maxLength?, platforms, partial}`, `AiGenerate {topic, tone?, audience?, channelIds}`, `AiDraft {provider?, platform, channelIds, maxLength?, text, count}`, `AiSplit {text, channelIds, maxLength?}`, `AiThread {posts, maxLength, adjusted}`, `AiImageRequest {prompt, size?}`.

Core (`Posta`):

- `ai_settings()`, `set_ai_settings(AiSettingsInput)` (checks addresses; Anthropic needs no address, OpenAI-compatible needs address and model), `clear_ai_settings()` (settings and every key), `set_image_ai_settings(ImageAiInput)`, `clear_image_ai_settings()`. The image service uses the OpenAI-compatible key when it has none of its own and the address is the same.
- `test_ai(Option<AiSettingsInput>) -> AiTestResult`: one tiny request with what is typed (or the saved settings).
- `ai_rewrite(AiRewrite) -> String`: the rewritten text only. For the whole post, the prompt gives the limit ("at most N characters, the limit on X and Y"); for a selection (`partial`) and for spelling fixes it asks to keep the length instead. Tones: `friendly`, `professional`, `playful`. Text over 20,000 characters is refused.
- `ai_generate(AiGenerate) -> Vec<AiDraft>`: one draft per platform among the channels (channels on the same platform share a draft), each asked for within that platform's limit as the core counts it; a draft over the limit is sent back once to be shortened. Requests run in parallel. No channels: one draft for "Any platform".
- `ai_split(AiSplit) -> AiThread`: the limit is the smallest of the channels' limits (first post and replies) and `maxLength`. The AI is asked to break the text without changing words; its answer is used only if the words are exactly the original's, else (or for any post over the limit) Posta splits locally at paragraphs, lines, sentences, then words (`ai::split_to_fit`) and sets `adjusted`. Text that already fits, or no limit: `invalid`.
- `ai_image(AiImageRequest) -> Media`: the picture is imported into the media library like any file. `test_image_ai(Option<ImageAiInput>)`.

Tauri commands added (in `ai_commands.rs`): `ai_settings {}`, `set_ai_settings {settings}`, `clear_ai_settings {}`, `test_ai {settings?}`, `set_image_ai_settings {settings}`, `clear_image_ai_settings {}`, `test_image_ai {settings?}`, `ai_rewrite {request}`, `ai_generate {request}`, `ai_split {request}`, `ai_image {request}`.

CLI: `posta ai show | set [--provider anthropic|openai] [--model] [--base-url] [--key-from-stdin] | test | clear`, `posta ai write <improve|shorten|lengthen|fix|tone|translate> [text] [--tone] [--language] [--max N] [--channel <id> ...]`, `posta ai generate <topic> [--tone] [--audience] [--channel <id> ...]`, `posta ai split [text] (--channel <id> ... | --max N)`, `posta ai image-set --base-url --model [--key-from-stdin]`, `posta ai image <prompt> [--size]`. Text is read from stdin when left out. The key comes from stdin or `POSTA_AI_API_KEY`, never from a flag.

MCP: no AI tools. An assistant connected over MCP writes its own text.

Desktop: Settings → AI (service, key, model, Test, Save, Forget; an optional picture service). In the composer, an AI row: Rewrite (whole post or the selected text; the suggestion is shown beside the original with Replace, Insert below and Discard), Write a post (a draft per platform: use it for all channels or as that platform's own text), Make a thread (from the "All channels" text; replaces the thread posts after "Use this thread"), Make a picture. Without a key the row stays and leads to Settings → AI. The browser mock answers with canned text; a key containing `wrong`, `credit` or `busy`, or a model containing `nope`, shows the matching error.

## Additions 0.11: automation

All additive; existing calls and JSON keep their shape. Code: `crates/posta-core/src/automation/` (`feeds.rs`, `feed_parse.rs`, `webhooks.rs`, `local_api.rs`, `fetch.rs`). Database migration: one self-contained step (`AUTOMATION_MIGRATION`), last in the list, only new tables: `feeds`, `feed_items` (primary key `(feed_id, item_key)`), `webhooks`, `webhook_deliveries`.

Types (camelCase JSON):

- `Feed {id, url, title, channelIds, template, mode: "draft"|"nextSlot", enabled, intervalMinutes, checkedAt?, nextCheckAt?, failures, lastError?, note?, postedCount, lastPostedAt?, createdAt, updatedAt}`. `FeedInput {id?, url, channelIds, template?, mode, enabled?, intervalMinutes?}`. `FeedCheck {feed, notModified, newItems, posts: [Post], skipped}`.
- `WebhookEvent`: `"post.published"`, `"post.failed"`, `"post.needs_attention"`, `"test"` (test sends only). `Webhook {id, name, url, events, channelIds (empty: every channel), enabled, hasSecret, lastDelivery?, createdAt, updatedAt}`. `WebhookInput {id?, name, url, events, channelIds, enabled?, secret?}`: `secret` absent keeps the saved one, `""` removes it, otherwise at least 16 characters. The secret is never returned. `WebhookDelivery {id, webhookId, deliveryId, event, postId?, outcome: "sending"|"delivered"|"failed", attempts, statusCode?, message?, createdAt, finishedAt?}`.
- `LocalApiStatus {enabled, port, running, address?, error?, hasToken}`; `LocalApiChange {status, token?}` (`token` only when a new key was made).
- `Reach::{Any, PublicOnly}`: whether a fetch may reach this computer or a private network.

Core (`Posta`):

- Feeds: `feeds()`, `get_feed(id)`, `save_feed(FeedInput) -> Feed`, `remove_feed(id)`, `check_feed(id) -> FeedCheck` (now; `invalid` when the feed is off), `poll_feeds()` (every enabled feed that is due), `run_feeds(shutdown)` (a loop checking every minute; `run_scheduler` starts it), `feed_item_count(id)`. Adding a feed, changing its address or turning it back on reads it once and marks every item as seen, so the first run posts nothing. An item is never posted twice: its key (`id`, else link, else title and date) and link are remembered per feed in `feed_items`, and the post is created in the same transaction as that row (compare-and-set, as series do). At most `MAX_FEED_POSTS_PER_RUN` (5) items per check, newest first; the rest are marked seen and the feed's `note` says how many. Conditional requests with `If-None-Match` / `If-Modified-Since`. A failed check waits `interval × 2^failures`, at most a day. `nextSlot` mode schedules at `next_free_slot` of the feed's channels; if the post fails validation it is saved as a draft with `error` saying why. Template placeholders: `{title}`, `{link}`, `{summary}` (HTML stripped, at most 500 characters). Feeds: RSS 2.0, RSS 1.0 (RDF) and Atom; no DTDs or external entities; at most 5 MB, 500 items; `http(s)` only.
- Webhooks: `webhooks()`, `get_webhook(id)`, `save_webhook(WebhookInput)`, `remove_webhook(id)`, `webhook_deliveries(id)` (last 20, newest first), `test_webhook(id) -> WebhookDelivery` (one try, no retries), `flush_webhooks()` (waits for deliveries in progress; the CLI waits up to 20 seconds for them before exiting). The scheduler sends `post.published` (including posts the platform published on its own schedule), `post.failed` (`Failed`, `Disconnected`, and the last retry) and `post.needs_attention` (unknown outcome, or interrupted) after the post's row is saved. Deliveries run in the background: a slow or failing receiver never delays or changes publishing. Retries after 5 s, 30 s and 2 min on network errors, 408, 429 and 5xx; other answers are final. Redirects are not followed. Deliveries in progress when Posta quits are not resumed.
- Local HTTP API: `local_api_status()`, `set_local_api(enabled, Option<port>) -> LocalApiChange` (port 1024 to 65535, default 8765; makes a key on first enable), `regenerate_local_api_token() -> String`, `apply_local_api()` (start or stop per the settings; errors such as a taken port are kept in `status.error`), `start_local_api_at(addr)` (refuses any address but `127.0.0.1`), `stop_local_api()`. Settings `local_api_enabled`, `local_api_port`; key in the secret store as `local-api-token`, compared by SHA-256 hash in constant time. Endpoints, rules and errors: `docs/HTTP-API.md`.
- Media: `upload_media_from_url(url, Reach) -> Media` (`http(s)`, `Content-Type` image/* or video/*, at most 100 MB, redirects re-checked; with `PublicOnly`, every resolved address must be public and the connection is pinned to the checked address), `import_media_bytes(&[u8]) -> Media`.
- `automation::sign(secret, timestamp, body)`: the webhook signature, for receivers written in Rust and for tests.

Webhook request: `POST` with `Content-Type: application/json`, `User-Agent: Posta/<version>`, `X-Posta-Event`, `X-Posta-Delivery` (the same id on every retry; use it to drop duplicates), `X-Posta-Timestamp` (Unix seconds) and, with a secret, `X-Posta-Signature: sha256=<hex>` = HMAC-SHA256(secret, `"<timestamp>.<raw body>"`). Receivers should check the signature over the raw body and refuse old timestamps. Body:

```json
{
  "event": "post.published",
  "deliveryId": "…",
  "sentAt": "2026-12-10T09:00:03Z",
  "webhook": { "id": "…", "name": "Zapier" },
  "post": {
    "id": "…", "groupId": "…", "parentId": null,
    "channel": { "id": "…", "name": "Maya", "platform": "bluesky" },
    "content": "…", "status": "published",
    "publishAt": "…", "publishedAt": "…", "url": "https://…", "error": null, "tags": ["Launch"]
  }
}
```

`test` events have `"post": null` and a `message`. Each post of a thread is its own event.

Tauri commands added (in `automation_commands.rs`): `feeds {}`, `save_feed {feed}`, `remove_feed {id}`, `check_feed {id}`, `webhooks {}`, `save_webhook {webhook}`, `remove_webhook {id}`, `test_webhook {id}`, `webhook_deliveries {id}`, `local_api_status {}`, `set_local_api {enabled, port?}`, `regenerate_local_api_token {}`, `upload_media_from_url {url}` (`Reach::Any`: the person typed it). The app starts the local API at launch when it is on and stops it on quit.

MCP: new tools `upload_media_from_url {url}` (`PublicOnly`), `list_feeds` and `list_webhooks` (read-only; feed and webhook addresses shown as scheme and host only, secrets never; feed titles and problems as `untrustedTitle` / `untrustedProblem`). No tool changes feeds, webhooks or the local API, connects channels or shows a key.

CLI: `posta feeds list | add <url> --channel <id>… [--template T] [--schedule] [--every MIN] | check <id> | pause <id> | resume <id> | remove <id>`; `posta webhooks list | add <url> [--event published|failed|needs-attention]… [--channel <id>]… [--name N] [--secret-from-stdin] | test <id> | log <id> | remove <id>` (the secret also from `POSTA_WEBHOOK_SECRET`; never a flag, never printed); `posta media add-url <url> [--allow-local]`.

Desktop: Settings → Automation (Feeds, Webhooks, Local API); Media → "From a web address".

Differences from Postiz: Postiz checks feeds hourly and posts only the newest item, remembering its last URL; Posta checks at the feed's interval, remembers every item, posts up to 5 per check and marks existing items seen when the feed is added. Postiz webhooks send on publish only, without signing or a delivery log; Posta adds failure and needs-attention events, optional signing, retries and the last 20 deliveries. Postiz's public API is a hosted service with API keys; Posta's is loopback-only, off by default, refuses browser and rebinding requests, and cannot connect channels.

## Additions 0.12: appearance, notifications, time zone

All additive; existing calls and JSON keep their shape. No database migration: everything is kept in the `settings` table (keys below) and the keychain.

Types (camelCase JSON):

- `Theme`: `"system"` (default), `"light"`, `"dark"`.
- `TimeZoneSetting {zone: string | null, effective, computer}`: the zone picked (`null`: the computer's), the one in use, and the computer's (`TZ` first, then the system setting).
- `NoticeKinds {published, failed, attention, reconnect}` (all `false` by default) and `NotificationSettings {desktop: NoticeKinds, email: NoticeKinds}`.
- `NoticeKind`: `failed`, `attention`, `reconnect`, `published`. `NoticeEvent {kind, postId?, channelId?, channelName, platform, preview, detail?, at}`. `Notice {kind, title, body, postId?, channelId?, count}`: what is shown; `postId` only when it is about one post.
- `SmtpSecurity`: `"tls"`, `"starttls"` (default), `"none"`. `EmailSettings {host, port, security, username, password, passwordSaved, from, to}`. `password` is never returned (empty); saving an empty one keeps the password saved for the same host and port (see Security notes). `port` 0 picks 465, 587 or 25 by security.

Core (`Posta`):

- Time zone: `zone() -> Zone` (the picked zone, else the computer's), `time_zone() -> TimeZoneSetting`, `set_time_zone(Option<&str>) -> TimeZoneSetting` (IANA name, any case; `None` or blank goes back to the computer's; unknown: `invalid`). `zone::Zone` implements chrono's `TimeZone`, so the zone-generic functions take it. `zone::zone_names()` lists the accepted names. Used by repeat rules (`series::next_slot`, the series view and materializing), `next_free_slot` and the CLI's displays. A wall time the clocks skip moves forward an hour; a repeated one uses the first, as before. Changing the zone keeps existing posts at their instants; repeats and slots follow the new zone from then on.
- Theme: `theme()`, `set_theme(Theme)`. Only the native window reads it (at start, so it opens in the right colours); the page keeps its own copy in `localStorage` (`posta.theme`) to paint before anything loads.
- Notifications: `notification_settings()`, `set_notification_settings(NotificationSettings)`, and `collect_notice_events() -> Vec<NoticeEvent>`: what happened since the last call, each event once, even across restarts. Sources are the scheduler's existing records: `jobs` outcomes (`published` for root posts → published; `failed` and `disconnected` → failed; `needs_review` → attention), late posts (`late_posts`, → attention) and channels with `needsReconnect` (→ reconnect, again only after a reconnect clears it). The first call ever only sets the starting point; events older than `STALE_AFTER_HOURS` (24) are dropped. Handed-off posts (sent by the platform's own scheduling) make no event.
- `group_notices(&[NoticeEvent], &NoticeKinds) -> Vec<Notice>`: at most one notice per kind per batch (failed, attention, reconnect, published, in that order); several of a kind become one ("3 posts published", "Posted to A, B, C and 2 more."). Pure, tested without the OS.
- Email: `email_settings() -> Option<EmailSettings>`, `set_email_settings(EmailSettings)` (checks the host and both addresses; the password goes to the keychain as `email-smtp`), `clear_email_settings()`, `send_test_email(Option<EmailSettings>) -> String` (the address it went to; with settings, tries them before saving), `send_notice_email(&[Notice])`, `email::notice_email(&[Notice]) -> (subject, body)`. Error sentences never contain the password; 530/534/535 mention app passwords. `set_mail_sender(Option<Arc<dyn MailSender>>)` swaps the SMTP sender (tests).
- Settings keys: `time_zone`, `theme`, `notification_settings`, `notices_state` (the cursor and seen sets), `email_settings` (without the password).

Tauri commands added (in `app_commands.rs`, each `{args}`): `time_zone {}`, `set_time_zone {zone}`, `time_zones {}`, `theme {}`, `set_theme {theme}` (also sets the window's theme and background now), `notification_settings {}`, `set_notification_settings {settings}`, `send_test_notification {}`, `email_settings {}`, `set_email_settings {settings}`, `clear_email_settings {}`, `send_test_email {settings?}`.

Desktop app:

- A background task (`notifier.rs`, every 5 seconds, alongside the scheduler) collects events once, shows the grouped desktop notices through the notification plugin (`tauri-plugin-notification`), and emails the email-grouped ones. A click on a notification focuses the window and emits `posta://open` with `{kind: "post", id}`, `{kind: "channels"}` or `{kind: "calendar"}`; the page opens the post or that page. On macOS the permission prompt comes with the first notification, so turning the first kind on explains this and sends a test notification.
- Dark mode is made from colour tokens: `index.css` defines `--color-surface`, `ink`, `ink-soft`, `muted`, `faint`, `line`, `line-strong`, `side`, `hover`, `subtle`, `selected`, `track`, `switch-on`, `on-ink`, `ink-hover`, `ink-disabled`, `scrim`, `danger-*`, `ok-*`, `warn-bg`, `link`, `mention-bg`, `selection`, `over-limit`, and redefines them under `.dark` on `<html>`. Use these (`bg-surface`, `text-on-ink` on `bg-ink`, ...) rather than fixed colours. Inside `.light-scope` (platform previews) the light values apply again. `index.html` sets the class before the first paint.
- Times: `src/lib/zone.ts` moves instants into "wall time in Posta's zone" (`zoned`) for the calendar, composer, sidebar and lists, and back (`unzoned`) before a time is sent to the core. With no zone picked both are the identity.
- Settings tabs "Appearance" (theme, time zone) and "Notifications" (desktop kinds, email server, kinds and Send test).

CLI: `posta settings timezone` (shows it), `posta settings timezone <name>`, `posta settings timezone --reset`. `--json` prints the `TimeZoneSetting`.

Not changed: the MCP server still turns times into local ones with the computer's zone (`crates/posta-mcp/src/time.rs`); a follow-up can use `Posta::zone()` there too.

## Additions 0.13: media details, links

All additive; existing calls and JSON keep their shape. One migration (`MEDIA_DETAILS_AND_LINKS`, the last entry of `MIGRATIONS`): nullable `media.thumbnail_id` and `media.thumbnail_ms`, and a new table `short_links (post_id, original, short, service, created_at, PRIMARY KEY (post_id, original))`.

Types (camelCase JSON):

- `Media` and `MediaRef` gain `thumbnailId?: string | null` (a library picture chosen as a video's cover) and `thumbnailMs?: number | null` (the frame chosen as its cover). As with `alt`, they live on the library item and a post takes a copy when it is saved.
- `MediaSupport {provider, altText, altMax?, coverFrame, coverImage, note}`: what each platform takes (see `media_details.rs`). `MediaDetailsInput {alt?, thumbnailId?, thumbnailMs?}`: a missing field stays, `null` removes it, blank alt text removes it.
- `ShortenerService`: `"dub"`, `"shortio"`, `"kutt"`. `ShortenerSettings {service, name, domain, apiUrl?, hasKey}`. `ShortenerInput {service, domain?, apiUrl?, statsUrl?, apiKey?}` (an empty key keeps the saved one; Short.io needs a domain).
- `LinkClicks {original, short, clicks?, error?}`, `PostLinkClicks {service?, period?, links}` (`period`: `"all time"`, or `"last 30 days"` for Short.io).
- `LinkPreview {url, title, description?, imageUrl?, site}`.

Core (`Posta`):

- `media_support() -> Vec<MediaSupport>`, `set_media_details(id, MediaDetailsInput) -> Media` (a cover only for a video; the cover picture must be a JPEG or PNG and not the video itself).
- Sending: `MediaFile` gains `thumbnail: Option<Box<MediaFile>>` and `thumbnail_ms`. Instagram (as `instagram.provider.ts`): a single Reel with a cover picture sends `cover_url` (the picture, hosted like other media), otherwise `thumb_offset` (ms); carousel videos send `thumb_offset`; stories neither; pictures keep `alt_text` (max 1000, not stories). TikTok direct post sends `post_info.video_cover_timestamp_ms` (as `tiktok.provider.ts`; not in upload-to-inbox mode). Alt text already went to Bluesky, Mastodon, Threads and LinkedIn pictures.
- Link shortener: `link_shortener()`, `set_link_shortener(ShortenerInput)` (key to the keychain as `link-shortener`; settings key `link_shortener`), `clear_link_shortener()`, `test_link_shortener(Option<ShortenerInput>) -> String` (one request that makes no link), `short_links(post_id)`, `link_clicks(post_id) -> PostLinkClicks` (the thread's links). Requests follow Postiz's `dub.ts`, `short.io.ts`, `kutt.ts`: Dub `POST {api}/links {url, domain}` (Bearer) → `shortLink`, clicks from `GET /links/info?domain&key`; Short.io `POST {api}/links {originalURL, domain}` → `shortURL`, clicks from `GET /links/expand?domain&path` then `GET {stats}/statistics/link/{id}?period=last30&tz=UTC` → `totalClicks`; Kutt `POST {api}/links {target, domain, reuse: false}` (`X-API-Key`) → `link`, clicks from the link list's `visit_count` (5 pages of 100). API addresses can be changed (self-hosted Kutt, tests).
- Shortening is a post setting: `settings.shortenLinks: true` on the first post of a thread. The stored text keeps the full links. Short links are made when the post is scheduled (`create_post`, `update_post`) and, if any are missing, when it is sent; each is stored per post and link, so a retry never makes a second one. Links already on the service's domain are left alone. If the service fails, the post goes out with its links as written (as Postiz does).
- LinkedIn link cards: a post with a link and no media is sent with `content.article {source, title, description?, thumbnail?}` (LinkedIn's Posts API does not read pages itself). Posta reads the page's Open Graph / Twitter / `<title>` tags through the automation fetcher (`http(s)` only, public addresses only, pinned, redirects re-checked, 3 MB page and 5 MB picture caps); the picture is uploaded with the Images API first and the post is created on the next check, as with pictures. Title cut at 200 characters and description at 300 (Posta's choice; LinkedIn states no limit). If the page can't be read, the post goes out as plain text as before; if the picture can't be read, the card goes without it. `Linkedin::with_card_reach(Reach)` (tests). `link_preview(url, Reach) -> LinkPreview` gives the card for the composer.

Tauri commands added (in `composer_commands.rs`, each `{args}`): `media_support {}`, `set_media_details {id, details}`, `link_shortener {}`, `set_link_shortener {settings}`, `clear_link_shortener {}`, `test_link_shortener {settings?}`, `link_clicks {postId}`, `link_preview {url}` (public addresses only).

Desktop app: per attached item an "ALT" button opens its details (alt text with each chosen platform's count and limit; for a video, the cover: the platform's choice, a frame picked on a slider, or a library picture). "Merge into one post" under a thread shows the merged text first; the merge moves the other posts' media to the first and can be undone from the toast. "Shorten links when sending" appears when the text has a link (or a link to Settings → Links when no shortener is set up). The LinkedIn preview shows the link card. The post statistics dialog lists link clicks; it opens for a published post that used short links even on platforms without post statistics. Settings tab "Links".

## Additions 0.14: analytics for more platforms

All additive; existing calls and JSON keep their shape. No database migration. Extends 0.8; Postiz sources are cited in each provider file and in `docs/PLATFORM-STATUS.md` (Analytics).

- `Provider::analytics_unavailable() -> Option<String>` (default `None`): when `analytics()` is `None`, `channel_analytics` and `post_analytics` answer `notAvailable` with this sentence instead of "planned for a later version". LinkedIn uses it (its statistics need the reviewed Community Management API).
- `ProviderInfo.analytics` is now set for `x` (days 7, 30, 90; no period before; no permission or choice), `threads` (7, 30; period before; `threads_manage_insights` behind the sign-in choice `analytics`), `bluesky` and `mastodon` (7, 30; counts as of now; no permission or choice). `linkedin` stays without it.
- Metrics. X: `Impressions`, `Likes`, `Reposts`, `Replies`, `Quotes`, `Bookmarks` (channel: `sum`, one point each, totals over the posts published in the period; post: the same labels). Threads channel: `Views` (daily series), `Likes`, `Replies`, `Reposts`, `Quotes` (one point each); post: the same. Bluesky and Mastodon channel: `Followers`, `Following`, `Posts` (`latest`, as TikTok). Bluesky post: `Likes`, `Reposts`, `Replies`, `Quotes`, `Bookmarks`. Mastodon post: `Favorites`, `Boosts`, `Replies`, `Quotes` (Postiz's labels).
- `Bluesky::with_appview(url)`: statistics are read from Bluesky's public AppView (`https://public.api.bsky.app`) without signing in.
- The "needs permission" sentence for a platform with no named permission (Mastodon) now reads "Check the permissions of your … app or access token" instead of "Add it to …".
- Sign-in choice `analytics` added on `threads`; its guide step carries `"option": "analytics"` in `docs/guides/steps.json`.

Desktop: when every metric is a single period total (X), the Analytics screen adds "These are the totals of the posts published in these N days". The channel list heading for platforms without statistics reads "No statistics in Posta", and the not-available panel "No statistics from <platform>".

## Additions 0.15: per-platform extras

All additive; existing calls and JSON keep their shape. No database migration and no new permission or sign-in choice. Each provider file cites the Postiz lines it follows.

- `Provider::platform_scheduling_for(settings) -> Option<PlatformScheduling>` (default: `platform_scheduling()`): the platform's own scheduler for one post, by its settings. Facebook answers `None` for stories and posts labelled "Made with AI", so those are sent from this computer at their time. `plan_send_from` (and so `create_post`, `update_post`, `predict_send_from` and series) now passes the post's settings to it.
- New post settings (`ProviderInfo.settingsFields`):
  - `facebook`: `post_type` (`post` default, or `story`), `text_format_preset_id` (select of Postiz's 74 backgrounds), `made_with_ai` (checkbox). `url` and `title` stay. A story needs at least one photo or video, MP4 for videos, no thread replies; a video story needs a storage bucket (`needs_media_host_for`). A background goes only with text-only posts of at most 130 characters.
  - `instagram`, `instagram-facebook`: `collaborators` (text, comma-separated, at most 3; a list of strings or `{label}` objects is accepted too), `is_trial_reel` (checkbox; exactly one video), `graduation_strategy` (`MANUAL` default or `SS_PERFORMANCE`), `made_with_ai` (checkbox).
  - `linkedin`: `post_as_images_carousel` (checkbox; two or more images, no video), `carousel_name` (text; empty means "slides").
- `linkedin::images_to_pdf(&[Vec<u8>]) -> Result<Vec<u8>>`: the carousel PDF.
- Facebook stories and AI-labelled videos use the pending flow (`check_status` / `finalize`). Pending data shapes are internal.

Desktop: the settings render through the existing generic settings form; the browser mock lists the same fields.

## Additions 0.16: plugs

All additive; existing calls and JSON keep their shape. One migration step (last in `MIGRATIONS`, only new tables: `plug_rules`, `plug_watch`, `plug_jobs`). Ported from Postiz's `@Plug` and `@PostPlug` (module docs of `crates/posta-core/src/plugs.rs`); no new permission.

- `Provider::plugs() -> PlugCaps` (default: none) and `Provider::repost(ctx, secrets, release) -> Result<(), ProviderError>` (default: refused). `PlugCaps { likeRepost, likeReply, othersRepost, othersComment, readCost? }`. X: like repost and reply, other accounts repost (`POST /2/users/{id}/retweets {"tweet_id"}`), `readCost` set. Bluesky: like repost (a `app.bsky.feed.repost` record) and reply. Threads: like reply (likes need `threads_manage_insights`, sign-in choice `analytics`). LinkedIn: other accounts repost (`POST /rest/posts` with `reshareContext.parent`) and comment. Replies and comments use `comment_with`.
- Like rules: `plug_support() -> Vec<PlatformPlugs>` (`provider`, `name`, the caps flattened, `maxChecks`, `checkEveryHours`, `likesPermission?`); `plug_rules(channel?)`; `save_plug_rule(PlugRuleInput { channelId, plug: "repost"|"reply", likes, text?, enabled? }) -> PlugRule` (one per channel and action; saving again changes it; turning it off cancels checks under way, turning it on watches posts published from then on; reply text checked against the platform's reply limit); `get_plug_rule(id)`; `remove_plug_rule(id)`.
- Per post: settings key `plugs` on the first post of a thread: `[{ plug: "repost"|"comment", channelIds, delayMinutes (0 to 10080), text? }]`, checked by `validate_post` and `create_post` (supported action, at least one account, comment text within the reply limit). Each channel becomes a job once the post is published, due at its publish time plus the delay. The other channels must be on the same platform; that is checked when the job is made (`failed` with a sentence otherwise).
- `plug_activity(PlugQuery { channelId?, postId?, openOnly, limit? }) -> Vec<PlugActivity>`; `post_plugs(postId)` (stored actions plus the post's choices not stored yet: `planned` before publishing, `cancelled` when the post failed); `cancel_plug(id)` (only `watching` or `waiting`). `PlugActivity { id, source: "likes"|"post", plug, postId, channelId, state, ruleId?, threshold?, likes?, checks, maxChecks, delayMinutes?, text?, nextAt?, message?, resultUrl?, updatedAt? }`. States: `planned`, `watching`, `waiting`, `sending`, `done`, `failed`, `unknown`, `ended`, `stopped`, `cancelled`.
- Running: `run_plugs_once() -> PlugRun { checked, sent }` and `run_plugs(shutdown)` (every minute), started by `run_scheduler`. Likes are read with `post_analytics(post, refresh)` ("Likes" metric): first check 6 hours after publishing, at most 3 checks per post and action, 6 hours apart, posts at most 7 days old, at most 10 posts read per run (one read per post, shared by its rules) and 10 actions sent per run. A read the platform put off waits an hour and does not count (3 in a row: `stopped`); a missing permission or sign-in stops it with the reason. A job more than 24 hours late (Posta was closed) is cancelled.
- At most once: every action is a row unique per post and action (rules) or per post, action and channel (jobs), claimed by a compare-and-set update to `sending` that commits before the platform is called. A failure that sent nothing (`Retryable`) is tried again up to 3 times; a `sending` row older than 30 minutes, a timeout (5 minutes) or an unclear answer becomes `unknown` and is never sent again. A deleted or unpublished post cancels its open actions.

Tauri commands (`src-tauri/src/plug_commands.rs`): `plug_support {}`, `plug_rules { channelId? }`, `save_plug_rule { rule }`, `remove_plug_rule { id }`, `plug_activity { query }`, `post_plugs { postId }`, `cancel_plug { id }`. Desktop: channel menu "Repost or reply after likes" (X, Bluesky, Threads; X shows the read cost), composer "Other accounts" per channel when another account of the platform is connected, and "After publishing" with each action's state on a saved post. CLI: `posta plugs support|rules|set|remove|activity|cancel|run`. MCP: `list_plugs` (read-only) and `save_plug_rule` (needs a confirmation token, see Security notes).

## Additions 0.17: workspaces

All additive; existing calls and JSON keep their shape. No database migration: the registry is a file. Code in `crates/posta-core/src/workspace.rs`.

Layout under the data root (`default_data_dir()`: the platform folder, or `POSTA_DATA_DIR`):

- The root itself is the **Default** workspace (id `default`), exactly as before: `posta.db`, `media/`, keychain service `posta`. Nothing is moved or migrated.
- Every other workspace is `<root>/workspaces/<id>/` (id: 12 lower-case hex characters) with its own `posta.db` and `media/`, a marker `workspace.json` (`{"id"}`), and `secret-names.json` (the names, never the values, of its keychain entries). Its database is made when the workspace is created, so two programs never set it up at once.
- `<root>/workspaces.json`: `{version: 1, current, workspaces: [{id, name, color?, emoji?, createdAt?}]}`, written through a temporary file and a rename. It is written only once a second workspace is made (or `use` is called); without it the root is the only, current workspace. Entries whose ids are not Posta's own (lower-case letters, digits, `-`) are ignored, so no id names a folder outside `workspaces/`.
- Every workspace folder (the root included) gets `scheduler.lock` when a scheduler first runs there.

Types (camelCase JSON): `Workspace {id, name, color?, emoji?, createdAt?}`; `WorkspaceInfo` = `Workspace` + `{current, isDefault, path}`; `WorkspaceInput {name, color?, emoji?}`. Names are trimmed with inner spaces collapsed, 1 to 60 characters, unique ignoring case. Colours: `gray`, `blue`, `green`, `amber`, `orange`, `red` (the app paints them with the status colour tokens). Emoji: one grapheme, no letters or digits.

Core:

- `Workspaces::at(root)`, `Workspaces::from_env()`; `list()`, `current()`, `get(id)`, `find(name_or_id)` (name ignoring case, then id; unknown: `invalid`, naming the workspaces), `create(input)` (does not become current), `update(id, input)`, `rename(id, name)` (keeps colour and emoji; Default can be renamed), `set_current(id)`, `open(id) -> Posta`, `delete(id)` and `delete_with(id, secrets_for_dir)` (tests pass a fake keychain).
- `delete` refuses the Default workspace, a workspace whose scheduler lock is held (the app or `posta daemon`), and one with posts in `publishing`; then deletes its keychain entries (every name in `secret-names.json`, its channel ids, `webhook-secret-<id>` of its webhooks, `oauth-app:<platform>` for every platform, `ai-keys`, `email-smtp`, `link-shortener`, `media-bucket`, `local-api-token`), removes it from the registry (current falls back to Default) and removes its folder. A keychain error stops it before anything is removed.
- Secrets: `secrets::from_env(dir)` uses `workspace::keychain_service(dir)`: `posta` for any folder without a marker (the Default workspace, and every folder used before 0.17), `posta.workspace.<id>` for the others, wrapped in `IndexedSecretStore` (records a name in `secret-names.json` before saving it). `POSTA_SECRETS=file` keeps `secrets.json` in each workspace's folder; `memory` is per process.
- `SchedulerLock::try_acquire(dir) -> Option<SchedulerLock>`: an OS file lock (`File::try_lock`) on `<dir>/scheduler.lock`, held until dropped or the process ends. `Posta::scheduler_lock()`, `Posta::run_scheduler_exclusive(shutdown, retry_every)` (waits for the lock, retrying, then runs `run_scheduler`), `Posta::data_dir()`, `Posta::sending_count()`. `run_scheduler` itself is unchanged (tests call it directly). Before 0.17 nothing stopped the app and `posta daemon` from both running on one folder; now both take the lock. `workspace::SCHEDULER_BUSY` is the daemon's refusal.

Desktop app (`workspace_commands.rs`, each `{args}`): `workspaces {}` (`current` = the workspace this window shows), `create_workspace {workspace}`, `update_workspace {id, workspace}`, `switch_workspace {id}` (saves it as current, then restarts the app into it), `delete_workspace {id, confirmName}` (not Default, not the one shown, `confirmName` must equal the name, nothing being sent; stops that workspace's loops first; the core checks again under the lock).

- The window shows the registry's current workspace at start. All Tauri commands use that workspace's `Posta`; switching restarts the process, so no page state, cache, asset scope (only the shown workspace's `media/` is allowed) or local API carries over.
- **Every workspace's scheduler runs while the app is open** (`Runners`), each under its folder's lock: a post scheduled in a workspace you are not looking at still goes out, which matters more than the cost of one SQLite connection and one idle loop per workspace. A workspace whose lock a `posta daemon` holds is retried every 30 seconds. Each workspace has its own notification loop (its own settings and mail server); once there are two workspaces, titles read `"<workspace> · <title>"`, and a click on another workspace's notification emits `posta://open {kind: "workspace", id}`, which asks before switching. The change watcher and the local API run for the shown workspace only.
- Theme stays global: `set_theme` also saves it in every running workspace, and a new workspace starts with the current theme. Time zone, notifications, email, AI keys, link shortener, storage bucket, feeds, webhooks and the local API are per workspace.
- UI: `WorkspaceSwitcher` at the top of the sidebar (only with two or more workspaces), Settings → Workspaces (list, New workspace…, Edit, Switch, Delete… with the name typed, the MCP command for the open workspace), a line under the Settings title naming the workspace the settings belong to. With a post open in the composer, a switch request asks first ("Discard and switch").

CLI: global `--workspace <name or id>`; `--data-dir` still wins (and for `posta workspaces` it is the root holding the workspaces). `posta workspaces list | create <name> [--color C] [--emoji E] | rename <name> <new name> | delete <name> [--yes] | use <name> | repair <name>` (`repair` writes the folder's missing or wrong `workspace.json` marker again, see Security notes); delete asks for the name on a terminal and otherwise needs `--yes`. Without flags, commands use the current workspace. `posta daemon` refuses when the workspace's scheduler lock is held.

MCP: `posta-mcp [--workspace <name>]` serves one workspace for its whole life (the named one, else the current one at start). New read-only tool `list_workspaces` (`{workspaces: [{id, name, emoji, served, currentInApp, isDefault}], note}`; no folders shown). `--print-config <client> --workspace <name>` prints a server named `posta-<slug>` started with `--workspace <name>`; register one per workspace. The instructions say the server works in one workspace.

Local API: serves the workspace open in the app only (`docs/HTTP-API.md`).

Tests: `crates/posta-core/tests/workspaces.rs` (registry; isolation of channels, posts, settings and secrets; an old data folder as Default with unchanged files and keychain names; one scheduler per workspace; deleting removes only that workspace's keychain entries), unit tests in `workspace.rs` (delete refuses while sending, names-only index, hand-edited ids), `crates/posta-cli/tests/workspaces.rs`, `crates/posta-mcp/tests/stdio.rs` (`one_workspace_per_server`), `apps/desktop/src-tauri/tests/workspace_commands.rs`.

## Additions 0.18: Mastodon sign-in on your server

All additive; existing calls and JSON keep their shape. No database migration. Code in `crates/posta-core/src/providers/mastodon.rs` and `connect.rs`.

The person types their server's address (`mastodon.social`) and signs in there; Posta registers itself on the server, so no developer app or keys (Postiz: `externalUrl`, `mastodon.custom.provider.ts`). Pasting an access token (`add_channel` with `instanceUrl` and `accessToken`) stays, under "Advanced" in the app, for servers that don't let apps register. Its address follows the same rules as the sign-in's (`check_server_address`: `https://` only, no IP address, port, path, user name or local name) and the token is checked (`verify_credentials`) through the same network guard (public addresses only, no redirects); publishing later is unchanged. (`mastodon::tests::a_pasted_token_follows_the_sign_in_address_rules`)

Core:

- `Posta::begin_server_connect(provider, server) -> ConnectStart`; then `finish_connect`, `finish_connect_with_url` and `cancel_connect` as for the other browser sign-ins. `begin_connect` on Mastodon answers `invalid` ("Mastodon signs in on your own server: give its address").
- Provider trait, with defaults (only Mastodon overrides them): `server_sign_in() -> Option<ServerSignInInfo>`, `check_server(input) -> Result<String, String>` (the base address, nothing sent), `prepare_server_sign_in(ctx, server, saved) -> ServerSignIn {spec, app}` (`oauth::ServerSignIn`). `describe` fills `ProviderInfo.serverSignIn {scopes, redirectUri, example}` (camelCase; absent for other platforms). Mastodon's `authKind` stays `fields`.
- The address (`mastodon::check_server_address`): a host name, the same with `https://` and a final `/`, or a handle (`@me@mastodon.social`: the part after the last `@`). Refused with `invalid`, before anything is sent: any scheme but `https`, a user name or password, a port, a path, a query or a fragment, an IP address, and names of this computer or a local network (`fetch::is_local_host`: `localhost`, names without a dot, `.local`, `.lan`, `.home`, `.internal`, `.home.arpa`).
- Every request of the sign-in (discovery, registration, token, account, revoke) goes through `automation::fetch::request` with `Reach::PublicOnly` (the name resolved once, the connection pinned to the checked address; loopback, private, link-local, shared and reserved addresses refused), `follow_redirects: false` (any 3xx: "sent Posta to another address"), answers capped at 1 MB (`MAX_ANSWER_BYTES`), 30 seconds each. Errors quote the server's JSON message (tokens scrubbed) or the HTTP status, never an HTML page.
- Discovery: `GET /.well-known/oauth-authorization-server`; `S256` in `code_challenge_methods_supported` means PKCE `S256`; no document (any non-200) means the plain code flow with `state`.
- Registration: `POST /api/v1/apps` JSON `{client_name: "Posta", redirect_uris, scopes}`; the answer's `client_id` and `client_secret` are kept in the secret store under `oauth-app:mastodon:<host>` with `instanceUrl`, `redirect_uri` and `scopes`, and reused while all three still match (else Posta registers again). Before reusing one, Posta asks the server for an app token (`POST /oauth/token` `grant_type=client_credentials`, scope `read:accounts`) and revokes it at once: 401 or `invalid_client` means the server deleted the registration (Mastodon removes unused ones), and Posta registers again; any other answer keeps it. A non-2xx answer: "<host> did not let Posta register (<reason>). Some servers close this to new apps. Connect with an access token instead (Advanced)"; a 2xx without credentials: "does not look like a Mastodon server".
- Redirect: `http://127.0.0.1:8724/mastodon/callback`, a fixed port as X's (8723), because the registration is reused and Mastodon compares the redirect with the registered one exactly. (Mastodon's OAuth library may accept any loopback port, RFC 8252 7.3; Posta does not rely on that.)
- Scopes (`mastodon::SCOPES`), the minimum the provider uses: `read:accounts` (account check, follower counts), `read:statuses` (post statistics), `write:statuses`, `write:media`. No notifications: Mastodon has no mention search or plugs in Posta.
- Token: `POST /oauth/token` form `grant_type=authorization_code`, `code`, `client_id`, `client_secret`, `redirect_uri`, `scope`, and `code_verifier` with PKCE. 401 or `invalid_client`: `Disconnected` ("no longer knows Posta's registration"), and the core deletes the saved registration so the next sign-in registers again; other refusals: "refused the sign-in (<reason>)". Then `GET /api/v1/accounts/verify_credentials`.
- Channel secrets: `instanceUrl`, `accessToken`, `grantedScopes` (from the token's `scope`), `app {client_id, client_secret, instanceUrl}`. External id `<host>:<account id>`, as with a pasted token, so signing in to an account connected with a token updates that channel.
- Removing (`remove_channel`, the one path for the app, `posta channels remove` and `disconnect_channel`): `supports_revoke` is true; `POST /oauth/revoke` form `client_id`, `client_secret`, `token`. A channel connected with a pasted token has no registration: `revokeError` says so and how to delete the application in Mastodon, nothing is sent. The per-server registration stays for the next account.
- Sessions record where their app credentials are saved (`oauth-app:<provider>` for the own-keys platforms, as before).

Desktop app: command `begin_server_connect {provider, server}` (`BeginServerConnectArgs`). The Channels setup screen for a provider with `serverSignIn`: the steps, the permissions in plain words with their names, the address field and "Sign in with Mastodon"; while waiting, the usual waiting card (open again, paste the address, cancel); "Advanced: paste an access token" opens the token form. A failed registration offers "Connect with an access token instead".

CLI: `posta channels connect mastodon --server <address>` (with `--paste`, `--no-browser`); without `--server` it says to add it; `--field` and `--option` are refused with `--server`. `posta channels add mastodon --field instanceUrl=... --field accessToken=...` still connects with a token. MCP: unchanged; connecting accounts is not a tool.

Guide: `docs/guides/mastodon.md`.

Tests (stand-in servers only): `crates/posta-core/tests/mastodon_sign_in.rs` (registration with PKCE and the stored token, reuse of a saved registration after checking it and registering again when the redirect changes or the server deleted it, the plain flow without discovery, state mismatch, a refused registration pointing to the token method, a redirect and an oversized answer refused, address checks, token exchange failures, revoke on removal, a pasted token's removal), unit tests in `mastodon.rs` (the network guard refuses loopback, private, link-local and shared address literals), `crates/posta-cli/tests/connect.rs` `mastodon_needs_a_public_server_address`, `apps/desktop/src-tauri/tests/commands.rs` `mastodon_server_sign_in_is_described_and_checks_the_address`.

Not verified against a real server: everything above. Reasoned from Mastodon's documentation only: GoToSocial, Pleroma, Akkoma and other servers with the same API (granular scopes, `/oauth/revoke`, the discovery document) are expected to work where they implement those endpoints; Posta falls back to the plain flow without discovery.

## Additions 0.18: posts on the platform

All additive. Code in `crates/posta-core/src/remote.rs`, the providers, `confirm.rs`, `scheduler.rs`. Migration `release_resolution` (appended; `ALTER TABLE posts ADD COLUMN resolve_next_at TEXT`, `resolve_tries INTEGER NOT NULL DEFAULT 0`, `resolve_state TEXT`).

Provider (all methods have defaults, so other providers are unchanged):

- `platform_posts() -> PlatformPostsInfo {available, reason?, permissions, option?, costNote?}` and `recent_posts(ctx, secrets, limit) -> Vec<RemotePost>`. `RemotePost {id, url, text, createdAt?, mediaThumb?, meta}`: `id` and `url` are what `publish` would have stored (Bluesky: the at:// URI, meta `{uri, cid}`). Every listing request is `Effect::Safe`. A listing permission is never added to the sign-in silently: `permissions` names what it needs beyond posting and `option` the optional sign-in choice that adds it; a channel connected without it answers `needsPermission`. `costNote` (X): every listing is billed, so it runs only on an explicit go-ahead.
- `live_edit() -> LiveEditInfo {available, reason?, replies}` and `edit_live(ctx, secrets, release, &OutgoingPost)`. Requests use the new `Effect::Edit`, which follows the publish rules: never sent again after a 5xx, a broken connection or an unclear answer (`ProviderError::Unknown`), and a rate limit is a refusal.
- `resolve_release(ctx, secrets, release, settings) -> ReleaseCheck {Resolved(Release), NotYet, Never(reason)}`. Default `Never`. A release whose `meta.provisional` is `true` (`providers::is_provisional`) has no public address yet.
- `ProviderInfo` gains `platformPosts` and `liveEdit` (serde default, so older JSON still reads).

| Platform | Listing | Live edit |
|---|---|---|
| Mastodon | `verify_credentials`, then `/api/v1/accounts/{id}/statuses` (no reblogs, no replies) | `PUT /api/v1/statuses/{id}` `{status}` (Mastodon 3.5+), replies too |
| Bluesky | AppView `getAuthorFeed` `filter=posts_no_replies`, own posts only | No (no edit in the protocol) |
| X | `/2/users/{id}/tweets` with media; billed, go-ahead needed | No (the API has no edit) |
| LinkedIn | No (`r_member_social` is restricted to approved partners) | `POST /rest/posts/{urn}` `X-RestLi-Method: PARTIAL_UPDATE` `$set.commentary`; shares and ugcPosts, first post only |
| Facebook Pages | `/{page}/published_posts` | `POST /{page}_{post}` `{message}`; feed posts only (not stories, videos, reels, comments) |
| Instagram (both sign-ins) | `{ig-user}/media` | No (captions can't be changed through the API) |
| Threads | `{user}/threads`, reposts left out | No |
| TikTok | `POST /v2/video/list/`, needs `video.list` (sign-in choice `analytics`) | No |

Posta (`remote.rs`):

- `platform_posts(post_id, FindOptions {limit?, goAhead, refresh}) -> PlatformPostList {postId, channelId, provider, platform, status, reason?, permissions, option?, costNote?, posts: [PlatformPost], suggestion?, canLink, fetchedAt?}`. `status`: `ok`, `notAvailable`, `needsPermission`, `needsGoAhead`. `PlatformPost` = `RemotePost` + `{matches, linkedPostId?}`. Limit 1-100 (default 20). A listing is kept 15 minutes per channel (`refresh` reads again; a kept listing needs no go-ahead). `matches`: the first 40 characters of the text agree (spaces, case and links ignored; at least 4) and, for a `needs_review` post, it was made no earlier than 2 minutes before the last attempt started. `suggestion` is set only when exactly one unlinked post matches and the post can be linked. Reading never changes the post. A signed-out channel is refreshed once, then marked for reconnecting.
- `link_summary(post_id, remote_id)` and `link_platform_post(post_id, remote_id) -> Post`: records the post as the one already on the platform. Allowed for `draft`, `scheduled` (not handed to the platform's own scheduler), `failed`, `needs_review`, and `published` only while its id is provisional. The remote post must be in the listing (kept or read again up to 100); one already linked to another post is refused. The update is guarded (`claim_owner IS NULL`, `handed_off = 0`, status unchanged), so a post being sent is never linked. Sets `status = published`, `release_id`, `release_url`, `published_at` (the platform's time), clears the error, gives the next reply its `publish_at` (its wait from now), writes a jobs row `linked`, detaches it from a series and sends the `post.published` webhook. Nothing is sent to the platform.
- `mark_not_published(post_id, Draft | Scheduled, publish_at?)`: "it did not go out", only for `needs_review`; the same path and checks as `update_post` (the thread follows), then a jobs row `not_sent`.
- `edit_live_post(post_id, content) -> Post`: only `published`, a release that is not provisional, the platform's `liveEdit`, and replies only where `replies` is true. The text is converted and length-checked as for publishing. One request; on an unclear answer a jobs row `edit_unknown` and an error saying the change was not sent again. On success the stored content changes and a jobs row `edited` is written.
- `release_status(post_id) -> ReleaseStatus {provisional, state?, tries, nextCheckAt?}`.

TikTok provisional ids (Postiz `resolveReleaseId`): when the status check finds a post sent to the inbox (`SEND_TO_USER_INBOX`) or complete without a public id, the release keeps the publish id with `provisional: true` and the scheduler's `finish` starts checks (`resolve_state = pending`). `SchedulerConfig.release_checks` (default 2, 10, 30, 60, 180, 360, 720, 1440, 1440, 1440 minutes, about 4 days in all) are the waits; `check_releases` claims a due row (compare-and-set on `resolve_next_at`), asks `resolve_release` (a status read, `Effect::Safe`), and stores the public id and address (guarded on the old `release_id`, jobs row `resolved`), waits for the next try, or ends `gave_up` / `unavailable` (private posts: `SELF_ONLY`, friends only). Nothing is ever sent again.

Confirmation (`confirm.rs`, one rule each): `for_link(post, platform, url, repliesFollow)`, `for_live_edit(platform, url)` and `for_paid_read(note)` always ask. "It did not go out" uses `for_post_edit`.

Tauri commands (`{args}`): `platform_posts {id, goAhead, refresh}`, `link_platform_post {id, remoteId}`, `mark_not_published {id, status, publishAt?}`, `edit_live_post {id, content}`. The app asks in its own words before each change.

MCP: `find_platform_posts {id, limit?, refresh?, confirmationToken?}` (read-only; a token only for a billed read), `link_platform_post {id, remoteId, confirmationToken}` (always), `mark_post_not_sent {id, status, publishAt?, confirmationToken?}` (post-edit rule), `edit_live_post {id, content, confirmationToken}` (always; destructive hint).

CLI: `posta post find <id> [--limit N] [--refresh] [--go-ahead]`, `posta post link <id> --remote <remote id>`, `posta post not-sent <id> [--at TIME]`, `posta post edit-live <id> --text TEXT`.

Local API: `GET /v1/posts/{id}/platform-posts`, `POST /v1/posts/{id}/link`, `/not-sent`, `/edit-live` (`docs/HTTP-API.md`). Provider errors (`provider_*`) now answer `502`.

Desktop: `components/PlatformPosts.tsx`. In the composer, a post needing review lists the platform's latest posts at once (not on X) with "We found this post on <platform>. Is this it?" and "It didn't go out", which offers "Make it a draft" or "Schedule it again…" (the time dialog of "Move to…", a future time only, then "Posta will send this post to <platform> on <when>. Do this only if it isn't on <platform>" before `mark_not_published(Scheduled, at)`); drafts, scheduled and failed posts offer "Find it on <platform>". A published post on Mastodon, LinkedIn or Facebook has "Edit live post" (a dialog, then a second "Yes, update" step). Attempt log outcomes `linked`, `not_sent`, `edited`, `edit_unknown`, `resolved`.

Tests: `crates/posta-core/tests/platform_posts.rs` (stand-in servers for every platform: listing, refusals, live edits, TikTok ids resolved and given up; every server refuses publish requests with `expect(0)`), `tests/remote_posts.rs` (match suggestion, link, did not go out, edit refusals, a post being sent is never linked), `confirm.rs` unit tests, `tests/automation.rs` (`the_api_finds_links_and_edits_posts_on_the_platform_behind_confirmation`), `posta-mcp/tests/stdio.rs` (`posts_on_the_platform_over_stdio`), `posta-cli/tests/e2e.rs` (`posts_on_the_platform_from_the_cli`).

## Desktop: interface languages

Desktop app only; no core, Tauri command, CLI or MCP change. Code in `apps/desktop/src/i18n/`; how to translate in `docs/TRANSLATING.md`.

- Catalogues: `locales/en.json` (the source; flat keys such as `composer.schedule`, a string or plural forms `{one, other, ...}` as in `Intl.PluralRules`, `{name}` placeholders) and one file per language: `ar`, `bn`, `de`, `es`, `fr`, `he`, `it`, `ja`, `ko`, `pt`, `ru`, `tr`, `vi`, `zh` (Postiz's complete set). Each starts with `"_status": "machine-translated, not reviewed by a native speaker"`. English is bundled; the others are separate chunks loaded before the first render. A key missing from a catalogue shows the English.
- `t(key, params?)`, `tr(key, nodeParams)` (React nodes in placeholders), `errorText(e)` and `coreText(code, message)`: core errors whose code alone says what happened (`ai_no_key`, `ai_wrong_key`, `ai_no_credit`, `ai_rate_limited`, `ai_model_not_found`, `ai_busy`, `ai_offline`, `ai_bad_answer`, `media_host_required`) are shown translated in other languages; every other core message is shown as the core wrote it (English).
- `i18n/format.ts`: `formatDate(date, pattern)` (English keeps the date-fns pattern exactly; other languages get the same fields from Intl), `formatNumber`, `relativeTime`, `formatList`, `weekdayName`. Dates are wall times in Posta's zone already (`zoned`).
- The choice: `localStorage` `posta.language` (absent: match the computer's `navigator.languages`, else English). `public/lang-init.js` sets `<html lang dir>` before the first paint (a file, for the CSP); changing the language reloads the window. Arabic and Hebrew are right to left: layout uses logical classes (`ms-`, `pe-`, `start-`, `border-e`, `text-start`).
- Tests (`pnpm test` in `apps/desktop`, `tests/i18n.test.mjs`): no hard-coded text in `src` (`tests/i18n-scan.mjs`, allow-list and `// i18n-ignore`), every catalogue has exactly the English keys, the same placeholders and its language's plural forms, and `lang-init.js` lists the same languages.

### Additions 0.18: coded messages from the core

Additive; no database or behaviour change, and every English text is byte for byte what it was (CLI, MCP and logs are unchanged).

- `posta_core::messages`: `Msg` is the one list of user-facing sentences the core writes (post failures and needs-review reasons, the publish-at-most-once texts, the newer-version refusal, scheduler banner reasons, workspace refusals, composer validation, channel sign-in problems, media import refusals, statistics reasons, plug activity, feed/webhook/email/link shortener/storage test results, notification titles and bodies). Each variant has `code()` (stable, snake_case), an English template with `{name}` placeholders, and typed parameters: text, numbers, or `Detail` (which may be another coded message). `Display` gives the English; `Msg::coded()` gives `Coded { code, params }`, serialised `{"code": "...", "params": {...}}`; a `Detail` parameter is a nested `{code, params}` or a string (a platform's own words).
- `messages::recognise(text) -> Option<Coded>` reads a sentence the core wrote back into its code and parameters (also with its first letter capitalised, as errors are). The code travels beside the English this way, so stored texts (a post's `error`, a job's message, a plug's message, a feed's last error) need no migration and rows written before 0.18 are coded too. Text that fits no template (a platform's message) gives `None`.
- New optional JSON fields, omitted when there is no code: `Post.errorCoded`, `PostProblem.coded`, `SchedulerProblem.reasonCoded`, `ChannelAnalytics.reasonCoded` and `PostAnalytics.reasonCoded`, `PlugActivity.messageCoded`, `Feed.lastErrorCoded` and `Feed.noteCoded`, `WebhookDelivery.messageCoded`, the desktop's `Attempt.messageCoded`, and `CmdError.coded` (Tauri errors: `{code, message, coded?}`).
- `apps/desktop/tests/core-messages.json` (code → English) is generated from `Msg` (`POSTA_WRITE_MESSAGES=1`); a core test fails when it is stale, and `pnpm test` checks that `en.json` has `coreMsg.<code>` with the same placeholders and English for every code, and no other `coreMsg` key. Plural forms in `coreMsg` are picked by `count`.
- App: `coreMessage(text, coded)` and `coreText(code, message, coded)` in `src/i18n` show `coreMsg.<code>` with nested parameters translated; English shows the core's own text. The app never matches on the English.
- Tray and notifications (`src-tauri/src/lang.rs`): the catalogues are embedded with `include_str!`; command `set_interface_language { language }` (a code or `"system"`) saves `interface-language` in the data folder root (`Workspaces::root`), sets the native side's language and rebuilds the tray menu; the window calls it at start and when the language changes. At start the saved choice is read before the window opens ("system" or no file: the OS locale through `sys-locale`), so the newer-version dialog, the tray menu (`tray.open`, `tray.quit`), the test notification (`notifications.test.*`) and every notification title and body (through `recognise`) are in that language.

## Security notes

Rules the core and the app keep (tests in brackets).

- **A saved secret is bound to where it was saved for.** Each AI key is stored with the origin (scheme, host, port) of its address, as `<name>.origin` next to it in the `ai-keys` keychain entry; the mail password with its server's host and port in `email-smtp`. An empty key or password keeps the saved one only for that same origin or server. For another address `set_ai_settings`, `set_image_ai_settings`, `test_ai`, `test_image_ai`, `set_email_settings` and `send_test_email` refuse with "Enter the key again: the address changed" ("Enter the password again: the mail server changed") and send nothing. Exception: an AI address on this computer or the local network (a local model such as Ollama) may be saved and used without a key; the old key then stays with its old address and is not sent. `hasKey` / `image.hasKey` count only a key saved for the current address. Secrets saved before origins were recorded are bound to the address saved at the time, on first read. (`a_saved_key_goes_only_to_its_address`, `an_old_key_is_bound_to_the_saved_address`, `the_saved_mail_password_goes_only_to_its_server`, `an_old_mail_password_is_bound_to_the_saved_server`)
- **Secrets travel encrypted unless the traffic stays local.** A key is refused over `http://`, and mail sign-in with security `none`, unless the host is loopback, a private or link-local address, `localhost`, a name without a dot, or a name under `.local`, `.lan`, `.home`, `.internal` or `.home.arpa` (`fetch::is_local_host`; nothing is looked up). (`keys_go_over_https_except_to_this_computer`)
- **Redirects.** `fetch::request` follows redirects by hand. `Reach::Any` (addresses the person typed: feeds, webhooks, media from the app or `posta media add-url --allow-local`) covers the address given only: a redirect may stay on the same host and port while no hop so far was public; any other hop, and every hop after a public one, must be a public address. A redirect from `https://` to `http://` is refused. `Reach::PublicOnly` checks every hop. Public means not loopback, private, link-local, shared, multicast or reserved; for IPv6, global unicast `2000::/3` outside `2001::/23`, `2001:db8::/32` and `3ff0::/12`, with 6to4 and NAT64 (`64:ff9b::/96`) judged by the IPv4 address they carry. (`redirects_do_not_lead_into_this_computer`, `any_covers_the_first_address_only`, `ipv6_that_carries_ipv4_or_is_special_is_refused`)
- **Remote text is text.** Feed fields are plain text. `render_template` fills `{title}`, `{link}`, `{summary}` in one pass (inserted text is not scanned again) and `{link}` only with an `http(s)` address; when the result would read as HTML, every line is escaped into a `<p>`, so a feed can't add markup or mentions. AI drafts and threads go into the composer through `plainToHtml`. MCP `list_feeds` shows a feed's address as `site` (scheme and host) and returns the site's words as `untrustedTitle` / `untrustedProblem`, with a note that they are data, not instructions. Feed documents are read on a blocking thread with a 10-second limit (entity decoding is linear); one that takes longer fails and waits longer like a failed fetch. Pictures named by an image service's `url` answer are downloaded through `fetch::request` (public addresses only unless the service itself is local, at most 50 MB).
- **Local API.** Headers within 5 seconds; a connection with no request in progress is closed after 5 idle seconds; past 32 connections the answer is `503 {"error":{"code":"busy"}}`. Database, file, keychain and stored-data errors answer with a general sentence; the details go to the log. The access key has 244 random bits.
- **Secrets file.** With `POSTA_SECRETS=file`, `secrets.json` is written through a new temporary file created with mode 0600 (a leftover file or link is removed first), then renamed.
- **Content-Security-Policy** (`apps/desktop/src-tauri/tauri.conf.json`): `default-src 'self'`; `script-src 'self'` (no inline scripts: the theme and language scripts before first paint are `public/theme-init.js` and `public/lang-init.js`; Tauri adds hashes and nonces for its own scripts); `style-src 'self' 'unsafe-inline'` (Tauri's style nonce injection is turned off with `dangerousDisableAssetCspModification: ["style-src"]`, since a nonce would cancel `'unsafe-inline'` for style attributes the editor sets); `img-src` and `media-src` `'self' asset: http://asset.localhost https: data: blob:` (the media library, remote avatars and previews); `connect-src 'self' ipc: http://ipc.localhost`; `object-src`, `frame-src` `'none'`; `form-action 'none'`; `base-uri 'self'`. `devCsp` is `null`, so `pnpm tauri dev` (Vite's inline preamble and HMR socket) is not restricted.
- **Database migrations are recorded by name.** `db::MIGRATIONS` is a list of `Migration { name, sql }`; each applied step is a row in `schema_migrations(name TEXT PRIMARY KEY, applied_at)`, and a step runs when its name is missing, whatever its position. A shipped step keeps its name and SQL for good; a new one is added at the end with a new name (and to the pin test). `PRAGMA user_version` is still written (the number of recorded steps) for older builds. A database without the table (made before 0.17) is bootstrapped once: its `user_version` N says the first N steps of the current list ran, but each of those is checked against what it creates (tables, indexes, added columns, read from its SQL) and any missing object is created again and logged (`database schema repaired`); data statements of a step run again only if something it creates was missing. A database recording a name this build doesn't know, or (without the table) a `user_version` above the list's length, is refused with `Error::NewerData` (code `newer_version`): "This data was last opened by a newer version of Posta. Update Posta to continue." The app shows that in a dialog and quits; the CLI and MCP server print it and exit. Migrating runs under `BEGIN IMMEDIATE` and re-reads what was applied inside it; opening retries for up to 10 seconds while another process holds the write lock. (`a_database_from_a_renumbered_build_gets_its_missing_column`, `a_database_from_a_newer_posta_is_refused`, `eight_programs_opening_a_new_database_at_once_all_succeed`, `every_historical_prefix_upgrades_to_the_full_schema`, `shipped_migrations_keep_their_names_and_order`)
- **Every write transaction is `BEGIN IMMEDIATE`.** Several programs write the same database (the app, `posta`, the MCP server, the local API). A deferred transaction that reads and then writes cannot wait for another program's commit: SQLite refuses its first write at once with "database is locked" (its snapshot is out of date), whatever the busy timeout; that lost the result of a sent post. So every transaction starts with `db::write_tx` (`BEGIN IMMEDIATE`: the write lock is taken first, waiting up to the busy timeout), and a sequence that reads and then writes on the strength of what it read runs in one (claim recovery, adding an account, saving a tag, moving handed-off posts to published: only the posts this call moved send `post.published`). `clippy.toml` refuses `unchecked_transaction`, `transaction`, `transaction_with_behavior`, `Transaction::new*` and `Connection::open`/`open_with_flags`; `tests/write_tx_rule.rs` also refuses them and SQL `BEGIN` other than `IMMEDIATE`/`EXCLUSIVE`. Every connection is opened by `db::open`: WAL, `busy_timeout` 10 s (`db::BUSY_TIMEOUT`), `synchronous = FULL`, foreign keys, the SQL functions. (`a_deferred_transaction_that_read_cannot_wait_for_another_write`, `write_tx_holds_the_write_lock_from_the_start`, `every_connection_gets_the_same_settings`, `scheduler::tests::a_result_is_saved_when_another_program_writes_meanwhile`, `tests/two_programs.rs`)
- **Results of outward actions survive a busy database.** A write that records something already done outside (`Posta::db_record`) is tried again after 0.25, 1 and 4 s (`db::RECORD_RETRY_WAITS`) while another program holds the write lock past the busy timeout, then logged as an error. A send's result (`finish`) that still can't be saved stays `publishing` under its claim, so it is never claimed or sent again, and is kept in memory and saved at the next scheduler turns; if the program stops first, the claim goes stale and the post goes to review. The start of an attempt (its job row) is retried the same way. A plug action's result: the row stays `sending` and becomes `unknown` after 30 minutes (never sent again). A webhook delivery's outcome: only its log row stays "sending" (deliveries are never re-sent from the log). A renewed sign-in is saved to the keychain with two more tries (0.25 s, 1 s); if it still fails the refresh is an error and nothing is sent with it. Feed items and their posts are written in one transaction, so a failure makes neither (the item is new again next time). (`a_result_the_database_refused_is_saved_at_the_next_turn`, `retry_busy_tries_again_until_the_lock_is_free`)
- **A workspace's keychain entries follow its folder.** A folder `<root>/workspaces/<name>/` uses the keychain service `posta.workspace.<name>`; only the root folder (Default) and a folder anywhere else (`--data-dir`, `POSTA_DATA_DIR`) use `posta`, unchanged. A folder under `workspaces/` opens (and is deleted) only when its `workspace.json` marker exists and names the folder; otherwise it is refused with a sentence that names the problem and the repair command, `posta workspaces repair <name>`, which writes the marker again (never for Default). Deleting a workspace refuses any folder whose service would be `posta`, so it can never remove Default's secrets. (`a_folder_without_its_marker_never_reaches_default_secrets`, `repairing_the_marker_lets_the_workspace_open_and_go`, `the_keychain_service_follows_the_folder`)
- **Confirmation tokens (MCP and the local HTTP API).** One rule (`posta_core::confirm`): a call that publishes now or within 15 minutes (or at a past time), changes a scheduled post that goes out within 15 minutes, schedules again a `failed`, `needs_review` or late post, deletes anything (posts, thread replies, a recurring post's unsent posts), or creates or changes a rule that sends by itself (a recurring post, a plug rule) is refused, with nothing done, and the refusal carries a `confirmationToken`: random (two UUIDs), bound to the tool (or method and path) and a SHA-256 of the arguments as canonical JSON (the `confirm` and `confirmationToken` fields left out), valid 5 minutes, usable once. The same call with the token goes through. MCP returns it as a tool error whose text names the token and whose `structuredContent` is `{confirmationToken, expiresInSeconds, tool, reason}`; the HTTP API answers `409 confirm_required` with `confirmationToken` and `expiresInSeconds`. `confirm: true` alone no longer lets anything through. This cannot prove that a person agreed (the caller holds the token); it makes each such action a second, deliberate call after the effect was spelled out. Tokens live in the server process only. (`confirm::tests::*`, `every_tool_over_stdio`, `the_api_follows_the_confirm_rules`)
- **Importing media.** `media::import` checks the path first (links followed, then the opened file checked again): only a regular file, never a FIFO, device or folder (opened non-blocking). Its type is read from the first bytes, its size checked against the cap for that type before copying (`MAX_IMAGE_BYTES` 50 MB, `MAX_VIDEO_BYTES` 1 GB), and it is copied as a stream into a temporary file renamed into place. Publishing checks the same caps before reading a file; X video uploads read the file chunk by chunk. MCP `import_media` reads only under `$HOME`, not in hidden folders (a path part starting with `.`) and not in Posta's data root or the served workspace, after resolving links; `posta-mcp --allow-import-from <folder>` (repeatable) allows more. Temporary files of uploads go to the workspace's `tmp/` folder, and files there older than an hour are removed when Posta opens. The app's file picker offers the core's `media::PICKER_EXTENSIONS` (`media_extensions` command), and the asset protocol has no static scope: the shown workspace's `media/` folder is allowed at run time. (`a_fifo_is_refused_without_blocking`, `a_file_over_the_cap_is_refused_before_it_is_read`, `import_media_reads_only_allowed_folders`, `the_picker_list_comes_from_the_core_and_no_media_is_exposed_statically`)
- **The sign-in return page** (`site/oauth/`, a copy of `docs/bounce/`) has no inline script (`relay.js`), and `site/_headers` sends for `/oauth/*`: `Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`, `Cache-Control: no-store`, `Referrer-Policy: no-referrer`, `X-Content-Type-Options: nosniff`. In the app, a sign-in that came back through that page (and is not a reconnect) adds the channel turned off and shows its name and picture with "Is this the right account?"; "Yes, use it" turns it on, "No, remove it" removes it. Sign-ins with an account list (Facebook Pages, Instagram) already show names and pictures before anything is added.

### Publish at most once

A post is published at most once. Where Posta cannot tell whether a request went out, the post becomes `needs_review` ("Check the account before sending it again") instead of being sent again.

- **No re-send after an unclear answer** (`providers/http.rs`). A request that publishes (`Effect::Publish`, `Effect::PublishDeduplicated`) is never sent again after any HTTP 5xx, after a broken connection once the body may have been sent, or after an answer a provider classifies `Unclear` (Facebook's "Sorry, something went wrong", Instagram's "An unknown error occurred"): the error is `Unknown` and the post goes to review. Only a request that failed to connect, or a refusal the provider recognises (`Classified::Retry` on a 4xx, such as LinkedIn's "Unable to obtain activity"), is sent again. [`tests/http.rs` `publish_answered_with_a_5xx_is_unknown_and_never_sent_again`, `unclear_answer_is_unknown_for_a_publish_and_retried_for_a_read`, `refusal_the_provider_recognises_is_sent_again_for_a_publish`]
- **Rate limits.** A rate-limited publish (HTTP 429 or a provider's rate-limit text) fails the post ("... Nothing was published; try again later") instead of waiting and sending again, unless the platform recognises a repeat (`PublishDeduplicated`: Bluesky's fixed record key, Mastodon's `Idempotency-Key`, an X repost). Postiz re-sends; that is no proof the platform drops the first request. [`rate_limited_publish_is_refused_and_not_sent_again`, `rate_limited_deduplicated_publish_is_sent_again`, `tests/x.rs` `rate_limit_fails_the_post_without_sending_again`, `tests/tiktok.rs` `rate_limited_init_fails_without_sending_again`]
- **Repeat detection where the platform has it.** Bluesky records are created under a record key fixed by the post (`bluesky::record_key`: a TID made from a SHA-256 of the post id; a repost's from the reposted post) and read back with `getRecord` before creating and after a failure: a record already there is the earlier attempt. Mastodon's `Idempotency-Key` is the post id stored with the post (the same after a restart). A plug reply is sent under its own key (`plug-watch-<id>`, `plug-job-<id>`), so it is never taken for the post it answers. [`tests/bluesky.rs` `publish_answered_with_a_5xx_is_never_sent_again`, `publish_answered_with_a_5xx_but_created_is_published`, `record_already_there_is_not_created_again`, `record_keys_are_fixed_tids`]
- **Settling an unknown answer.** An Instagram `media_publish` answered with a 5xx is settled by the container's status (`PUBLISHED` is published). A pending post whose `finalize` answers `Unknown` goes to review at once. Facebook's background is dropped and the post sent again only after a 4xx naming `text_format_preset_id`. [`tests/facebook.rs` `background_post_with_an_unknown_error_is_sent_once`]
- **Claims** (migration `claim_owner`: `posts.claim_owner`, `posts.claimed_at`). A send or a status check is claimed with the id of the `Posta` that claimed it (process id and a random part) and confirmed every 30 s (`CLAIM_HEARTBEAT`). Only claims without an owner, or not confirmed for 120 s (`CLAIM_STALE`), are taken as interrupted (`recover_interrupted`, when the scheduler starts and at every turn of its loop). An attempt's result is saved only while its claim is held (`status = 'publishing'` and the same owner); otherwise the job notes it (`superseded`). A check whose claim hits a database error is due again. [`tests/scheduler.rs` `a_send_in_progress_elsewhere_is_not_taken_for_interrupted`, `a_result_after_a_takeover_does_not_overwrite_it`, `publishing_at_startup_becomes_needs_review`]
- **One sender per workspace.** `posta post create --now` sends under the scheduler lock. When the app or `posta daemon` holds it, the new posts (due now) are left to that scheduler and the command waits for their result (up to 15 minutes), taking over if the lock is released. A running scheduler checks every 5 s (`LOCK_CHECK_EVERY`) that `scheduler.lock` is still the file it locked; if the file was deleted or replaced it stops with `SCHEDULER_LOCK_LOST`. A folder whose file system has no locks runs no scheduler. [`posta-cli/tests/e2e.rs` `now_leaves_the_post_to_the_scheduler_that_holds_the_lock`, `posta-cli/tests/workspaces.rs` `a_daemon_whose_lock_file_is_deleted_stops_and_says_why`, `tests/scheduler.rs` `scheduler_stops_when_its_lock_file_is_removed`]
- **Why a workspace is not sending** (`scheduler_state`). A scheduler that can't start or stops on an error writes `scheduler-problem.json` in the workspace folder; a scheduler that starts removes it. The app shows "Posts in <workspace> are not being sent: <reason>" in a banner (command `scheduler_problems`, event `scheduler-state`); `posta workspaces list` shows it under the workspace (`schedulerProblem` in JSON).
- **Token refresh across processes.** A refresh holds `<data>/locks/refresh-<channel>.lock` (waiting up to 60 s) as well as the in-process lock, then reads the stored sign-in again: tokens another process saved meanwhile are used instead of refreshing again. A refresh refused with `invalid_grant` reads the store once more and uses tokens someone else saved. [`tests/mock_oauth.rs` `two_processes_refresh_a_rotating_token_once`]
- **Sign-in sessions.** Before listening for a browser sign-in, sessions whose time ran out stop listening and are dropped (before, they were pruned only after binding and kept 10 more minutes, holding a fixed port); every listener also stops by itself at its deadline. A token answer without an access token is quoted in errors with token-like fields (`*token*`, `*secret*`, `*password*`, `*jwt*`, `code`, keys) replaced by `[hidden]` (`oauth::scrub_tokens`). [`tests/x.rs` `an_abandoned_sign_in_does_not_hold_the_fixed_port`, `a_token_answer_without_an_access_token_never_quotes_tokens`]
- **Recurring posts.** A series whose next time is more than one step ahead of the clock (the clock was ahead and has been put right) moves back to now and goes on from there. [`tests/series.rs` `a_clock_that_was_ahead_does_not_stall_the_series`]

## Additions 0.19: Posta Relay (publish while the computer is off)

A small Worker in the person's own Cloudflare account (free plan) that holds scheduled posts and publishes them at their time while no Posta is running. There is still no Posta server: the relay belongs to the person, Posta deploys and updates it through Cloudflare's API with a token the person pastes, and the Worker's code is in this repository (`crates/posta-core/relay/worker.ts`, built to `relay/worker.js` by `node crates/posta-core/relay/build.mjs` and embedded in every Posta build with `include_str!`; `relay::RELAY_VERSION` and `VERSION` in the Worker are the same number, checked by a test). Code: `crates/posta-core/src/relay/` (`plan.rs` the plan language, `client.rs` the signed desktop↔relay client, `cloudflare.rs` deploy/update/remove, `sync.rs` hand-over, take-back and results), the providers' `relay_plan` functions, and the Worker.

### Cloudflare facts this relies on (read 2026-12-10)

| Fact | Value (free plan) | Source |
|---|---|---|
| CPU time per HTTP request / per Cron Trigger | 10 ms | https://developers.cloudflare.com/workers/platform/limits/ |
| CPU time of a Durable Object invocation | 30 s default per the DO limits page, not split by plan: **unverified for free** | https://developers.cloudflare.com/durable-objects/platform/limits/ |
| Wall time of a Cron Trigger or DO alarm | 15 minutes | workers/platform/limits/, durable-objects/platform/limits/ |
| Subrequests per invocation (fetch; R2, KV, D1 calls count) | 50 ("internal services" 1,000) | workers/platform/limits/ |
| Whether each DO request or alarm gets its own 50 | not stated: **unverified**; the relay never sends more than 40 per invocation (below) | |
| Requests | 100,000 per day | workers/platform/limits/ |
| Request body size | 100 MB (zone plan) | workers/platform/limits/ |
| Worker size | 64 MiB uncompressed, no compressed limit | workers/platform/limits/ |
| Cron Triggers | 5 per account; `* * * * *` allowed; UTC; changes take up to 15 min to apply and may miss runs meanwhile; no delivery guarantee documented (treated as "may be late, missed or twice") | workers/configuration/cron-triggers/, workers/runtime-apis/handlers/scheduled/ |
| Variables (secrets + text) per Worker | 64, 5 KB each | workers/platform/limits/ |
| Memory | 128 MB per isolate | workers/platform/limits/ |
| Durable Objects on free | SQLite storage backend only; 100,000 requests, 13,000 GB-s, 5 M rows read, 100,000 rows written per day; 5 GB in all; 100 classes; past a daily limit operations fail until 00:00 UTC | https://developers.cloudflare.com/durable-objects/platform/pricing/ , durable-objects/platform/limits/ |
| One instance | "each Durable Object has one active instance at any particular time"; single-threaded | https://developers.cloudflare.com/durable-objects/reference/in-memory-state/ |
| Gates | input gates block new events during synchronous execution; awaiting `fetch()` lets other events in; output gates hold outgoing messages until pending storage writes are confirmed | https://developers.cloudflare.com/durable-objects/best-practices/rules-of-durable-objects/ |
| Atomic writes | "Any series of write operations with no intervening `await` will automatically be submitted atomically" | https://developers.cloudflare.com/durable-objects/api/sqlite-storage-api/ |
| Alarms | one per object; at-least-once, retried with backoff up to 6 times when `alarm()` throws; "in rare cases, alarms may fire more than once" | https://developers.cloudflare.com/durable-objects/api/alarms/ |
| KV | eventually consistent (60 s or more), no atomic operations; 1,000 writes per day | https://developers.cloudflare.com/kv/concepts/how-kv-works/ , kv/platform/limits/ |
| D1 | 100,000 rows written per day, 50 queries per invocation | https://developers.cloudflare.com/d1/platform/limits/ |
| Upload a module Worker | `PUT /accounts/{account}/workers/scripts/{name}`, multipart: part `metadata` (`main_module`, `compatibility_date`, `bindings`, `migrations` with `new_sqlite_classes`), module part `application/javascript+module`. **Marked deprecated** in the API reference (no REST replacement named there; the Versions/Deployments API is the successor) | https://developers.cloudflare.com/api/resources/workers/subresources/scripts/methods/update/ , https://developers.cloudflare.com/workers/configuration/multipart-upload-metadata/ |
| Bindings | `{"type":"durable_object_namespace","name","class_name"}`, `{"type":"r2_bucket","name","bucket_name"}`, `{"type":"secret_text","name","text"}`, `{"type":"plain_text","name","text"}` | multipart-upload-metadata |
| Cron schedules | `PUT /accounts/{a}/workers/scripts/{n}/schedules` body `[{"cron":"* * * * *"}]` | api/resources/workers/subresources/scripts/subresources/schedules |
| workers.dev | `GET /accounts/{a}/workers/subdomain` (error 7003 when the account has none), `POST /accounts/{a}/workers/scripts/{n}/subdomain` `{"enabled":true,"previews_enabled":false}` (also marked deprecated); address `<script>.<subdomain>.workers.dev` | https://developers.cloudflare.com/workers/configuration/routing/workers-dev/ |
| Delete | `DELETE /accounts/{a}/workers/scripts/{n}?force=true` deletes the script and the Durable Object namespaces it implements (their data) | scripts/methods/delete |
| Tokens | user tokens: `GET /user/tokens/verify`; account-owned tokens (`cfat_`): `GET /accounts/{a}/tokens/verify`; accounts: `GET /accounts` | https://developers.cloudflare.com/fundamentals/api/get-started/account-owned-tokens/ |
| Permissions | "Workers Scripts Edit" (API pages: "Workers Scripts Write") covers upload, secrets, schedules, workers.dev and delete; "Account Settings Read" to list accounts (whether `GET /accounts` needs it is **unverified**); no separate Durable Objects permission (inferred); whether binding an existing R2 bucket needs "Workers R2 Storage Read" is **unverified** | https://developers.cloudflare.com/fundamentals/api/reference/permissions/ |
| Pre-filled token page | `https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys=<url-encoded JSON>&accountId=*&zoneId=all&name=<name>`, keys such as `{"key":"workers_scripts","type":"edit"}`; unknown keys are dropped silently | https://developers.cloudflare.com/fundamentals/api/how-to/account-owned-token-template |
| Outbound fetch | no set time limit per subrequest (the relay sets its own 60 s with `AbortController`); an R2 object body is a `ReadableStream` usable as a request body | workers/platform/limits/, https://developers.cloudflare.com/workers/runtime-apis/request/ |
| Crypto | `crypto.subtle` HMAC sign/verify, AES-GCM, `crypto.getRandomValues` | https://developers.cloudflare.com/workers/runtime-apis/web-crypto/ |

Consequences: everything the relay does runs inside one Durable Object (`PostaRelay`, one object named `posta`), woken by a Cron Trigger every minute and by its own alarm at the next due time. Durable Objects, not KV (no atomic operations, eventual consistency: two runs could both see a plan as free) and not D1 (a conditional `UPDATE` is atomic, but nothing stops a run that lost its place from sending; the object's output gate holds a fetch until the write before it is confirmed, so a stale instance whose "sending" write fails can't send). A run sends at most 40 subrequests (`RUN_BUDGET`) and continues in the next invocation; a step is one subrequest (a polling step one per attempt). The 10 ms CPU limit applies to the Worker's own `fetch` and `scheduled` handlers, which only forward to the object; the work happens in the object, whose free-plan CPU limit is unverified (a run decrypts a few kilobytes and builds JSON).

### What is relayed (0.19)

Decided when a post is handed over (compiling can refuse, and `relay_note` keeps the reason), and shown for a saved post in the composer (`relay_route`). Recurring posts are not relayed. A post is handed over at a sync when it is at least 3 minutes away.

| Platform | Relayed | Not relayed (why; shown as "This one needs your computer on: …") |
|---|---|---|
| X | Text posts and threads of text posts | Pictures and video (uploads are not in the plan compiler yet; video needs chunked uploads beyond the subrequest budget) |
| Bluesky | Text posts with links and hashtags, and threads of them | Mentions (`@handle` facets need a lookup at send time), pictures |
| Mastodon | Threads of text posts | Single posts are not relayed: Mastodon holds them itself (`scheduled_at`, below). Media |
| LinkedIn | None in 0.19 | Not in the compiler yet: a post with a link gets its preview card from a fetch of the page at send time (`link_card`), and media uploads are three-step; a plan would need both. LinkedIn gives refresh tokens only to approved apps, so a relayed post must also fall inside the 60-day sign-in |
| Threads | None in 0.19 | Not in the compiler yet: a container, a status wait and `threads_publish` fit the plan language (a polling step), but it is not written and tested; pictures need a public address |
| Facebook Pages | Not needed: Facebook holds the post (`sendFrom: platform`, as before) | Stories and AI-labelled posts stay on this computer, as before |
| Instagram (both sign-ins) | None | Every post has media Instagram fetches from a web address, then a status wait and `media_publish`; not in the compiler yet |
| TikTok | None | Video uploads are chunked (`FILE_UPLOAD`) or need a verified domain (`PULL_FROM_URL`); photo posts need the domain too |

Mastodon platform-held scheduling: `Mastodon::platform_scheduling()` is `{minLeadMinutes: 6, maxLeadMinutes: 365 days}` (Mastodon refuses `scheduled_at` less than 5 minutes ahead). A single scheduled post is sent at hand-off with `scheduled_at` (media uploaded then); `POST /api/v1/statuses` answers a `ScheduledStatus`; the post stays `scheduled` with `sendFrom: platform` (release id = the scheduled status id, no address yet) and shows as published at its time, as Facebook's. Threads stay on this computer or go to the relay.

### The plan language (`posta-plan`, version 1)

The core compiles one scheduled post and its thread on one channel into a plan; the Worker interprets it and knows nothing about platforms. JSON:

- `{v: 1, planId, channelId, publishAt, lateUntil, auth, segments: [Segment], secrets: {name: string}}`. `secrets` holds only the values the steps name. `lateUntil`: after it nothing is sent (`late`).
- `auth`: `{kind: "static"}` or `{kind: "lease", refresh: Request, map: {accessToken, refreshToken, expiresIn}}` (JSON pointers into the token answer; a channel whose refresh token rotates, see "Sign-ins at the relay").
- `Segment {postId, delayMinutes, steps: [Step], release: {id: Template, url: Template, meta: JsonTemplate}}`: one per post of the thread, in order. Segment `i > 0` starts `delayMinutes` after segment `i - 1` was published.
- `Step {name, effect: "safe" | "publish" | "publish_dedup", request: Request, accept?: [status], extract?: {var: JSON pointer}, doneIf?: {status}, poll?: {until: {pointer, in: [value]}, failIf?: {pointer, in}, attempts (≤ 10), waitSeconds (≤ 30)}, classify?: [{status?, contains?, as: "retry" | "bad" | "unclear" | "disconnect" | "refresh"}]}`.
- `Request {method, url: Template, headers: [[name, Template]], body: Body}`; `Body` = `{kind: "none"}` | `{kind: "json", value: JsonTemplate}` | `{kind: "form", fields: [[name, Template]]}` | `{kind: "media", index}` (an object of the R2 bucket bound to the relay, streamed) | `{kind: "multipart", parts: [{name, value: Template} | {name, media: index, filename}]}`. `media` items are `{key, mime}` in the plan (no compiler emits media in 0.19; the interpreter and its tests support it).
- `Template`: text with `{{name}}` placeholders: `secret.<name>`, `auth.accessToken` (and `auth.refreshToken` in the lease's refresh request), `v.<var>` (a value extracted earlier in this segment), `s<i>.<var>` (a value extracted in segment `i`), `postId`, `now` (RFC 3339 with milliseconds). `Step.optional` (safe steps only): any failure goes on to the next step (Bluesky's look-up of an earlier record). In a JSON template a string that is exactly one placeholder is replaced by the value with its type; other strings are filled in as text. An unknown placeholder fails the segment before its request is sent.
- Results per segment: `{postId, state: "published" | "failed" | "unknown" | "late" | "not_sent", release?, error?, at}`.

Execution of a step (the rules of `providers/http.rs`): 2xx (or a listed `accept`) is success; `doneIf` ends the segment with that answer as the release (Bluesky's `getRecord` finding the record of an earlier attempt). For `publish` and `publish_dedup`: any 5xx, any thrown fetch (connection or timeout: the relay can't tell whether the body went out), an unparseable 2xx, and a `classify` match `unclear` are **unknown**: the plan stops, the segment is `unknown`, nothing is sent again. 429 or a rate-limit text: `publish` fails the segment ("nothing was published"); `publish_dedup` is tried again at the next run, three runs at most. 401 or `refresh`: with a lease, one refresh and the step again; otherwise failed (reconnect). Other 4xx: failed with the platform's message. For `safe`: 5xx, 429 and thrown fetches wait for the next run (three runs at most), other failures fail the segment. Polling: `until` matched is success, `failIf` matched fails, out of attempts is `unknown` when a creating step came before it in the segment, else failed.

### Who holds a post

A post (with its thread on that channel) is owned by exactly one executor: `posts.handed_off` is 0 for this computer, 1 for the platform, 2 for the relay; `posts.relay_state` says how far a hand-over is.

```
this computer (handed_off 0)
  │ sync: compiled; compare-and-set handed_off 0→2, relay_state = handing (status scheduled, claim_owner IS NULL)
  ▼
handing ── hold answered "held" ──► held ── results ──► published / failed / needs_review (unknown) / this computer, late
  │  unclear answer: stays handing; the next sync sends the same plan again (idempotent by planId)
  └─ "refused": back to this computer, relay_note says why
held ── edit, delete, move, disable or remove the channel, remove relay: take ──► taking
taking ── "returned" or "unknown_post" ──► this computer (handed_off 0, send_from this_computer)
       ├─ "started" / "finished": back to held, the change is refused ("has started sending this post")
       └─ unreachable or unclear: back to held (still the relay's), the change is refused ("couldn't reach it")
held, missing from the relay's states at a sync ──► this computer if its time has not come, else needs_review
```

`take` of a plan the relay does not hold (never arrived, or already returned) writes a tombstone `gone:<planId>` (kept 7 days); a `hold` of that id later (a resend from an older answer) is refused "taken back", so a post that came back here can't also be held there. Hand-over, resend and take run under the relay lock (in-process and a file lock, so the app and `posta daemon` don't interleave); a channel's refresh lock is always taken before the relay lock.

At the relay (one record per plan): `held` → `running` (one invocation) → `waiting` (between segments, or a step to try at the next run) → `done` | `failed` | `unknown` | `late`. `take` succeeds only for `held`, or `waiting` with nothing creating sent, and deletes the record and its secrets. Results stay until the desktop acknowledges them (`ack`).

### Publish at most once, with two executors

Worker tests: `crates/posta-core/relay/test/` (run by `pnpm test` in `apps/desktop`). Rust: `crates/posta-core/tests/relay.rs` (wiremock as Cloudflare, as the relay and as platforms) and `tests/relay_e2e.rs` (the real Worker code under Node with fake storage, against wiremock platforms; skipped with a note when `node` is missing).

- **One owner.** The local scheduler only claims `handed_off = 0`; handing over is a compare-and-set from 0 under `status = 'scheduled' AND claim_owner IS NULL`, written before the hold request is sent. [`a_post_being_sent_here_is_never_handed_over`, `a_handed_post_is_never_sent_here_even_when_its_time_passes`]
- **Unclear hand-over stays the relay's.** No answer, a 5xx or a bad reply signature on `hold` keeps `handing`; the next sync sends the same plan again and the relay keeps one copy. [`an_unclear_hold_is_sent_again_and_held_once`; Worker `hold is idempotent by planId`]
- **Take-back is atomic at the relay.** `take` and a run both enter the plan in the object's in-memory set synchronously before any `await`, so a run and a take of the same plan can't interleave; a running plan, or one with a creating step sent, answers `started`. [Worker `take racing a run: exactly one wins`; Rust `an_edit_is_refused_when_the_relay_started_it`]
- **Edits need the relay.** Editing, moving or deleting a held post takes it back first; when the relay can't be reached the change is refused. [`editing_a_relayed_post_takes_it_back_first`, `an_edit_is_refused_when_the_relay_is_unreachable`]
- **Claim before the first creating step; progress after every step.** A run marks the plan `running` with its instance id and writes each step as `sending` before the request and `done` with its values after it. [Worker `progress is written before and after each step`]
- **No re-send after an unclear answer.** 5xx, thrown fetch, unparseable 2xx or `unclear` on a creating step: `unknown`. [Worker `5xx on a creating step is unknown and never sent again`, `a thrown fetch on a creating step is unknown`]
- **Crash between steps.** A `running` plan whose instance is gone (the object restarted) whose last step is `sending` and creating becomes `unknown`; a `sending` safe step is sent again; otherwise the run resumes after the last `done` step. [Worker `crash between steps resumes`, `crash during a creating step is unknown`]
- **Cron twice or late.** Two runs at once: the in-memory set lets one run a plan. A run after `lateUntil` (the post's time plus the late window) sends nothing and reports `late`; the desktop puts the post in the late list. [Worker `double cron sends once`, `late cron sends nothing`]
- **Replayed or forged requests.** Every desktop request carries `X-Posta-Time`, `X-Posta-Nonce`, `X-Posta-Signature` = hex HMAC-SHA256(auth key, `method\npath\nsha256hex(body)\ntime\nnonce`), checked with `crypto.subtle.verify`; more than 300 s off or a nonce already seen (kept 600 s) is refused with 401 and nothing done. Answers carry `X-Posta-Reply` = HMAC(`reply\nnonce\nsha256hex(body)`), checked by the desktop, which treats a bad one as no answer. [Worker `replayed request is refused`, `wrong signature is refused`; Rust `a_reply_with_a_wrong_signature_is_no_answer`]
- **Reconciling.** At start and every minute while the scheduler runs, `relay_sync` pulls results (published with the platform's id and address, failed, unknown → `needs_review`, late → back to this computer's late list), acknowledges them after saving, and sends `handing` plans again. A held post whose time passed shows "At your relay, not confirmed yet" until the relay answers; it is never sent here. The existing "needs review" flow and find-on-platform matching apply to unknowns. [`results_come_back_after_the_computer_was_off`, `an_unknown_result_needs_review`, `a_late_result_comes_back_to_this_computer`]
- **Too close to hand over.** A post due within 3 minutes is not handed over (its note says so) and stays here. [`a_post_due_within_minutes_stays_here_with_a_reason`]
- **Nothing without a relay.** No relay set up, or "Use the relay when possible" off: nothing is handed over. [`nothing_happens_without_a_relay_or_with_auto_off`]
- **End to end.** The Rust plan, run by the real Worker code under Node (fake storage, the cron called twice), against stand-in platforms, results and renewed X tokens back in the database; and an edit taking a post back from the real Worker. [`relay_e2e.rs`: `a_thread_goes_out_from_the_real_worker_and_its_results_come_home`, `editing_takes_the_post_back_from_the_real_worker`]

### Sign-ins at the relay

- A plan carries only the values its steps use: an access token, Bluesky's identifier and app password (the relay signs in with `createSession` itself, which does not end the app's sessions), and for a lease the refresh request's client values. Never the whole channel record.
- Platforms whose access token outlives the post's time (Mastodon; Bluesky signs in with its app password): static; a post whose token runs out before its time plus a day is not relayed now (reason shown) and is handed over once the token was renewed here.
- Rotating refresh tokens (X): the refresh token is used by exactly one side, the **lease** holder (`relay_leases`: `owner` `desktop` | `relay`, `gen`). Handing over an X plan gives the relay the lease: the desktop writes `owner = relay, gen + 1` before sending, and from then on never refreshes that channel itself. The relay refreshes when its access token expires within 5 minutes and keeps the new set encrypted; results carry it back and the desktop saves it (still `owner = relay`). When the desktop needs a refresh (`refreshed_secrets`), it first takes the channel's plans back and then the lease (`/v1/lease/take`, refused while a plan of the channel is running); if the relay can't be reached the refresh is refused (retried later). `lease/take` marks the lease taken and returns the tokens, and a repeated take returns the same tokens, so a lost answer loses nothing; the relay deletes the lease only when the desktop acknowledges it (`ack` with `takenLeases`). A hold with the same generation as a taken lease, or a lower one, is refused "stale lease". With no relayed plans left for the channel, sync takes the lease back. A plan whose lease is missing or taken fails with nothing sent (`lease_back`) and comes back here. TikTok also rotates, but is not relayed. [`the_refresh_token_is_used_by_one_side_only`, `a_lease_with_nothing_left_to_send_comes_back`; Worker `refresh under lease`, `lease take refused while running; a plan without its lease sends nothing`]

### What is stored in the Cloudflare account, and the threat model

- Stored: the Worker `posta-relay` (code from this repository), its Durable Object data (held plans: post text, requests, and only the secrets named above, all encrypted with AES-256-GCM; X leases, encrypted; results until acknowledged; nonces for 10 minutes; the last run's time and today's counts), one Cron Trigger, two secrets (`POSTA_RELAY_AUTH_KEY` to check requests, `POSTA_RELAY_DATA_KEY` for encryption at rest; 32 random bytes each, made by Posta and also kept in the keychain), and `POSTA_RELAY_VERSION` as plain text.
- The Cloudflare token is kept only in the keychain, used for verify, deploy, update, remove and status, never sent to the relay, never shown, never in MCP or CLI output.
- The relay answers only `POST /v1/*` with a valid signature and a plain 404 otherwise: no listing, no CORS headers, nothing on `GET`. Platform answers are scrubbed of token-like fields before they are stored.
- Threats considered: someone who learns the relay's address (401s); a replayed or altered request (time window, nonce, signature over the body); a lost reply (the unclear states above); the computer coming back while the relay runs a plan (take answers `started`); the cron twice or late; the object restarted mid-plan. Not protected: anyone with access to the Cloudflare account, or Cloudflare itself, can read the Worker's secrets and so the held posts and sign-ins (said in Settings and on the privacy page).

### Interfaces

- Core (`Posta`): `relay_status() -> RelayStatus` (no network: set up, version deployed and carried, update available, account name, bound bucket, last contact, last problem, posts held, next post, daily request estimate), `relay::setup_guide() -> SetupGuide` (privacy text, steps, `tokenUrl`, permissions, free-plan note), `relay_connect(token, account_id?) -> RelayStatus` (verifies the token, finds the account (several: refused with their names, choose one), finds or makes the workers.dev subdomain, keeps existing keys or makes new ones, uploads, sets the cron and the workers.dev address, saves the token in the keychain, runs the self-test), `relay_update() -> RelayStatus` (same keys, same storage), `relay_remove()` (brings results home, takes back every held post and every lease, then deletes with `force=true`; refused with "still sending N post(s)" while one has started, and nothing is deleted when the relay can't be reached), `relay_check() -> RelayCheck` (signed ping, the self-test, then a sync), `relay_sync() -> SyncReport`, `relay_auto()` / `set_relay_auto(bool)` ("Use the relay when possible", default on), `relay_route(post_id) -> (SendFrom, reason?)`, `relay_take_back(post_id)`.
- Self-test: a plan whose one step has method `NOOP` (the interpreter answers it without a request) is held, run with `/v1/run`, read from `/v1/results` as `done`, and acknowledged; tried four times over about 14 s while a new workers.dev address comes up.
- Desktop commands: `relay_status`, `relay_setup_guide`, `relay_connect {token, accountId?}`, `relay_update`, `relay_check`, `relay_remove`, `set_relay_auto {on}`, `relay_route {id} -> {sendFrom, reason?}`. CLI: `posta relay status | guide | setup --token-from-stdin [--account] | check | update | remove --yes | auto on|off | route <post>`; the token is read from stdin or `POSTA_CLOUDFLARE_TOKEN`, never a flag. MCP: `relay_status`, `relay_setup_guide`, `relay_check` (no confirmation), `relay_update` and `relay_remove` (always confirmed). No MCP tool takes the Cloudflare token: the person pastes it into the app or the CLI.
- `Post.sendFrom` gains `relay`; `Post.relayState` (`handing` | `held` | `taking`) and `Post.relayNote` are added (absent otherwise).
- Migration `relay` (appended): `posts.relay_state`, `posts.relay_plan`, `posts.relay_handed_at`, `posts.relay_note`, index `posts_relay_plan`, table `relay_leases(channel_id, owner, gen, updated_at)`.
- Settings kept: `relay.auto`, `relay.last_contact`, `relay.last_problem`, `relay.deployed` (version, account name, bucket, time). Keychain: `relay` (`url`, `authKey`, `dataKey`) and `relay-cloudflare` (`token`, `accountId`, `api`).
- Tests of the deploy client (a fake Cloudflare on wiremock, never the real API): `relay_cloudflare.rs`: `setting_up_deploys_the_worker_and_tests_it` (metadata, bindings, DO migration, cron, workers.dev, token only in the keychain and never sent to the relay), `a_bad_token_is_refused_with_a_clear_message`, `a_token_for_several_accounts_needs_a_choice`, `updating_keeps_the_keys_and_the_storage`, `removing_takes_the_posts_back_then_deletes_it`, `the_token_link_asks_for_exactly_these_permissions`.

Not verified, because nothing was deployed: every call against the real Cloudflare API (shapes are from the documentation, checked only against stand-ins), the Worker under `workerd` (it is tested under Node with fake storage, fetch and R2), the object's free-plan CPU limit, whether binding R2 needs an R2 permission, and every platform request (stand-ins only, as for the rest of Posta).
