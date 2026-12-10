# Connect Instagram to Posta through Facebook

Use this guide when your Meta app's Instagram use case shows **API setup with Facebook login**. That is what most Meta apps show today. If it shows **API setup with Instagram login** instead, you can also use [instagram.md](instagram.md).

## What you'll be able to do

- Publish photos, videos (as Reels), carousels (up to 20 items) and Stories to your Instagram professional account from Posta.
- Add text comments under your post, such as a first comment: each reply in a Posta thread becomes a comment.
- Post up to 100 times in 24 hours. That is Instagram's limit for posts made through its API.

## What you won't

- Post without a storage bucket (online file storage Instagram can fetch from). Instagram only takes photos and videos from a public web address, and photos only as JPEG. Set up a bucket first: see [storage-bucket.md](storage-bucket.md).
- Count on the public seeing your posts. Your app stays unpublished (Meta's development mode). Meta does not say whether posts from an unreviewed app are public.
- Post when your computer is off. Instagram has no way to hold a post until later, so Posta sends it at the scheduled time from your computer.
- Stay signed in for more than about 60 days. Facebook sign-ins can't be renewed automatically. Posta asks you to reconnect when it ends.
- Add shopping tags, collaborators or music.

If you would rather skip this setup, "Connect with Posta" will connect Instagram in one click, with no bucket needed. It is coming later and will be part of the paid service.

## Before you start

You will use a developer app: a registration that lets Posta post for you. It lives in your own Meta developer account. If you already made one for Facebook Pages in Posta, use the same app.

- An Instagram professional account (Business or Creator). A personal account will not work. To switch, search "switch to a professional account" in the Instagram Help Center.
- A Facebook Page you manage, with your Instagram account linked to it. To link them, search "connect Instagram to a Facebook Page" in the Facebook Help Center.
- A Facebook account, to sign in to Meta for Developers. It must be the account that manages the Page.
- A storage bucket connected in Posta. See [storage-bucket.md](storage-bucket.md).
- Posta open on the Instagram setup screen, with **Through Facebook** selected, so you can copy the values it shows you.

## Values Posta shows you

| Placeholder | What it is |
|---|---|
| `{{redirect_uri}}` | The return address: where Facebook sends you back to Posta after you sign in. It is Posta's sign-in page, `https://posta.undivided.app/oauth/`, unless you changed it in Posta. It is the same address as for Facebook Pages. |

## Steps

1. Go to [developers.facebook.com/apps](https://developers.facebook.com/apps/) and sign in with Facebook.
2. Open the app you made for Facebook Pages in Posta. If you have none, click **Create app**, enter an app name, for example `Posta for <your name>`, and your contact email, and click **Next**. <!-- unverified label -->
3. Add the Instagram use case. In an existing app, click **Add use case** on the Dashboard. In a new app, it is the use case list you see next. Choose **Manage messaging and content on Instagram**, then follow the screens to the dashboard. <!-- unverified label: the use case name is from Meta's mapping table; the "Add use case" button is not confirmed -->
4. In the left menu, open the Instagram use case. It shows **API setup with Facebook login** and **API setup with Unified login**. Open **API setup with Facebook login**. Posta does not use Unified login. <!-- unverified label: names reported by a tester on 2026-12-10, not seen by us -->
5. Click **Add** next to each of these permissions: `instagram_basic`, `instagram_content_publish`, `instagram_manage_comments`, `pages_show_list`, `pages_read_engagement` and `pages_read_user_content`. Some may already be added. <!-- unverified label: where the Add buttons are -->
6. Check that every permission in step 5 says it is added. Meta refuses the sign-in if Posta asks for one that is missing. Meta also needs `pages_read_user_content` before it accepts `instagram_basic`, even though Posta does not ask for it.
7. In the left menu, click **Facebook Login for Business**, then **Settings**. <!-- unverified label -->
8. Under **Client OAuth settings**, check **Valid OAuth Redirect URIs**. If `{{redirect_uri}}` is not there yet, paste it exactly as Posta shows it, with the slash at the end, and click **Save changes**. If you set up Facebook Pages in Posta with this app, it is already there.
9. Leave the app unpublished. It works for you and anyone with a role on it.
10. In the left menu, open **App settings**, then **Basic**. Copy the **App ID**. <!-- unverified label -->
11. Click **Show** next to **App secret**, enter your Facebook password if asked, and copy it. <!-- unverified label -->
12. In Posta, paste both values. If Posta already has them saved for Facebook Pages, it offers to use those: leave the fields empty.
13. Click the button to sign in. Your browser opens Facebook. Select the Page your Instagram account is linked to, and approve every permission.
14. Back in Posta, choose your Instagram account.

## Copy these into Posta

| On Meta's screen (App settings, Basic) | Posta field |
|---|---|
| App ID | Client ID |
| App secret | Client secret |

These are the same values as for Facebook Pages. Do not use the Instagram App ID from Instagram's Business login settings: that is for the other method. Keep the App secret private. If it leaks, reset it on the same Basic page.

## If something goes wrong

| Problem | Fix |
|---|---|
| Facebook shows "Invalid Scopes" followed by a permission name when you sign in | That permission is not added to your app. Go back to step 5, click **Add** next to the permission Facebook named, then sign in again. If Facebook then names another one, add that one too. |
| Facebook says the address is not allowed | The address in Valid OAuth Redirect URIs differs from Posta's. Copy `{{redirect_uri}}` from Posta again and paste it exactly. |
| Posta says Facebook shared no Pages | Sign in again and, on Facebook's screen, select the Page your Instagram account is linked to. |
| Posta says none of your Pages has an Instagram account linked | Link your Instagram professional account to one of your Pages, then sign in again. A personal Instagram account cannot be linked this way: switch it to professional first. |
| Posta says a permission is missing | Go back to step 5 and check that every permission is added, then sign in again and approve every permission. |
| Posta refuses a first comment and names `instagram_manage_comments` | You did not allow comments when you signed in. Add `instagram_manage_comments` (step 5), then reconnect the channel. Posts without comments still work. |
| Posta says you have no permission to manage the Page | Ask a Page admin to give your Facebook account full access to the Page, then reconnect. |
| Posta cannot post an image | Check your storage bucket in Posta. The image must be reachable at a public address. |
| Posta asks you to reconnect after about two months | Facebook sign-ins last about 60 days. Reconnect the channel from Posta's Channels screen. |
| "access_denied" | You cancelled the Facebook screen. Start again and approve. |

## Sources

- https://developers.facebook.com/docs/instagram-platform/content-publishing (permissions for Facebook Login: `instagram_basic`, `instagram_content_publish`, `pages_read_engagement`; 20 items per carousel; 100 API posts in 24 hours)
- https://developers.facebook.com/docs/permissions/reference/instagram_manage_comments (its dependencies: `instagram_basic`, `pages_read_engagement`, `pages_show_list`; `instagram_basic` depends on `pages_read_user_content` and `pages_show_list`)
- https://developers.facebook.com/documentation/development/create-an-app/use-cases-permission-mapping
- https://developers.facebook.com/docs/facebook-login/guides/advanced/manual-flow
- https://developers.facebook.com/docs/development/create-an-app/app-dashboard/basic-settings
- https://developers.facebook.com/docs/development/build-and-test/app-modes
- Postiz `instagram.provider.ts` (the provider Posta's is ported from)
- docs/PLATFORM-RULES.md (checked 2026-12-10)
