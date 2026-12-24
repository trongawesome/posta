# Connect Threads to Posta

## What you'll be able to do

- Publish text posts, photos, videos and carousels (up to 20 items) to your Threads profile from Posta.
- Publish threads: each reply in a Posta thread is posted as a reply to the one before.
- Write up to 500 characters per post. Threads counts an emoji as several characters (its size in bytes), so a post full of emoji holds fewer.
- Post up to 250 times in 24 hours, plus up to 1,000 replies. Those are Threads' limits for posts made through its API.
- Post text without a storage bucket.
- Reply to your post by itself once it has the number of likes you choose (channel menu, "Repost or reply after likes"). Reading likes needs the statistics choice when you connect.
- Reach the public while your app is unreviewed (Meta's test state): a post sent this way showed to people who weren't logged in to Threads (checked 2026-12-18). Only you and other testers on your app can connect, as Meta says an unapproved app can "only post on behalf of Threads testers on your app".

## What you won't

- Post photos or videos without a storage bucket (online file storage Threads can fetch from). Threads only takes media from a public web address. Set up a bucket first: see [storage-bucket.md](storage-bucket.md).
- Post when your computer is off, unless you set up Posta Relay (Settings → Computer off). Threads has no way to hold a post until later, so otherwise Posta sends it at the scheduled time from your computer.
- Put more than 5 links in one post, or add polls, topic tags, link previews or location tags.

If you would rather skip this setup, "Connect with Posta" will connect Threads in one click, with no bucket needed. It is coming later and will be part of the paid service.

## Before you start

You will create a developer app: a registration that lets Posta post for you. It lives in your own Meta developer account. You don't need to publish it, but your Threads account must accept the app's tester invitation (step 12) before you can sign in.

- A Threads profile, and the Threads app or threads.com signed in to it.
- A Facebook account, to sign in to Meta for Developers.
- A storage bucket connected in Posta, if you will post photos or videos. See [storage-bucket.md](storage-bucket.md).
- Posta open on the Threads setup screen, so you can copy the values it shows you.

## Values Posta shows you

| Placeholder | What it is |
|---|---|
| `{{redirect_uri}}` | The return address: where Threads sends you back to Posta after you sign in. It is Posta's sign-in page, `https://posta.undivided.app/oauth/`, unless you changed it in Posta. |

## Steps

1. Go to [developers.facebook.com/apps/creation](https://developers.facebook.com/apps/creation/) and sign in with Facebook.
2. Enter an app name, for example `Posta for <your name>`, and your contact email. Click **Next**. <!-- unverified label -->
3. Select the use case **Access the Threads API**. Click **Next**.
4. When asked about a business portfolio, choose **I don't want to connect a business portfolio yet.** Click **Next**. <!-- unverified label: copied from the Instagram app wizard -->
5. On the requirements screen, click **Next**, then check the overview and click **Go to dashboard**. <!-- unverified label -->
6. In the left menu, click **Use cases**, then open **Access the Threads API**. Click **Add** next to `threads_content_publish` and `threads_manage_replies`. `threads_basic` is already there and can't be removed. Posta uses `threads_manage_replies` to post the replies of a thread.
7. Only if you turn on **Also read statistics (Analytics)** in Posta: on the same page, click **Add** next to `threads_manage_insights`. Posta uses it to read your profile's views, likes, replies, reposts and quotes, and those of each post, on the Analytics screen. Leave this step out if you won't use Analytics: Posta then does not ask for it. <!-- unverified label: that the Access the Threads API use case lists threads_manage_insights next to the others -->
8. In the left menu of the use case, click **Settings**.
9. In **Client OAuth Settings**, add `{{redirect_uri}}` as a valid OAuth redirect URI, exactly as Posta shows it, with the slash at the end. Unless you changed it in Posta, it is `https://posta.undivided.app/oauth/`. If Meta also asks for a **Deauthorize callback URL** and a **Data Deletion Requests URL**, enter the same address in both. Click **Save**. <!-- unverified label: whether the two callback fields are required -->
10. On the same page, copy the **Threads app ID** and the **Threads app secret**. Do not use the App ID from App settings: it is a different number.
11. On the same page, click **Add or Remove Threads Test Users**. The page changes to **App roles** > **Roles**. Click **Add People**, choose **Threads Tester**, enter your Threads username and send the invitation. <!-- unverified label: Meta's pages say both "Threads Tester" and "Threads Testers" -->
12. In the Threads app or on threads.com, open your account settings, then **Website permissions**, and accept the invitation from your app. <!-- unverified label: the name of the invitations tab -->
13. In Posta, paste both values and click the button to sign in. Your browser opens Threads. Approve access.

## Optional permissions

Posta's setup screen has one choice that asks Threads for more. It starts unticked. Tick it only after you add its permission to your app: if Posta asks for a permission your app doesn't have, the sign-in can stop on Threads' page without coming back to Posta. *Unverified: the exact words Threads shows.*

When you tick it, Posta shows the same steps as below and asks you to tick **I've added it** before it signs in. If the sign-in seems stuck, Posta offers **Connect without statistics** after about 20 seconds. You can turn it on later: add the permission, then reconnect the channel with the choice ticked. Threads does not tell Posta which permissions it granted, so a reconnect starts with the choice unticked.

### Optional: statistics

For **Also read statistics (Analytics)** (CLI: `--option analytics`). Posta reads your profile's views, likes, replies, reposts and quotes, and those of each post, on the Analytics screen. Needs `threads_manage_insights`.

1. On developers.facebook.com, open the app you use with Posta.
2. Open the use case named "Access the Threads API" (look in the left menu, or under Use cases on the dashboard).
3. Open its list of permissions: look for **Permissions and features**, or a **Customize** button. *Unverified: in step 6 the permissions are on the use case's own page.*
4. Find `threads_manage_insights` in that list and click **Add** next to it. *Unverified: that this use case lists it.*
5. Check that the list now shows it as added.

## Copy these into Posta

| On Meta's screen (Access the Threads API > Settings) | Posta field |
|---|---|
| Threads app ID | Client ID |
| Threads app secret | Client secret |

## If something goes wrong

| Problem | Fix |
|---|---|
| Threads says the redirect address is invalid | The address in Client OAuth Settings differs from Posta's. Meta may have added or removed the slash at the end. Make it match `{{redirect_uri}}` exactly. |
| "The user has not accepted the invite to test the app" | Accept the invitation in Threads (step 12), then sign in again from Posta. |
| "Matching code was not found or was already used" | The sign-in code was used or expired (it lasts 1 hour, once). Start the sign-in again from Posta. |
| Sign-in fails and you used the App ID from App settings | That is the Facebook App ID. Use the Threads app ID and Threads app secret from the use case's Settings. |
| The first post works but the replies of a thread fail | `threads_manage_replies` is missing. Go back to step 6, add it, then sign in again from Posta and approve every permission. |
| Posta cannot post a photo or video | Check your storage bucket in Posta. Photos must be JPEG or PNG, videos MP4 or MOV, at most 5 minutes and 1 GB (1,000 MB). |
| Analytics says statistics need one more permission | The channel was connected without "Also read statistics (Analytics)". Add `threads_manage_insights` to your app (step 7), then reconnect the channel in Posta with that choice turned on. |
| Posta says to sign in again after about two months | Threads sign-ins last 60 days unless Posta renews them. Sign in again from Posta. |
| "access_denied" | You cancelled the Threads screen. Start again and approve. |

## Sources

- https://developers.facebook.com/docs/development/create-an-app
- https://developers.facebook.com/documentation/development/create-an-app/threads-use-case
- https://developers.facebook.com/documentation/threads/get-started/create-an-app
- https://developers.facebook.com/docs/threads/get-started (accepting a tester invitation in Website permissions)
- https://developers.facebook.com/docs/threads/get-started/get-access-tokens-and-permissions
- https://developers.facebook.com/documentation/threads/get-started/long-lived-tokens
- https://developers.facebook.com/docs/threads/posts (500 characters, 20 carousel items, 5 links, 250 posts in 24 hours)
- https://developers.facebook.com/documentation/threads/retrieve-and-manage-replies/create-replies (`threads_manage_replies`, testers only for unapproved apps)
- https://developers.facebook.com/documentation/threads/troubleshooting (1,000 replies in 24 hours)
- https://developers.facebook.com/docs/threads/overview (JPEG and PNG; MP4 or MOV, 5 minutes)
- https://developers.facebook.com/docs/threads/insights (`threads_manage_insights`; not opened for this change, the requests follow Postiz `threads.provider.ts`)
- docs/PLATFORM-RULES.md (checked 2026-12-10)
