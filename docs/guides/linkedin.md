# Connect LinkedIn to Posta

## What you'll be able to do

- Publish posts to your personal LinkedIn profile from Posta: text and links, with up to 20 images or one video.
- Add comments under your post: each reply in a Posta thread becomes a text comment on the post.
- Turn two or more images into a carousel people swipe through, with "Post images as a carousel" in the post's LinkedIn settings. Posta makes it into one document for you.
- Post up to 150 times a day. That is LinkedIn's daily limit per member for its posting service.
- Have another LinkedIn account you connected comment on or repost your post, right away or up to 24 hours later ("Other accounts" in the composer).

## What you won't

- Post to a company page. Company pages need a LinkedIn product that only approved, registered businesses can get.
- Post when your computer is off. LinkedIn has no way to hold a post until later, so Posta sends it at the scheduled time from your computer.

If you would rather skip this setup, "Connect with Posta" will connect LinkedIn in one click. It is coming later and will be part of the paid service.

## Before you start

You will create a developer app: a registration that lets Posta post for you. It lives in your own LinkedIn account.

- A LinkedIn account.
- A LinkedIn Page. LinkedIn's app form asks for one. If you have none, the form offers to create one.
- Posta open on the LinkedIn setup screen, so you can copy the values it shows you.

## Values Posta shows you

| Placeholder | What it is |
|---|---|
| `{{redirect_uri}}` | The return address: where LinkedIn sends you back to Posta after you sign in. It is Posta's sign-in page, `https://posta.undivided.app/oauth/`, unless you changed it in Posta. |
| `{{privacy_policy_url}}` | A privacy policy address for the app form. |
| `{{app_logo}}` | A logo image you can upload to the app form. |

## Steps

1. Go to [linkedin.com/developers](https://www.linkedin.com/developers/) and sign in.
2. Click **My apps**, then **Create app**.
3. In **App name**, type a name, for example `Posta for <your name>`.
4. In **LinkedIn Page**, type your page name or address. If you have none, click **Create a new LinkedIn Page** and follow the steps.
5. In **Privacy policy URL**, paste `{{privacy_policy_url}}`.
6. Click **Upload a logo** and choose `{{app_logo}}`.
7. Tick **I have read and agree to these terms**.
8. Click **Create app**.
9. Open the **Products** tab.
10. Find **Share on LinkedIn** and add it. <!-- unverified label: docs say "add the product", not the button name -->
11. Find **Sign in with LinkedIn using OpenID Connect** and add it. Posta uses it to know which profile you are. <!-- unverified label: button name -->
12. Open the **Auth** tab.
13. Under the redirect addresses, add `{{redirect_uri}}` exactly as Posta shows it, with the slash at the end. Unless you changed it in Posta, it is `https://posta.undivided.app/oauth/`. <!-- unverified label: docs call the list "Redirect URLs" -->
14. Save. <!-- unverified label -->
15. On the same **Auth** tab, copy the **Client ID** and the **Client Secret**.
16. In Posta, paste both values and click the button to sign in. Your browser opens LinkedIn. Click **Allow**.

## Copy these into Posta

| On LinkedIn's screen (Auth tab) | Posta field |
|---|---|
| Client ID | Client ID |
| Client Secret | Client secret |

Keep the Client Secret private. Do not paste it anywhere except Posta.

## If something goes wrong

| Problem | Fix |
|---|---|
| "Redirect_uri doesn't match" | The address on the Auth tab differs from Posta's. Copy `{{redirect_uri}}` from Posta again and paste it exactly. |
| "Client_id doesn't match" | You pasted the Client ID of another app, or only part of it. Copy it again from the Auth tab. |
| "Invalid scope" | A product is missing. Check that the Products tab lists both Share on LinkedIn and Sign in with LinkedIn using OpenID Connect. |
| "authorization code not found" or "authorization code expired" | The sign-in took too long or was used twice. Start the sign-in again from Posta. |
| "user_cancelled_authorize" | You clicked cancel on LinkedIn's screen. Start again and click Allow. |
| Posta says you must sign in again after about two months | LinkedIn sign-ins last 60 days. Sign in again from Posta. |

## Sources

- https://www.linkedin.com/help/learning/answer/a1667239 (create an app)
- https://learn.microsoft.com/en-us/linkedin/shared/authentication/authorization-code-flow
- https://learn.microsoft.com/en-us/linkedin/shared/authentication/getting-access
- https://learn.microsoft.com/en-us/linkedin/consumer/integrations/self-serve/share-on-linkedin
- https://learn.microsoft.com/en-us/linkedin/consumer/integrations/self-serve/sign-in-with-linkedin-v2
- docs/PLATFORM-RULES.md (checked 2026-12-10)
