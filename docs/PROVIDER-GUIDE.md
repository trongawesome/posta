# Adding a platform to Posta

This guide is enough to add one platform ("provider") to Posta without reading the rest of the code. A provider is **one new file** in `crates/posta-core/src/providers/`, **one test file** in `crates/posta-core/tests/`, and **one line** in shared code (the registry list). Nothing else changes: the scheduler, the desktop app, the CLI and the MCP server pick it up from what the provider declares.

Worked example: `crates/posta-core/src/providers/mock_oauth.rs` (a fictional platform that uses every feature) and its tests `tests/oauth_connect.rs` and `tests/mock_oauth.rs`. Simpler real examples: `bluesky.rs` (sign-in with fields), `mastodon.rs`.

Before you start, read the platform's section in `docs/PLATFORM-RULES.md` (sign-in redirect rules, media rules, scheduling) and the matching Postiz provider in `reference/postiz-app/libraries/nestjs-libraries/src/integrations/social/` (it shows the API calls, error texts and quirks that already work in production).

## 1. The file and the registration line

Create `crates/posta-core/src/providers/<id>.rs`:

```rust
use std::sync::Arc;
use async_trait::async_trait;
use super::http::{Effect, HttpClient, Classified};
use super::*;
use crate::types::*;

pub struct Example { http: HttpClient }

/// Called once at startup. Return None to stay off (for example a test-only provider).
pub fn register(env: &ProviderEnv) -> Option<Arc<dyn Provider>> {
    Some(Arc::new(Example { http: env.http.clone() }))
}

#[async_trait]
impl Provider for Example {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "example".into(),          // stable, lowercase; stored with every channel
            name: "Example".into(),        // shown to people
            fields: vec![/* see section 2 */],
            max_length: 500,
            supports_threads: true,
            supports_media: true,
            ..Default::default()
        }
    }
    // ...the methods you need, see section 3
}
```

Then add the module name to the one list in `crates/posta-core/src/providers/mod.rs`:

```rust
providers! { bluesky, mastodon, mock, mock_oauth, example, }
```

That macro declares the module, calls its `register` and lists it in `providers::BUILTIN_MODULES`. The order of the list is the order platforms are shown in. The registry test (`tests/additions.rs`) reads `BUILTIN_MODULES`, so it needs no edit: it expects every module to register, with an id equal to the module name with `-` for `_`, and only `mock*` providers to be hidden unless `POSTA_ENABLE_MOCK=1`. Keep `register` unconditional: a platform that can't work yet should still be listed and say why (see the sign-in page below), not disappear.

## 2. How people connect an account

### Fields (app passwords, instance tokens)

List what to ask in `info().fields` and implement `connect`:

```rust
fields: vec![
    FieldSpec::new("identifier", "Handle", FieldKind::Text, Some("you.example.com")),
    FieldSpec::new("password", "App password", FieldKind::Password, None),
    FieldSpec::new("service", "Server", FieldKind::Text, None)
        .with_default("https://example.com").optional(),
],

async fn connect(&self, fields: &Fields) -> Result<Connected, ProviderError> { ... }
```

`with_default` fills an empty field before `connect` is called and tells the app what to prefill. `connect` returns `Connected { account: AccountDetails { external_id, name, username, avatar_url }, secrets }`. `secrets` is a JSON map saved in the OS keychain and handed back to every later call. `external_id` identifies the platform account: connecting the same account again updates the existing channel (this is how "reconnect" works).

### Browser sign-in (OAuth)

Return an `OAuthSpec` from `oauth()`. Core then runs the whole flow: it asks for the app credentials (client id, optional secret) from `info().fields`, saves them per platform so a second account doesn't ask again, opens a listener on 127.0.0.1, builds the sign-in address with `state` and PKCE, checks `state` on the way back, exchanges the code, and stores the tokens.

