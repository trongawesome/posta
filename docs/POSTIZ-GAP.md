# Postiz feature gap

What Postiz has that Posta does not, and where each item stands. The Postiz side was read from the source in `reference/postiz-app` (commit `820a02f0`, 2026-12-09) on 2026-12-10. Sizes are estimates, not measurements. Live results last checked 2026-12-18; the one-page summary of what has run on real accounts is [STATUS.md](STATUS.md).

Status words: **Done** (merged), **Building** (an agent is on it), **Queued** (in version 1, not started), **Later** (after version 1), **Cloud** (needs a server; belongs with the paid side), **Skipped** (decided against).

Version 1 scope, decided 2026-12-10: everything that works locally or with a key from the user, except extra platforms and AI video generation.

## Composer

| Feature | Status | Size | Notes |
|---|---|---|---|
| Mention picker with account search | Done | Medium | Search on X and Bluesky. Not run live. LinkedIn has none: even company search needs a permission that requires LinkedIn's review |
| Recurring posts | Done | Medium | Postiz offers 1 to 7, 14 or 30 days |
| Republish and duplicate | Done | Small | |
| Templates and signatures | Done | Small | |
| Sets (saved channels, settings and content) | Done | Small | |
| Tags with colours | Done | Small | |
| Alt text and video thumbnail per media item | Done | Small | Alt text to Bluesky, Mastodon, Threads, Instagram and LinkedIn pictures; covers to Instagram (picture or frame) and TikTok (frame). Not X or Facebook: Postiz sends neither, so the API shape is unconfirmed |
| Merge a thread into one post | Done | Small | Preview first, Undo in the toast. Postiz's merge dialog is unused there, so the design is Posta's |
| Update a published post's details | Partly | Small | Done (0.18) where the platform's API allows it: the text on Mastodon (3.5+, replies too), LinkedIn (the first post) and Facebook Page feed posts. Refused, with the reason, on X, Bluesky, Instagram, Threads and TikTok, whose APIs have no edit. Text only (not media or settings); always confirmed; sent once. Not run live |
| Connect a post published outside Posta | Done | Small | 0.18. The latest posts on the platform, with the matching one suggested for a post needing review; the person says yes, then Posta marks it published with that address (nothing sent). "It didn't go out" turns it back into a draft or schedules it again. Not LinkedIn (reading posts needs a partner-only permission); X only when asked (billed reads); TikTok with the "analytics" sign-in choice. Not run live |
| AI writing assistant | Done | Medium | Your own Anthropic key, or any OpenAI-compatible service (OpenAI, Ollama). Settings → AI; guide in docs/guides/ai-key.md |
| AI writing with no key | Done (Posta only) | Medium | Postiz has none. A model app on this computer (Ollama, LM Studio, Jan, llama.cpp, found automatically) or Apple Intelligence on a Mac; guide in docs/guides/ai-local.md. Apple not run live (the test Mac's model was still downloading) |
| AI writing with your own Claude Code or Codex | Done (Posta only) | Medium | Postiz has none. Runs the person's signed-in CLI (Claude Code, Codex; Gemini CLI untested) with tools off, in an empty folder; shows plan usage. Vendor terms for third-party use of subscription sign-ins: open question |
| AI post generator | Done | Medium | One draft per platform, sized to its limit |
| AI "split into a thread" | Done | Small | Keeps the exact wording; Posta re-splits locally when the AI changes words or overshoots |
| AI image generation | Done | Small | OpenAI-compatible images endpoint only (Anthropic has none); the picture goes into the media library |
| AI agent (chat that schedules, edits and reports) | Done | Large | 2026-12-11. Postiz: Mastra agent on its own OpenAI account, 26 tools, confirmation asked for in the prompt only. Posta: the user's own AI (signed-in Claude Code, Codex or Gemini CLI, a local model or a key), the 48 MCP tools run in-process, every change a card the user applies, attachments, conversations kept in the workspace. Tested live with Codex. Guide: docs/guides/assistant.md |
| Link shortening with click statistics | Done | Medium | Your own Dub, Short.io or Kutt key (Settings → Links). Made at schedule time and stored, so a retry reuses them. LinkDrip left out (Postiz reads no clicks from it) |
| Link preview cards on LinkedIn | Done | Small | Posta reads the page's Open Graph tags and sends an article card with an uploaded picture (Postiz doesn't); plain text if the page can't be read |
| Posting while the computer is off | Partly | Large | 0.19, Posta Relay: a Worker Posta deploys to the person's own Cloudflare account (free plan) with a pasted API token, instead of Postiz's always-on server. Relayed (0.20): Instagram (both sign-ins) and Threads with pictures, video and carousels, X text and pictures, Bluesky text, mentions and pictures, Mastodon threads with media; TikTok videos up to 1 GB, Posta's own video limit (0.21: the relay pushes the file from the bucket in one upload and checks TikTok's status over its minute runs; 0.22: above 64 MB in 10 MiB chunks over several runs, resuming at the right chunk, with the desktop putting large files in the bucket in parts); media come from the person's R2 bucket bound to the Worker, through links the Worker signs for an hour, and are deleted when the post is final. Facebook and single Mastodon posts are held by the platform. X and Bluesky video, recurring posts, LinkedIn PDF carousels and link cards (0.25: LinkedIn text posts and their comments go to the relay, which reads the post's id from a response header; relay version 8, 16 Dec: LinkedIn posts with up to 20 pictures or one video up to 500 MB), and TikTok photos unless the bucket has a public address on a domain verified with TikTok (TikTok fetches photos only from such a domain) stay on the computer, with the reason shown. Each post is sent by one side only (hand-over, take-back, unclear answers become "needs review"). 0.26: Instagram stories with several items (one publish each, stopping at the first unclear one, the count shown) and Reels with a chosen cover picture (uploaded to the bucket with the video) go to the relay too. 0.25: "Forget this relay" for a relay that can't be reached any more: everything comes back without the relay confirming (posts due within the hour need review, later ones are scheduled here, reply channels primed again). Guide in docs/guides/relay.md. Tested against the Worker under Node and stand-ins for Cloudflare and the platforms, and live: deployed to the owner's Cloudflare account (relay version 8), it published a TikTok photo post (12 Dec) and a LinkedIn picture post and video post (16 Dec) with the computer off. Not yet live through the relay: Instagram, Threads, X, Bluesky, Mastodon, TikTok video, Instagram comment replies |
| AI video generation | Later | Large | Needs two paid services |
| Design editor (Polotno) | Skipped | Large | Needs a commercial licence |

