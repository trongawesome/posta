# Platform status

What Posta's core does for each of the five priority platforms (and Threads), what the tests prove, and what is still unproven. Written 2026-12-10.

"Stand-in server" means a local `wiremock` server that answers like the platform, as the platform's docs and Postiz's provider describe it. No test talks to a real platform. Every row under "Implemented" is covered by a test against a stand-in server unless the row says otherwise; the test file is `crates/posta-core/tests/<platform>.rs`.

"Needs a real account" lists what only a run against the real platform can settle. The setup guides in `docs/guides/` also carry `<!-- unverified label -->` markers where a button or menu name comes from the docs, not from the real screen (X 7, LinkedIn 4, Facebook 5, Instagram 3, Instagram through Facebook 7, Threads 6, TikTok 10).

## Live test results

First run against the real platforms, 2026-12-10, with an unpublished Meta developer app owned by the tester and the sign-in page at `https://posta.undivided.app/oauth/`.

| Platform | Confirmed on the live platform | Still open |
|---|---|---|
| Facebook Pages | Sign-in through the hosted sign-in page, with the browser returning to the app by itself. Page selection. Text post. Photo post. Post with a reply published as a comment. Scheduled post published at its time. | Whether posts from an unpublished app are visible to people without a role on the app (Facebook labels the audience "Public"; not yet checked logged out). Whether the scheduled post was published by Facebook with Posta closed. Several photos, video. |
| Threads | Sign-in through the hosted sign-in page. Text post. Reply chain (each post took about 25 seconds because of the 20-second readiness check). | Images, video and carousels (need a storage bucket). Visibility to non-testers. |

Found during the test: Facebook rejects sign-in with "Invalid Scopes" until every requested permission is added to the app's use case, and `pages_manage_engagement` also needs `pages_read_user_content` to be added. Since then Posta asks for those two comment permissions only when "Also post thread replies as comments" is turned on at connect time, and refuses a thread on a channel connected without them; the Facebook guide marks the step as optional. Instagram's `instagram_business_manage_comments` is handled the same way. Not yet re-run live.

Nothing else in this document has been run against a live platform. The same test found that the tester's Meta app offers no Instagram Login setup, which led to the Instagram through Facebook method below (not yet run live).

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

The sign-in page address is a setting (`Posta::set_sign_in_page_url`, or `POSTA_OAUTH_BOUNCE_URL`); the built-in value is the temporary domain above. The page itself is tested only by running its script against sample addresses; it is not deployed by this repository.

## X

| | |
|---|---|
| Implemented | Browser sign-in with PKCE as a public client (no secret), fixed loopback port. Text posts, reply settings, community, disclosures. Threads (each reply answers the previous post). Up to 4 pictures, or one video uploaded in chunks with processing polled. Weighted length (links 23, CJK 2): 280, or 4,000 with the post's "Verified account" setting, the first post's setting for replies, or the account's `verified` flag saved at sign-in. Postiz's error texts, rate-limit retries, token refresh with rotation, a create that may have reached X is never repeated. |
| Covered by stand-in tests | All of the above (`tests/x.rs`, 28 tests). |
| Not verifiable from official docs | Whether `verified` from `/2/users/me` always means the account may post 4,000 characters (Posta follows Postiz). Whether a free API tier still exists for new apps (PLATFORM-RULES.md). |
| Needs a real account | The real console screens and labels in the guide; pricing per post; that X accepts `http://127.0.0.1:8723/callback` as registered; long-post behaviour on a Premium account. |

## LinkedIn

| | |
|---|---|
| Implemented | Browser sign-in through Posta's sign-in page (standard flow, client secret, no PKCE), scope check, member id from `/v2/userinfo`. Text posts with mentions, links, up to 20 images (one or multi-image), WebP converted to JPEG, one video uploaded in the parts LinkedIn lists (ETags read from response headers) and posted when available. Thread replies as text comments on the first post. Post id from the `x-restli-id` header. Postiz's retry texts, refresh when LinkedIn gave a refresh token, reconnect otherwise. |
| Covered by stand-in tests | All of the above (`tests/linkedin.rs`), plus the shared sign-in page path (`tests/sign_in_page.rs`). |
| Not verifiable from official docs | The Developer Portal button and tab names marked in the guide. |
| Needs a real account | That LinkedIn accepts `https://posta.undivided.app/oauth/` and the page's forward to `127.0.0.1` completes in a real browser; `LinkedIn-Version: 202611` still being served; video processing times; the 150-posts-a-day limit. |

