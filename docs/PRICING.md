# Pricing: what others charge, and what Posta's paid service would cost to run

Written 2026-12-17. A proposal: no price is decided. Competitor prices come from third-party reviews and aggregators unless marked "official"; vendors' own pricing pages were not all reached, so check them before quoting any number publicly. The paid service itself is defined in `FREE-AND-PAID.md` ("What the paid service is made of").

## 1. What others charge

| Tool | Cheapest paid plan | How it scales | Free option |
|---|---|---|---|
| Postiz (cloud) | $29/month, 5 channels | $39 for 10, $49 for 30, $99 for 100 channels; unlimited posts | Self-host (free, your server); 7-day trial |
| Buffer (official) | $6/month per channel (Essentials), $5 on annual | Cheaper per channel past 10 ($4), 25 ($3), 50 ($1); Team $12 per channel | Small free plan |
| TryPost (cloud) | $10/month per workspace ($120/year) | Per workspace, no per-seat charge | Self-host (free, your server); 7-day trial |
| Mixpost | $299 one-time (Pro, 1 year of updates) | Enterprise $1,199 to resell it | Lite (self-host, few platforms) |
| Later | $25/month (one profile on each of 8 platforms) | Per "social set" and user | None |
| Metricool | $25/month, 5 brands | Plus $10/month per X account | Free plan |
| Publer | From about $5/month | Per account | Free plan |
| Hootsuite | $99 per user/month (annual), $149 monthly | Per user | None |
| Sprout Social | $79 per seat/month (annual) | $199 to $399 per seat | None |

What the market says:

- **Solo creators pay $5 to $30 a month.** Hootsuite and Sprout are team tools at $79+ per seat and not Posta's fight.
- **X is now charged separately by some tools** (Metricool's $10 per X account), because X charges per post. That gives Posta room to treat X differently.
- **The cheapest real competitor for Posta's audience is TryPost at $10 per workspace** and Buffer at $6 per channel (a typical 5-channel solo user pays Buffer $30).

## 2. What Posta's paid service is made of

From `FREE-AND-PAID.md`:

1. **Connect with Posta**: sign-in through Posta's reviewed apps.
2. **Media relay**: short-lived public links on a domain verified with TikTok.
3. **Cloud send**: scheduled posts published from Posta's servers (the relay, run by Posta).
4. **Hosted sync** (proposal): end-to-end encrypted sync on Posta's servers.

AI is never part of it. The heavy work (editing, media, the database) stays on the user's computer, so Posta's servers only hold what is needed to send a post and short-lived media. That is why the costs below are small.

## 3. Running costs

### Prices used (Cloudflare and X are official, checked 2026-12-17)

| Item | Price |
|---|---|
| Cloudflare Workers Paid (needed for Durable Objects) | $5/month per account minimum |
| Durable Objects requests | 1 million included, then $0.15 per million |
| Durable Objects duration | $12.50 per million GB-seconds (one source; not confirmed on the main page) |
| R2 storage | $0.015 per GB-month (10 GB free) |
| R2 writes (class A) / reads (class B) | $4.50 / $0.36 per million |
| R2 egress | Free |
| X API, create a post | $0.015 per post; **$0.20 per post with a link** |
| Paddle (merchant of record: handles VAT and sales tax) | 5% + $0.50 per payment |
| Apple Developer Program (signing and notarising the Mac app) | $99/year (not re-checked) |
| Azure Artifact Signing (signing the Windows app) | $9.99/month, 5,000 signatures |

### The other platforms' APIs: free, but limited

Only X charges per post. The others charge nothing; the cost is time (reviews) and limits.

| Platform | API price | Gate | Limits that matter for a shared app |
|---|---|---|---|
| TikTok | Free | Audit of the app; until then posts are private only and about 5 users a day | About 15 posts a day per creator, shared across every app using Direct Post (TikTok says it varies); 6 post starts a minute per user |
| Meta (Instagram, Facebook, Threads) | Free | App review per permission, and business verification (needs a registered business) | Instagram: 50 API posts per account per rolling 24 hours (one Meta page says 100), 400 containers a day; per-app call limits scale with the number of users |
| LinkedIn | Free | Personal posting is open; company pages need LinkedIn's approval of the app | Daily call limits per member and per app |
| Bluesky, Mastodon | Free | None | Server rate limits |

For Posta these limits are per account, so a solo user never meets them. The real costs are one-off: the time to pass each review, and a registered company for Meta's business verification.


Assumed "typical solo user": 5 channels, 60 scheduled posts a month (300 platform sends), 3 GB of media passing through, 2 GB of synced data, 30 of the posts going to X (10 with a link).

| Cost | Estimate | Working |
|---|---|---|
| Cloud send: Durable Object requests | under $0.01 | About 5,000 requests (sends, status checks, sync pulls every minute while a computer is open would add about 40,000 more) at $0.15 per million |
| Cloud send: Durable Object running time | about $0.01 | 300 sends × ~10 s × 0.125 GB; long video uploads add a little |
| Media relay: R2 | under $0.01 | Files held for minutes to days; writes are a few hundred |
| Hosted sync: R2 storage | about $0.03 | 2 GB at $0.015 |
| **Infrastructure subtotal** | **about $0.05** | |
| X API, posts without a link | $0.30 | 20 × $0.015 |
| X API, posts with a link | $2.00 | 10 × $0.20 |
| **X subtotal** | **about $2.30** | Varies most from user to user |
| Payment fees on a $9 plan | $0.95 | 5% + $0.50 |

**Infrastructure is nearly free. X is the cost that matters**, and only for people who post links to X. A user posting 3 linked X posts a day would cost about $18 a month in X fees alone.

### Fixed costs, per month

| Item | Per month |
|---|---|
| Cloudflare Workers Paid | $5 |
| Windows signing | $10 |
| Apple Developer Program | about $8 ($99/year) |
| Domain(s) | about $2 |
| Transactional email (sign-in links, receipts) | $0 to $20 |
| **Total** | **about $25 to $45** |

Not counted: the owner's time (platform reviews, support), a company to own the Meta and TikTok apps (Meta's business verification needs one), accounting, and the cost of a platform suspending Posta's app for everyone at once.

