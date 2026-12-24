# Publish while your computer is off (Posta Relay)

## What this is for

Posta sends your posts from your own computer, so it has to be on and awake at each post's time. The relay removes that for the posts it can send: it is a small program that Posta puts in your own Cloudflare account. Posta hands it a post a few minutes before its time, the relay sends it at its time, and Posta brings the result home the next time it runs.

Your relay runs in your own free Cloudflare account, not on a Posta server, and it holds only the posts you hand it and the sign-ins needed to send them, encrypted. Nobody else, including Posta's makers, can read them, and removing the relay deletes all of it.

## What you'll be able to do

- Send these while your computer is off:
  - Instagram (either sign-in): posts, Reels (with the cover picture you chose), carousels and stories (several items too), with pictures and video, and first comments. Stories with several items go out one at a time, as from your computer; if Instagram doesn't clearly answer for one of them, the relay stops there and the post shows how many were published, so you can check the account (it never sends one twice).
  - Threads: text, pictures, video and carousels, and threads of them.
  - X: text posts and threads, with pictures up to 5 MB.
  - Bluesky: text posts and threads, with links, hashtags, mentions and pictures.
  - Mastodon: threads, with pictures and video. Single Mastodon posts are held by Mastodon itself, as Facebook holds Facebook posts.
  - LinkedIn: text posts, with mentions, and threads (each later post a comment on the first), and posts with up to 20 pictures or one video up to 500 MB. Your relay needs to be updated to this version first: Settings offers **Update relay**.
  - TikTok: videos up to 1 GB (the largest video Posta takes), posted directly or sent to your TikTok inbox as a draft. The relay sends the file to TikTok itself, a large one in parts over a few minutes, then checks until TikTok has finished with it. Videos over 64 MB need a relay updated to this version: Settings offers **Update relay**.
  - TikTok photo posts (slideshows), when your media bucket has a public address on your own domain and that domain is verified with TikTok (see the TikTok guide, "Let TikTok fetch your photos"). Posta puts the photos in the bucket when it hands the post over, and at its time the relay asks TikTok to fetch them from your domain.
  - Pinterest: pictures, carousels, and videos up to 40 MB. Larger videos stay on your computer. Not yet tried with a real account.
  - Pictures and video need your media hosting to be the R2 bucket the relay is connected to (see "Pictures and videos" below).
- See, for each post, where it is sent from: "This computer", "Your relay" or "Held by Facebook" (or Mastodon), and why a post stays on this computer.
- Edit, move or delete a post the relay holds. Posta takes it back first.
- Answer Instagram comments while your computer is off: in a channel's **Reply to comments automatically**, turn on **Also answer while this computer is off**. The relay then checks that channel's comments every 5 minutes and answers them with the same rules and limits as Posta on your computer, and what it answered shows in Posta after it next syncs. Only one of them answers a channel at a time, and no comment is answered twice. Your relay needs to be updated to this version first: Settings offers **Update relay**.

## What you won't