```rust
fn info(&self) -> ProviderInfo {
    ProviderInfo {
        fields: vec![
            FieldSpec::new("client_id", "Client ID", FieldKind::Text, None),
            FieldSpec::new("client_secret", "Client secret", FieldKind::Password, None),
        ],
        ..
    }
}

fn oauth(&self) -> Option<OAuthSpec> {
    Some(OAuthSpec::new(
        "https://example.com/oauth/authorize",
        "https://api.example.com/oauth/token",
        &["read", "write", "offline.access"],
        Pkce::S256,
        RedirectStyle::LoopbackFixed { host: "127.0.0.1".into(), port: 8723, path: "/callback".into() },
    ))
}

async fn oauth_connect(&self, ctx: &ProviderContext, app: &AppCredentials, tokens: TokenSet)
    -> Result<Connected, ProviderError>
{
    let me = /* GET the profile with tokens.access_token */;
    Ok(Connected { account: ..., secrets: tokens.into_secrets(ctx.now()) })
}
```

Pick the options from PLATFORM-RULES.md:

| Choice | Options |
|---|---|
| `Pkce` | `None`; `S256` (RFC 7636, base64url); `HexSha256` (TikTok: hex SHA-256 of the verifier) |
| `RedirectStyle` | `LoopbackFixed { host, port, path }`: the platform needs the exact address registered (X: `http://127.0.0.1:<port>/callback`). `LoopbackAny { host, path }`: any port is accepted (TikTok desktop apps). `RedirectStyle::sign_in_page()`: the platform requires HTTPS (LinkedIn, Facebook, Instagram, Threads). The platform redirects to Posta's sign-in page (`docs/bounce/`), which forwards the query to `http://127.0.0.1:<port>/callback`, where the port is the last `.`-separated part of `state`. Use this, not your own address: the core fills in the one configured address (see below). `Bounce { url, path }` with a non-empty `url` is for tests |
| Other `OAuthSpec` fields (public) | `scope_separator` (default space), `client_id_param` (default `client_id`; TikTok uses `client_key`), `token_auth` (`Body` or `Basic`, how the client secret is sent), `extra_auth_params` |

Defaults you can override when a platform is unusual: `authorize_url(spec, req)` (build the sign-in address yourself) and `exchange_code(ctx, spec, app, code, verifier, redirect_uri)`. The helpers in `crate::oauth` (`standard_authorize_url`, `exchange_code`, `refresh_tokens`, `refresh_secrets`, `TokenSet::from_json`) do the common form-encoded flow.

Posta's sign-in page is one setting for every platform that uses it: the value saved with `Posta::set_sign_in_page_url`, else `POSTA_OAUTH_BOUNCE_URL`, else `oauth::DEFAULT_SIGN_IN_PAGE_URL` (`https://posta.undivided.app/oauth/`). `Posta::providers()` puts it in `oauth.redirectUri`, which is the exact address people register. If the value that applies is explicitly empty, `oauth.redirectUri` is empty, `oauth.signInPageMissing` holds a sentence for the UI, and `begin_connect` returns `Error::SignInPageMissing` (code `sign_in_page_missing`). `LoopbackAny` shows the address with the wildcard port the platform expects (`http://127.0.0.1:*/callback/` for TikTok).

Stored token keys: `oauth::ACCESS_TOKEN` (`accessToken`), `oauth::REFRESH_TOKEN` (`refreshToken`), `oauth::EXPIRES_AT` (unix seconds), and `app` (the app credentials, so refresh works later). Read the token with `oauth::access_token(secrets)?`.

### Choosing accounts (Pages, organizations, business accounts)

When one sign-in can manage several accounts (Facebook Pages, LinkedIn organizations), return `true` from `needs_account_selection()`, list them in `list_accounts(ctx, secrets)` and turn the chosen one into a channel in `select_account(ctx, secrets, account_id)` (add the page id and page token to the secrets). Core asks the person between sign-in and channel creation: `finish_connect` returns `ChooseAccount { sessionId, accounts }`, then `choose_accounts(sessionId, ids)` creates one channel per id.

## 3. The `Provider` trait

Only `info` is required. Everything else has a default that is right for a simple platform.

