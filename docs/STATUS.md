# Where Posta stands

One page: what's built, what has been tested on real accounts, what has only been tested against stand-ins, and how Posta compares with Postiz. Updated 2026-12-11.

Details live in: [PLATFORM-STATUS.md](PLATFORM-STATUS.md) (per platform, request by request), [POSTIZ-GAP.md](POSTIZ-GAP.md) (feature by feature), [TESTING.md](TESTING.md) (how it's tested), [AI.md](AI.md) (AI features), [PLAN.md](PLAN.md) (the original plan).

## In one paragraph

Posta is a working desktop app (macOS build tested daily; Windows and Linux build in CI but haven't been tried by a person) with a Rust core, a command line and an MCP server. It publishes to eleven platforms; four of them (Facebook Pages, Instagram, Threads, LinkedIn) have published real posts from real accounts. Version 1's feature list is almost entirely built; most features beyond plain posting are proven only against stand-in servers. The new assistant chat works with a real signed-in Codex. Not done: live tests of X, TikTok, Bluesky, Mastodon, YouTube and Pinterest, an automatic live test run, code signing, and the paid "Connect with Posta" service.

## Platforms: what's been tried for real

"Live" means on a real account through the desktop app (owner's test accounts, Meta apps in development mode). Everything else is proven only against stand-in servers that imitate the platform's documented API.

| Platform | Connected live | Published live | Proven live | Not yet tried live |
|---|---|---|---|---|
| **Facebook Pages** | Yes, 2 Pages (10 and 11 Dec) | 6 posts | Sign-in, Page choice, text, photos, a reply posted as a comment, a scheduled post at its time | Several photos, video, Stories, statistics (blocked: the test app doesn't have `read_insights`), whether posts are public from an unreviewed app |
| **Instagram, through Facebook** | Yes, 1 account (10 Dec) | 1 post | Sign-in (with the empty Page list workaround), an image post | Reels, carousels, Stories, first comments, statistics |
| **Instagram, Unified login** (no Facebook Page) | Yes, 3 accounts (11 Dec) | Not yet | Sign-in with a configuration ID, account list from the business portfolio | Any post, how long the sign-in lasts, whether `/me/permissions` answers |
| **Instagram, through Instagram** | Not possible | n/a | n/a | Meta no longer offers it to new apps; kept for older apps |
| **Threads** | Yes, 2 accounts (10 and 11 Dec) | 8 posts | Sign-in, text, reply chains, image posts through the storage bucket | Video, carousels, statistics |
| **LinkedIn** (personal profile) | Yes, 1 profile (10 Dec) | 3 posts | Sign-in, text with a link, an image | Link preview cards, PDF carousels, video, comments, statistics |
| **X** | No | No | Nothing yet | Everything (needs X API credit) |
| **TikTok** | No | No | Nothing yet | Everything |
| **Bluesky** | No | No | Nothing yet | Everything |
| **Mastodon** | No | No | Nothing yet | Everything |
| **YouTube** (added 23 Dec) | No | No | Nothing yet | Everything (needs a Google app; see [guides/youtube.md](guides/youtube.md)) |
| **Pinterest** (added 23 Dec) | No | No | Nothing yet | Everything. Until Pinterest approves the app, only pictures in its test area can be tried (see [guides/pinterest.md](guides/pinterest.md)) |

Also tried live: the hosted sign-in page (`posta.undivided.app/oauth/`), the R2 storage bucket for Meta media, and one Instagram comment-reply flow (11 Dec).

## Features: built, and how far each is proven

| Area | Built | Proven live | Only stand-ins or not run |
|---|---|---|---|
| Composer, calendar (day, week, month, list), drag to reschedule, search | Yes | Used daily | — |
| Recurring posts, templates, signatures, sets, tags, republish | Yes | — | Stand-ins |
| Media library, alt text, covers, storage bucket | Yes | Bucket and images on Meta | Covers, alt text on each platform |
| Analytics (channel and per post) | Yes | — | Stand-ins; Facebook blocked by the app's permissions |
| Link shortening (Dub, Short.io, Kutt), LinkedIn link cards | Yes | — | Stand-ins |
| Like rules, other accounts reposting, Instagram keyword replies, RSS, webhooks, local HTTP API | Yes | Instagram replies once | Mostly stand-ins |
| Relay (publishing while the computer is off, in your own Cloudflare) | Yes | — | Stand-ins and its own worker tests |
| Notifications (desktop, email), dark mode, time zone, 15 languages, workspaces | Yes | Desktop UI | Email against a real mail server |
| AI writing tools (rewrite, write, thread, pictures) | Yes | Codex for writing | Pictures need an OpenAI key with credit |
| **Assistant chat** (your own AI, 49 tools, Apply cards) | Yes (11 Dec) | Real Codex turns: lookups, a scheduling card, the right time | Claude Code, Gemini CLI, local models, picture generation |
| MCP server for Claude Code, Codex, Cursor | Yes | — | Its own test over stdio |
| One-click setup in Settings → Assistants (Claude Code, Codex) | Yes (22 Dec) | — | Adding, repairing and removing from the installed app; putting an old Claude Code entry back after a failed Replace (`real_claude_code_round_trip`, run from a normal terminal); whether macOS asks about the keychain, unsigned and signed |
| `posta` in a terminal: Settings → Assistants, `posta command`, `terminal_command_status` | Yes (23 Dec) | — | macOS's real password window (a script stood in for it); a clean Mac; anything on Windows (compiled and its rules tested on a Mac, never run); Linux |
| New look (after Pond) | Yes (11 Dec) | Desktop build | Windows and Linux |

## Compared with Postiz

**Where Posta matches Postiz:** posting and scheduling on the shared platforms, threads and first comments, recurring posts, templates, signatures, sets, tags, analytics, link shortening, like rules, RSS, webhooks, Instagram keyword replies, mention search (X, Bluesky), the AI writing tools, image generation, an AI agent and an MCP server, 15 languages.

**Where Posta goes further:**

- Runs on your computer: no server, no Docker, no account with us.
- AI is always yours: a signed-in Claude Code, Codex or Gemini CLI, a model on your computer, or your own key. Postiz uses its own OpenAI account.
- Assistant changes wait for your Apply click (Postiz only asks the model to confirm).
- Instagram without a Facebook Page (Unified login), LinkedIn link cards, editing live posts where allowed, linking posts published outside Posta, custom channel pictures, workspaces.
- Publish at most once: an unclear answer sends the post to review instead of posting twice.

**What Postiz has that Posta doesn't** (by decision):

| Gap | Why |
|---|---|
| ~23 more platforms (Telegram, Discord, Reddit...) | After version 1 |
| Teams, roles, client preview links, private messages to commenters, billing | Need a server: the future paid side |
| AI video generation, YouTube clipping | Paid third-party services |
| Design editor (Polotno) | Needs a commercial licence |
| X Articles, Instagram music, TikTok for Business, LinkedIn company pages | Unclear APIs or platform review |
| Opening Posta in a browser | Native app first |

Full list: [POSTIZ-GAP.md](POSTIZ-GAP.md).

## Tests

- 1,005 Rust tests (core, assistant, MCP server, command line, desktop commands), all offline against stand-in servers or a simulated clock; 164 tests for the app's pages and translations; one opt-in test that runs a real Codex turn.
- No automatic live tests yet: everything "live" above was done by hand.

## What's next

1. **Live tests for the untested platforms**: X, TikTok, Bluesky, Mastodon; Instagram Unified login posting; video and carousels everywhere.
2. **The assistant**: web research tools, routines ("every Monday, draft...").
3. **Release prep**: Apple Developer ID signing (decided: when we're ready to release), the `main` branch after your test pass, installers for Windows and Linux.
4. **"Connect with Posta"**: reviewed apps so people don't need their own developer apps (paid).
5. **An automatic live test run** on private test accounts, and frontend tests.
