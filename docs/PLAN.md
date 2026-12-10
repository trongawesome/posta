# Posta: local-first social scheduler in Rust

Updated 2026-12-10. Reference code: `reference/postiz-app` (Postiz, AGPL-3.0). Related: `docs/UI-RESEARCH.md`, `docs/rust-anything-plan.md`.

Items marked **(verify)** come from reading Postiz's code or from general knowledge of platform rules. They have not been tested against the live platforms and Phase 0 must confirm them.

## 1. Decisions made

| Topic | Decision |
|---|---|
| Name | Posta (working name) |
| Licence | AGPL-3.0, crediting Postiz. No Postiz name or logo |
| Approach | New architecture in Rust with Postiz as reference. Not a whole-app port |
| Desktop shell | Tauri 2: all logic in Rust, interface in HTML/CSS |
| Interface | New, clean, white, minimal. See `docs/UI-RESEARCH.md` |
| Priority platforms | Instagram, TikTok, X, LinkedIn, Facebook |
| Media for pull-by-URL platforms | User's own storage bucket on the free tier; Posta relay on paid |
| TikTok, free tier | Send to drafts, or post privately then switch to public by hand |
| TikTok, paid tier | Automatic public posting through Posta's reviewed app |
| Verification | Rust Anything for logic that must match Postiz exactly; recorded platform calls for providers; written specification plus failure tests for the scheduler |

## 2. What Postiz is today

| Fact | Detail |
|---|---|
| Size | 131,706 lines of TypeScript, 476 source files, **0 test files** |
| To self-host | 9 containers (Postgres, Redis, Temporal, a second Postgres, Elasticsearch, tooling), a public HTTPS domain, and a developer app per platform |
| Publishing core | One Temporal workflow per post: sleep until publish time, then a publish/confirm state machine with duplicate-avoidance rules |
| AI | Hard-coded to OpenAI |
| MCP | 26 tools, HTTP only, needs the full server |
| CLI / desktop | Not in the repo / none |

## 3. Architecture

```
┌──────────────── Desktop app (Tauri 2) ────────────────┐
│  UI: React + TipTap editor, calendar, media, channels  │
├────────────────────────────────────────────────────────┤
│  posta-core (Rust library, no UI dependency)           │
│   • SQLite database, about 12 tables                   │
│   • Scheduler: durable job table + timers              │
│   • Provider trait + one module per platform           │
│   • Media store, image processing, bucket upload       │
│   • Secrets in the OS keychain                         │
└───────┬───────────────┬──────────────────┬─────────────┘
        │               │                  │
   posta CLI      MCP server         posta daemon
                (stdio + local    (headless: tray service,
                    HTTP)          home server, or Posta cloud)
```

The core runs as a background service from day one, with or without the window. The same build runs in the tray on a laptop, headless on a user's own always-on machine, and on Posta's cloud.

| Postiz piece | Replacement |
|---|---|
| Postgres + Prisma (91 models) | SQLite |
| Temporal + Elasticsearch | Job table plus background service |
| Redis | In-memory state |
| R2 / nginx uploads | Local folder, plus user's bucket for public links |
| Auth, orgs, teams, Stripe | Removed (single user) |
| Env-var credentials | Guided setup screen, OS keychain |
| OpenAI-only AI | User's own assistant over MCP or CLI; optional key for in-app AI |

## 4. The five platforms

| Platform | Free, own keys | Paid, via Posta |
|---|---|---|
| X | User creates a developer app; X charges for API use (verify) | One-click connect |
| LinkedIn | User creates a developer app; personal profiles only | One-click; company pages once approved |
| Facebook Pages | User creates a Meta developer app; direct upload where possible (verify) | One-click connect |
| Instagram | Meta app plus own bucket for images; video may upload directly (verify) | One-click, relay for media |
| TikTok video | Drafts, or private then switch by hand (verify) | Automatic public posting |
| TikTok slideshow | Needs the user's own verified domain; effectively unavailable | Works through our verified relay domain |

Also shipped early because they need no developer app: Bluesky, Mastodon, Telegram, and similar paste-a-token platforms.

### Media that must be at a public address

Instagram images, Threads, and TikTok slideshows are fetched by the platform from a web address. The address is only needed for the moments of the fetch.

1. **User's own bucket** (chosen for free tier): upload, post, delete.
2. **Temporary tunnel from the laptop**: no setup if Meta accepts it. Test in Phase 0 (verify).
3. **Posta relay** (paid): file held for minutes, then deleted.

### TikTok on the paid tier

Supported: automatic public video, slideshows, visibility and comment/duet/stitch settings, branded-content disclosure, drafts, post status, analytics, cloud send.

Not possible even when paid (verify): attaching sounds from TikTok's library to videos, stories and LIVE, editing or deleting after posting, unlimited daily volume.

Requirements: pass TikTok's app review, build the composer to TikTok's posting-screen rules, verify the relay domain, manage the per-app daily user cap.

## 5. Posting while the computer is off

Something must be awake at post time. Four of the five platforms have no scheduling in their posting API (verify), so the app must call them at the moment of publishing.

