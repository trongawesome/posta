# Connect Instagram to Posta through Facebook

This is Posta's default way to connect Instagram (**Through Facebook** on Posta's Instagram screen). Use it when your Meta app's Instagram use case shows **API setup with Facebook login**. That is what Meta apps show today: in the app we tested on 2026-12-10, the Instagram use case offered only **API setup with Unified login** and **API setup with Facebook login**, with no Instagram login and no Instagram App ID or secret. Only if your app shows **API setup with Instagram login** can you also use [instagram.md](instagram.md).

Tested live on 2026-12-10 with an unpublished app: sign-in, choosing the Instagram account, and an image post that appeared on the real account. Videos, carousels and first comments are not tested live yet.

## What you'll be able to do

- Publish photos, videos (as Reels), carousels (up to 20 items) and Stories to your Instagram professional account from Posta.
- Invite up to 3 collaborators, post a Reel as a Trial Reel, or mark a post as made with AI, from the post's Instagram settings. No extra permissions are needed.
- Add text comments under your post, such as a first comment, if you turn on "Comments: post and reply" when you connect: each reply in a Posta thread becomes a comment. The same choice lets Posta answer comments automatically. It needs one more permission in your app.
- Post up to 100 times in 24 hours. That is Instagram's limit for posts made through its API.

## What you won't