## 4. What a price could look like

A proposal to argue with, not a decision.

| Option | Price | Margin on the typical user | Notes |
|---|---|---|---|
| **A. One plan, X included up to a limit** | $9/month or $90/year | about $9 − $0.95 fees − $0.05 − $2.30 X ≈ **$5.70 (63%)** | Includes 50 X posts and 10 X posts with a link a month; more X is bought as credit. Simple to explain |
| B. One plan, X passed on at cost | $8/month | about $8 − $0.90 − $0.05 ≈ **$7.05 (88%)** | X usage billed monthly at X's own price. Fair, but a bill that changes every month |
| C. One plan, X with the user's own X key | $8/month | **about 88%** | Connect with Posta for every platform except X; X stays on the person's own developer app (as in the free tier). No X risk for Posta, but X keeps the hardest setup step |

Recommendation: **A at $9/month ($90/year)**.

- Undercuts the tools Posta's audience compares it with: Postiz $29, Later $25, Buffer $30 for 5 channels; matches TryPost's $10.
- Per account, not per channel: matches the "simple, no counting" feel of a desktop app.
- Covers the fixed costs at about 5 paying users; everything after that is mostly X fees and payment fees.
- The X limit protects against the one user who posts 100 links a day.

Price risks:

- **X can change its prices.** The plan needs a clause that X limits may change.
- **Too cheap reads as a toy.** If the guided setup and reviewed apps are the real value, $12 to $15 is defensible; test with early users.
- **Annual billing halves the payment fee** ($90 once: $5 fee instead of $11.40 over 12 months).

## 5. Open questions

- Is it one plan, or "Connect" and "Cloud send" as separate steps? (Also open in `FREE-AND-PAID.md`.)
- Should hosted sync be in the base plan or a step up?
- Teams (if they ever come) as a per-seat add-on on top.
- Which merchant of record: Paddle at 5% + $0.50, or Stripe's own; Lemon Squeezy is reported to be closing to new sign-ups.

## Sources

Postiz: [Socialync](https://www.socialync.io/compare/postiz.md), [Toolradar](https://toolradar.com/tools/postiz/pricing). Buffer: [official](https://buffer.com/pricing.md), [SocialPilot](https://www.socialpilot.co/insights/buffer-pricing). TryPost: [aisotools](https://aisotools.com/pricing/trypost). Mixpost: [Blotato](https://www.blotato.com/blog/mixpost-vs-postiz), [unsubbed](https://unsubbed.pages.dev/tools/mixpost/). Later and Hootsuite: [timetopost](https://timetopost.co/compare/later-vs-hootsuite/), [SocialPilot](https://www.socialpilot.co/insights/hootsuite-pricing). Sprout: [NapoleonCat](https://napoleoncat.com/blog/sprout-social-pricing/). Metricool: [Buffer's comparison](https://buffer.com/resources/buffer-vs-metricool/). Publer: [Capterra](https://www.capterra.com/p/143492/Buffer/pricing/). Cloudflare: [Durable Objects](https://developers.cloudflare.com/durable-objects/platform/pricing), [R2](https://developers.cloudflare.com/r2/pricing/index.md), [Workers](https://developers.cloudflare.com/workers/platform/pricing/). X: [official pricing](https://docs.x.com/x-api/getting-started/pricing). Paddle: [checkoutpage](https://checkoutpage.com/blog/paddle-pricing). Lemon Squeezy: [beancount](https://beancount.io/blog/2026/11/22/paddle-vs-lemon-squeezy-vs-gumroad-merchant-of-record-guide). TikTok: [content sharing guidelines](https://developers.tiktok.com/doc/content-sharing-guidelines), [Socialync guide](https://www.socialync.io/blog/tiktok-content-posting-api-guide-2026). Instagram: [publishing limit](https://developers.facebook.com/docs/instagram-platform/instagram-graph-api/reference/ig-user/content_publishing_limit), [content publishing](https://developers.facebook.com/docs/instagram-platform/content-publishing/). Azure signing: [Microsoft](https://azure.microsoft.com/en-us/pricing/details/trusted-signing/).
