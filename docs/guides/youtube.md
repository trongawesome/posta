# Connect YouTube to Posta

## What you'll be able to do

- Publish a video to your channel from Posta, with a title, description, tags, thumbnail and who can watch it.
- Schedule a video up to a year ahead, at least 15 minutes from now, and turn your computer off once the upload has finished. YouTube publishes a public video at its time. A private or unlisted one is uploaded right away and stays as it is.
- Edit, move or delete a scheduled video in Posta, also while YouTube holds it.
- Post Shorts and longer videos. YouTube decides which it is: up to 3 minutes, square or vertical, is a Short. Posta tells you before you send it.

## What you won't

- Keep an unlisted video's link from working until its time. YouTube can only time public videos, so anyone who has the link can watch as soon as the upload has finished.
- Change or delete a video in Posta after it is published. Do that in YouTube Studio.
- Repeat a post. YouTube refuses the same video twice.
- Upload more than 100 videos a day. That is Google's limit for one project.
- Post a video over 15 minutes, or set a thumbnail, before your channel is verified by phone at [youtube.com/verify](https://www.youtube.com/verify).

If you would rather skip this setup, "Connect with Posta" will connect YouTube in one click. It is coming later and will be part of the paid service.

## Before you start

You will create a developer app: a registration that lets Posta post for you. It lives in your own Google Account, in Google's "Personal mode". Personal mode needs no review by Google, shows no warning when you sign in, and keeps you signed in.

- The Google Account that owns your YouTube channel. Only the account that creates a Personal mode app can sign in with it. If your channel belongs to another Google Account, see [Someone else's channel](#someone-elses-channel).
- A YouTube channel in that account. If you have none, create one at youtube.com first.
- Posta open on the YouTube setup screen.

## Steps

1. Open Google's [Personal mode page](https://console.cloud.google.com/auth/overview/personal) and sign in with the Google Account that owns your channel.
2. Under **Personal mode project**, keep the new project Google suggests. <!-- unverified label: from Google's help page, not seen on the real screen -->
3. Under **Select an Application type**, choose **Desktop app**. <!-- unverified label -->
4. Accept the terms and click **Continue**. <!-- unverified label -->
5. In **OAuth client created**, copy the **Client ID** and the **Client secret** into Posta. Google shows the whole secret only this once. <!-- unverified label -->
6. Open [YouTube Data API v3](https://console.cloud.google.com/apis/library/youtube.googleapis.com), check that the project at the top is the one from step 2, and click **Enable**. <!-- unverified label -->
7. In Posta, click the button to sign in. Your browser opens Google. Choose your account, then your channel if Google asks, and allow access.

Google's screen says Posta can "see, edit, and permanently delete your YouTube videos". Posta needs this to upload, and to change or delete a video you scheduled. It never changes or deletes a video that is already published.

## Copy these into Posta

| On Google's screen (OAuth client created) | Posta field |
|---|---|
| Client ID | Client ID |
| Client secret | Client secret |

Keep the Client secret private. Do not paste it anywhere except Posta.

## Someone else's channel

A Personal mode app works only for the Google Account that created it, and can't be changed later. For a channel in another account, such as a client's, make an "External" app in a separate project:

1. [Create a project](https://console.cloud.google.com/projectcreate), then turn on [YouTube Data API v3](https://console.cloud.google.com/apis/library/youtube.googleapis.com) in it.
2. Open [Branding](https://console.developers.google.com/auth/branding), click **Get Started**, and fill in the app name and your email address. Under **Audience**, choose **External**. Finish with **Create**.
3. Open [Audience](https://console.developers.google.com/auth/audience) and click **Publish app**. Don't skip this: while the app is in "Testing", Google ends every sign-in after 7 days.
4. Open [Clients](https://console.developers.google.com/auth/clients), click **Create Client**, choose **Desktop app** and click **Create**. Copy the Client ID and the Client secret into Posta.
5. Sign in from Posta with the account that owns the channel. Google warns that it hasn't verified the app. That is expected for an app you made yourself: open the details on that screen and continue. <!-- unverified label: Google's help doesn't give the words of this screen -->

Google allows 100 people in total to sign in to an app it hasn't verified.

## If something goes wrong

| Problem | Fix |
|---|---|
| `client_user_mismatch` on Google's screen | You signed in with a different Google Account than the one that created the app. Choose that account, or see [Someone else's channel](#someone-elses-channel). |
| "YouTube Data API v3 is turned off in your Google project" | Do step 6, in the same project as your Client ID. Wait a few minutes and try again. |
| "This Google account has no YouTube channel" | Create a channel at youtube.com, then connect again. |
| Posta asks you to reconnect every 7 days | Your app is "External" and still in "Testing". Open Audience in the Google console and click Publish app, then reconnect. |
| You lost the Client secret | In the Google console, open Clients, then your client, and click **Add Secret**. Paste the new one into Posta. |
| "Your Google project has used up YouTube's daily limit" | It starts again at midnight Pacific time. Send the post again after that. |
| The thumbnail could not be set | Verify your channel by phone at youtube.com/verify, then set the thumbnail in YouTube Studio. |

## Sources

Read on 2026-12-23. Nobody has followed these steps on Google's real screens yet.

- https://support.google.com/cloud/answer/15544987 (Personal mode)
- https://support.google.com/cloud/answer/15549945 (Personal, External, Testing)
- https://support.google.com/cloud/answer/15549257 (clients and secrets)
- https://support.google.com/cloud/answer/7454865 (unverified apps)
- https://developers.google.com/workspace/guides/configure-oauth-consent
- https://developers.google.com/youtube/v3/docs/videos/insert
- https://developers.google.com/youtube/v3/revision_history (2 November 2026: uploads from unverified projects are no longer private only)
- https://support.google.com/youtube/answer/171664 (verify by phone)
