# Connect Pinterest to Posta

## Read this first: Pinterest has to approve your app

A new Pinterest app gets **Trial access**. With Trial access your pins go to Pinterest's **test area**, where only you can see them. For public pins, Pinterest has to give your app **Standard access**. You ask for it with a privacy policy and a short video of your app at work, also when you are the only person who uses it. Pinterest doesn't say how long its answer takes; people report waiting weeks.

So there are two ways to connect in Posta:

| In Posta | For | Your pins |
|---|---|---|
| My app has Trial access | A new app | Pinterest's test area, seen only by you. Pictures only, no video |
| My app has Standard access | An app Pinterest has approved | Public. Pictures, carousels and video |

If you would rather skip this, "Connect with Posta" will connect Pinterest in one click. It is coming later and will be part of the paid service.

## What you'll be able to do

- Pin a picture, a carousel of 2 to 5 pictures, or a video to one of your boards, with a title, a description, a link and alt text.
- Edit, move or delete a pin in Posta until it goes out.
- Have a scheduled pin sent while your computer is off, with [Posta Relay](relay.md) and a storage bucket. Videos over 40 MB are sent from your computer.

## What you won't

- Post publicly, or post a video, before Pinterest gives your app Standard access.
- Have Pinterest hold a scheduled pin. It has no way for apps to do that, so Posta or your relay sends it at its time.
- Change or delete a pin in Posta after it is published. Do that on Pinterest.
- Post GIF pictures, or a carousel whose pictures have different sizes.

## Before you start

You will create a developer app: a registration that lets Posta post for you.

- A Pinterest **business account**. It is free, and Pinterest asks for one to manage apps. Its email address has to be confirmed.
- The address of your privacy policy. Pinterest turns down apps whose policy can't be opened or isn't on the app's own website.
- Posta open on the Pinterest setup screen.

## Steps

1. Open [My apps](https://developers.pinterest.com/apps/) and sign in with your business account. Accept the Developer Terms of Service if Pinterest asks.
2. Click **Connect app** and fill in the form. The name needs at least three letters or numbers and can't contain the word "Pinterest": for example "Posta for" and your name. Say plainly what the app does: it publishes your own pins to your own boards. <!-- unverified label: the form's fields are not in Pinterest's documents -->
3. Send the request for Trial access and wait for Pinterest's email.
4. Back in **My apps**, click **Manage** on your app and open the **Configure** tab.
5. Under **Redirect URIs**, enter the address Posta shows, exactly as it is, with the slash at the end, and click **Add**. Unless you changed it in Posta, it is `https://posta.undivided.app/oauth/`.
6. Copy the app ID and the app secret key into Posta. <!-- unverified label: Pinterest's documents call them "app ID" and "app secret" -->
7. In Posta, choose **My app has Trial access** and click the button to sign in. Your browser opens Pinterest. Allow access.
8. Make a board in the test area (next section). Then create your first pin in Posta and look for it in your own Pinterest profile.

## Make a board in the test area

The test area has its own boards. Boards you make on pinterest.com don't show up there, and Pinterest offers no page to make one: it can only be done through its API. Once is enough.

1. In **My apps**, click **Manage**, then **Configure**, and find **Generate Access Token**. Choose **Sandbox** and click **Generate token**. Copy the token.
2. On a Mac or Linux, open Terminal, paste this and press Enter. It asks for the token and doesn't show it while you paste:

   ```sh
   printf 'Token: '; read -rs T; echo; printf 'Authorization: Bearer %s' "$T" | curl -sS -H @- -H 'Content-Type: application/json' -d '{"name": "Posta test"}' https://api-sandbox.pinterest.com/v5/boards; unset T
   ```

3. The answer names the new board. In Posta, choose **Try again** under Board.

<!-- not run live: from Pinterest's sandbox page and API description -->

## Ask for Standard access

1. In **My apps**, click **Upgrade** on your app. The button is there only when the app may ask.
2. Check what you wrote about the app and the address of your privacy policy.
3. Add a video. It has to show the whole sign-in (Posta opening Pinterest, you allowing access, Posta saying it is connected) and then Posta creating a pin that shows up on Pinterest. The test area is enough for that. Drawings and general product videos are turned down.
4. Send it and wait for Pinterest's email.
5. In Posta, add Pinterest again and choose **My app has Standard access**. Posta still has the app ID and the secret, so you can leave both fields empty. The test channel stays until you remove it, and pins scheduled on it still go to the test area. To make one public, create it again for the new channel.

## Copy these into Posta

| On Pinterest (My apps, Manage, Configure) | Posta field |
|---|---|
| App ID | App ID |
| App secret | App secret key |

Keep the secret private. Do not paste it anywhere except Posta.

## If something goes wrong

| Problem | Fix |
|---|---|
| "Pinterest hasn't given this app Standard access yet" | You connected with "My app has Standard access", but the app still has Trial access. Add Pinterest again and choose "My app has Trial access". |
| Pinterest says the redirect address is wrong | The address under Redirect URIs has to be exactly the one Posta shows, with the slash at the end. |
| No boards to choose in the test area | See [Make a board in the test area](#make-a-board-in-the-test-area). |
| "Pinterest doesn't let this app read the account's boards" | Switch the Pinterest account you post to into a business account (free), then try again. Pinterest may require this for apps registered since 14 September 2026. |
| "Pinterest blocked the link of this pin" | Pinterest thinks the website may be spam. Check the link, or ask Pinterest's Help Center about your website. |
| You lost the app secret, or someone else saw it | On the Configure tab click **Reset app secret**, then **Reset**. Paste the new one into Posta and sign in again. |

Posta stays signed in by itself while it is running. If it hasn't been opened for about 50 days, Pinterest ends the sign-in and Posta asks you to reconnect.

## Sources

Read on 2026-12-22 and 2026-12-23. Nobody has followed these steps on Pinterest's real screens yet.

- https://developers.pinterest.com/docs/getting-started/connect-app/
- https://developers.pinterest.com/docs/getting-started/set-up-authentication-and-authorization/
- https://developers.pinterest.com/docs/key-concepts/access-tiers/ (Trial and Standard access)
- https://developers.pinterest.com/docs/developer-tools/sandbox/ (the test area, its boards, no video)
- https://developers.pinterest.com/docs/work-with-organic-content-and-users/create-boards-and-pins/
- https://developers.pinterest.com/docs/reference/rate-limits/
- https://community.pinterest.biz/t/frequently-asked-questions-pinterest-api/2083 (Trial apps are refused outside the test area; waiting times)
