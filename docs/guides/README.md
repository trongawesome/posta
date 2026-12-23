# Setup guides

Posta posts to your accounts from your own computer. For each platform below you create a developer app: a registration that lets Posta post for you. Then you paste its values into Posta and sign in through your browser.

The guides were written from each platform's official documentation on 2026-12-10, without access to the real screens. Steps marked `<!-- unverified label -->` in the source still need checking with a real account. Labels a tester saw on the real screens on 2026-12-10 (Facebook, Instagram through Facebook) are no longer marked. The "Optional permissions" sections (Facebook, Instagram, Threads, TikTok) say *Unverified* in the text itself next to a label nobody has checked yet, because Posta shows those steps on the setup screen and in `posta channels connect --option`; the steps there come from the core (`ScopeOption.steps`) and say what to look for rather than where, since the dashboards change.

| Platform | Guide | Time it takes | Cost | What works | What does not |
|---|---|---|---|---|---|
| X | [x.md](x.md) | Varies | Pay per use: $0.015 per post, $0.200 per post with a link, bought as prepaid credits | Posting to your own account | Free posting; posting while your computer is off |
| LinkedIn | [linkedin.md](linkedin.md) | Varies | No fee in LinkedIn's docs | Posting to your personal profile (text, links, up to 20 images or one video, comments), up to 150 posts a day | Company pages; posting while your computer is off |
| Facebook | [facebook.md](facebook.md) | Varies | No fee in Meta's docs | Posting to a Page you manage, with comments; Facebook holds scheduled posts, so your computer can be off | Public visibility before Meta reviews your app: posts may be visible only to you |
| Instagram, through Facebook (Posta's default) | [instagram-facebook.md](instagram-facebook.md) | Varies | No fee in Meta's docs; needs a storage bucket | Posting to a professional account linked to a Facebook Page you manage (carousels up to 20 items, Stories, comments), up to 100 posts in 24 hours; uses the same Meta app as Facebook Pages | Staying signed in beyond about 60 days; public visibility from an unreviewed app is not documented; posting while your computer is off |
| Instagram, without a Facebook Page (Unified login) | [instagram-unified.md](instagram-unified.md) | Varies | No fee in Meta's docs; needs a storage bucket and a business portfolio | Posting to a professional account with no Facebook Page, sign-in with Instagram on Meta's business login; Meta's recommended setup for new apps. Not yet tested live | Public visibility before App Review; staying signed in past the configuration's token lifetime; posting while your computer is off |
| Instagram, through Instagram | [instagram.md](instagram.md) (only if your app shows "API setup with Instagram login") | Varies | No fee in Meta's docs; needs a storage bucket | Posting to a professional account (carousels up to 20 items, comments), up to 100 posts in 24 hours | Images without a storage bucket; public visibility from an unreviewed app is not documented; posting while your computer is off |
| Threads | [threads.md](threads.md) | Varies | No fee in Meta's docs; photos and videos need a storage bucket | Text posts, photos, videos and carousels (up to 20 items), thread replies, up to 250 posts and 1,000 replies in 24 hours | Photos and videos without a storage bucket; public visibility from an unreviewed app is not documented; more than 5 links in a post; posting while your computer is off |
| TikTok | [tiktok.md](tiktok.md) | Varies | No fee in TikTok's docs | Private video and photo posts on an account set to private, or drafts sent to your TikTok inbox | Public posts; photos without a storage bucket on a verified address; library music, editing or deleting; posting while your computer is off |
| YouTube | [youtube.md](youtube.md) | Varies | No fee in Google's docs | One video per post (Shorts and longer), scheduled up to a year ahead with your computer off, edited or deleted while YouTube holds it. Not yet tested live | Keeping an unlisted video's link closed until its time; repeats; changing a published video; more than 100 uploads a day |
| Pinterest | [pinterest.md](pinterest.md) | Varies; Pinterest reviews the app twice | No fee in Pinterest's docs | A picture, a carousel of 2 to 5 pictures or a video on one of your boards, with a title, description and link; until Pinterest gives your app Standard access, pictures only, seen only by you. Not yet tested live | Public pins and video before Standard access; changing a published pin; GIFs |
| Mastodon | [mastodon.md](mastodon.md) | About a minute | Free; no developer app (Posta registers itself on your server) | Posting to your account on your server (up to 4 pictures or videos, threads, visibility) | Servers that close app registration (use an access token instead); posting while your computer is off |
| Relay (publish while your computer is off) | [relay.md](relay.md) | A few minutes | Free on Cloudflare's free plan | X text posts and threads, Bluesky text posts and threads, Mastodon threads, sent from your own Cloudflare account while your computer is off | Pictures and video, recurring posts, and LinkedIn, Threads, Instagram and TikTok posts (they stay on your computer) |
| Storage bucket (Cloudflare R2) | [storage-bucket.md](storage-bucket.md) | Varies | Free tier: 10 GB-month storage, 1 million Class A and 10 million Class B operations a month; usage above is billed | Images for Instagram; photos and videos for Threads; photos for TikTok | Needs an R2 subscription in your Cloudflare account |

## AI

| Topic | Guide |
|---|---|
| Everything AI in Posta (writing tools, pictures, assistant, MCP) | [../AI.md](../AI.md) |
| The assistant: chat with your own AI, every tool and real examples | [assistant.md](assistant.md) |
| Use Posta from Claude Code, Codex, Cursor or Claude Desktop (MCP), all 49 tools | [mcp.md](mcp.md) |
| Type `posta` in a terminal, or let an AI agent run it | [command-line.md](command-line.md) |
| Your own AI key (Anthropic, OpenAI and others), pictures | [ai-key.md](ai-key.md) |
| A model on your computer (Ollama, LM Studio, Apple Intelligence) | [ai-local.md](ai-local.md) |

"Connect with Posta" will connect these platforms in one click, without a developer app. It is coming later and will be part of the paid service.

## For the app

`steps.json` holds the same steps in a form the setup screen can show. Text in double braces, such as `{{redirect_uri}}`, is filled in by Posta.

Redirect addresses Posta shows, by platform:

| Platform | Address to register |
|---|---|
| X | `http://127.0.0.1:8723/callback` |
| TikTok | `http://127.0.0.1:*/callback/` (any port) |
| YouTube | Nothing: Google's "Desktop app" clients accept any loopback port |
| Mastodon | Nothing: Posta registers `http://127.0.0.1:8724/mastodon/callback` on your server itself |
| LinkedIn, Facebook, Instagram (both methods), Threads, Pinterest | Posta's sign-in page, `https://posta.undivided.app/oauth/` unless changed in Posta (see [../bounce/README.md](../bounce/README.md)) |
