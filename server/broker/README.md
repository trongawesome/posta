# Posta sign-in broker

The server side of "Connect with Posta": channels signed in with Posta's own Meta, TikTok and LinkedIn apps instead of the person's own. Design: `docs/superpowers/specs/2026-12-18-connect-with-posta-broker-design.md`.

**Status: built and tested, not deployed.** Version 1 launches without it (`docs/PLAN.md`, "Launch order"). It is used only once Posta's own platform apps exist and have passed review.

## What it does

The app keeps a placeholder (`{{posta.secret}}`) where a Posta-app channel's secret would be, and sends every request carrying it here instead of to the platform. The broker checks the licence key, matches the request against `RULES` in `worker.ts` (sign-in, token refresh and revoke only; never an app token), puts the secret in, sends it on and returns the platform's answer with any copy of the secret removed. It stores no tokens and logs no bodies; licence keys are stored as SHA-256 hashes in KV.

## Test

```sh
node --test server/broker/test/*.test.mjs   # also run by `pnpm test` in apps/desktop and in CI
```

## Deploying (when Connect with Posta is taken up)

Not done yet; the `cf` syntax below is unverified, so check `cf --help` first.

1. Create the KV namespace named in `cloudflare.config.ts` (`posta-broker-licences`).
2. Set the secrets. The owner types each value at a hidden prompt; never paste them into a chat, a file or a command line: `ADMIN_TOKEN`, and for each platform app that exists, its ID and secret (`META_APP_ID`/`META_APP_SECRET`, `INSTAGRAM_…`, `THREADS_…`, `TIKTOK_CLIENT_KEY`/`TIKTOK_CLIENT_SECRET`, `LINKEDIN_CLIENT_ID`/`LINKEDIN_CLIENT_SECRET`). A platform without both answers "not set up for this platform yet".
3. `cf deploy .` from this folder, after the owner says so (it is a public address).
4. Check `GET https://posta.undivided.app/broker/health`.
5. Make keys with `POST /broker/admin/licences` (`{"action":"create","kind":"reviewer"|"test"|"paid"}`, `Authorization: Bearer <ADMIN_TOKEN>`).
6. In the app, Posta's public app fields go in `posta_app_fields` (`crates/posta-core/src/broker.rs`); until they are built in, `POSTA_APP_<NAME>` holds them as JSON.
