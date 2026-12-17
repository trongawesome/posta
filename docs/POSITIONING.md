# Positioning: Posta and Postiz

How Posta should compete with Postiz. Written 2026-12-17 from a last30days research run on Postiz and on cross-posting (Nov 17 to Dec 17, 2026), plus web reviews. This is a proposal: none of it is decided by the owner. Revenue figures below come from the Postiz founder's own posts and are unverified.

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
- Signed-in AI tools (Claude Code, Codex) as the user's AI: whether vendor terms allow this for a product like Posta is not confirmed in writing.

## Raw research

Saved outside the repo, in `~/Documents/Last30Days/postiz-raw-v3.md` and `~/Documents/Last30Days/cross-posting-to-multiple-social-media-platforms-raw-v3.md`.
