# Connect with Posta: the sign-in broker

Written 2026-12-18. Status: built and tested, not deployed. The owner asked for the work to go ahead and left the technical calls to Claude; calls marked *(Claude's call)* are open to correction. Later the same day the owner decided version 1 launches with people's own developer apps only, and no payment for now (`docs/PLAN.md`, "Launch order"): this waits until Connect with Posta is taken up.

## Why

The paid service's first part (`docs/FREE-AND-PAID.md`, `docs/PLAN.md` §6, "Launching with the paid service ready"): a paying user clicks Connect, signs in, and never creates a developer app. That needs Posta's own reviewed apps on Meta, TikTok and LinkedIn, and their app secrets must never ship inside the desktop app. Meta's and TikTok's reviewers test this flow, so it must exist before the reviews are submitted.

## Goals

- A channel can be connected with Posta's app instead of the person's own, for Facebook Pages, Instagram (both sign-ins), Threads, TikTok and LinkedIn.
- The app secret stays on Posta's server. Every request that needs it (code swap, token refresh, Meta's long-lived token swap, revoke) goes through the broker.
- Only people with a valid licence can use it; reviewers get a free licence.
- The free route (own developer app) keeps working unchanged.

## Non-goals

- Cloud send and the media relay (the other paid parts). The broker is built so cloud send can reuse its secrets later.
- Payment of any kind. Licence keys are made by hand (admin route); whether they become free invite keys or go away is open (`docs/PLAN.md`).
- X: stays on the person's own key (`docs/PRICING.md`, plan C).

## Anti-goals

- The broker must not hold or log anyone's tokens. It forwards and forgets. Local-first stays true: tokens live on the person's computer.
- The broker must not become a way to use Posta's app secret for anything but the user's own sign-in. Above all it must never mint an app access token (Meta `grant_type=client_credentials`), which would give the caller full control of Posta's app.

## Approaches considered

1. **Placeholder and forward** *(chosen, Claude's call)*. A Posta-app channel stores Posta's public app ID and a placeholder (`{{posta.secret}}`) in place of the secret. The app's HTTP client spots any request that contains the placeholder (query, form or multipart body, or a Basic `Authorization` header) and sends it to the broker instead: method, URL, headers and body, plus the licence key. The broker checks the request against a strict rule table, puts the real secret in, sends it to the platform, and returns the platform's status and body unchanged. One change in the core's HTTP client; no provider code changes, because every secret use site already goes through `HttpClient`.
2. **One broker endpoint per operation** (`/exchange/{platform}`, `/refresh/{platform}`). Tighter on the server, but each provider's sign-in code gets a second path, and Meta, Instagram, Threads and TikTok each send the secret differently (GET query, POST form, multipart, Basic auth). Several times the code and the tests.
3. **Broker holds the tokens** (the app gets a handle; the broker refreshes and serves access tokens). Needed for cloud send anyway, but it puts every user's sign-ins on Posta's server for a feature that doesn't need them, against the anti-goal above.

## Design

### Desktop app (posta-core)

- `AppCredentials` for a Posta-app channel: `client_id` = Posta's app ID for that platform, `client_secret` = the literal `{{posta.secret}}`, plus `posta_app = true`. The app IDs come from a built-in table (public values; the IDs are not secret).
- `HttpClient::send*`: build the `reqwest::Request`; if a broker is configured and the request contains the placeholder, send `POST {broker}/forward` instead (JSON: `method`, `url`, `headers` [only `content-type`, `accept`, `authorization`], `body` base64, `licence`). Map the broker's response back to the platform's status and body, so the existing error handling sees what the platform said. Broker-level failures (licence refused, rule refused, broker unreachable) become clear `ProviderError`s with a sentence for the person.
- Licence key: one secret in the OS keychain (same store as other secrets), set in Settings and with `posta licence set`.
- `begin_connect` gains "use Posta's app": the redirect is always the Posta sign-in page (`https://posta.undivided.app/oauth/`), as today.
- Broker address: `https://posta.undivided.app/broker` by default, overridable (`POSTA_BROKER_URL`) for tests.

### The broker (Cloudflare Worker)

- Its own Worker, `posta-broker`, routed at `posta.undivided.app/broker/*` *(Claude's call: separate from the static site so a site deploy never touches secrets)*. TypeScript, built like the relay (`node build.mjs`, no bundler), tested with Node's test runner and the relay's fake-fetch style.
- Secrets as Worker secrets: one per platform app (`META_APP_SECRET`, `INSTAGRAM_APP_SECRET`, `THREADS_APP_SECRET`, `TIKTOK_CLIENT_SECRET`, `LINKEDIN_CLIENT_SECRET`), and an admin token.
- Licences in a KV namespace: key = SHA-256 of the licence, value = `{ status: active|revoked, kind: paid|reviewer|test, note, created }`. Only hashes are stored.
- `POST /broker/forward`: check licence → match the rule table → substitute → `fetch` → return `{ status, body, contentType }`. No logging of bodies or tokens; counters only (per-licence request count per day, for abuse limits).
- `POST /broker/admin/licences` (admin token): create or revoke a key, by hand.

### The rule table (the security boundary)

Each rule: platform, method, exact URL (scheme, host, path; no other hosts), where the placeholder may appear, and the allowed `grant_type` values. Requests that don't match exactly are refused. `redirect_uri`, when present, must equal Posta's sign-in page.

| Platform | Endpoint | Allowed |
|---|---|---|
| Meta (Facebook, Instagram via Facebook) | `GET graph.facebook.com/v*/oauth/access_token` | code swap (no `grant_type`, has `code`), `fb_exchange_token` |
| Instagram Login | `POST api.instagram.com/oauth/access_token`; `GET graph.instagram.com/access_token` | `authorization_code`; `ig_exchange_token` |
| Threads | `POST graph.threads.net/oauth/access_token`; `GET graph.threads.net/access_token` | `authorization_code`; `th_exchange_token` |
| TikTok | `POST open.tiktokapis.com/v2/oauth/token/`; `POST .../v2/oauth/revoke/` | `authorization_code`, `refresh_token`; revoke |
| LinkedIn | `POST www.linkedin.com/oauth/v2/accessToken` | `authorization_code`, `refresh_token` |

`client_credentials` and any grant not listed is refused for every platform. Exact paths and API versions are taken from the providers' code when building, not from this table.

### Errors the person sees

- No licence / licence refused: "Connect with Posta needs an active licence. Add yours in Settings." The channel is not disconnected.
- Broker unreachable: treated like a network error (retry), never as a disconnect.
- Platform refusal: unchanged from today (the broker returns the platform's own answer).

## Testing

- Worker: rule table (every allowed shape passes; `client_credentials`, other hosts, wrong `redirect_uri`, placeholder in a disallowed spot are refused), licence checks, substitution in query, form, multipart and Basic auth, no secret ever returned in a response body that echoes the request.
- Core: a request with the placeholder goes to the broker and nowhere else; one without goes to the platform; the mapped response feeds the existing classifiers. Uses the existing stand-in server tests (`crates/posta-core/tests/common`).
- End to end: the existing OAuth stand-in (`mock_oauth`) through a local broker.

## Left to the builder

- Exact KV and Worker names, admin endpoint shape, rate-limit numbers (start generous: 1,000 forwards per licence per day).
- Settings UI wording (follow `docs/DESIGN.md` and `ux-copy`); a "Use Posta's app" choice in the Connect dialog, shown only with a licence set.

## Later (after the business exists)

Reviewer pack and privacy policy naming the operator. Payment, if ever, after that.
