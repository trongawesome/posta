# Platform status

What Posta's core does for each of the five priority platforms (and Threads), what the tests prove, and what is still unproven. Written 2026-12-10, live results updated 2026-12-11. One-page summary: [STATUS.md](STATUS.md).

"Stand-in server" means a local `wiremock` server that answers like the platform, as the platform's docs and Postiz's provider describe it. No test talks to a real platform. Every row under "Implemented" is covered by a test against a stand-in server unless the row says otherwise; the test file is `crates/posta-core/tests/<platform>.rs`.

Publishing on every platform (2026-12-10, CONTRACT.md "Publish at most once"): a request that publishes is never sent again after a 5xx, a broken connection or an answer that does not say whether it went out; the post goes to review. A rate-limited publish fails ("Nothing was published; try again later") instead of being re-sent as Postiz does, except where the platform recognises a repeat: Bluesky (record key fixed by the post, checked with `getRecord`; needs a real account to confirm `createRecord` accepts a client-chosen TID for `app.bsky.feed.post`), Mastodon (`Idempotency-Key`, the post id) and X reposts. Instagram settles a 5xx on `media_publish` with the container status.

"Needs a real account" lists what only a run against the real platform can settle. The setup guides in `docs/guides/` also carry `<!-- unverified label -->` markers where a button or menu name comes from the docs, not from the real screen (X 7, LinkedIn 4, Facebook 6, Instagram 3, Instagram through Facebook 6, Threads 6, TikTok 11).

## Live test results

Run against the real platforms on 2026-12-10, with unpublished developer apps owned by the tester (Meta apps in development mode) and the sign-in page at `https://posta.undivided.app/oauth/`.

| Platform | Confirmed on the live platform | Still open |
|---|---|---|
| Facebook Pages | Sign-in through the hosted sign-in page, with the browser returning to the app by itself. Page selection. Text post. Photo post. Post with a reply published as a comment. Scheduled post published at its time. | Whether posts from an unpublished app are visible to people without a role on the app (Facebook labels the audience "Public"; not yet checked logged out). Whether the scheduled post was published by Facebook with Posta closed. Several photos, video. |
| Instagram (through Facebook) | Sign-in with the main Meta App ID and secret, after the fix below for an empty Page list. The Instagram account listed and connected. An image post published to the real account. | Video (Reels), carousels, Stories and first comments. Whether people without a role on the app see the posts. The 59-day reconnect. |
| Threads | Sign-in through the hosted sign-in page. Text post. Reply chain (each post took about 25 seconds because of the 20-second readiness check). Image post through an R2 storage bucket with 15-minute signed links, so Meta accepts presigned addresses. | Video and carousels. Whether people without a role on the app see the posts. |
| LinkedIn | Sign-in through the hosted sign-in page. Text post with a link (LinkedIn showed it as a short `lnkd.in` link, with no preview card; audience public). Image post. | Link preview cards (an article card for a link post). Mentions. Video, several images, thread replies as comments. |