## Per-platform extras

| Platform | Missing | Status | Size |
|---|---|---|---|
| X | Articles | Queued. Postiz signs `/2/articles` with OAuth 1.0a keys; Posta's X sign-in is OAuth 2.0, and neither codebase shows which OAuth 2.0 permission those endpoints take. Articles also need a formatted body, and Posta's X editor is plain text | Small |
| LinkedIn | PDF carousel | Done (0.15). "Post images as a carousel" and a title: the images become one PDF (one page per image, sized to the largest), uploaded through LinkedIn's Documents API and posted as a document. Not run live | Medium |
| LinkedIn | Company pages | Later | Large; needs LinkedIn's review |
| Facebook | Stories, background presets, AI label | Done (0.15). Photo and video stories (video needs a storage bucket), the 74 Postiz backgrounds for short text-only posts (dropped if Facebook refuses one), "Made with AI". Stories and labelled posts are sent from this computer, not handed to Facebook's scheduler. Not run live | Small |
| Instagram | Collaborators, trial reels, AI label | Done (0.15), for both sign-in methods. Not run live | Small |
| Instagram | Audio selection | Queued. Postiz finds music with an `ig_audio` search that works only through Facebook Login, and neither codebase shows which permission it needs; it also needs a search picker the settings don't have | Medium |
| TikTok | Finding a post TikTok published without telling us | Done (0.18). A scheduler step asks TikTok's publish status again at growing intervals (10 tries, about 4 days) and stores the public address when it appears; gives up after that, and at once for private posts. Not run live | Small |
| Mastodon | Sign-in per instance in place of a pasted token | Done (CONTRACT.md "Additions 0.18"). The person types their server; Posta registers itself there (`POST /api/v1/apps`, kept per server and reused), signs in on a fixed loopback port with PKCE when the server lists it, and revokes the token when the channel is removed. App (Channels), CLI (`posta channels connect mastodon --server ...`); not an MCP tool. The pasted token stays under Advanced. Tested against stand-in servers only: no sign-in has run against mastodon.social or any real server, and GoToSocial, Pleroma, Akkoma and other servers with the same API are reasoned about from Mastodon's documentation, not tried | Small |
| TikTok for Business | Whole provider | Later | Medium |

