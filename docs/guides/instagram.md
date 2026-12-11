# Connect Instagram to Posta

> **Newer Meta apps can't use this method.** Meta says "API setup with Instagram login is not available for newer apps". Without a Facebook Page, use **Through Instagram (Unified login)** instead: see [instagram-unified.md](instagram-unified.md).
>
> **Check this first.** Most people should use [instagram-facebook.md](instagram-facebook.md) and **Through Facebook**, Posta's default way to connect Instagram. This guide (Posta's "Through Instagram" method) only works if your Meta app's Instagram use case shows **API setup with Instagram login**. In the Meta app we tested on 2026-12-10, the Instagram use case showed only **API setup with Unified login** and **API setup with Facebook login**, there was no Instagram App ID or Instagram app secret, and **Add more to this use case** only offered Webhooks. If yours looks like that, use [instagram-facebook.md](instagram-facebook.md). Through Facebook is the method that was tested live and posted to a real account.

## What you'll be able to do

- Publish photos, videos and carousels (up to 20 items) to your Instagram professional account from Posta.
- Add text comments under your post, such as a first comment, if you turn on "Comments: post and reply" when you connect: each reply in a Posta thread becomes a comment. The same choice lets Posta answer comments automatically. It needs one more permission in your app.
- Post up to 100 times in 24 hours. That is Instagram's limit for posts made through its API.
- Invite up to 3 collaborators, post a Reel as a Trial Reel, or mark a post as made with AI, from the post's Instagram settings. No extra permissions are needed.

## What you won't