- Send these through the relay yet: video or GIFs to X or Bluesky, recurring posts, LinkedIn image carousels (sent as a PDF document), LinkedIn posts with a link (Posta reads the linked page for LinkedIn's preview when it sends the post), and TikTok photo posts while your bucket's public address is r2.dev or missing. They stay on your computer, and the composer says why. TikTok takes photos only from a web address on a domain verified with TikTok, and an r2.dev address or the relay's own can't be verified.
- Make a TikTok app that is not yet approved by TikTok post publicly. Until TikTok approves your app, it posts only to private accounts, seen only by you, whether the relay or your computer sends the post. TikTok's refusal is shown on the post.
- Send pictures or video through the relay from a bucket other than the connected R2 bucket.
- Change a post while the relay is sending it, or while Posta can't reach the relay. Posta refuses the change instead of risking a post going out twice. Try again in a minute.
- Change a channel's reply rules while Posta can't reach the relay that answers its comments. Try again when you're online.
- Keep your posts private from Cloudflare or from anyone who can sign in to your Cloudflare account: they can read the relay's secrets.

## What it costs

Nothing on Cloudflare's free plan. The relay wakes once a minute (1,440 times a day) and Posta talks to it about once a minute while it runs, a few thousand of the 100,000 requests a day the free plan allows. Each picture or video the relay holds adds a few requests when the platform fetches it. Waiting for Instagram, Threads or Mastodon to finish a video happens inside the relay's minute runs and adds no requests. Answering comments adds no requests either: each check runs inside a minute run. It does add storage writes, about 900 a day per channel (the free plan allows 100,000), so about 80 channels at most; Settings shows the estimate. It stores a few kilobytes per post. Files stay in your R2 bucket only until the post is out, well inside R2's free 10 GB, and R2 doesn't charge for downloads.

## Before you start

- A Cloudflare account. Sign up at [dash.cloudflare.com](https://dash.cloudflare.com). The free plan is enough.
- Posta open on **Settings**, **Computer off**.

## Values Posta shows you

None. The token link fills in everything Cloudflare needs.

## Steps

1. Sign in to Cloudflare at [dash.cloudflare.com](https://dash.cloudflare.com), or create a free account.
2. In Posta, choose **Open Cloudflare's token page**. It opens Cloudflare's **Create API token** page with the permissions filled in. <!-- unverified label: from Cloudflare's documentation of the pre-filled link -->
3. Check that the permissions read:
   - **Account**, **Workers Scripts**, **Edit**
   - **Account**, **Account Settings**, **Read**
4. Choose **Continue to summary**, then **Create Token**. <!-- unverified label -->
5. Copy the token. Cloudflare shows it once.
6. Paste it into Posta's **Cloudflare token** field and choose **Set up relay**. Posta checks the token, puts the relay in your account, and sends it a test that publishes nothing. This takes up to a minute.
7. Leave **Use the relay when possible** on. Posts it can send go to the relay a few minutes before their time.

If your token can use more than one Cloudflare account, Posta lists them by name and ID. Paste the ID of the one to use into **Cloudflare account ID** and choose **Set up relay** again.

### Pictures and videos

If your media hosting (Settings, Media hosting) is a Cloudflare R2 bucket in the same account, Posta connects the relay to it when you set up or update the relay, and says so. Then:

1. When Posta hands a post to the relay, it puts the post's pictures and videos in that bucket, in a folder `posta/relay/`.
2. At the post's time, the relay gives the platform a private link to each file, valid for one hour, or sends the file itself (X, Bluesky, Mastodon, TikTok videos, Pinterest videos). TikTok photos are the exception: TikTok gets each photo's address on your bucket's own domain. The relay makes these links with its own key: no new secret goes to Cloudflare.
3. Once the post is out, or comes back to your computer, the relay and Posta delete the files.

If your media hosting is another kind of bucket, or you changed it after setting up the relay, posts with pictures or video stay on your computer. Choose **Update relay** after switching to an R2 bucket in the same account.

## What Posta puts in your Cloudflare account

- A Worker named `posta-relay` (its code is in Posta's source, `crates/posta-core/relay/worker.ts`), with its own storage (a Durable Object), woken by a schedule every minute.
- Two secrets made by Posta: one to check that requests come from your Posta, one to encrypt what it stores.
- For each channel whose comments it answers: the channel's sign-in and reply rules (encrypted), the IDs of comments it has seen in the last few days, and the replies it made (the comment, its author and the reply, encrypted) until Posta collects them. Turning **Also answer while this computer is off** off, removing the channel or removing the relay deletes them. The relay never renews the sign-in: Posta on your computer does, and passes the new one on.
- Its address, `posta-relay.<your subdomain>.workers.dev`. If your account has no workers.dev subdomain, Posta makes one named `posta-` and eight letters and numbers.

The token stays in your computer's keychain. Posta uses it only to set up, update, check and remove the relay, and never sends it to the relay.

## Update, check and remove

- **Check relay**: Posta reaches the relay, runs the test again, and brings results home.
- **Update relay**: when a new Posta carries a new relay version, Settings says so. Updating keeps the posts it holds.
- **Remove relay**: Posta first takes back every post and every channel's comment replies the relay holds, then deletes the relay and everything it stored. Those posts are then sent from your computer.
- **Forget this relay**: for when the relay can't be reached any more, for example because it was deleted in Cloudflare's dashboard, its key was revoked or the Cloudflare account is gone. Settings offers it after **Remove relay** fails (also `posta relay forget --yes`). Posta tries the normal removal first. If that fails, it stops talking to the relay and takes every post and comment-reply channel back to your computer **without the relay confirming**. If the relay is in fact still running, it may still send what it holds, so a post could go out twice. To limit that:
  - Posts whose time has passed or is within the next hour come back as **needs review**: check the account, then mark them published or send them.
  - Later posts are scheduled on your computer again, with a note that the relay may send them too.
  - Channels whose comments the relay answered are answered by your computer again, starting with new comments only: comments made meanwhile are never answered here, since the relay may have answered them. Replies the relay had not reported come back as unclear.
  - Posta also deletes the relay from your Cloudflare account if its token still works. If it can't, delete the Worker `posta-relay` in Cloudflare's dashboard yourself.

## If something goes wrong

| Problem | Fix |
|---|---|
| "Cloudflare did not accept this token" | Copy the token again, or create a new one with Posta's button. |
| "this Cloudflare token is missing a permission Posta needs" | Create a new token with Posta's button, which fills in the permissions. |
| "your relay is deployed but did not pass its test" | A new relay's address can take a minute to come up. Choose **Check relay** in a minute. |
| "Posta couldn't reach it" when you edit a post | Your computer is offline or Cloudflare is unreachable. Try again when you are online. |
| **Remove relay** fails with "Posta couldn't reach it", and the relay is gone for good | Choose **Forget this relay** (see above). Read what it says first: a post due within the hour comes back for review. |
| "your relay has started sending this post" | Wait for it to finish: the result shows in a minute or two. |
| "your relay sends pictures and video only from an R2 media bucket…" | Set your media hosting to an R2 bucket in the same Cloudflare account, then choose **Update relay**. |
| "your relay needs an update to send LinkedIn posts" | Choose **Update relay**. |
| "your relay needs an update to send pictures and video" | Choose **Update relay**. A relay set up before TikTok videos could go to it, or before TikTok videos over 64 MB could, also needs this. |
| "a file is larger than your relay can send to TikTok (1 GB)" | Make the video smaller. Posta takes in no video over 1 GB, so this comes only from a file that grew after you added it. |
| "the media could not be put in your bucket for the relay" | The upload to your R2 bucket failed, which a large video on a slow connection makes more likely. Nothing was left in the bucket, and the post stays on your computer, which sends it at its time if it is on. |
| A TikTok post fails with "the upload address ran out (it lasts 60 minutes)" | TikTok gives an hour to send a video, and the relay could not send all of it in time. Nothing was published; send it again. |
| A TikTok post fails with "TikTok lets an app it has not audited post only to private accounts" | Your TikTok app is not yet approved by TikTok. Set the TikTok account to private and choose "Only me", or ask TikTok to review your app. |
| A post with a video fails at the relay with "did not finish in time" | The platform took longer than half an hour to process it. Nothing was published; send it again from your computer. |
| A post shows "needs review" after the relay sent it | The platform's answer was unclear, so neither side sends it again. Check the platform and mark it published or send it again. |

## For assistants

An AI assistant connected to Posta (`posta-mcp`) can explain these steps (`relay_setup_guide`), read the relay's state (`relay_status`) and run the check (`relay_check`). Updating, removing and forgetting the relay (`relay_forget`, only after removing failed) need your confirmation. The assistant never sees the Cloudflare token: you paste it into Posta yourself, or run `posta relay setup --token-from-stdin` in your own terminal.

## Sources

- https://developers.cloudflare.com/fundamentals/api/how-to/account-owned-token-template
- https://developers.cloudflare.com/fundamentals/api/reference/permissions/
- https://developers.cloudflare.com/workers/platform/limits/
- https://developers.cloudflare.com/durable-objects/platform/pricing/
- https://developers.cloudflare.com/workers/configuration/multipart-upload-metadata/
- https://developers.cloudflare.com/r2/api/workers/workers-api-reference/
- https://developers.cloudflare.com/r2/pricing/
- https://developers.tiktok.com/doc/content-posting-api-media-transfer-guide
- https://developers.tiktok.com/doc/content-posting-api-reference-direct-post
- https://developers.tiktok.com/doc/content-posting-api-reference-photo-post
- https://developers.tiktok.com/doc/content-sharing-guidelines
