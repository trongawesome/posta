# Connect Instagram without a Facebook Page (Unified login)

Meta's recommended setup for new apps is **Instagram API with Unified login**. You sign in with Instagram (or Facebook) on Meta's business login, and **no Facebook Page is needed**. In Posta this is the method **Through Instagram (Unified login)**.

Use it when:

- your Instagram account isn't linked to a Facebook Page, and
- your Meta app is new: Meta says "API setup with Instagram login" (Posta's "Through Instagram") is not available for newer apps.

Written on 2026-12-11 from Meta's documentation ([Unified login](https://developers.facebook.com/documentation/instagram-platform/instagram-api-with-unified-login), [Get started](https://developers.facebook.com/documentation/instagram-platform/instagram-api-with-unified-login/get-started), [Authentication](https://developers.facebook.com/documentation/instagram-platform/instagram-api-with-unified-login/authentication), [Permissions](https://developers.facebook.com/documentation/instagram-platform/instagram-api-with-unified-login/permissions)). **Not yet tested with a real account**: screen labels may differ, and we'd like to hear what you see.

## Which Instagram method?

| Method in Posta | Meta setup | Facebook Page? | New apps? |
|---|---|---|---|
| Through Facebook | API setup with Facebook login | Needed | Yes (tested live) |
| Through Instagram | API setup with Instagram login | Not needed | **No**, older apps only |
| **Through Instagram (Unified login)** | API setup with Unified login | **Not needed** | **Yes** |

## What you'll be able to do

- Publish photos, videos (as Reels), carousels (up to 20 items) and Stories to your Instagram professional account.
- Post first comments and answer comments automatically, when your configuration includes `instagram_manage_comments` (Meta's default configuration does).
- Read statistics on Posta's Analytics screen, when your configuration includes `instagram_manage_insights`.
- Post up to 100 times in 24 hours (Instagram's limit).

## What you won't

- Post without a storage bucket: Instagram fetches photos and videos from a public address. See [storage-bucket.md](storage-bucket.md).
- Count on the public seeing your posts before Meta reviews your app. A new configuration gives Standard Access, which works for accounts of people with a role on your app. Connecting other people's accounts needs App Review, Live mode and Business Verification.
- Stay connected forever: the sign-in's lifetime is set in your configuration. When it ends, or the app is removed from your business portfolio, Posta asks you to reconnect.
- Post while your computer is off, unless you set up the relay ([relay.md](relay.md)).

## Before you start

- An Instagram **professional** account (Business or Creator).
- A **business portfolio** (free, at <https://business.facebook.com>) that owns your Meta app and contains your Instagram account. Meta shows Unified login only for apps owned by a business portfolio.
- A Facebook account, to sign in to Meta for Developers.
- A storage bucket connected in Posta (Settings → Media hosting).

## In Meta's dashboard

1. Go to <https://developers.facebook.com/apps> and sign in.
2. Create an app (or open yours): choose the use case **Manage messaging and content on Instagram** and connect your **business portfolio** when asked.
3. Open that use case and click **Customize**.
4. Choose **API setup with Unified login**. Not there? The app isn't owned by a business portfolio, or still uses plain Facebook Login: connect it to your portfolio, or create a new app.
5. Under **Configure your app**, choose **Create new configuration** (or an existing one marked **Instagram Login Compatible**, so you can sign in with Instagram).
6. Open the configuration's preview, use **Edit permissions** so it includes:
   - `instagram_basic` and `instagram_content_publish` (needed),
   - `instagram_manage_comments` (comments; in Meta's default),
   - `instagram_manage_insights` (statistics; optional),

   then choose **Use this configuration**.
7. Copy the **configuration ID** (also visible in the Login URL as `config_id=...`).
8. Under **Redirect URL**, paste Posta's address, `https://posta.undivided.app/oauth/` unless you changed it in Posta, with the slash at the end. Click **Save**.
9. Open **App settings → Basic**: copy the **App ID**, click **Show** next to **App secret** and copy it. These are the Meta App ID and secret, the same as for Facebook Pages.

## In Posta

1. Click **@** (Channels) in the rail, then **Instagram**.
2. Under **How to connect Instagram**, pick **Through Instagram (Unified login)**.
3. Open **Advanced: use my own developer app**.
4. Paste the **App ID** (Client ID), **App secret** (Client secret) and **Configuration ID**.
5. Click **Sign in with Facebook**. Meta's business login opens in your browser: continue with Instagram (or Facebook), pick your business portfolio and your Instagram account, approve.
6. Back in Posta, choose your Instagram account. It's connected.

The permissions come from your configuration, so this method has no "Comments" or "Statistics" ticks: change them in the configuration instead and reconnect.

## If something goes wrong

| Problem | Fix |
|---|---|
| No "API setup with Unified login" in the use case | Connect the app to your business portfolio (App settings → Basic), or create a new app with the Instagram use case. |
| Meta says the redirect address isn't allowed | The configuration's Redirect URL differs from Posta's. Paste it exactly, with the slash at the end. |
| "Meta shared no Instagram account with Posta" | Sign in again and pick your Instagram account. It must be Business or Creator, in the portfolio you approve. |
| "The sign-in didn't grant ..." | Add that permission to your configuration (Edit permissions), then sign in again. |
| Posta asks you to reconnect | The sign-in ended, or the app was removed from your business portfolio. Reconnect from Channels. |
| Analytics says statistics need one more permission | Your configuration does not ask for `instagram_manage_insights`. Adding it to the app's **Permissions** list is not enough: with Unified login, Meta asks only for what the configuration lists. In Meta's dashboard, open **Facebook Login for Business**, then **Configurations**, click **Edit** on the configuration whose ID you gave Posta, tick `instagram_manage_insights` on the permissions step and save (the ID stays the same). Then click **Reconnect channel** for each Instagram channel signed in with it: a sign-in keeps the permissions it was given. |
| Analytics shows a small Follower Count | It is the number of new followers each day, as Instagram reports it, not your total. |
| Posta can't post an image | Check the storage bucket; images must be JPEG at a public address. |

## How it works (for the curious)

Posta opens `https://www.facebook.com/v27.0/dialog/oauth` with your App ID and `config_id` (no `scope`: the configuration holds the permissions), exchanges the code with your App ID and secret for a business token, lists the accounts at `/me/assigned_instagram_accounts`, and publishes on `graph.facebook.com` with the same code as the other Instagram methods. Code: `crates/posta-core/src/providers/instagram_unified.rs`.
