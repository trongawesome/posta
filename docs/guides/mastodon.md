# Connect Mastodon to Posta

## What you'll be able to do

- Publish posts to your Mastodon account from Posta, at the time you choose.
- Publish threads: each reply in a Posta thread is posted as a reply to the one before.
- Add up to 4 pictures or videos to a post, with a description (alt text) for each.
- Choose who sees each post: public, quiet public or followers only.
- See your follower counts and each post's favourites, boosts and replies on the Analytics screen.

## What you won't

- Post when your computer is off. Mastodon has no way to hold a post until later, so Posta sends it at the scheduled time from your computer.
- Search for accounts to mention. Type `@user@server` and it goes out as you wrote it.

## Before you start

You don't need a developer account or keys. You need:

- A Mastodon account, and its password (or a browser already signed in to your server).
- Your server's address: the part after the second `@` in your handle. For `@maya@mastodon.social` it is `mastodon.social`.

## Steps

1. In Posta, open **Channels**, then **Mastodon**.
2. Type your server's address, for example `mastodon.social`. You can also type your whole handle, such as `@maya@mastodon.social`.
3. Click **Sign in with Mastodon**. Posta introduces itself to your server, then your browser opens your server's sign-in page.
4. Sign in if your server asks. It then shows what Posta asks for. Click **Authorize**. <!-- unverified label: the button's name on mastodon.social -->
5. Your browser sends you back to Posta, and the account appears under Channels.

To add another account on the same server, sign out of the first one in your browser, then repeat the steps.

## What Posta asks for

| Permission | What Posta does with it |
|---|---|
| `read:accounts` | Checks which account you signed in with, and reads its follower counts for Analytics |
| `read:statuses` | Reads your posts' favourites, boosts and replies for Analytics |
| `write:statuses` | Publishes your posts and thread replies |
| `write:media` | Uploads your pictures and videos |

Posta can't follow or block anyone, and it can't read your messages or notifications.

## Removing Posta

Remove the channel in Posta (channel menu, **Remove**). Posta asks your server to end its access. If that does not work, Posta says so: remove Posta yourself in Mastodon under **Preferences**, then **Account**, then **Authorized apps**. <!-- unverified label -->

## If your server does not let apps sign in

Some servers close app registration. Posta then says it could not register. Use an access token instead:

1. In Mastodon, open **Preferences**, then **Development**, then **New application**. <!-- unverified label -->
2. Name it `Posta`. Tick the `read` and `write` permissions, and leave the rest. Click **Submit**.
3. Open the application you made and copy **Your access token**.
4. In Posta, on the Mastodon screen, open **Advanced: paste an access token**. Enter your server's address and paste the token.
5. Click **Test connection**.

To remove a channel connected this way, delete the application in Mastodon under **Preferences**, then **Development**: Posta can't end a pasted token's access by itself.

## Troubleshooting

| Problem | Fix |
|---|---|
| "is a name on this computer or a local network" | Posta signs in only to servers on the internet. Check the address. |
| "sent Posta to another address" | Type your server's address as your browser shows it when you are signed in (some servers use a different name for Mastodon than for their website). |
| "did not let Posta register" | Your server closed app registration. Use an access token (above). |
| "Posta could not listen on port 8724" | Another program uses that port. Close it and try again. |
| Your server says the application or client is unknown | Cancel in Posta and start again: Posta checks its registration and registers again if your server deleted it. |
| The browser does not come back to Posta | Click **Paste the address instead** in Posta and paste the address your browser ended on. |

## Servers other than Mastodon

Posta uses Mastodon's documented API. Servers that offer the same API, such as GoToSocial, Pleroma and Akkoma, should work, but none has been tried. If yours refuses the sign-in, use an access token.
