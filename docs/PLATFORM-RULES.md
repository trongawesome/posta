# Platform rules, checked against official docs on 2026-12-10

Research by a subagent reading official developer documentation. Not tested against live accounts. "Not documented" means the official docs do not settle it.

## Sign-in from a desktop app

| Platform | Loopback redirect | Client secret needed | Source |
|---|---|---|---|
| X | Yes: `http://127.0.0.1` on a fixed, pre-registered port (not `localhost`) | No (PKCE public client) | https://docs.x.com/resources/fundamentals/developer-apps |
| LinkedIn | Standard flow documents HTTPS only. Loopback + PKCE exists but LinkedIn must enable it per app | Yes on the standard flow | https://learn.microsoft.com/en-us/linkedin/shared/authentication/authorization-code-flow-native |
| Facebook Login | HTTP localhost only while the app is in development mode; HTTPS once Live | Yes | https://developers.facebook.com/docs/facebook-login/guides/advanced/manual-flow |
| Instagram Login, Threads | Not documented; developers report HTTPS is enforced. Plan an HTTPS bounce page | Yes | https://developers.facebook.com/docs/threads/get-started/get-access-tokens-and-permissions |
| TikTok (Login Kit for Desktop) | Yes: `localhost` or `127.0.0.1`, wildcard port allowed | Yes, plus PKCE (hex-encoded SHA256 challenge) | https://developers.tiktok.com/doc/login-kit-desktop |
| YouTube (Google "Desktop app" client; read 2026-12-23) | Yes: `http://127.0.0.1` on any port, nothing to register | Yes, plus PKCE | https://developers.google.com/identity/protocols/oauth2/native-app |
| Pinterest (read 2026-12-22) | Not settled: the address must match exactly, and the documents use `http://localhost/` as an example. Posta uses its sign-in page | Yes (HTTP Basic) | https://developers.pinterest.com/docs/getting-started/set-up-authentication-and-authorization/ |

## Media

- **Instagram**: images by public URL only, JPEG only. Resumable upload exists for video (Reels, video Stories, carousel video) but only for apps using Facebook Login for Business. https://developers.facebook.com/docs/instagram-platform/content-publishing
- **Threads**: all media by public URL only. https://developers.facebook.com/docs/threads/posts
- **Facebook Pages**: binary upload works for photos (multipart) and videos (resumable). https://developers.facebook.com/docs/graph-api/reference/page/photos/
- **TikTok**: video by direct file upload; photos by URL only, from a verified HTTPS domain, no redirects. https://developers.tiktok.com/doc/content-posting-api-media-transfer-guide
- **YouTube**: the video file is uploaded in parts (resumable), up to 256 GB. Thumbnails JPEG or PNG up to 50 MB. https://developers.google.com/youtube/v3/guides/using_resumable_upload_protocol
- **Pinterest**: pictures as base64 in the request or by URL; 2 to 5 pictures of the same size in a carousel; JPEG, PNG or WebP. A video is registered (`POST /v5/media`), sent to the address Pinterest gives with every field it gives, and used once it is processed. https://developers.pinterest.com/docs/work-with-organic-content-and-users/create-boards-and-pins/
- **Meta URL hosts**: no documented restriction. Community reports: use a raw file URL with no redirect and a correct content type; signed bucket URLs valid for several minutes usually work; tunnel domains are an undocumented risk.

## Scheduling on the platform side

Facebook Pages (`scheduled_publish_time`, 10 minutes to 30 days ahead) and YouTube (`status.publishAt`: the video is uploaded as private and becomes public at that time; it has no time for unlisted or private videos, so Posta uploads those ahead as they stay). Instagram, Threads, TikTok, X, LinkedIn and Pinterest have none.

## Review and limits

- **TikTok, unreviewed app**: posts are private only, the account itself must be set to private at posting time, and at most 5 users per 24 hours. To make a post public afterwards the owner must switch the account to public, then set each post to "Everyone". https://developers.tiktok.com/doc/content-sharing-guidelines
- **TikTok drafts (inbox upload)**: the private-only rule is documented for Direct Post only; whether it applies to drafts is not documented. Up to 5 pending drafts per 24 hours.
- **TikTok audit**: rejects "a utility tool to help upload contents to the account(s) you or your team manages". Reviewed apps: about 15 posts per day per creator, plus a per-app active-creator cap. Strict posting-screen rules (no default privacy, toggles off by default, disclosure, consent, preview).
- **TikTok API**: no library music on videos, no edit, no delete.
- **Meta, development mode**: works for people with a role on the app, but "any data generated while an app is in Development mode, such as test posts, can only be seen by role users". Public posting needs a Live app with Advanced access: App Review per permission plus Business Verification. Whether this hides Instagram posts too is not documented. https://developers.facebook.com/docs/development/build-and-test/app-modes
- **LinkedIn**: personal profile posting is self-serve. Company pages need the vetted Community Management API: registered legal organisation, commercial use, verified business email.
- **X**: pay-per-use, about $0.015 per post and $0.20 per post containing a link; whether a free tier still exists for new apps is not settled by the official docs. https://docs.x.com/x-api/getting-started/pricing
- **YouTube**: since 2 November 2026 uploads from a project Google has not verified are no longer forced to private (https://developers.google.com/youtube/v3/revision_history). 100 uploads a day per project. A "Personal mode" app works only for the Google Account that created it: no review, no warning screen, no 7-day sign-out. An "External" app in "Testing" ends each sign-in after 7 days; published and unverified it shows a warning and takes 100 people in total. https://support.google.com/cloud/answer/15549945
- **Pinterest**: a new app has Trial access: pins and boards are "only visible to their creator as Sandbox entities". On the normal address a Trial app is refused (403, code 29; reported in Pinterest's forum, not in its documents). The test area (`api-sandbox.pinterest.com`) has its own sign-in and its own boards, which only the API can make, and takes no video. Standard access needs a privacy policy and a video of the sign-in and a pin, also for a single user. Trial: 1,000 requests a day, 300 of them writes. Apps registered since 14 September 2026 can be refused a non-business account's boards. https://developers.pinterest.com/docs/key-concepts/access-tiers/ https://developers.pinterest.com/docs/developer-tools/sandbox/ https://community.pinterest.biz/t/frequently-asked-questions-pinterest-api/2083

## What one user with their own unreviewed app can do

| Platform | Outcome |
|---|---|
| X | Works fully; costs per post |
| LinkedIn profile | Works; needs a client secret and probably an HTTPS bounce page |
| LinkedIn company page | Not realistic |
| Facebook Page | Posts are probably visible only to the app's own role users until the app is reviewed |
| Instagram | Works for role users; images need a public URL. Not documented by Meta, but a post sent through Facebook Login from a development-mode app showed to logged-out visitors (checked 2026-12-18); the other two sign-ins not checked |
| Threads | Works for role users (testers); media needs a public URL. A post from an unreviewed app showed to logged-out visitors (checked 2026-12-18) |
| TikTok | Private posts only, on a private account; drafts possibly usable |
| YouTube | Works fully by Google's documents (read 2026-12-23); not run live |
| Pinterest | Pictures in Pinterest's test area, seen only by the owner; not run live |
