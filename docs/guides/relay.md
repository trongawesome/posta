# Publish while your computer is off (Posta Relay)

## What this is for

Posta sends your posts from your own computer, so it has to be on and awake at each post's time. The relay removes that for the posts it can send: it is a small program that Posta puts in your own Cloudflare account. Posta hands it a post a few minutes before its time, the relay sends it at its time, and Posta brings the result home the next time it runs.

Your relay runs in your own free Cloudflare account, not on a Posta server, and it holds only the posts you hand it and the sign-ins needed to send them, encrypted. Nobody else, including Posta's makers, can read them, and removing the relay deletes all of it.

## What you'll be able to do

- Send these while your computer is off:
  - X: text posts and threads.
  - Bluesky: text posts and threads, with links and hashtags.
  - Mastodon: threads. Single Mastodon posts are held by Mastodon itself, as Facebook holds Facebook posts.
- See, for each post, where it is sent from: "This computer", "Your relay" or "Held by Facebook" (or Mastodon), and why a post stays on this computer.
- Edit, move or delete a post the relay holds. Posta takes it back first.

## What you won't

- Send posts with pictures or video, posts with Bluesky mentions, recurring posts, or posts to LinkedIn, Threads, Instagram or TikTok through the relay yet. They stay on your computer, and the composer says why.
- Change a post while the relay is sending it, or while Posta can't reach the relay. Posta refuses the change instead of risking a post going out twice. Try again in a minute.
- Keep your posts private from Cloudflare or from anyone who can sign in to your Cloudflare account: they can read the relay's secrets.

## What it costs

Nothing on Cloudflare's free plan. The relay wakes once a minute (1,440 times a day) and Posta talks to it about once a minute while it runs, a few thousand of the 100,000 requests a day the free plan allows. It stores a few kilobytes per post.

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

If your media hosting (Settings, Media hosting) is a Cloudflare R2 bucket in the same account, Posta connects the relay to it, and says so. Posts with pictures or video still stay on your computer in this version.

## What Posta puts in your Cloudflare account

- A Worker named `posta-relay` (its code is in Posta's source, `crates/posta-core/relay/worker.ts`), with its own storage (a Durable Object), woken by a schedule every minute.
- Two secrets made by Posta: one to check that requests come from your Posta, one to encrypt what it stores.
- Its address, `posta-relay.<your subdomain>.workers.dev`. If your account has no workers.dev subdomain, Posta makes one named `posta-` and eight letters and numbers.

The token stays in your computer's keychain. Posta uses it only to set up, update, check and remove the relay, and never sends it to the relay.

## Update, check and remove

- **Check relay**: Posta reaches the relay, runs the test again, and brings results home.
- **Update relay**: when a new Posta carries a new relay version, Settings says so. Updating keeps the posts it holds.
- **Remove relay**: Posta first takes back every post the relay holds, then deletes the relay and everything it stored. Those posts are then sent from your computer.

## If something goes wrong

| Problem | Fix |
|---|---|
| "Cloudflare did not accept this token" | Copy the token again, or create a new one with Posta's button. |
| "this Cloudflare token is missing a permission Posta needs" | Create a new token with Posta's button, which fills in the permissions. |
| "your relay is deployed but did not pass its test" | A new relay's address can take a minute to come up. Choose **Check relay** in a minute. |
| "Posta couldn't reach it" when you edit a post | Your computer is offline or Cloudflare is unreachable. Try again when you are online. |
| "your relay has started sending this post" | Wait for it to finish: the result shows in a minute or two. |
| A post shows "needs review" after the relay sent it | The platform's answer was unclear, so neither side sends it again. Check the platform and mark it published or send it again. |

## For assistants

An AI assistant connected to Posta (`posta-mcp`) can explain these steps (`relay_setup_guide`), read the relay's state (`relay_status`) and run the check (`relay_check`). Updating and removing need your confirmation. The assistant never sees the Cloudflare token: you paste it into Posta yourself, or run `posta relay setup --token-from-stdin` in your own terminal.

## Sources

- https://developers.cloudflare.com/fundamentals/api/how-to/account-owned-token-template
- https://developers.cloudflare.com/fundamentals/api/reference/permissions/
- https://developers.cloudflare.com/workers/platform/limits/
- https://developers.cloudflare.com/durable-objects/platform/pricing/
- https://developers.cloudflare.com/workers/configuration/multipart-upload-metadata/
