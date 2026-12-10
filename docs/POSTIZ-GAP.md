# Postiz feature gap

What Postiz has that Posta does not, and where each item stands. The Postiz side was read from the source in `reference/postiz-app` (commit `820a02f0`, 2026-12-09) on 2026-12-10. Sizes are estimates, not measurements.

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
| Alt text and video thumbnail per media item | Queued | Small | Core stores alt text; nothing lets the user set it |
| Merge a thread into one post | Queued | Small | |
| Update a published post's details | Queued | Small | Posta refuses to edit published posts |
| Connect a post published outside Posta | Queued | Small | |
| AI writing assistant | Queued | Medium | Needs the user's AI key |
| AI post generator | Queued | Medium | Needs the user's AI key |
| AI "split into a thread" | Queued | Small | Needs the user's AI key |
| AI image generation | Queued | Small | Needs an image API key |
| Link shortening with click statistics | Queued | Medium | Needs a key for Dub, Short.io, Kutt or LinkDrip |
| Link preview cards on LinkedIn | Queued | Small | Seen live: links post as plain `lnkd.in` links |
| AI video generation | Later | Large | Needs two paid services |
| Design editor (Polotno) | Skipped | Large | Needs a commercial licence |

## Per-platform extras

| Platform | Missing | Status | Size |
|---|---|---|---|
| X | Articles | Queued | Small |
| LinkedIn | PDF carousel | Queued | Medium |
| LinkedIn | Company pages | Later | Large; needs LinkedIn's review |
| Facebook | Stories, background presets, AI label | Queued | Small |
| Instagram | Collaborators, trial reels, AI label | Queued | Small |
| Instagram | Audio selection | Queued | Medium |
| TikTok | Finding a post TikTok published without telling us | Queued | Small |
| Mastodon | Sign-in per instance in place of a pasted token | Queued | Small |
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
| Channel analytics page | Building | Large | First for Facebook, Instagram and TikTok; often needs an extra permission |
| Per-post statistics | Building | Medium | |
| Analytics for X, LinkedIn, Threads, Bluesky, Mastodon | Queued | Medium | After the mention picker lands, which edits the same files |

## Automation and integrations

| Feature | Status | Size | Notes |
|---|---|---|---|
| Auto-repost or auto-reply past a like threshold | Queued | Medium | Works by polling while Posta runs |
| Other accounts comment on or repost your post | Queued | Medium | |
| Auto-post from RSS | Queued | Medium | |
| Outgoing webhooks on publish | Queued | Small | |
| Local HTTP API | Queued | Medium | Loopback only |
| Open Posta in a browser (local web access) | Later | Medium | User decision 2026-12-10: native app first |
| More MCP tools (analytics, upload from URL, connect channel) | Queued | Small | |
| Upload media from a URL | Queued | Small | |
| Media search by file name | Done | Small | Name kept from 0.9 on |

## App

| Feature | Status | Size |
|---|---|---|
| Desktop notifications | Queued | Small |
| Email notifications | Queued | Small; needs the user's mail settings |
| Dark mode | Queued | Medium |
| Time zone override | Queued | Small |
| Interface languages (Postiz has 15) | Queued | Medium |
| Separate workspaces | Queued | Small |

## Platforms Posta does not have

All **Later**, by decision on 2026-12-10.

| Platform | What it needs | Size |
|---|---|---|
| Telegram | A bot token | Small |
| Discord | A bot token | Small to medium |
| Slack | A Slack app | Medium |
| YouTube | A Google Cloud app; unverified apps are limited | Large |
| Pinterest | A developer app; review for production | Medium |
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
| Keyword auto-replies and messages on Facebook and Instagram comments | Meta delivers comments to a public address |
| Posting while the computer is off | Except where the platform holds the schedule, as Facebook does |
| Billing | |
| Third-party apps signing in to Posta, HubSpot | |
| Video clipping | Rented GPU in Postiz |

Postiz has no approval workflow; an earlier list of ours said it did.
