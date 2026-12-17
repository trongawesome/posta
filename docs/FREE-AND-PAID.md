# Free limits, and what a paid service would solve

Posta is free and runs on the person's own computer with their own keys. That choice has costs. This page lists each limit a free user meets, what they can do about it today, and what a paid Posta service would do instead.

Status of this page (2026-12-11): the free column describes what is built. The paid column is a plan: nothing in it is built, priced or promised. Items marked *proposal* have not been decided by the owner.

## The short version

| A free user has to… | With a paid service |
|---|---|
| Create their own developer app on each big platform | Click "Connect with Posta" and sign in |
| Live with what platforms allow an unreviewed app to do | Use Posta's reviewed apps, with full features |
| Set up their own storage bucket for some media | Nothing to set up |
| Keep the computer awake, or set up their own Cloudflare relay | Posts go out from Posta's servers |
| Set up their own relay to use the workspace on several computers | Sync works after signing in |
| Work alone | Share with a team or a client |

## 1. Connecting a channel

| Platform | Free today | Limit | Paid |
|---|---|---|---|
| Bluesky, Mastodon | Sign in or paste a token | None | Same |
| X | Own developer app | X charges the person per post (about $0.015, more with a link; see `PLATFORM-RULES.md`) | Posta's app. Who pays X's charge is a pricing decision |
| LinkedIn | Own developer app | Personal profiles only; company pages need LinkedIn's approval of the app | Posta's approved app, company pages included |
| Facebook Pages | Own Meta app | An app Meta has not reviewed works only for people who have a role in it. Statistics and comments need extra permissions added by hand | Posta's reviewed app |
| Instagram | Own Meta app, two possible setups | Same as Facebook. Needs a professional account | Posta's reviewed app |
| Threads | Own Meta app | Same as Facebook | Posta's reviewed app |
| TikTok | Own developer app | Until TikTok audits the app: posts are private only, and only a handful of accounts a day can use it | Posta's audited app: public posts |

What we would have to do: pass Meta's, TikTok's and LinkedIn's app reviews and run a sign-in service that keeps Posta's app secrets off users' computers. The reviews are the longest wait in the whole plan.

## 2. Media that a platform fetches from a web address

Instagram, Threads and TikTok photo posts do not accept an upload: the platform downloads the file from a public address.

| | Free today | Paid |
|---|---|---|
| Instagram and Threads pictures and video | The person sets up their own storage bucket (Cloudflare R2 has a free tier; guide: `guides/storage-bucket.md`). Posta uploads, posts, deletes | Posta's media relay holds the file for minutes, then deletes it |
| TikTok photo posts | The address must be on a domain the person has verified with TikTok. In practice unavailable | Posta's verified domain |

## 3. Posting while the computer is off

Most platforms have no scheduling of their own, so something must be awake at the posting time.

**Free today, three ways:**

1. **The platform holds the post.** Facebook, and single Mastodon posts. Nothing to set up.
2. **The computer is awake.** If it was asleep, a post less than 10 minutes late (a setting) goes out on waking. Anything later is marked late and waits for the person to choose.
3. **Posta Relay**: a small program Posta installs in the person's own free Cloudflare account (guide: `guides/relay.md`).

**Limits of the relay:**

| Limit | Detail |
|---|---|
| Setup | A Cloudflare account and one pasted key. Media also needs an R2 bucket in that account |
| LinkedIn | Text posts and their comments only. No pictures, video or documents, no first post with a link |
| TikTok | Videos up to 1 GB. Photo posts only when the bucket has a public address on the person's own domain, verified with TikTok |
| X and Bluesky | Text and pictures. No video |
| Instagram | Everything Posta sends from the computer: posts, Reels with a chosen cover, carousels, stories with several items (one at a time) |
| Repeating posts | Stay on the computer |
| Posts due in under 3 minutes | Stay on the computer |
| Cloudflare's free plan | Daily caps on requests and storage. Generous for one person, but they are Cloudflare's to change |
| Editing | A post must be taken back from the relay before it can be changed |
| Proof | Never yet run against real Cloudflare or a real platform (see `CONTRACT.md`) |

**Paid:** cloud send. Every post type on every platform goes out from Posta's servers, with nothing to set up.

The cost to the user is privacy: with cloud send, the post and the channel's sign-in sit on Posta's server until it is published. The free app never holds them anywhere but the person's computer (and their own Cloudflare account, if they use the relay). The app must say this plainly where the choice is made.

## 4. AI writing

AI is never part of a paid plan. People always use their own AI (owner's decision, 2026-12-11), so there is no free limit here that a paid service would lift.

| Way | Free today | Limit |
|---|---|---|
| Local model (Ollama, LM Studio, Apple's model) | Works, nothing leaves the computer | Needs a capable computer; quality varies |
| Signed-in tools (Claude Code, Codex) | Works with the person's own subscription | Whether the vendors' terms allow this for a product like Posta is not confirmed in writing |
| Own API key | Works | The person pays the AI company |

## 5. Things that need a server at all

These cannot be done by an app on one computer. They are not built, and there is no free workaround.

| Feature | Why | Paid |
|---|---|---|
| Teams, roles, approvals | Several people cannot share one local database | Shared workspace (*proposal*) |
| Preview links for a client to comment on | Needs a public address | Hosted preview pages (*proposal*) |
| Automatic replies to comments on Facebook and Instagram | Instagram: free, while Posta is open (keyword rules; Posta reads new comments every 5 minutes, no public address needed), and with the computer off through the person's own relay when they turn it on for a channel (0.24; the channel's sign-in and rules are then kept, encrypted, in their Cloudflare account). Facebook: not yet (not tested against a real Page) | Not needed for Instagram |

A comment inbox is deliberately not planned.

## 6. One workspace on several computers

Decided by the owner (2026-12-17): sync through the person's own relay is free and open source; sync on Posta's servers is the paid version. Design: `superpowers/specs/2026-12-17-multi-device-sync-design.md` (not built).

| | Free (planned) | Paid |
|---|---|---|
| Same workspace on work, home and travel computers | Through the person's own relay: a Cloudflare account, the relay and its R2 bucket, then one pairing code per computer. Everything is encrypted with a key Cloudflare never sees | Hosted sync (*proposal*): the same protocol on Posta's servers, end-to-end encrypted, nothing to set up |

Why free: it follows the rule of this page (free = your own setup, paid = Posta does it), Posta's code stays open under the AGPL, and a browser-based competitor works on every computer at no extra cost.


1. **Connect with Posta**: sign-in through Posta's reviewed apps.
2. **Media relay**: short-lived public links, on a domain verified with TikTok.
3. **Cloud send**: scheduled posts published from Posta's servers.
4. **Hosted sync** (*proposal*): the multi-device sync protocol on Posta's servers, end-to-end encrypted.

The items in section 5 (teams, client links, auto-replies) are possible additions, not decided. AI is not part of the paid service.

## Open decisions

- Price and shape of the plan (one plan, or connect-only and cloud-send as separate steps).
- Whether X's per-post charge is included or passed on.
- Whether free users of the relay and paid cloud send can be mixed per channel.
- When to start the platform reviews: they need a working app to record, and take the longest.