## Calendar and lists

| Feature | Status | Size |
|---|---|---|
| Day view | Done. One wide column with free time slots; click a weekday or a month day to open it | Small |
| List view with status tabs | Done. All, Scheduled, Drafts, Published and Failed or late; grouped by day, 50 at a time | Small |
| Drag to reschedule | Done. Week, day and month views, through the core's edit rules, with Undo and a "Move to…" menu; published posts don't move (Postiz allows it) | Small |
| Search posts | Done. Text, replies, channel names and tags, case ignored; app, CLI and MCP (Postiz searches text only) | Small |

## Channels

| Feature | Status | Size |
|---|---|---|
| Time slots per channel and "next free slot" | Done. Postiz's defaults (02:00, 06:40, 11:40), kept as local times rather than UTC; next free slot across the chosen channels, never in the past, daylight-saving aware; free slots in the week view; composer, CLI and MCP | Small |
| Rename a channel, custom picture | Done. Local name and picture, with "Reset name" and "Reset picture"; both survive reconnecting and token refreshes. Postiz has no custom picture | Small |
| Customer groups, with a calendar filter | Done. Groups made by name as in Postiz; one picker narrows the sidebar, calendar and channel picker; groups can be renamed or deleted (deleting keeps the channels) | Small |

## Analytics

| Feature | Status | Size | Notes |
|---|---|---|---|
| Channel analytics page | Done | Large | Facebook Pages, Instagram (both sign-in methods) and TikTok (X, Threads, Bluesky and Mastodon: row below). Each needs a statistics permission, an optional sign-in choice "Also read statistics (Analytics)", off by default. Tested against stand-in servers only: nothing has run against a real account yet |
| Per-post statistics | Done | Medium | Same platforms, opened from the Analytics screen's list of published posts or from a published post in the composer. Tested against stand-in servers only: nothing has run against a real account yet |
| Analytics for X, LinkedIn, Threads, Bluesky, Mastodon | Done | Medium | X: totals over the period's posts (7, 30, 90 days) and per post, as Postiz; no new permission, but X bills reads. Threads: profile insights with the period before and per post, `threads_manage_insights` behind the optional "Also read statistics (Analytics)". Bluesky and Mastodon: follower, following and post counts as of now, and per-post likes, reposts and replies; no permission. LinkedIn: "not available" with the reason (statistics need LinkedIn's reviewed Community Management API). Tested against stand-in servers only: nothing has run against a real account yet |

## Automation and integrations

