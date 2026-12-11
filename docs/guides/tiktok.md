# Connect TikTok to Posta

## What you'll be able to do

- Upload a video, or a photo post of up to 35 photos, from Posta to your TikTok account as a private post that only you can see.
- Send a post to your TikTok inbox as a draft instead ("Send to my TikTok inbox as a draft" in the post's TikTok settings), then finish and publish it in the TikTok app.
- Make a post public later by hand, in the TikTok app.

## What you won't

- Publish public posts. An app TikTok has not audited can only post as "only me". Your whole account must also be set to private when Posta posts. To make a post public afterwards, switch your account to public, then set each post's privacy to "Everyone".
- Post photos without a storage bucket on a verified address. TikTok downloads each photo from a web address you have proven you own, so photo posts need a storage bucket in Posta (see [storage-bucket.md](storage-bucket.md)) whose address you verify with TikTok (step 14). Posta refuses to schedule a photo post until a bucket is connected. Videos need neither.
- Add music from TikTok's library, or edit or delete a post after it is up.
- Post when your computer is off, unless you set up Posta Relay (Settings → Computer off). TikTok has no way to hold a post until later, so otherwise Posta sends it at the scheduled time from your computer.
- Post many times a day. TikTok limits each account to a number of posts a day, typically around 15.

If you would rather skip this setup, "Connect with Posta" will post publicly to TikTok with an app TikTok has audited. It is coming later and will be part of the paid service.

## Before you start

You will create a developer app: a registration that lets Posta post for you. You will use it in sandbox mode (TikTok's private test mode), which needs no review.

- A TikTok account, set to private while you use this.
- Posta open on the TikTok setup screen, so you can copy the values it shows you.

## Values Posta shows you

| Placeholder | What it is |
|---|---|
| `{{redirect_uri}}` | The return address: where TikTok sends you back to Posta after you sign in. It is `http://127.0.0.1:*/callback/`: the `*` stands for any port, because Posta picks a free port each time. |
| `{{website_url}}` | A website address for the app form. |
| `{{terms_of_service_url}}` | A terms of service address for the app form. |
| `{{privacy_policy_url}}` | A privacy policy address for the app form. |
| `{{app_logo}}` | A 1024 x 1024 pixel icon you can upload to the app form. |

## Steps

1. Go to [developers.tiktok.com](https://developers.tiktok.com) and log in with your TikTok account. <!-- unverified label -->
2. Click your profile icon, then **Manage apps**.
3. Click **Connect an app**.
4. At **Select the app owner**, choose yourself and confirm. <!-- unverified label: TikTok recommends an organization for real integrations -->
5. Switch the toggle at the top to **Sandbox**.
6. Click **Create Sandbox**, type a name such as `Posta`, and click **Confirm**.
7. Upload `{{app_logo}}` as the app icon. Type a name, for example `Posta for <your name>`, pick a category, and type a short description such as `Posts my own videos from my computer.` <!-- unverified label: sandbox may not ask for these -->
8. If the form asks for a terms of service or privacy policy address, paste `{{terms_of_service_url}}` and `{{privacy_policy_url}}`. <!-- unverified label -->
9. Under platforms, choose **Desktop**. If asked for a website, paste `{{website_url}}`. <!-- unverified label -->
10. Click **Add products** and add **Login Kit**.
11. In Login Kit, add the redirect address `{{redirect_uri}}` exactly as Posta shows it: `http://127.0.0.1:*/callback/`, with the `*` as the port and the slash at the end. <!-- unverified label -->
12. Click **Add products** again and add **Content Posting API**.
13. In Content Posting API, turn on **Direct Post**. <!-- unverified label: docs call it the "Direct Post configuration" --> Drafts sent to your inbox do not need it.
14. Only if you will post photos: in Content Posting API, verify the domain or URL prefix of your storage bucket's public address, as TikTok's page explains. <!-- unverified label: docs describe "URL properties" verification, not the button names -->
15. In the scopes section, check that `user.info.basic`, `video.publish` and `video.upload` are listed. Add any that are missing. `video.upload` is used for inbox drafts. <!-- unverified label -->
16. Only if you turn on **Also read statistics (Analytics)** in Posta: in the scopes section, also add `user.info.stats` and `video.list`. Posta uses them to read your follower, like and video counts and the views, likes, comments and shares of your videos, on the Analytics screen. Leave this step out if you won't use Analytics: Posta then does not ask for them. <!-- unverified label: video.list may need the Display API product added first -->
17. Under **Target users**, click **Add account** and log in with your TikTok account.
18. Click **Apply changes**.
19. Under **Credentials**, copy the **Client key** and the **Client secret**.
20. In the TikTok app on your phone, set your account to private. <!-- unverified label: TikTok's app menus are not in the developer docs -->
21. In Posta, paste both values and click the button to sign in. Your browser opens TikTok. Approve access.

## Optional permissions

Posta's setup screen has one choice that asks TikTok for more. It starts unticked. Tick it only after you add its scopes to your app: if Posta asks for a scope your app doesn't have, the sign-in can stop on TikTok's page or come back with an error. *Unverified: what TikTok shows in that case.* When TikTok comes back to Posta with an error about scopes, Posta says which one your app lacks.

When you tick it, Posta shows the same steps as below and asks you to tick **I've added it** before it signs in. If the sign-in seems stuck, Posta offers **Connect without statistics** after about 20 seconds. If you approve the sign-in but TikTok does not grant a scope, Posta connects the account anyway and tells you statistics are off. You can turn it on later: add the scopes, then reconnect the channel with the choice ticked. A reconnect starts with the choice ticked only if TikTok granted it last time.

TikTok's developer portal changes its layout. Look for the words below rather than an exact place. All labels in this section are *unverified*.

### Optional: statistics

For **Also read statistics (Analytics)** (CLI: `--option analytics`). Posta reads follower, like and video counts, and the views, likes, comments and shares of your videos. Needs `user.info.stats` and `video.list`.

1. On developers.tiktok.com, open **Manage apps** and choose the app you use with Posta.
2. Find the app's list of scopes (next to Login Kit and Content Posting API).
3. Add `user.info.stats` and `video.list`. If `video.list` is not offered, add the product that lists it (**Display API**) first.
4. Click **Apply changes** (or **Save**) so TikTok keeps them.

## Copy these into Posta

| On TikTok's screen (Credentials) | Posta field |
|---|---|
| Client key | Client ID |
| Client secret | Client secret |

## If something goes wrong

| Problem | Fix |
|---|---|
| "unaudited_client_can_only_post_to_private_accounts" | Your TikTok account is public. Set it to private in the TikTok app, then retry the post. |
| TikTok says the redirect address is wrong | The address in Login Kit differs from Posta's. Copy `{{redirect_uri}}` from Posta again and paste it exactly. |
| "scope_not_authorized" | Your sign-in does not include posting. Check `video.publish` in step 15, then sign in again from Posta. |
| "access_token_invalid" | Your sign-in expired. Sign in again from Posta. |
| "spam_risk_too_many_posts" | You reached TikTok's daily post limit for your account. Try again tomorrow. |
| Posta says photo posts need a storage bucket, or TikTok says the URL or domain is not verified | Connect a storage bucket in Posta, then verify its address with TikTok (step 14). |
| "reached_active_user_cap" | Too many accounts posted through your app today. Try again tomorrow. |
| You cannot sign in with a TikTok account | A sandbox app is for the accounts listed under Target users (up to 10). Add the account in step 17. |
| Analytics says statistics need one more permission, or "scope_not_authorized" on the Analytics screen | The channel was connected without "Also read statistics (Analytics)". Add `user.info.stats` and `video.list` to your app, then reconnect the channel in Posta with that choice turned on. |

## Sources

- https://developers.tiktok.com/doc/getting-started-create-an-app
- https://developers.tiktok.com/doc/add-a-sandbox
- https://developers.tiktok.com/doc/login-kit-desktop
- https://developers.tiktok.com/doc/content-posting-api-get-started
- https://developers.tiktok.com/doc/content-posting-api-reference-direct-post
- https://developers.tiktok.com/doc/content-posting-api-reference-upload-video (inbox drafts)
- https://developers.tiktok.com/doc/content-posting-api-media-transfer-guide (photos from a verified address)
- https://developers.tiktok.com/doc/content-sharing-guidelines
- https://developers.tiktok.com/doc/tiktok-api-scopes
- docs/PLATFORM-RULES.md (checked 2026-12-10)