## Facebook Pages

| | |
|---|---|
| Implemented | Browser sign-in through Posta's sign-in page, short-lived then long-lived token, permission check of what was requested (`pages_show_list`, `pages_manage_posts`, `pages_read_engagement`; plus `pages_manage_engagement` and `pages_read_user_content` with the `comments` sign-in choice), granted permissions kept with the channel, Page choice, Page token stored. A thread on a channel known to lack `pages_manage_engagement` is refused when scheduling (channels from earlier versions, with nothing recorded, are left to Facebook). Text and link posts, photos uploaded unpublished then attached, video through the resumable upload. Thread replies as comments (text and at most one photo). Platform-side scheduling 10 minutes to 30 days ahead. Postiz's error texts; unclassified errors show Facebook's own nested message through the shared HTTP helper. |
| Covered by stand-in tests | All of the above (`tests/facebook.rs`). |
| Not verifiable from official docs | `published=false` with `scheduled_publish_time` on the resumable video flow (documented on `page/videos`, not shown in the Video API publishing guide; comment in `facebook.rs`). Whether the "Manage everything on your Page" use case offers `pages_manage_engagement` and `pages_show_list` under those names. |
| Needs a real account | Who can see posts from an app in development mode; that comments as the Page work with the requested permissions; the app dashboard labels in the guide. |

## Instagram (Instagram Login)

Shown in the app as Instagram, "Through Instagram". Usable only when the Meta app's Instagram use case offers "API setup with Instagram login"; a tester's app on 2026-12-10 did not (see the next section).

| | |
|---|---|
| Implemented | Browser sign-in through Posta's sign-in page, permission check of what was requested (`instagram_business_basic`, `instagram_business_content_publish`; plus `instagram_business_manage_comments` with the `comments` sign-in choice), granted permissions kept with the channel, long-lived token refreshed in its last week. Single image (PNG, GIF, WebP converted to JPEG), Reels, carousels up to 20 items, image and video Stories, all from the storage bucket by URL. Containers polled, then published; restart while polling resumes; a container already published is not published again. Thread replies as text comments (a first comment), refused when scheduling if the channel is known to lack the comment permission. A post with media is refused at scheduling time when no bucket is set up. |
| Covered by stand-in tests | All of the above (`tests/instagram.rs`). |
| Not verifiable from official docs | The use case name in the app wizard (guide step 3). Whether posts from an unreviewed app are public (PLATFORM-RULES.md). Whether Meta keeps or changes the trailing slash of the redirect address. |
| Needs a real account | That Instagram fetches from the bucket's presigned or public URLs; that the sign-in page forward completes; comment posting with `instagram_business_manage_comments` on an unreviewed app. |

## Instagram (through Facebook Login)

Added 2026-12-10 after a tester's Meta app offered only "API setup with Unified login" and "API setup with Facebook login" in its Instagram use case. Provider `instagram-facebook` (`src/providers/instagram_facebook.rs`), ported from Postiz `instagram.provider.ts`; publishing shares `IgGraph` with `instagram`, sign-in shares Facebook Login code with `facebook`. The UI shows one Instagram entry with two methods, "Through Facebook" first.