| Option | Reliable | For non-technical users | Tier |
|---|---|---|---|
| Platform holds the post (Facebook; also YouTube, Mastodon, WordPress) | Yes | Yes | Free |
| Wake the computer from sleep | Partly; fails on closed lids, battery, shut-down machines | Yes | Free |
| Posta cloud send | Yes | Yes | Paid |
| User's own always-on device running `posta daemon` | Yes | No | Free |

In the app, every scheduled post shows where it will be sent from: this computer, the platform, or Posta cloud. On wake, a post a few minutes late goes out; anything later asks first.

## 6. The paid service

1. **Connect with Posta's approved apps**: no developer accounts.
2. **Media relay**: temporary public links.
3. **Cloud send**: posts go out with the laptop off.

For a non-technical user who wants these five platforms and cannot keep a machine on, the paid service covers nearly everything. The free app is strongest for technical users, machines that stay on, and the simpler platforms. Cloud send means post content and channel access sit on our server until publish time; the app must say so plainly.

Longest lead time in the plan: TikTok and Meta app reviews. Start them as soon as a composer exists to record.

## 7. What we will not build

- Comment and DM auto-replies (need a public address for incoming calls)
- Teams, approvals, public preview links, agencies, billing inside the app
- Video clipping and AI video rendering (rented GPU servers in Postiz)
- The built-in design editor (commercial component)
- Skool, Farcaster, MeWe, Moltbook integrations

## 8. How we make sure it works

Target: for the same post, Posta sends each platform the same requests Postiz would, and handles failures at least as safely. Identical unless a reason to differ is written down.

| Part | Should match Postiz? | How it is verified |
|---|---|---|
| Text conversion, character limits, mentions, link handling | Exactly | Rust Anything unit port: record the original functions, gate the Rust |
| What each platform is sent for a given post | Exactly | Record outgoing platform calls from real Postiz in Docker; Rust provider must send the same. Try Rust Anything's app recorder with effects capture first; build our own harness if it does not fit |
| Scheduler and failure handling | Same rules, new engine | Specification written from Postiz's current post workflow; simulated-time tests with injected crash, timeout, rate limit, expired sign-in, sleep and wake |
| Sign-in, media hosting, storage | Different on purpose | Live tests against real platforms |
| Everything, ongoing | n/a | Nightly run posting to private test accounts on all five platforms |

Fixed case set per platform: text only, one image, carousel, video, thread, first comment, each platform setting.

Known Postiz bugs we will not copy: the Dribbble token refresh that calls Pinterest; the workflow start that swallows every error and can leave posts queued forever.

After launch: watch Postiz's provider files for upstream fixes and port the relevant ones; opt-in failure reports without post content; a beta period per platform before it is marked stable.

## 9. Build order

| Phase | Scope | Done when |
|---|---|---|
| 0. Spikes | Install Rust. Tauri shell + SQLite + scheduler skeleton. Test accounts and developer apps on the five platforms. Local sign-in redirect on X, LinkedIn, Meta. Meta fetch from bucket and from tunnel. Instagram direct video upload. Unreviewed TikTok app in draft and private modes. Rust Anything effects recording against Postiz in Docker | Every (verify) in this document is resolved |
| 1. Core | Data model, scheduler with catch-up, provider trait, background service, paste-a-token platforms. Pure-logic units ported and gated with Rust Anything | Scheduler specification tests pass |
| 2. Interface | Calendar, composer with previews, channels with guided key setup, media library, settings | A post can be written, scheduled and published end to end |
| 3. Assistants | CLI and MCP server on the same core; one-click setup for Claude Code and Codex | An assistant can draft and schedule a week of posts |
| 4. Five platforms | X, LinkedIn, Facebook, Instagram (with bucket), TikTok (drafts and private) | Request parity cases and nightly live run pass for each |
| 5. Paid service | Connection broker, media relay, cloud send. Platform app reviews submitted during phase 2 | TikTok and Meta reviews passed |
| 6. Distribution | Auto-update, Apple notarisation, Windows code signing, Linux packages | Installable by a non-technical user on all three systems |

Phases 1 to 3 do not depend on any platform rule and can proceed while Phase 0 findings come in.

## 10. What the end user does

**Free**
1. Download and install. No account.
2. Add a channel: paste a token (simple platforms), or follow the in-app guide to create a developer app and paste two values (X, LinkedIn, Meta, TikTok).
3. For Instagram images, connect a storage bucket once.
4. Write a post, pick channels and a time. Keep the computer on or asleep at that time, or run the daemon on an always-on machine.
5. Optional: connect Claude Code or Codex and ask it to draft and schedule posts.

**Paid**: install, click Connect on each channel, sign in. Posts go out with the laptop closed, including public TikTok posts and slideshows.

## 11. Open questions

1. Positioning: local-first with cloud as an add-on, or desktop app with a cloud account by default and a fully local mode?
2. Pricing shape for the paid service.
3. Whether the temporary tunnel becomes the default free media route, if Phase 0 shows Meta accepts it.