- Post without a storage bucket (online file storage Instagram can fetch from). Instagram only takes photos and videos from a public web address, and photos only as JPEG. Set up a bucket first: see [storage-bucket.md](storage-bucket.md).
- Count on the public seeing your posts. Your app stays unpublished (Meta's development mode). Our test post appeared on the account, but we have not yet checked whether people without a role on the app see it.
- Post when your computer is off, unless you set up Posta Relay (Settings → Computer off). Instagram has no way to hold a post until later, so otherwise Posta sends it at the scheduled time from your computer.
- Stay signed in for more than about 60 days. Facebook sign-ins can't be renewed automatically. Posta asks you to reconnect when it ends.
- Add shopping tags or music.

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
4. In the left menu, open the Instagram use case. It lists **API setup with Unified login** and **API setup with Facebook login**. You don't need to open either one, and you don't need **Add more to this use case** (it only offers Webhooks).
5. In the Instagram use case, open **Permissions and features**. Click **Add** next to `instagram_basic` and `instagram_content_publish`. Some may already be added. <!-- unverified label: the name of the Add button -->
6. Only if you turn on "Comments: post and reply" in Posta: on the same **Permissions and features** page, click **Add** next to `instagram_manage_comments` too. Posta uses it to post comments under your post, such as a first comment. Leave this step out if you won't post comments: Posta then does not ask for it.
7. Only if you turn on **Also read statistics (Analytics)** in Posta: on the same **Permissions and features** page, click **Add** next to `instagram_manage_insights` too. Posta uses it to read the account's reach, views and interactions, and the statistics of each post, on the Analytics screen. Leave this step out if you won't use Analytics: Posta then does not ask for it, and Facebook won't refuse the sign-in over it.
8. Check that `pages_show_list` and `pages_read_engagement` are added. If you set up Facebook Pages in Posta with this app, they already are, under the Page use case. If not, add them the same way. You don't need `pages_read_user_content` for Instagram.
9. Check that every permission in the steps before says it is added. Meta refuses the whole sign-in ("Invalid Scopes") if Posta asks for one that is missing.
10. In the left menu, click **Facebook Login for Business**, then **Settings**. <!-- unverified label -->
11. Under **Client OAuth settings**, check **Valid OAuth Redirect URIs**. If `{{redirect_uri}}` is not there yet, paste it exactly as Posta shows it, with the slash at the end, and click **Save changes**. If you set up Facebook Pages in Posta with this app, it is already there.
12. Leave the app unpublished. It works for you and anyone with a role on it.
13. In the left menu, open **App settings**, then **Basic**. Copy the **App ID**. <!-- unverified label -->
14. Click **Show** next to **App secret**, enter your Facebook password if asked, and copy it. <!-- unverified label -->
15. In Posta, paste both values. If Posta already has them saved for Facebook Pages, it offers to use those: leave the fields empty.
16. Click **Sign in with Facebook**. Your browser opens Facebook. When it asks which Pages and Instagram accounts Posta may use, tick the Page your Instagram account is linked to and the Instagram account, and approve every permission.
17. Back in Posta, choose your Instagram account. If Posta says Facebook shared no Pages, see the first row under "If something goes wrong".

## Optional permissions

Posta's setup screen has two choices that ask Facebook for more. Both start unticked. Tick one only after you add its permission to your app: if Posta asks for a permission your app doesn't have, Facebook stops the whole sign-in on its own page ("Invalid Scopes: ..." or "This content isn't available at the moment") and never sends you back to Posta. This is what happens with **Also read statistics (Analytics)** when `instagram_manage_insights` is not added.

When you tick a choice, Posta shows the same steps as below and asks you to tick **I've added it** before it signs in. If Facebook still shows "Invalid Scopes", Posta offers **Connect without** that choice after about 20 seconds. If you approve the sign-in but don't grant the permission, Posta connects the account anyway and tells you which choice is off. You can turn a choice on later: add the permission, then reconnect the channel with the choice ticked. A reconnect starts with only the choices Facebook granted last time.

The labels on Meta's screens change. Look for the words below rather than an exact place. Labels marked *unverified* were not yet seen on a real Meta dashboard.

### Optional: comments

For **Comments: post and reply** (CLI: `--option comments`). Posta posts each reply in a thread as a comment under your post, such as a first comment. Needs `instagram_manage_comments`.

1. On developers.facebook.com, open the app you use with Posta.
2. Open the use case named "Manage messaging and content on Instagram" (look in the left menu, or under Use cases on the dashboard). *Unverified: the use case's name; in the app we tested, the menu called it the Instagram use case.*
3. Open its list of permissions: look for **Permissions and features**, or a **Customize** button.
4. Find `instagram_manage_comments` in that list and click **Add** next to it.
5. Check that the list now shows it as added.

#### Answering comments automatically

The same choice also lets Posta answer comments by itself: in Posta, open the channel's **…** menu and choose **Reply to comments automatically**. You write rules (words to look for, and a reply); when someone comments with one of the words, Posta posts your reply under the comment, publicly. It needs `instagram_manage_comments` and this choice ticked, so if the channel was connected without it, add the permission as above and reconnect the channel with the choice ticked. The dialog has a **Reconnect** button for this.

It works only while Posta is open: Posta looks at your latest 10 posts every 5 minutes. Comments made before a rule was turned on, your own comments, and replies to other comments are never answered, and each comment gets one reply at most. Posta sends at most 20 replies an hour and 100 a day from one account; the rest wait.

### Optional: statistics

For **Also read statistics (Analytics)** (CLI: `--option analytics`). Posta reads the account's reach, views and interactions, and each post's statistics, on the Analytics screen. Needs `instagram_manage_insights`.

1. On developers.facebook.com, open the app you use with Posta.
2. Open the use case named "Manage messaging and content on Instagram" (look in the left menu, or under Use cases on the dashboard). *Unverified: the use case's name; in the app we tested, the menu called it the Instagram use case.*
3. Open its list of permissions: look for **Permissions and features**, or a **Customize** button.
4. Find `instagram_manage_insights` in that list and click **Add** next to it. *Unverified: that the list offers `instagram_manage_insights` without App Review.*
5. Check that the list now shows it as added.

## Copy these into Posta

| On Meta's screen (App settings, Basic) | Posta field |
|---|---|
| App ID | Client ID |
| App secret | Client secret |

These are the same values as for Facebook Pages. Do not use an Instagram App ID: that is for the other method, and apps that only offer Facebook login don't have one. Keep the App secret private. If it leaks, reset it on the same Basic page.

## If something goes wrong

| Problem | Fix |
|---|---|
| Posta says Facebook shared no Pages, or that none of the Pages shared with Posta has an Instagram account linked | Facebook decides which Pages and Instagram accounts your app may see, and changing them on its sign-in screen is not always reliable. On Facebook, open **Settings & privacy**, then **Settings**, then **Business integrations**. Find your app, click **View and edit**, tick the Page and the Instagram account, and save. Then sign in again from Posta. |
| Facebook shows "Invalid Scopes" followed by a permission name, or "This content isn't available at the moment", when you sign in | That permission is not added to your app. Go back to the **Permissions and features** step, click **Add** next to the permission Facebook named, then sign in again. If it is `instagram_manage_comments` or `instagram_manage_insights` (see "Optional permissions") and you don't need that choice, click **Connect without** it in Posta (or untick it) instead. |
| Facebook says the address is not allowed | The address in Valid OAuth Redirect URIs differs from Posta's. Copy `{{redirect_uri}}` from Posta again and paste it exactly. |
| Posta says none of your Pages has an Instagram account linked, and Business integrations already shows both ticked | Link your Instagram professional account to the Page, then sign in again. A personal Instagram account cannot be linked this way: switch it to professional first. |
| Posta says a permission is missing | Go back to the **Permissions and features** step and check that every permission is added, then sign in again and approve every permission. |
| Posta refuses a first comment and names `instagram_manage_comments` | The channel was connected without comments. Add `instagram_manage_comments` (the comments step), then reconnect the channel with "Comments: post and reply" turned on. Posts without comments still work. |
| Posta says you have no permission to manage the Page | Ask a Page admin to give your Facebook account full access to the Page, then reconnect. |
| Posta cannot post an image | Check your storage bucket in Posta. The image must be reachable at a public address. |
| Posta asks you to reconnect after about two months | Facebook sign-ins last about 60 days. Reconnect the channel from Posta's Channels screen. |
| "access_denied" | You cancelled the Facebook screen. Start again and approve. |
| Analytics says statistics need one more permission | The channel was connected without "Also read statistics (Analytics)". Adding the permission to your app does not change a channel that is already connected. Add `instagram_manage_insights` to your app, click **Reconnect channel** on the Analytics screen (the choice is turned on for you), approve every permission, then click **Check again**. |
| Analytics says Instagram can't reach this account | Meta answered "Object with ID ... does not exist, cannot be loaded due to missing permissions, or does not support this operation". Despite the words, no permission is missing: the sign-in no longer reaches the account. Meta sometimes answers this for a while and then works again, so click **Check again** first. If it stays, check that the Instagram account is still linked to its Page and that the Page and the account are still ticked for your app (**Business integrations**, as above), then reconnect. |
| Analytics shows a small Follower Count | It is the number of new followers each day, as Instagram reports it, not your total. |

## Sources

- https://developers.facebook.com/docs/instagram-platform/content-publishing (permissions for Facebook Login: `instagram_basic`, `instagram_content_publish`, `pages_read_engagement`; 20 items per carousel; 100 API posts in 24 hours)
- https://developers.facebook.com/docs/permissions/reference/instagram_manage_comments (its dependencies: `instagram_basic`, `pages_read_engagement`, `pages_show_list`. The reference also lists `pages_read_user_content` for `instagram_basic`, but in the live test it was not offered on the Instagram use case and was not needed.)
- Live test, 2026-12-10: the Instagram use case's menu entries, its Permissions and features page, the Business integrations screen on Facebook, and an image post from an unpublished app
- https://developers.facebook.com/documentation/development/create-an-app/use-cases-permission-mapping
- https://developers.facebook.com/docs/facebook-login/guides/advanced/manual-flow
- https://developers.facebook.com/docs/development/create-an-app/app-dashboard/basic-settings
- https://developers.facebook.com/docs/development/build-and-test/app-modes
- Postiz `instagram.provider.ts` (the provider Posta's is ported from)
- docs/PLATFORM-RULES.md (checked 2026-12-10)