| | |
|---|---|
| Implemented | Browser sign-in with the main Meta App ID and secret through Posta's sign-in page (Facebook dialog, `auth_type=rerequest`), short-lived then long-lived user token stored as 59 days, permission check. Requested: `instagram_basic`, `pages_show_list`, `pages_read_engagement`, `instagram_content_publish`, `instagram_manage_comments`; required: all but `instagram_manage_comments`. Account choice among the Instagram accounts linked to the person's Pages (`/me/accounts` with `instagram_business_account`), with plain messages for no Pages and for Pages without a linked account. Page token stored for publishing, user token for status checks and permalinks (as Postiz). Single image (PNG, GIF, WebP converted to JPEG), Reels, carousels up to 20 items, image and video Stories, from the storage bucket by URL; containers polled, then published; restart while polling resumes. First comments as text comments; refused at scheduling time when the sign-in did not grant `instagram_manage_comments`. Postiz's error texts (as `instagram`), plus "Error validating access token" as a reconnect and Postiz's Page-specific `(#200)` text. No automatic renewal: the channel asks for a reconnect at 59 days (Postiz `refreshToken` returns nothing). Reuses the App ID and secret saved for Facebook Pages when none are saved for this method. |
| Covered by stand-in tests | All of the above (`tests/instagram_facebook.rs`, 22 tests). |
| Not verifiable from official docs | Whether container creation and `media_publish` need the Page token or accept the user token (Meta's page says both in different places; Posta follows Postiz: the Page token). The dashboard labels in the guide (use case name, "API setup with Facebook login", where the Add buttons are). Whether `pages_read_user_content` must be added for `instagram_basic` in this use case (Meta's permissions reference lists it as a dependency; not asked for in the sign-in). People whose Page role comes through Business Manager: Meta says they also need `ads_management` and `ads_read`, which Posta does not ask for; and Pages reachable only through Business Manager are not listed (Postiz walks `/me/businesses`, which needs `business_management`). The 100 versus 50 posts per 24 hours figure (Meta's page gives both). |
| Needs a real account | Everything: sign-in, the account list, posting, comments, the token lifetime. Nothing here has been run against Meta. |

## Threads

| | |
|---|---|
| Implemented | Browser sign-in through Posta's sign-in page (Threads app ID and secret, comma scopes `threads_basic`, `threads_content_publish`, `threads_manage_replies`, no PKCE), code exchange, then long-lived token; refreshed with `th_refresh_token` in its last week, refused without a request once past 60 days. Text posts (no bucket needed), one photo (JPEG, PNG) or video (MP4, MOV) with alt text, carousels of 2 to 20 items, "Made with AI" label; photos and videos from the storage bucket by URL, decided per post. Every post is a container polled until `FINISHED`, then `threads_publish`; carousel items first, then the parent. Restart while polling resumes; a container found `PUBLISHED` is not published again (the latest post is looked up instead). Thread replies as Threads replies (`reply_to_id` = previous post), text or media, published the same way. 500 characters with emoji counted as their UTF-8 bytes; at most 5 links. Postiz's error texts plus Meta's link-limit code. |
| Covered by stand-in tests | All of the above (`tests/threads.rs`, 26 tests). |
| Not verifiable from official docs | `fields=permalink` on a published post (taken from Postiz). Which characters Threads counts as emoji (`threads_length`). Whether the Graph API accepts the token as a Bearer header (Posta sends it as a parameter, as Meta's examples do). Whether the Deauthorize and Data Deletion callback fields must be filled in, and the tester invitation labels (guide). Whether posts from an unreviewed app are public. |
| Needs a real account | That `threads.com/oauth/authorize` and `graph.threads.com` (Meta's current pages; Postiz uses the `threads.net` hosts) answer as documented; that Threads accepts `https://posta.undivided.app/oauth/` and the sign-in page forward completes; that Threads fetches from the bucket's presigned or public URLs; reply posting with `threads_manage_replies` on an unreviewed app; the console labels in the guide. |

## TikTok

| | |
|---|---|
| Implemented | Browser sign-in (client key, hex SHA-256 PKCE, comma scopes) on any loopback port. Direct Post of a video (single or chunked upload, polled) and of photo posts up to 35 photos (PNG sent as JPEG, short side at most 1,080 px) pulled from the storage bucket. Inbox drafts ("Send to my TikTok inbox as a draft") for video and photos. Creator info tools for the posting screen, privacy required for Direct Post, disclosure rules. A photo post is refused at scheduling time when no bucket is set up; videos need none. |
| Covered by stand-in tests | All of the above (`tests/tiktok.rs`). |
| Not verifiable from official docs | Whether the private-only rule for unaudited apps applies to inbox drafts (PLATFORM-RULES.md). The sandbox form fields and labels marked in the guide. |
| Needs a real account | Domain or URL-prefix verification of the bucket address and TikTok pulling photos from it; the daily post cap; that `http://127.0.0.1:*/callback/` is accepted as registered. |