| Method | What it's for | Default |
|---|---|---|
| `info()` | id, name, connection fields, character limit, threads, media | required |
| `max_concurrent()` | posts sent to this platform at once | 1 |
| `editor()` | how the composer's HTML is turned into text (`Editor::Normal`, `Editor::Markdown`, `Editor::Html`); copy Postiz's `editor` value | `Normal` |
| `mention_format()` | how mentions are written (`MentionFormat::Handle` gives `@handle`) | none |
| `inline_images(settings)` | keep `<img>` in the text (articles) | false |
| `validate(post, is_reply)` | platform rules checked before a post is scheduled; return `Err("sentence")` | accept |
| `validate_with(ctx, post)` | the same, with a `ValidationContext`: the channel's stored data without credentials (`ctx.channel`), whether a bucket is set up (`ctx.has_media_host`), the thread's first-post settings (`ctx.root_settings`; replies have none of their own) and `ctx.is_reply`. The core calls this one | calls `validate` |
| `text_length(text)` | how the platform counts characters | UTF-16 units; X's weighted count for `x` |
| `max_length_for(ctx, post)` | the limit for this post (X: 4,000 with Premium); 0 for none | `info().max_length` |
| `length_hint(ctx, post, length)` | an extra sentence for the too-long message | none |
| `settings_fields()` | per-post settings the composer shows (privacy, title, board) | none |
| `tools()` / `run_tool(ctx, secrets, name, args)` | dynamic lists for settings (boards, playlists); a setting points at one with `options_tool` | none |
| `platform_scheduling()` | the platform can hold a post until its time (Facebook Pages `scheduled_publish_time`) | none |
| `needs_media_host()` | the platform fetches media by URL, so a storage bucket is needed | false |
| `needs_media_host_for(ctx, post)` | per post: this post needs a bucket (TikTok: photos yes, a video no) | post has media and `needs_media_host()` |
| `connect(fields)` | fields sign-in | error "connects through the browser" |
| `oauth()`, `authorize_url`, `exchange_code`, `oauth_connect` | browser sign-in | none |
| `needs_account_selection`, `list_accounts`, `select_account` | account choice | false / none |
| `refresh(secrets)` or `refresh_with(ctx, secrets)` | new tokens when the platform says the token expired | `Disconnected` |
| `publish(secrets, post)` or `publish_with(ctx, secrets, post)` | send a post | error |
| `comment(...)` or `comment_with(ctx, secrets, post, reply_to)` | send a thread reply | error |
| `check_status(ctx, secrets, pending)` / `finalize(ctx, secrets, pending)` | asynchronous publishing, see section 5 | error |

Implement the `_with` versions when you need the context (`ctx`): the HTTP client, the clock (`ctx.now()`), the post id, the scheduled time (`ctx.scheduled_for()`) and media hosting (`ctx.public_url`). The plain versions are kept for older providers; the `_with` defaults call them.

`OutgoingPost { post_id, content, media: Vec<MediaFile>, settings }`: `content` is already converted for your `editor()` (bold as Unicode letters, paragraphs as line breaks, entities decoded), the same way Postiz does it. Don't convert it again. `settings` is the post's settings object (keys from `settings_fields`). `ReplyTo { root, parent }` carries the `Release` of the thread's first and previous post.

Return `Release { id, url, meta }`. `meta` is free JSON stored with the post (Bluesky keeps `cid` there for replies).

## 4. HTTP and errors

Use `self.http` (or `ctx.http()`), never a bare `reqwest::Client`. It applies Postiz's retry and classification rules and the shared timeout:

```rust
let v: Value = self.http.send_json(Effect::Publish, classify, |c| {
    c.post(&url).bearer_auth(&token).json(&body)
}).await?;
```