Added on 2026-12-11 (owner's accounts, same setup):

| Platform | Confirmed on the live platform | Still open |
|---|---|---|
| Facebook Pages | A second Page connected. Six posts published in total, including a scheduled one at 16:00. Reconnect with "Also read statistics" stopped on Facebook's "Invalid Scopes: read_insights": the test app's use case doesn't offer `read_insights` (the waiting screen now offers "Connect without statistics" at once). | Statistics. |
| Instagram, Unified login (`instagram-unified`) | Sign-in with the Meta App ID, secret and a configuration ID; Meta's business login; three Instagram accounts listed from `/me/assigned_instagram_accounts` and connected, with no Facebook Page. Connecting one already connected through Facebook made a duplicate channel, now fixed (one channel per account across methods). | Any post; the token's lifetime; whether `/me/permissions` answers for this token. |
| Threads | A second account connected (tester invitation accepted, browser switched to that account). Eight posts published in total, four with media, one with a reply chain. | Video, carousels, statistics. |
| Instagram, through Facebook | Comment replies: the media list with nested comments and `POST /{ig-comment-id}/replies`. | As above. |

Found during the test:

- Facebook rejects sign-in with "Invalid Scopes" until every requested permission is added to the app's use case, and `pages_manage_engagement` also needs `pages_read_user_content` to be added. Posta now asks for comment permissions only when "Comments: post and reply" is turned on at connect time, and refuses a thread on a channel connected without them. Facebook (`pages_manage_engagement`, `pages_read_user_content`), Instagram through Instagram (`instagram_business_manage_comments`) and Instagram through Facebook (`instagram_manage_comments`) all work this way. The comments choice itself has not been re-run live; the Facebook reply-as-comment result above was with the permissions added.
- The tester's Meta app offers no Instagram Login setup: its Instagram use case shows only "API setup with Unified login" and "API setup with Facebook login", there is no Instagram App ID or secret, and "Add more to this use case" only offers Webhooks. Hence the Instagram through Facebook method, now the default. The permissions were added on the Instagram use case's "Permissions and features" page (`instagram_basic`, `instagram_content_publish`, `instagram_manage_comments`; `pages_show_list` and `pages_read_engagement` were already there from the Page use case). `pages_read_user_content` was not offered there and was not needed.
- Sign-in granted every permission, but `GET /me/accounts` returned `{"data":[]}`, although `debug_token`'s `granular_scopes` listed the Page under `pages_show_list` and `pages_read_engagement` and the Instagram account under the `instagram_*` scopes. `/me/businesses` answered "(#100) Missing Permission". Posta now reads `debug_token` when the Page list is empty and fetches each `pages_show_list` Page by id (`facebook::pages`, used by Facebook Pages and Instagram through Facebook). With it the account was listed and the post went out. When the list is not empty Posta does not ask `debug_token` (one request saved per lookup; the live case was all or nothing).
- Which Pages the app may see is set on Facebook, not in Posta. Changing it on Facebook's sign-in screen was unreliable (the tester ended with none shared). The reliable place was Facebook, Settings & privacy, Settings, Business integrations, the app, View and edit, ticking the Page and the Instagram account. Posta's "no Pages" messages and the guide point there.

Everything else in this document has been checked only against stand-in servers.

## Mention search

Typing `@` in the composer searches accounts where Postiz does (`mention()` in its providers). None of this has been run against a live platform.

| Platform | Search | How | Not yet run live |
|---|---|---|---|
| X | Yes | Exact username: `GET /2/users/by/username/{username}` (Postiz x.provider.ts:1740). Found accounts are kept and offered again by name. Sent as `@username`. | Yes |
| Bluesky | Yes | `app.bsky.actor.searchActors`, 10 results (Postiz bluesky.provider.ts:1065). Sent as `@handle`, with a mention facet resolved through `com.atproto.identity.resolveHandle`. | Yes |
| LinkedIn | No | Postiz looks up companies by vanity name; that needs `rw_organization_admin` (Community Management API), which Posta's sign-in does not request. People cannot be searched. The composer says so. | Yes |
| Threads | No | Postiz's search is commented out. Typed `@username` is sent as written. | Yes |
| Mastodon | No | Postiz has none. Typed `@user@server` is sent as written. | Yes |
| Facebook, Instagram, TikTok | No | Postiz has none. | Yes |

## Sign-in addresses

| Platform | Redirect address Posta shows (to register) | How it reaches Posta |
|---|---|---|
| X | `http://127.0.0.1:8723/callback` | Fixed loopback port |
| TikTok | `http://127.0.0.1:*/callback/` | Loopback, any port (Login Kit for Desktop wildcard) |
| LinkedIn | `https://posta.undivided.app/oauth/` | Posta's sign-in page (`docs/bounce/`), which forwards to the loopback port named in `state` |
| Facebook | `https://posta.undivided.app/oauth/` | Same page |
| Instagram (both methods) | `https://posta.undivided.app/oauth/` | Same page (for "Through Facebook", the same Facebook Login setting as Facebook Pages) |
| Threads | `https://posta.undivided.app/oauth/` | Same page |
| YouTube | Nothing to register | Loopback, any port (Google "Desktop app" client) |
| Pinterest (both ways) | `https://posta.undivided.app/oauth/` | Same page |
| Mastodon | Nothing to register: Posta registers `http://127.0.0.1:8724/mastodon/callback` on the server itself | Fixed loopback port |

The sign-in page address is a setting (`Posta::set_sign_in_page_url`, or `POSTA_OAUTH_BOUNCE_URL`); the built-in value is the temporary domain above. The page itself is tested only by running its script against sample addresses; it is not deployed by this repository.

## X

| | |
|---|---|
| Implemented | Browser sign-in with PKCE as a public client (no secret), fixed loopback port. Text posts, reply settings, community, disclosures. Threads (each reply answers the previous post). Up to 4 pictures, or one video uploaded in chunks with processing polled. Weighted length (links 23, CJK 2): 280, or 4,000 with the post's "Verified account" setting, the first post's setting for replies, or the account's `verified` flag saved at sign-in. Postiz's error texts, token refresh with rotation, a create that may have reached X is never repeated (a 5xx goes to review; a rate-limited post fails with "Nothing was published" instead of being re-sent as Postiz does; a repost is re-sent after a rate limit, since X keeps one per account). |
| Covered by stand-in tests | All of the above (`tests/x.rs`, 28 tests). |
| Not verifiable from official docs | Whether `verified` from `/2/users/me` always means the account may post 4,000 characters (Posta follows Postiz). Whether a free API tier still exists for new apps (PLATFORM-RULES.md). |
| Needs a real account | The real console screens and labels in the guide; pricing per post; that X accepts `http://127.0.0.1:8723/callback` as registered; long-post behaviour on a Premium account. |

## LinkedIn

| | |
|---|---|
| Implemented | Browser sign-in through Posta's sign-in page (standard flow, client secret, no PKCE), scope check, member id from `/v2/userinfo`. Text posts with mentions, links, up to 20 images (one or multi-image), WebP converted to JPEG, one video uploaded in the parts LinkedIn lists (ETags read from response headers) and posted when available. Thread replies as text comments on the first post. Post id from the `x-restli-id` header. Postiz's retry texts, refresh when LinkedIn gave a refresh token, reconnect otherwise. |
| Covered by stand-in tests | All of the above (`tests/linkedin.rs`), plus the shared sign-in page path (`tests/sign_in_page.rs`). |
| Not verifiable from official docs | The Developer Portal button and tab names marked in the guide. |
| Added in 0.15, not run live | PDF carousel ("Post images as a carousel"): the images drawn on PDF pages (`linkedin::images_to_pdf`, checked to open in macOS PDFKit), `POST /rest/documents?action=initializeUpload`, one `PUT` with `Content-Type: application/pdf`, `content.media {title, id}`, one grace check. Stand-in tests in `tests/linkedin.rs`. Whether a member token may upload documents (Postiz does so) is not confirmed. |
| Needs a real account | Link preview cards (live, a link post showed a short `lnkd.in` link and no card); mentions; video processing times; the 150-posts-a-day limit. (Sign-in through the sign-in page, a text post with a link and an image post ran live on 2026-12-10, see above.) |

## Facebook Pages

| | |
|---|---|
| Implemented | Browser sign-in through Posta's sign-in page, short-lived then long-lived token, permission check of what was requested (`pages_show_list`, `pages_manage_posts`, `pages_read_engagement`; plus `pages_manage_engagement` and `pages_read_user_content` with the `comments` sign-in choice), granted permissions kept with the channel, Page choice (from `/me/accounts`, or, when that is empty, the Pages `debug_token` names under `pages_show_list`, read by id), Page token stored. A thread on a channel known to lack `pages_manage_engagement` is refused when scheduling (channels from earlier versions, with nothing recorded, are left to Facebook). Text and link posts, photos uploaded unpublished then attached, video through the resumable upload. Thread replies as comments (text and at most one photo). Platform-side scheduling 10 minutes to 30 days ahead. Postiz's error texts; unclassified errors show Facebook's own nested message through the shared HTTP helper. |
| Covered by stand-in tests | All of the above (`tests/facebook.rs`). |
| Not verifiable from official docs | `published=false` with `scheduled_publish_time` on the resumable video flow (documented on `page/videos`, not shown in the Video API publishing guide; comment in `facebook.rs`). Whether the "Manage everything on your Page" use case offers `pages_manage_engagement` and `pages_show_list` under those names. |
| Added in 0.15, not run live | Stories (each photo or video its own story; photos uploaded unpublished then `photo_stories`; videos through `video_stories` start, the `file_url` header (storage bucket) and finish), one story published per check after an arm-and-confirm step so an interrupted publish is never repeated. Background (`text_format_preset_id`) on text-only posts of up to 130 characters, retried once without it only when Facebook refuses it with a 4xx naming `text_format_preset_id` (an unknown error or a 5xx goes to review, never re-sent). "Made with AI": `is_ai_generated` edit of the live post, after the video is ready for a video, on the story call for stories. Stories and labelled posts are sent from this computer. Stand-in tests in `tests/facebook.rs`. The preset names are approximate (Facebook keeps no list). |
| Needs a real account | Who can see posts from an app in development mode; video and several photos; the app dashboard labels in the guide. (Sign-in, text, photo, a reply as a comment and a scheduled post ran live on 2026-12-10, see above.) |

## Instagram (Instagram Login)

Shown in the app as Instagram, "Through Instagram". Usable only when the Meta app's Instagram use case offers "API setup with Instagram login"; a tester's app on 2026-12-10 did not (see the next section).

| | |
|---|---|
| Implemented | Browser sign-in through Posta's sign-in page, permission check of what was requested (`instagram_business_basic`, `instagram_business_content_publish`; plus `instagram_business_manage_comments` with the `comments` sign-in choice), granted permissions kept with the channel, long-lived token refreshed in its last week. Single image (PNG, GIF, WebP converted to JPEG), Reels, carousels up to 20 items, image and video Stories, all from the storage bucket by URL. Containers polled, then published; restart while polling resumes; a container already published is not published again. Thread replies as text comments (a first comment), refused when scheduling if the channel is known to lack the comment permission. A post with media is refused at scheduling time when no bucket is set up. |
| Covered by stand-in tests | All of the above (`tests/instagram.rs`). |
| Not verifiable from official docs | The use case name in the app wizard (guide step 3). Whether posts from an unreviewed app are public (PLATFORM-RULES.md). Whether Meta keeps or changes the trailing slash of the redirect address. |
| Added in 0.15, not run live | Collaborators (up to 3, leading @ removed, not on stories; on a single item or the carousel container), Trial Reels (`trial_params` with `MANUAL` or `SS_PERFORMANCE`, one video only) and "Made with AI" (`is_ai_generated`, on the carousel container rather than its items). Sent as JSON body values with Postiz's values (Postiz puts them in the query string). Shared with Instagram through Facebook. Stand-in tests in `tests/instagram.rs`. |
| Needs a real account | That Instagram fetches from the bucket's presigned or public URLs; that the sign-in page forward completes; comment posting with `instagram_business_manage_comments` on an unreviewed app. |

## Instagram (through Facebook Login)

Added 2026-12-10 after a tester's Meta app offered only "API setup with Unified login" and "API setup with Facebook login" in its Instagram use case. Provider `instagram-facebook` (`src/providers/instagram_facebook.rs`), ported from Postiz `instagram.provider.ts`; publishing shares `IgGraph` with `instagram`, sign-in shares Facebook Login code with `facebook`. The UI shows one Instagram entry with two methods, "Through Facebook" first.

| | |
|---|---|
| Implemented | Browser sign-in with the main Meta App ID and secret through Posta's sign-in page (Facebook dialog, `auth_type=rerequest`), short-lived then long-lived user token stored as 59 days, permission check. Requested and required: `instagram_basic`, `pages_show_list`, `pages_read_engagement`, `instagram_content_publish`; plus `instagram_manage_comments` with the `comments` sign-in choice (off by default). Channels connected before the choice existed keep the permissions they were granted under this provider's own `permissions` key, so those with `instagram_manage_comments` keep taking first comments. Account choice among the Instagram accounts linked to the person's Pages (`/me/accounts` with `instagram_business_account`; when that is empty, the Pages `debug_token` names, read by id), with plain messages for no Pages and for Pages without a linked account that point to Facebook's Business integrations settings. Page token stored for publishing, user token for status checks and permalinks (as Postiz). Single image (PNG, GIF, WebP converted to JPEG), Reels, carousels up to 20 items, image and video Stories, from the storage bucket by URL; containers polled, then published; restart while polling resumes. First comments as text comments; refused at scheduling time when the channel was connected without `instagram_manage_comments`. Postiz's error texts (as `instagram`), plus "Error validating access token" as a reconnect and Postiz's Page-specific `(#200)` text. No automatic renewal: the channel asks for a reconnect at 59 days (Postiz `refreshToken` returns nothing). Reuses the App ID and secret saved for Facebook Pages when none are saved for this method. |
| Covered by stand-in tests | All of the above (`tests/instagram_facebook.rs`, 27 tests). |
| Not verifiable from official docs | Whether container creation and `media_publish` need the Page token or accept the user token (Meta's page says both in different places; Posta follows Postiz: the Page token). The dashboard labels still marked in the guide (use case name, Create app, Facebook Login for Business, App settings). People whose Page role comes through Business Manager: Meta says they also need `ads_management` and `ads_read`, which Posta does not ask for; and Pages reachable only through Business Manager are not listed (Postiz walks `/me/businesses`, which needs `business_management`). The 100 versus 50 posts per 24 hours figure (Meta's page gives both). |
| Needs a real account | Video (Reels), carousels, Stories, first comments (and the `comments` sign-in choice), the token lifetime. (An image post from the development-mode app showed to logged-out visitors, checked 2026-12-18.) Sign-in, the account list (through the `debug_token` fallback) and an image post ran live on 2026-12-10, see above. |

## Threads

| | |
|---|---|
| Implemented | Browser sign-in through Posta's sign-in page (Threads app ID and secret, comma scopes `threads_basic`, `threads_content_publish`, `threads_manage_replies`, no PKCE), code exchange, then long-lived token; refreshed with `th_refresh_token` in its last week, refused without a request once past 60 days. Text posts (no bucket needed), one photo (JPEG, PNG) or video (MP4, MOV) with alt text, carousels of 2 to 20 items, "Made with AI" label; photos and videos from the storage bucket by URL, decided per post. Every post is a container polled until `FINISHED`, then `threads_publish`; carousel items first, then the parent. Restart while polling resumes; a container found `PUBLISHED` is not published again (the latest post is looked up instead). Thread replies as Threads replies (`reply_to_id` = previous post), text or media, published the same way. 500 characters with emoji counted as their UTF-8 bytes; at most 5 links. Postiz's error texts plus Meta's link-limit code. |
| Covered by stand-in tests | All of the above (`tests/threads.rs`, 26 tests). |
| Not verifiable from official docs | `fields=permalink` on a published post (taken from Postiz). Which characters Threads counts as emoji (`threads_length`). Whether the Graph API accepts the token as a Bearer header (Posta sends it as a parameter, as Meta's examples do). Whether the Deauthorize and Data Deletion callback fields must be filled in, and the tester invitation labels (guide). |
| Needs a real account | Video and carousels from the bucket; the console labels in the guide. (A post with an image from the unreviewed app showed to logged-out visitors, checked 2026-12-18.) (Sign-in through the sign-in page, a text post, a reply chain and an image post from an R2 bucket with 15-minute signed links ran live on 2026-12-10, see above.) |

## TikTok

| | |
|---|---|
| Implemented | Browser sign-in (client key, hex SHA-256 PKCE, comma scopes) on any loopback port. Direct Post of a video (single or chunked upload, polled) and of photo posts up to 35 photos (PNG sent as JPEG, short side at most 1,080 px) pulled from the storage bucket. Inbox drafts ("Send to my TikTok inbox as a draft") for video and photos. Creator info tools for the posting screen, privacy required for Direct Post, disclosure rules. A photo post is refused at scheduling time when no bucket is set up; videos need none. |
| Covered by stand-in tests | All of the above (`tests/tiktok.rs`). |
| Not verifiable from official docs | Whether the private-only rule for unaudited apps applies to inbox drafts (PLATFORM-RULES.md). The sandbox form fields and labels marked in the guide. |
| Needs a real account | Domain or URL-prefix verification of the bucket address and TikTok pulling photos from it; the daily post cap; that `http://127.0.0.1:*/callback/` is accepted as registered. |

## YouTube

**Not run live.** Added 2026-12-23. Everything below is proven only against a stand-in for Google's API.

| | |
|---|---|
| Implemented | Browser sign-in with the person's own Google "Desktop app" client (PKCE, any loopback port, refresh). One MP4 video per post with title, description, tags, visibility, "made for kids", "altered or AI content" and a thumbnail. Upload in parts of 8 MB, with progress; carries on after a restart or a lost connection, and stops if the file changed. A public video at least 15 minutes ahead is uploaded at once and held by YouTube (`publishAt`), so the computer can be off; unlisted and private ones are uploaded at once too, as they stay, so an unlisted link works before its time. Editing, moving and deleting a scheduled video while it is uploading or while YouTube holds it. At its time Posta asks YouTube what became of the video before calling it published. |
| Covered by stand-in tests | All of the above (`tests/youtube.rs`, `tests/held.rs`). |
| Not verifiable from official docs | The words of Google's sign-in and warning screens. Whether a Personal mode app can choose a channel that belongs to a Brand Account. |
| Needs a real account | A private upload; a public video 20 minutes ahead with the computer off at its time; one scheduled video edited and moved; one deleted; each checked in YouTube Studio. The labels in the guide. |

## Pinterest

**Not run live.** Added 2026-12-23. Everything below is proven only against a stand-in for Pinterest's API, and the relay's part with the real relay program running locally.

| | |
|---|---|
| Implemented | Two ways to connect, `pinterest` (Standard access, public pins) and `pinterest-sandbox` (Trial access, Pinterest's test area), with the same app ID and secret. Sign-in through Posta's sign-in page; every renewal's new key is kept. Boards from every page. A pin from one picture (sent in the request; WebP as JPEG), 2 to 5 pictures of one size, or one video (registered, sent with every field Pinterest gives, checked until processed) with a chosen cover or second. Title, description, link, alt text. Creating a pin is never repeated: an unclear answer goes to review. The relay sends pictures, carousels and videos up to 40 MB, and Posta takes back the sign-in the relay renewed. |
| Covered by stand-in tests | All of the above (`tests/pinterest.rs`, `tests/relay_plan.rs`, `tests/relay_e2e.rs`). |
| Not verifiable from official docs | That code 29 is what a Trial app gets on the normal address (from Pinterest's forum). Whether Pinterest reads a picture's address while it creates the pin (the relay deletes the picture after that). Whether a local return address would work. The app form's fields. |
| Needs a real account | In the test area: a board made with the guide's command, a picture from this computer, a picture through the relay with the computer off. After Pinterest's approval: a public picture, a carousel, a video from this computer, a video through the relay. The labels in the guide. |

## Mastodon

| | |
|---|---|
| Implemented | Sign-in on the person's own server (CONTRACT.md "Additions 0.18"): the address checked (https, a host name, no credentials, port, path or query, not this computer or a local network), Posta registered on the server (`POST /api/v1/apps`, client name "Posta", redirect `http://127.0.0.1:8724/mastodon/callback`, scopes `read:accounts read:statuses write:statuses write:media`), the registration kept per server and reused, PKCE `S256` when `/.well-known/oauth-authorization-server` lists it (else the plain code flow with `state`), code exchange at `/oauth/token`, account from `verify_credentials`. Every sign-in request through the network guard (public addresses only, no redirects, 1 MB answers). Removing the channel revokes the token (`POST /oauth/revoke`). A pasted access token still works (Advanced). Publishing: text, up to 4 attachments through the v2 media API with alt text, thread replies, visibility, `Idempotency-Key`. |
| Covered by stand-in tests | Sign-in (`tests/mastodon_sign_in.rs`, 11 tests, and unit tests in `mastodon.rs` for the network guard), publishing (`tests/mastodon.rs`), statistics (`tests/analytics.rs`). |
| Not verifiable from official docs | Whether Mastodon accepts a loopback redirect on another port than the registered one (RFC 8252 7.3; Posta uses a fixed port, so it does not matter unless the port is busy). Which servers close `POST /api/v1/apps`. |
| Needs a real account | The whole sign-in against mastodon.social (registration, the authorize page, PKCE, the token's `scope`, revoke). Servers with the same API that Posta has only reasoned about: GoToSocial, Pleroma, Akkoma, Firefish/Iceshrimp, Misskey's Mastodon API. Each must accept granular scopes, `/oauth/revoke` and the `Idempotency-Key`; none was tried. |

## Analytics

Added 2026-12-10, ported from Postiz (`reference/postiz-app`, commit `820a02f0`). **Not run against any real platform**: every row below is checked only against stand-in servers (`crates/posta-core/tests/analytics.rs`, 22 tests: for each platform the normal answer, a missing permission, an empty answer, a rate limit and an expired sign-in). Statistics are read live when asked for and kept in memory for an hour (Postiz caches for an hour too); nothing is stored in the database. Each platform asks for its statistics permission only with the sign-in choice "Also read statistics (Analytics)" (key `analytics`, off by default). A channel connected without it shows what to add and a reconnect button; a channel with no recorded permissions (older channels) is left to the platform to refuse. A rate limit answers "try later" without waiting; an expired sign-in is renewed once where the platform allows it, otherwise the channel is marked for reconnecting. Additions 0.14 (also checked only against stand-in servers, 15 more tests in the same file): X, Threads, Bluesky and Mastodon; LinkedIn answers "not available" with the reason.

| Platform | Permission | Channel statistics | Post statistics | Needs a real account |
|---|---|---|---|---|
| Facebook Pages | `read_insights` | 7, 30 or 90 days, with the period before. `GET /{page}/insights` `page_total_media_view_unique`, `page_media_view`, `page_post_engagements`, `page_daily_follows`, `period=day` (Postiz `facebook.provider.ts` 1243-1330) | Feed posts: `GET /{post}/insights` `post_total_media_view_unique`, `post_reactions_by_type_total`, `post_clicks`, `post_clicks_by_type`, with reaction and click-type breakdowns. Videos and Reels: `GET /{video}/video_insights` (Postiz 1380-1520) | That `read_insights` is offered in the "Manage everything on your Page" use case; that the 2025 metric names (`page_total_media_view_unique`, `page_media_view`) answer for a small Page; the error codes Posta reads as a rate limit (4, 17, 32, 613, 80001-80009) and as a missing permission (10, 200-299) |
| Instagram (through Facebook) | `instagram_manage_insights` | 7 or 30 days, no period before (Postiz has none). `GET /{ig-user}/insights` followers and reach per day, then likes, views, comments, shares, saves and replies as totals, accounts engaged, reposts and total interactions when offered, and breakdowns by content type, follow type and follower type (Postiz `instagram.provider.ts` 1252-1470), with the Page token | `GET /{media}/insights` by media type: Reels, Stories (with a fallback when Stories metrics are refused), feed posts; watch time in seconds and minutes, skip rate in percent (Postiz 1529-1735) | That the Page token reads insights; the metric names on a real account; Stories older than 24 hours |
| Instagram (Instagram Login) | `instagram_business_manage_insights` | The same requests on `graph.instagram.com` with the Instagram token (Postiz `instagram.standalone.provider.ts` 317-347) | As above | That the Instagram Login app offers the permission; everything in the row above |
| TikTok | `user.info.stats`, `video.list` | Counts as of now, whatever period is chosen (as Postiz): `GET /v2/user/info/` followers, following, likes, videos; `POST /v2/video/list/` the latest 20 videos, then `POST /v2/video/query/` their views, likes, comments and shares summed (Postiz `tiktok.provider.ts` 1037-1180). The scopes TikTok granted are now kept with the channel at sign-in | `POST /v2/video/query/` views, likes, comments, shares for the published video (Postiz 1213-1265). Drafts sent to the inbox have no public id, so they answer "not available" | Whether a sandbox app may add `user.info.stats` and `video.list` (the Display API product may be needed); the answer shape on a real account; the error codes for a missing scope |
| X | None beyond the sign-in's `tweet.read` and `users.read`; no sign-in choice. Needs X API access that includes reads (X bills reads like posts) | 7, 30 or 90 days, no period before (Postiz leaves it off because X bills every read). `GET /2/users/{id}/tweets?tweet.fields=public_metrics&exclude=replies,retweets&start_time=&max_results=100`, every page (up to 33), impressions, likes, reposts, replies, quotes and bookmarks added up over the posts published in the period (Postiz `x.provider.ts` 1515-1648). Posta leaves out `end_time` for the current period (Postiz sends the end of today, in the future) | `GET /2/tweets/{id}?tweet.fields=public_metrics,created_at` (Postiz 1650-1740) | What X answers when the app's access does not include reads (Posta reads any 403 that is not a suspension that way, and Postiz's `usage-capped` as "try later"); the cost of a 90-day view; that `start_time` without `end_time` is accepted on the user timeline |
| Threads | `threads_manage_insights`, sign-in choice `analytics` (Postiz always asks for it) | 7 or 30 days, with the period before. `GET /v1.0/{user}/threads_insights?metric=views,likes,replies,reposts,quotes&period=day&since=&until=`: views per day, the others as period totals (Postiz `threads.provider.ts` 775-810). Threads does not report granted permissions, so a channel without the permission is told so by Threads' refusal (code 10 or 200-299) | `GET /v1.0/{media}/insights?metric=views,likes,replies,reposts,quotes` (Postiz 882-945) | That the use case offers `threads_manage_insights` to an unreviewed app; that `graph.threads.com` answers these as `graph.threads.net` does for Postiz; the error code for a missing permission; `until` at the end of today (as Postiz) |
| Bluesky | None (public data, read from `public.api.bsky.app` without signing in, as Postiz does for posts) | Followers, following and posts as of now: `app.bsky.actor.getProfile` (`followersCount`, `followsCount`, `postsCount` from the `profileViewDetailed` lexicon; Postiz has no Bluesky channel statistics) | `app.bsky.feed.getPosts?uris=` likes, reposts, replies, quotes, bookmarks (Postiz `bluesky.provider.ts` 853-930) | The public AppView's rate limits; accounts on other servers (Postiz says the AppView indexes them) |
| Mastodon | None: the sign-in asks for `read:accounts` and `read:statuses`, and a pasted token has read access (its setup asks for read and write). A token without it answers "needs permission" | Followers, following and posts as of now: `GET /api/v1/accounts/verify_credentials` (`followers_count`, `following_count`, `statuses_count`; Postiz has no Mastodon channel statistics) | `GET /api/v1/statuses/{id}` favourites, boosts, replies, quotes (Postiz `mastodon.provider.ts` 622-683; Postiz sends no token, Posta sends its token so followers-only posts work) | `quotes_count` on servers that have it; the 403 text for a token without read access |
| LinkedIn | Not available | Not available: Postiz has no statistics for personal profiles, and its Page statistics (`linkedin.page.provider.ts` 361-620) need the organization permissions of the Community Management API, which LinkedIn grants only after a review. The Analytics screen says so | Not available, same reason | Whether a self-serve app could read anything about a member's own posts |

## Posts on the platform

Added 2026-12-10 (CONTRACT.md "Additions 0.18"). **Not run against any real platform**: checked only against stand-in servers (`crates/posta-core/tests/platform_posts.rs`). Listing is a read; a live edit is sent once, like a publish.

| Platform | Listing your latest posts | Changing a live post's text | Needs a real account |
|---|---|---|---|
| Mastodon | Yes, with the pasted token's read access | Yes, Mastodon 3.5 or later; replies too | That an older server answers 404 (shown as "needs Mastodon 3.5"); 403 for a token without write access |
| Bluesky | Yes, from the public AppView, no sign-in needed | No: the protocol has no edit | |
| X | Yes, only when the person asks: X bills every read | No: the API has no edit | That `max_results` below 5 is refused (Posta asks for at least 5) |
| LinkedIn | No: reading posts needs `r_member_social`, which LinkedIn gives only to approved partners | Yes, the first post (`w_member_social`, already granted); not comments | The escaping of `commentary` in a partial update, and that the sign-in's permission covers it |
| Facebook Pages | Yes (`pages_read_engagement`, already asked for) | Yes, feed posts; not stories, videos, reels or comments | That the Page token may edit a message posted through the app |
| Instagram (both sign-ins) | Yes, with the posting permissions | No: the API can't change a caption | |
| Threads | Yes, with the posting permissions; reposts left out | No | |
| TikTok | Only with the sign-in choice "analytics" (`video.list`) | No | |

TikTok posts sent to the inbox, or published before TikTok gives them a public id, keep a provisional id; Posta asks TikTok's publish status again at growing intervals (2 minutes up to a day, about 4 days in all) and stores the public address when it appears, or stops. Private posts (only me, friends) never get one. **Needs a real account**: what the status answers once the person posts an inbox draft.

## Instagram through Unified login (`instagram-unified`)

Added 2026-12-11, after Meta's page said "API setup with Instagram login is not available for newer apps". Provider `instagram-unified` (`src/providers/instagram_unified.rs`), written from Meta's Unified login pages (not in Postiz). The UI shows it as the third Instagram method, "Through Instagram (Unified login)"; guide: [guides/instagram-unified.md](guides/instagram-unified.md).

| | |
|---|---|
| Sign-in | Facebook Login for Business: `dialog/oauth` with `config_id` and no `scope`; one code exchange with the Meta App ID and secret, giving a business integration system user token (no long-lived exchange, no refresh) |
| Accounts | `/me/assigned_instagram_accounts`, then the chosen account's details; no Facebook Page involved |
| Publishing, comments, statistics, relay | Shared with `instagram-facebook` (`IgGraph`, `IgInsights`, `IgRelay`), one token for everything |
| Permissions | From the configuration; checked with `/me/permissions` when that answers |
| Covered by stand-in tests | Sign-in URL, code exchange, accounts, choosing, an image post, errors (`tests/instagram_unified.rs`, 7 tests) |
| Not yet verified live | Everything: the dashboard labels, whether `/me/permissions` answers for a system user token, the token's lifetime and renewal |