- Post images without a storage bucket (online file storage Instagram can fetch from). Instagram only takes images from a public web address, and only JPEG. Set up a bucket first: see [storage-bucket.md](storage-bucket.md).
- Count on the public seeing your posts. Your app stays in development mode (Meta's unreviewed test state). Meta does not say whether posts from an unreviewed app are public. Meta also says Instagram "requires successful completion of the App Review process before your app can access live data."
- Post when your computer is off, unless you set up Posta Relay (Settings → Computer off). Instagram has no way to hold a post until later, so otherwise Posta sends it at the scheduled time from your computer.
- Add shopping tags, filters or music.

If you would rather skip this setup, "Connect with Posta" will connect Instagram in one click, with no bucket needed. It is coming later and will be part of the paid service.

## Before you start

You will create a developer app: a registration that lets Posta post for you. It lives in your own Meta developer account.

- An Instagram professional account (Business or Creator). A personal account will not work. To switch, search "switch to a professional account" in the Instagram Help Center.
- The Instagram account set to public. Meta's setup asks for a public account.
- A Facebook account, to sign in to Meta for Developers.
- A storage bucket connected in Posta. See [storage-bucket.md](storage-bucket.md).
- Posta open on the Instagram setup screen, so you can copy the values it shows you.

## Values Posta shows you

| Placeholder | What it is |
|---|---|
| `{{redirect_uri}}` | The return address: where Instagram sends you back to Posta after you sign in. It is Posta's sign-in page, `https://posta.undivided.app/oauth/`, unless you changed it in Posta. |

## Steps

1. Go to [developers.facebook.com/apps/creation](https://developers.facebook.com/apps/creation/) and sign in with Facebook.
2. Enter an app name, for example `Posta for <your name>`, and your contact email. Click **Next**.
3. Select the use case **Manage messaging and content on Instagram**. Click **Next**. <!-- unverified label: this use case name is in Meta's mapping table; Meta's Instagram guide instead says to choose "Other", then the "Business" app type -->
4. When asked about a business portfolio, choose **I don't want to connect a business portfolio yet.** Click **Next**.
5. On the requirements screen, click **Next**.
6. Check the overview and click **Go to dashboard**.
7. Open the Instagram use case and click **Add** next to `instagram_business_basic` and `instagram_business_content_publish`. <!-- unverified label: they may already be added -->
8. Only if you turn on **Comments: post and reply** in Posta: click **Add** next to `instagram_business_manage_comments` too. Posta uses it to post comments under your post. Leave this step out if you won't post comments: Posta then does not ask for it.
9. Only if you turn on **Also read statistics (Analytics)** in Posta: click **Add** next to `instagram_business_manage_insights` too. Posta uses it to read the account's reach, views and interactions, and the statistics of each post, on the Analytics screen. Leave this step out if you won't use Analytics: Posta then does not ask for it.
10. In the left menu, open **Instagram**, then **API setup with Instagram login**.
11. In the section for generating access tokens, add your Instagram account and sign in to it when asked. <!-- unverified label -->
12. In **3. Set up Instagram business login**, click **Set up**.
13. In **Redirect URL**, paste `{{redirect_uri}}` exactly as Posta shows it, with the slash at the end. Unless you changed it in Posta, it is `https://posta.undivided.app/oauth/`. Click **Save**.
14. Click **Business login settings**.
15. Check that **OAuth Redirect URIs** contains `{{redirect_uri}}` exactly as Posta shows it. Meta may change the address, for example by adding or removing a slash at the end. If it differs, correct it, then click **Save**.
16. On the same screen, copy the **Instagram App ID** and the **Instagram app secret**. Do not use the App ID from App settings: it is a different number.
17. In Posta, paste both values and click the button to sign in. Your browser opens Instagram. Approve access.

## Optional permissions

Posta's setup screen has two choices that ask Instagram for more. Both start unticked. Tick one only after you add its permission to your app: if Posta asks for a permission your app doesn't have, the sign-in can stop on Instagram's page (for example "Invalid Scopes") without coming back to Posta. *Unverified: the exact words Instagram shows; Facebook's are "Invalid Scopes" or "This content isn't available at the moment".*

When you tick a choice, Posta shows the same steps as below and asks you to tick **I've added it** before it signs in. If the sign-in seems stuck, Posta offers **Connect without** that choice after about 20 seconds. If you approve the sign-in but don't grant the permission, Posta connects the account anyway and tells you which choice is off. You can turn a choice on later: add the permission, then reconnect the channel with the choice ticked. A reconnect starts with only the choices Instagram granted last time.

The labels on Meta's screens change. Look for the words below rather than an exact place. Labels marked *unverified* were not yet seen on a real Meta dashboard.

### Optional: comments

For **Comments: post and reply** (CLI: `--option comments`). Posta posts each reply in a thread as a comment under your post. Needs `instagram_business_manage_comments`.

1. On developers.facebook.com, open the app you use with Posta.
2. Open the use case named "Manage messaging and content on Instagram" (look in the left menu, or under Use cases on the dashboard). *Unverified.*
3. Open its list of permissions: look for **Permissions and features**, or a **Customize** button. *Unverified.*
4. Find `instagram_business_manage_comments` in that list and click **Add** next to it.
5. Check that the list now shows it as added.

#### Answering comments automatically

The same choice also lets Posta answer comments by itself: in Posta, open the channel's **…** menu and choose **Reply to comments automatically**. You write rules (words to look for, and a reply); when someone comments with one of the words, Posta posts your reply under the comment, publicly. It needs `instagram_business_manage_comments` and this choice ticked, so if the channel was connected without it, add the permission as above and reconnect the channel with the choice ticked. The dialog has a **Reconnect** button for this.

It works only while Posta is open: Posta looks at your latest 10 posts every 5 minutes. Comments made before a rule was turned on, your own comments, and replies to other comments are never answered, and each comment gets one reply at most. Posta sends at most 20 replies an hour and 100 a day from one account; the rest wait.

### Optional: statistics

For **Also read statistics (Analytics)** (CLI: `--option analytics`). Posta reads the account's reach, views and interactions, and each post's statistics, on the Analytics screen. Needs `instagram_business_manage_insights`.

1. On developers.facebook.com, open the app you use with Posta.
2. Open the use case named "Manage messaging and content on Instagram" (look in the left menu, or under Use cases on the dashboard). *Unverified.*
3. Open its list of permissions: look for **Permissions and features**, or a **Customize** button. *Unverified.*
4. Find `instagram_business_manage_insights` in that list and click **Add** next to it.
5. Check that the list now shows it as added.

## Copy these into Posta

| On Meta's screen (Business login settings) | Posta field |
|---|---|
| Instagram App ID | Client ID |
| Instagram app secret | Client secret |

## If something goes wrong

| Problem | Fix |
|---|---|
| Instagram says the redirect address is invalid | The address in Business login settings differs from Posta's. Meta may have changed the slash at the end. Make it match `{{redirect_uri}}` exactly. |
| "Matching code was not found or was already used" | The sign-in code was used or expired (it lasts 1 hour, once). Start the sign-in again from Posta. |
| Sign-in fails and you used the App ID from App settings | That is the Facebook App ID. Use the Instagram App ID and Instagram app secret from Business login settings. |
| Posta says a permission is missing | Go back to step 7 and check that both permissions are added, plus `instagram_business_manage_comments` if you turned on "Comments: post and reply". Then sign in again and approve every permission. |
| Posta says thread replies need permission to comment | The channel was connected without "Comments: post and reply". Add `instagram_business_manage_comments` to your app, then reconnect the channel in Posta with that choice turned on. Or post without comments. |
| Posta cannot post an image | Check your storage bucket in Posta. The image must be JPEG and reachable at a public address. |
| Posta says to sign in again after about two months | Instagram sign-ins last 60 days unless Posta refreshes them. Sign in again from Posta. |
| "access_denied" | You cancelled the Instagram screen. Start again and approve. |
| Analytics says statistics need one more permission | The channel was connected without "Also read statistics (Analytics)". Add `instagram_business_manage_insights` to your app, then reconnect the channel in Posta with that choice turned on. |

## Sources

- https://developers.facebook.com/docs/development/create-an-app
- https://developers.facebook.com/documentation/development/create-an-app/other-app-types/instagram-apis
- https://developers.facebook.com/docs/instagram-platform/create-an-instagram-app
- https://developers.facebook.com/documentation/development/create-an-app/use-cases-permission-mapping
- https://developers.facebook.com/documentation/instagram-platform/instagram-api-with-instagram-login/business-login
- https://developers.facebook.com/docs/instagram-platform/instagram-api-with-instagram-login
- https://developers.facebook.com/docs/instagram-platform/content-publishing
- https://developers.facebook.com/docs/instagram-platform/instagram-graph-api/reference/ig-media/comments (commenting with Instagram Login needs `instagram_business_manage_comments`)
- docs/PLATFORM-RULES.md (checked 2026-12-10)
