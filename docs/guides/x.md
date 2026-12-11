# Connect X to Posta

## What you'll be able to do

- Publish posts to your own X account from Posta, at the time you choose.
- Publish threads: each reply in a Posta thread is posted as a reply to the one before.
- Posts up to 280 characters, counted the way X counts them (links count as 23). With X Premium, up to 4,000: turn on "Verified account (X Premium)" in the post's X settings. Posta also allows 4,000 when X reports your account as verified at sign-in. The first post's setting applies to the whole thread.
- Repost or reply to your post by itself once it has the number of likes you choose (channel menu, "Repost or reply after likes"), and have another X account you connected repost it. Each likes check is a paid read, so Posta checks a post at most 3 times, 6 hours apart, while it is open.

## What you won't

- Post for free. X charges for every post. Its pricing page lists $0.015 for each post and $0.200 for each post that contains a link. You buy credits (prepaid API balance) in advance.
- Post when your computer is off, unless you set up Posta Relay (Settings → Computer off). X has no way to hold a post until later, so otherwise Posta sends it at the scheduled time from your computer.
- Read statistics for free. The Analytics screen reads your recent posts and their counts from X, and X charges reads from your credits too. Posta reads once when you open a channel or post and keeps the answer for an hour. A channel's figures read every post you published in the chosen period, so a 90-day view of a busy account reads the most. <!-- unverified: X's price per read -->

If you would rather skip this setup, "Connect with Posta" will connect X in one click. It is coming later and will be part of the paid service.

## Before you start

You will create a developer app: a registration that lets Posta post for you. It lives in your own X account.

- An X account.
- A payment card, to buy X API credits.
- Posta open on the X setup screen, so you can copy the values it shows you.

## Values Posta shows you

| Placeholder | What it is |
|---|---|
| `{{redirect_uri}}` | The return address: where X sends you back to Posta after you sign in. It is `http://127.0.0.1:8723/callback`. |
| `{{website_url}}` | A web address you can give X if it asks for one. |

## Steps

1. Go to [console.x.com](https://console.x.com) and sign in with your X account.
2. Read and accept the Developer Agreement and Policy.
3. Fill in your profile. When asked how you will use the API, type: `Scheduling and publishing my own posts with the Posta desktop app.`
4. Click **New App**. <!-- unverified label: one X page says "New App", another says "Create App" -->
5. Enter a name (for example `Posta for <your name>`), a description and a use case. Any short plain description works, for example: `Posts to my own account from my computer.`
6. Open your app's settings and find the authentication settings. <!-- unverified label -->
7. Turn on OAuth 2.0 (X's way of signing in other apps). <!-- unverified label -->
8. For the type of app, choose **Native App**. This kind of app has no secret, which is what Posta needs.
9. In the callback address list, paste `{{redirect_uri}}` exactly as Posta shows it: `http://127.0.0.1:8723/callback`. Do not add or remove a slash at the end. <!-- unverified label: docs say "callback URL" and "allowlist", not the field name -->
10. If X asks for a website address, paste `{{website_url}}`. <!-- unverified label -->
11. Save the settings. <!-- unverified label -->
12. Open **Keys and Tokens** and copy the **Client ID**.
13. In the Developer Console, buy credits. <!-- unverified label: X names no button for this -->
14. Set a **Spending limit**, so you never spend more than you plan to in a billing cycle.
15. In Posta, paste the Client ID and click the button to sign in. Your browser opens X. Approve access.

## Copy these into Posta

| On X's screen | Posta field |
|---|---|
| Client ID (in Keys and Tokens) | Client ID |

X does not give a Native App a client secret, so this is the only value.

## If something goes wrong

| Problem | Fix |
|---|---|
| "Callback URL not approved" (error 415) | The callback address on X does not match Posta's. Copy `{{redirect_uri}}` from Posta again and paste it exactly, including any slash at the end. |
| X asks for a client secret, or you see one | You chose Web App or Automated App. Change the type of app to Native App. |
| Posting fails with a billing or credits message | You have no credits left, or you reached your spending limit. Buy credits or raise the limit in the Developer Console. |
| Sign-in fails after waiting on the X page | X's sign-in code lasts 30 seconds after you approve. Start the sign-in again from Posta and approve straight away. |
| You lost the keys X showed once | Posta only needs the Client ID, which stays in Keys and Tokens. |

## Sources

- https://docs.x.com/resources/fundamentals/developer-apps
- https://docs.x.com/x-api/getting-started/getting-access
- https://docs.x.com/resources/fundamentals/authentication/oauth-2-0/authorization-code
- https://docs.x.com/x-api/getting-started/pricing
- docs/PLATFORM-RULES.md (checked 2026-12-10)