- `Effect::Safe` for reads, sign-ins and uploads; `Effect::Publish` for the call that publishes. A timeout after a publish request was sent becomes `Unknown` (the post goes to "needs review" instead of being sent twice).
- The builder closure is called again on each retry. Rebuild multipart bodies inside it.
- `send` returns an `HttpResponse` with `status`, `body` and `headers`; `resp.header("x-restli-id")` reads one (LinkedIn's post id and upload `ETag`s come this way). Don't write a private copy of the retry loop to get at headers.
- Unclassified errors use the platform's own message, read by `http::platform_message` from a top-level `message`, `error_description`, `error` (text) or `detail`, or Meta's nested `error.error_user_msg` / `error.message`, or `error_message`. You don't need a classifier fallback just to surface a nested message.
- `classify(body, status) -> Option<Classified>` lets you map platform error texts, like Postiz's `handleErrors`: `Classified::RefreshToken(msg)` (token expired), `BadBody(msg)` (the post is wrong: fail with this message), `Retry(msg)` (try again later), `Disconnect(msg)` (access revoked: the channel needs reconnecting). Use `no_classifier` when the defaults are enough: 401 is `RefreshToken`, 429/rate-limit text and unclassified 500s are retried, anything else is `BadBody` with the platform's message.

What each `ProviderError` does in the scheduler:

| Error | Result |
|---|---|
| `RefreshToken` | refresh once (only one refresh per channel at a time; rotated refresh tokens are saved), then retry the call |
| `Retryable(msg)` | retry with backoff, up to 3 attempts |
| `BadBody(msg)` | post fails with `msg` (write it as a sentence a person can act on) |
| `Disconnected(msg)` | post fails, channel marked "needs reconnect" |
| `Unknown(msg)` | post goes to "needs review" (it may have been published) |
| `MediaHostRequired(msg)` | post fails: "connect a storage bucket" |

## 5. Platforms that process posts (video, carousels)

When the platform answers "processing", return `PublishResult::Pending(json)` from `publish_with`. `json` is whatever you need later (container id, upload id); it is saved in the database, so polling survives a restart. The scheduler then calls `check_status(ctx, secrets, &json)`, first after 2 seconds, then after 3, 5, 8 and 13 seconds, then every 20 seconds, for up to 30 minutes of waiting (90 × 20 s; time the app was closed does not count); 5 failed checks in a row end in "needs review". If the platform says when to look again (X's `check_after_secs`), keep it in the data and return it from `pending_check_after(&json)`; the scheduler waits that long instead, between 1 second and 5 minutes. Don't make up a rate: without one, return `None` (the default) and the ramp is used:

- `PendingCheck::Pending(json)`: still processing (you may update the data).
- `PendingCheck::Ready(json)`: processing finished, now publish: the scheduler calls `finalize(ctx, secrets, &json)` (Instagram's `media_publish`).
- `PendingCheck::Completed(release)`: published.
- `PendingCheck::Failed(msg)`: the platform turned it down, or nothing of it can be there; the post fails.
- `Err(BadBody(..))`: the request was refused; the post fails too, except an upload whose last piece may have been sent (`upload_progress` says `may_exist`): it is asked about again and then needs review, because it may be public.

A post that was pending when the app quit is still `publishing` after a restart and polling resumes. It is never sent again.

## 6. Media: bytes or a public URL

- The platform takes an upload: read the file with `ctx.media_bytes(&m).await?` (or `tokio::fs::read(&m.path)`) and upload it. `m.mime`, `m.width`, `m.height`, `m.alt` are known.
- The platform fetches media from a URL (Instagram, Threads, TikTok photos, Pinterest): return `true` from `needs_media_host()` (or decide per post in `needs_media_host_for`, as TikTok does for photos) and call `ctx.public_url(&m).await?`. Core uploads the file to the person's S3-compatible bucket (Cloudflare R2, AWS S3) with the right `Content-Type` and returns a public URL, or a presigned URL valid for 15 minutes that serves the file directly (no redirects). The file is deleted once the post is published or has failed. With no bucket configured, posts that need one are refused when they are scheduled, with an error telling the person to connect a bucket.

## 7. Settings, validation and scheduling on the platform

```rust
fn settings_fields(&self) -> Vec<SettingField> {
    vec![
        SettingField::new("privacy", "Who can see it", SettingKind::Select)
            .required()
            .option("PUBLIC_TO_EVERYONE", "Everyone")
            .option("SELF_ONLY", "Only me"),
        SettingField::new("title", "Title", SettingKind::Text).max_length(100),
        SettingField::new("board", "Board", SettingKind::Select).options_tool("boards"),
    ]
}
```

Core checks required fields, select choices and lengths before a post is scheduled (drafts are not checked) and the composer shows the form from this list. Core also checks the post's length, for every provider, in one place (`providers::check_length`): `text_length` against `max_length_for`, so don't repeat it in `validate`. It then refuses a post that `needs_media_host_for` says needs a bucket when none is set up (`Error::MediaHostRequired`). `validate` / `validate_with` is for anything else (counts, combinations). It receives the converted text and the real settings; thread replies are checked with `ctx.is_reply` and the first post's settings in `ctx.root_settings`.

`platform_scheduling()` returns `PlatformScheduling { min_lead_minutes, max_lead_minutes }`. Posts far enough ahead are handed to the platform with `ctx.scheduled_for()` set (pass it as the platform's scheduled time) and shown as "sent from platform". Posts sooner than the minimum, thread posts, and posts whose hand-over time was missed while the computer was off are sent from this computer at their time.

## 8. Testing against a fake platform

Never call the real platform in tests. Start a local server with `wiremock`, point the provider at it (take the base URL in a constructor, as `MockOAuth::new(http, base)` does), and drive it through `Posta` on simulated time.

```rust
mod common;
use common::*;   // env(), t0(), MockClock helpers; common::platform has the OAuth fake

#[tokio::test]
async fn publishes() {
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(method("POST")).and(path("/api/posts"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "1"})))
        .mount(&server).await;
    // register Example::new(http, &server.uri()) in a ProviderRegistry,
    // open Posta with Posta::open_with(dir, PostaOptions { clock, secrets, registry, config }),
    // create a post, call posta.tick(), assert on status, release URL and the requests the server got.
}
```

What to cover (see `tests/mock_oauth.rs` for each):

- sign-in: fields or the full browser flow (the test plays the browser: read `code_challenge` and `state` from the sign-in address, then GET the redirect address with a code; `common::platform::Platform::browse` does this);
- publishing a post, a thread, and media (with a `FakeHost` media host if you need public URLs);
- the platform's error texts map to the right outcome (`BadBody` message, 401 → refresh → success, disconnect);
- token refresh with rotation;
- pending posts: polling, finalize, restart while pending;
- settings validation and `validate` limits;
- platform-side scheduling, if any.

Simulated time: `env.clock.advance(..)` then `posta.tick()`. Retries wait on a `RecordingSleeper`, so tests run instantly.

## 9. Checklist

- [ ] One file `providers/<id>.rs` with `pub fn register(env: &ProviderEnv)` that always registers, and `<id>` added to the `providers!` list (the registry test follows on its own).
- [ ] `info()`: id, name, fields, `max_length`, threads, media.
- [ ] Sign-in: `connect` or `oauth()` + `oauth_connect` (+ account selection if one sign-in has several accounts). Redirect style and PKCE match PLATFORM-RULES.md; HTTPS-only platforms use `RedirectStyle::sign_in_page()`.
- [ ] `refresh_with` if the platform's tokens expire.
- [ ] `publish_with` / `comment_with` through `self.http` with `Effect::Publish`, and a `classify` function for the platform's error texts.
- [ ] `editor()` and `mention_format()` copied from Postiz.
- [ ] Media: bytes, or `needs_media_host()` + `ctx.public_url`.
- [ ] `max_length` in `info()` (and `text_length` / `max_length_for` if the platform counts differently), `validate` and `settings_fields` for the platform's other rules.
- [ ] Pending publishing if the platform processes posts.
- [ ] `platform_scheduling` only if the platform really holds posts (today: Facebook Pages).
- [ ] Error messages are sentences a person can act on.
- [ ] It works for an AI agent and a script, not only in the app: a test through `posta-mcp` (`crates/posta-mcp/tests/stdio.rs`) and one through `posta` (`crates/posta-cli/tests/platform_settings.rs`) that see the platform's settings and their choices, check a post, schedule it, and change it. Both read `settings_fields` and `options_tool`, so most platforms need only the tests.
- [ ] One test file against a wiremock server; `cargo test -p posta-core`, `cargo clippy -p posta-core --all-targets -- -D warnings`, `cargo fmt --check -p posta-core` pass.