| Feature | Status | Size | Notes |
|---|---|---|---|
| Auto-repost or auto-reply past a like threshold | Done | Medium | X (repost, reply), Bluesky (repost, reply), Threads (reply). Polls while Posta runs: up to 3 checks per post, 6 hours apart; at most once per post. LinkedIn company pages left out (Posta has no LinkedIn Page channel) |
| Other accounts comment on or repost your post | Done | Medium | X (repost), LinkedIn (repost, comment); delay 0 to 24 hours; at most once per account; cancelled if the post is deleted or not published |
| Keyword auto-replies to Instagram comments | Done | Medium | Instagram, both sign-in methods; public replies only, no private messages. Rules per channel (keywords, reply, on/off; first matching rule wins). Reads the latest 10 posts and their newest comments every 5 minutes while Posta runs, so no public address is needed; never answers comments from before a rule, the account's own comments or replies; one reply per comment, ever; at most 20 replies an hour and 100 a day per account. Needs the "comments" sign-in choice. Facebook Pages: not yet. 0.24: also while the computer is off, per channel by choice, through the person's own relay (same rules, limits and matching, one answerer at a time, results come home at the next sync). Tested against stand-in servers and the relay Worker under Node; the read and the reply were tried by hand on a real account (2026-12-11) |
| Auto-post from RSS | Done | Medium | RSS and Atom; drafts or next free slot; never twice; at most 5 per check |
| Outgoing webhooks on publish | Done | Small | Published, failed, needs attention; optional signing; retries; delivery log |
| Local HTTP API | Done | Medium | Loopback only, off by default; docs/HTTP-API.md |
| Open Posta in a browser (local web access) | Later | Medium | User decision 2026-12-10: native app first |
| More MCP tools (analytics, upload from URL, connect channel) | Done | Small | Analytics: `get_channel_analytics`, `get_post_analytics` (read only). Upload from URL: `upload_media_from_url`; images: `generate_image` (the user's own image AI); also `list_feeds`, `list_webhooks`. Connecting channels stays in the app on purpose |
| Upload media from a URL | Done | Small | App, CLI, MCP and HTTP API |
| Media search by file name | Done | Small | Media page, CLI and MCP `list_media --search`; names are kept for files added from 0.9 on |

## App

| Feature | Status | Size |
|---|---|---|
| Desktop notifications | Done | Small; published, failed, needs attention, reconnect; each can be turned off; grouped; a click opens the post. Not tried in the real window yet |
| Email notifications | Done | Small; through the person's own mail server (SMTP), password in the keychain, same events, Send test. Not tried against a real mail server |
| Dark mode | Done | Medium; Light, Dark or Match system; platform previews keep their light look |
| Time zone override | Done | Small; calendar, time picker, time slots and repeats; the MCP server still uses the computer's zone |
| Interface languages (Postiz has 15) | Done | Medium; English plus the 14 complete catalogues Postiz ships (Arabic, Bengali, Chinese, French, German, Hebrew, Italian, Japanese, Korean, Portuguese, Russian, Spanish, Turkish, Vietnamese; Postiz's half-done Georgian file, which its picker hides, is left out). Settings → Appearance → Language, "Match system" by default; right to left for Arabic and Hebrew; dates and numbers in the language. All non-English text is machine-translated and not reviewed by a native speaker (`docs/TRANSLATING.md`). Messages the core writes carry a stable code and parameters (`posta_core::messages`, about 240 codes: post failures and needs-review reasons, scheduler banner, workspace, composer validation, media, statistics, plugs, settings tests, notifications) and are translated in the app; a platform's own words stay as they came after a translated lead-in. The tray menu and desktop notifications follow the language too. Stays English: the setup guides in `docs/guides`, the CLI and MCP output, provider field labels, and the core messages without a code yet (connect and sign-in flow errors, AI test results, plain name and setting checks) |
| Separate workspaces | Done | Small; each workspace is its own folder (database, media) under the data folder, with its own keychain entries (`posta.workspace.<id>`); the existing folder is the Default workspace, untouched. Switcher at the top of the sidebar once there are two, Settings → Workspaces (new, edit, switch, delete by typing the name). While the app is open every workspace's scheduler runs; notices name the workspace. CLI `posta workspaces …` and `--workspace`; one MCP server per workspace; the local API serves the open one. Theme is shared; time zone, notifications, AI keys, link shortener and bucket are per workspace. Postiz's organisations are team accounts on a server; Posta's workspaces are local folders. Not tried in the real window yet (switching restarts the app) |

## Platforms Posta does not have

All **Later**, by decision on 2026-12-10. YouTube was added on 2026-12-23 (not run live): without Postiz's statistics, and with scheduled videos held by YouTube, which Postiz does not do. Pinterest was added on 2026-12-23 (not run live): without Postiz's statistics and pins from a web address, and with alt text and Pinterest's test area for apps it has not approved, which Postiz does not have.

| Platform | What it needs | Size |
|---|---|---|
| Telegram | A bot token | Small |
| Discord | A bot token | Small to medium |
| Slack | A Slack app | Medium |
| Reddit | An installed app | Medium |
| WordPress, Dev.to, Hashnode, Medium, Lemmy, Listmonk | A key or password each | Small each |
| Tumblr, VK, Twitch, Kick, Whop, Dribbble, Nostr | An app or key each | Small to medium each |
| Google Business Profile | Google's API approval | Large |
| Farcaster, MeWe, Moltbook, Skool | Ruled out in the plan | |

## Needs a server

All **Cloud**.

| Feature | Why |
|---|---|
| Teams, roles and invites | Several people cannot share one local database |
| "Share with a client" preview links with comments | Needs a public address |
| Private messages to people who comment | Meta delivers messages to a public address. Keyword replies to Instagram comments are done without one (above): Posta, or the person's relay, reads the comments every 5 minutes |
| Posting while the computer is off | Partly solved without one in 0.19: the platform holds the schedule (Facebook, single Mastodon posts), or the person's own relay in their Cloudflare account sends it (see above). Other posts still need the computer on |
| Billing | |
| Third-party apps signing in to Posta, HubSpot | |
| Video clipping | Rented GPU in Postiz |

Postiz has no approval workflow; an earlier list of ours said it did.
