# Positioning: Posta and Postiz

How Posta should compete with Postiz (and the other open-source schedulers). Written 2026-12-17 from a last30days research run on Postiz and on cross-posting (Nov 17 to Dec 17, 2026), plus web reviews. This is a proposal: none of it is decided by the owner. Revenue figures below come from the Postiz founder's own posts and are unverified.

## The one-line position

Don't be a smaller Postiz. Be the scheduler with **nothing to host and nothing of yours on someone else's server.**

## What we learned about Postiz

| Finding | Source |
|---|---|
| The month's conversation is mostly about its revenue ($5M, then $6M ARR claimed in Nov to Dec 2026) and its marketing method, not the product | Founder posts on X (@wickedguro), Marketing School on YouTube, creator reels |
| Growth credited to riding the AI-agent wave (OpenClaw, MCP) and to paid creators publishing marketing experiments as X articles | @wickedguro, @shannholmberg |
| Users pitch it as "the free, open-source Buffer" | X posts, about 44K GitHub stars on gitroomhq/postiz-app |
| Self-hosting is heavy: six containers, about 2.3 GiB RAM, a 7.6 GB image; Docker traps such as PORT breaking the API (502) | [Lance Keay review](https://lancekeay.com/writing/postiz-self-hosted-social-scheduler/), [dev.to](https://dev.to/greatsage_sh/postiz-docker-port-breaks-the-api-502-and-disableregistration-only-works-after-the-first-signup-1168) |
| A review reports channel tokens stored unencrypted | [Lance Keay review](https://lancekeay.com/writing/postiz-self-hosted-social-scheduler/) |
| Free still means your own developer apps: weeks of TikTok and Meta review, X billed per post | [Creator Tribune](https://creatortribune.com/postiz-review/) |
| The cloud is a single point of failure: Postiz shut down for every customer during the Railway breach (Oct 21, 2026) | [Bosnadev](https://bosnadev.com/2026/10/21/railway-breach-secrets-rotation) |
| Cloud plan starts at $29/month with 5 channels | Web reviews |

## What Posta should do differently

1. **A double-click install, not a deployment.** One desktop app, sign-ins in the system keychain, no Docker or database. Every self-hosting complaint above is a reason to pick Posta.
2. **Privacy as the pitch, stated as plain fact.** "Your accounts never leave your computer. There's no Posta server to breach." Don't name Postiz; the Railway shutdown already makes the point.
3. **Make setup the thing Posta does best.** The free tier shares Postiz's developer-app pain. Win on how it's handled: guides that show what's already done and the values to copy (see the guides-show-known-state rule), and the assistant walking people through setup over MCP. Twenty minutes instead of a weekend.
4. **Five platforms done really well, not 30 done adequately.** Instagram, TikTok, X, LinkedIn, Facebook just work, including the details behind this month's cross-posting reach complaints:
   - exports without another platform's watermark;
   - a separate caption for each platform;
   - saying up front when TikTok will post as private (unaudited app), instead of the user discovering zero views.
5. **Built for AI agents, with the user's own AI.** CLI, MCP and the in-app assistant ride the same wave that grew Postiz. Posta has no AI markup and nothing to resell: "bring the AI you already pay for." (AI is never in a paid plan; see `FREE-AND-PAID.md`.)
6. **Paid is convenience, not features.** "Connect with Posta" (reviewed apps, public TikTok posts, LinkedIn company pages) and cloud send. Pricing is undecided; the number to beat is $29 for 5 channels.

## Other open-source schedulers

Checked 2026-12-17 from web reviews, deploy templates and community guides; official docs for Mixpost and TryPost were not reached, so the details are unverified.

**Mixpost** (Inovector). A PHP/Laravel app on your own server. The free open-source edition (Lite) covers only a few platforms; Instagram, LinkedIn and Google Business Profile need Pro (about $299 one-time) or Enterprise (about $1,199, adds billing to resell it). Mature, aimed at agencies and freelancers.

**TryPost** (trypost.it). AGPL, one Docker image plus PostgreSQL and Redis, about 12 networks, an AI copilot and an MCP server. The paid version is their cloud, the same product hosted. Young (about 5 months old).

**Desktop apps that run on your computer.** None found that are established, open source, on Mac and Windows, and cover the big platforms. The closest are small projects: pendpost (Mac, many networks), Crossposter (a local web page, not an app), Kyrelo (X only), Skedoff (no automatic posting, no Mac version). Smart Post Studio has real Mac and Windows apps but is closed and freemium.

### Developer apps: the same problem everywhere

Every self-hosted tool makes the free user create their own developer app on each platform (and pass Meta's and TikTok's reviews). Only a paid cloud gets around it, by using the vendor's reviewed apps.

| | Free / self-hosted | Paid |
|---|---|---|
| Postiz | Own apps; keys set in server config | Cloud uses their apps |
| Mixpost | Own apps; keys pasted in an in-app Services page; Instagram and LinkedIn need Pro | Pro still means your own apps |
| TryPost | Own apps; keys set as server environment variables (Bluesky and Mastodon need none) | Cloud uses their apps |
| Posta | Own apps, with guided setup and no server | Connect with Posta (planned) uses reviewed apps |

The others also need a public server with a domain and HTTPS, because platforms send the sign-in back to a callback URL on it. Posta handles that callback on the user's own computer.

What this means for Posta:

- The developer-app burden is no worse for Posta than for anyone else; it is the market's shared pain.
- Posta can win on the **guided setup** (guides that show what Posta already knows: callback address filled in, which permissions to tick, whether it worked) and on **no public server**.
- Meta's and TikTok's app reviews hurt every tool, which makes **Connect with Posta** the strongest paid offer.
- The space is getting crowded (TryPost shares Posta's AGPL and agent angle), but all of them still assume the user will run a server. Keep pushing: nothing to host.

Sources: [Mixpost README](https://raw.githubusercontent.com/inovector/mixpost/main/README.md), [Mixpost vs Postiz](https://www.blotato.com/blog/mixpost-vs-postiz), [Mixpost pricing review](https://unsubbed.pages.dev/tools/mixpost/), [Mixpost X setup](https://www.gigazine.net/gsc_news/en/20240309-mixpost), [Mixpost configuration wiki](https://wiki.linux-server-admin.com/web-apps/social-media/mixpost/configuration), [Mixpost Lite overview](https://portalzine.de/day-16-mixpost-lite-self-hosted-social-media-management-7-days-of-docker/), [TryPost repository](https://github.com/trypostit/trypost), [TryPost Railway template](https://railway.com/deploy/trypost-auto-setup), [pendpost](https://alternativeto.net/software/pendpost/about/), [Crossposter](https://dev.to/apoorvdarshan/crossposter-compose-once-publish-to-12-socials-local-first-open-source-5dgp), [Kyrelo](https://kyrelo-buffer-alternative.vercel.app/), [Skedoff](https://dev.to/cas8398/skedoff-workstation-edit-social-media-drafts-from-your-pc-no-cloud-required-1i4g), [Smart Post Studio](https://alternativeto.net/software/smart-post-studio/about/).

## Distribution

The clearest lesson from the research: Postiz won on marketing, not product. Posta can use the same open-source moves:

- GitHub trending and a Show HN launch.
- r/selfhosted, where Postiz announced its own releases.
- Dogfooding: run Posta's own marketing through Posta and publish the results as experiments, the way Postiz's paid creators do.

## Who Posta is for

Solo creators and small businesses who want privacy and no server. Agencies are a fight Posta would lose for now: teams and approvals need a server.

## Risks

- Postiz is free to self-host, has about 44K stars and a large marketing operation.
- Posta's free tier needs the computer awake, or the user's own Cloudflare relay.
- Postiz could ship a desktop app.
- TryPost shares Posta's AGPL licence and agent angle, with a hosted cloud already.
- Signed-in AI tools (Claude Code, Codex) as the user's AI: whether vendor terms allow this for a product like Posta is not confirmed in writing.

## Raw research

Saved outside the repo, in `~/Documents/Last30Days/postiz-raw-v3.md` and `~/Documents/Last30Days/cross-posting-to-multiple-social-media-platforms-raw-v3.md`.
