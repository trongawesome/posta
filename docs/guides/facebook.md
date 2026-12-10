# Connect a Facebook Page to Posta

## What you'll be able to do

- Publish posts with text, photos and videos to a Facebook Page you manage.
- Let Facebook hold a scheduled post, from 10 minutes to 30 days ahead, so it goes out even when your computer is off.

## What you won't

- Reach the public straight away. Your app stays in development mode (Meta's unreviewed test state). Meta says that anything created in development mode "can only be seen by role users": people with a role on your app. Your posts may be visible only to you until Meta reviews your app. Review needs Meta's App Review and Business Verification.
- Post to a personal Facebook profile. Meta only allows posting to Pages.

If you would rather skip this setup, "Connect with Posta" will connect Facebook in one click with an app Meta has already reviewed. It is coming later and will be part of the paid service.

## Before you start

You will create a developer app: a registration that lets Posta post for you. It lives in your own Meta developer account.

- A Facebook account.
- A Facebook Page on which you can create content.
- Posta open on the Facebook setup screen, so you can copy the values it shows you.

## Values Posta shows you

| Placeholder | What it is |
|---|---|
| `{{redirect_uri}}` | The return address: where Facebook sends you back to Posta after you sign in. |

## Steps

1. Go to [developers.facebook.com/apps/creation](https://developers.facebook.com/apps/creation/) and sign in with Facebook. If asked, register as a developer first. <!-- unverified label -->
2. Enter an app name, for example `Posta for <your name>`, and your contact email. Click **Next**.
3. Select the use case **Manage everything on your Page**. Click **Next**.
4. When asked about a business portfolio, choose **I don't want to connect a business portfolio yet.** Click **Next**.
5. On the requirements screen, click **Next**.
6. Check the overview and click **Go to dashboard**.
7. In the left menu, click **Dashboard**, then open **Customize the Manage everything on your Page use case**.
8. Click **Add** next to `pages_manage_posts`.
9. Click **Add** next to `pages_read_engagement`.
10. In the left menu, click **Facebook Login for Business**, then **Settings**. <!-- unverified label: named in Meta's Pages guide, not confirmed for this use case -->
11. Under **Client OAuth settings**, paste `{{redirect_uri}}` into **Valid OAuth redirect URIs**.
12. Click **Save changes**.
13. In the left menu, open **App settings**, then **Basic**. <!-- unverified label -->
14. Copy the **App ID**.
15. Click **Show** next to **App secret**, enter your Facebook password if asked, and copy it. <!-- unverified label -->
16. In Posta, paste both values and click the button to sign in. Your browser opens Facebook. Choose your Page and approve every permission.

## Copy these into Posta

| On Meta's screen (App settings, Basic) | Posta field |
|---|---|
| App ID | Client ID |
| App secret | Client secret |

Keep the App secret private. If it leaks, reset it on the same Basic page.

## If something goes wrong

| Problem | Fix |
|---|---|
| Facebook says the address is not allowed | The address in Valid OAuth redirect URIs differs from Posta's. Copy `{{redirect_uri}}` from Posta again and paste it exactly. |
| Your Page is not in the list during sign-in | Sign in again and select the Page on Facebook's screen. You need permission to create content on that Page. |
| Posta says a permission is missing | Go back to step 8 and check that `pages_manage_posts` and `pages_read_engagement` are added, then sign in again. |
| Friends cannot see your posts | Expected for an unreviewed app: development mode posts are visible to people with a role on the app. Add them under App roles, use "Connect with Posta" when it is available, or submit your app for App Review. |
| "access_denied" | You cancelled the Facebook screen. Start again and approve. |

## Sources

- https://developers.facebook.com/docs/development/create-an-app
- https://developers.facebook.com/documentation/pages-api/create-an-app
- https://developers.facebook.com/documentation/development/create-an-app/use-cases-permission-mapping
- https://developers.facebook.com/docs/pages-api/getting-started
- https://developers.facebook.com/docs/facebook-login/guides/advanced/manual-flow
- https://developers.facebook.com/docs/development/create-an-app/app-dashboard/basic-settings
- https://developers.facebook.com/docs/development/build-and-test/app-modes
- docs/PLATFORM-RULES.md (checked 2026-12-10)
