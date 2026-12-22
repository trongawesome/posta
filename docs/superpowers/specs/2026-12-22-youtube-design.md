# YouTube

Written 2026-12-22. Status: approved by the owner (2026-12-22). Nothing here is built. Calls marked *(Claude's call)* are open to correction. Pinterest is a separate design, after this one.

## Why

The owner wants Posta to support the most popular platforms. YouTube is the largest one missing. Since 2 November 2026 it is also practical: Google no longer forces uploads from a person's own unverified app to private.

## Goals

- Connect a YouTube channel with the person's own Google app, in the same way as the other platforms.
- Post one video with a title, description, visibility, tags and thumbnail, from the app, the CLI and the MCP server.
- **A scheduled public video goes out with the computer off.** This is the owner's requirement.
- **A scheduled video can be edited and deleted in Posta**, also while YouTube holds it. Owner's requirement.
- Both Shorts and long videos.
- The person always knows which side sends the post: YouTube or this computer.

## Non-goals (this round)

- Statistics, comments, playlists, categories, captions, community posts, live streams.
- Unlisted and private videos with the computer off (see "Which side sends it").
- Sending YouTube through Posta Relay.
- Editing or deleting a video that is already public. Owner's decision: published posts work as on the other platforms.
- Editing posts that Facebook or Mastodon hold. The new core step is general, so they can use it later.
- Recurring YouTube posts *(Claude's call)*. Posta creates each repeat only when the one before it is due, so later ones would not go out with the computer off, and each would upload the same video again. The composer says repeats aren't available for YouTube.
- Connect with Posta (the shared-app route).
- Raising Posta's 1 GB video limit, or accepting anything but MP4.

It does not hold up version 1.

## Anti-goals

- Saying "published" when the video is only uploaded, or was rejected.
- Uploading the same video twice.
- A video going public at a surprising time, or after the person deleted it.
- Posta and YouTube disagreeing about a scheduled video after an edit.
- A setup guide that leaves people signed out every 7 days without saying why.

## Constraints

Read from Google's documentation on 2026-12-22, not tried live:

| Rule | Source |
|---|---|
| Uploads from unverified projects are no longer private-only (2 Nov 2026) | [revision history](https://developers.google.com/youtube/v3/revision_history) |
| 100 uploads a day per Google project; other calls share 10,000 units a day | [quota](https://developers.google.com/youtube/v3/determine_quota_cost) |
| `status.publishAt` needs `privacyStatus: private` and a video never published before. A time in the past publishes at once | [videos](https://developers.google.com/youtube/v3/docs/videos) |
| Title 1 to 100 characters, description up to 5,000, neither with `<` or `>`. Tags up to 500 characters in total; a tag with a space counts 2 more | same |
| Changing a video clears every detail left out of the request, turns embedding off if left out, and needs the title and category | [videos.update](https://developers.google.com/youtube/v3/docs/videos/update) |
| Changing and deleting need the `youtube.force-ssl` permission (or a wider one) | same, [videos.delete](https://developers.google.com/youtube/v3/docs/videos/delete) |
| Thumbnails: JPEG or PNG, up to 50 MB; on a Short only after processing has succeeded | [thumbnails.set](https://developers.google.com/youtube/v3/docs/thumbnails/set) |
| Square or vertical, up to 3 minutes: a Short | [Shorts](https://support.google.com/youtube/answer/15424877) |
| Over 15 minutes needs a phone-verified account | [long videos](https://support.google.com/youtube/answer/71673) |
| An upload session expires (no duration given) and then answers 404; no way to cancel one is documented | [resumable uploads](https://developers.google.com/youtube/v3/guides/using_resumable_upload_protocol) |
| Sign-in on `http://127.0.0.1:<port>` with PKCE S256 for Desktop clients; the client secret is documented as optional | [native apps](https://developers.google.com/identity/protocols/oauth2/native-app) |
| While the Google app is in "Testing", the sign-in expires after 7 days | [OAuth](https://developers.google.com/identity/protocols/oauth2) |
| An unverified app shows a warning screen and is limited to 100 users | [unverified apps](https://support.google.com/cloud/answer/7454865) |

## Approaches

| | How | Trade-off |
|---|---|---|
| A. Upload at the scheduled time | As Postiz does | Editable until it goes out, but the computer must be on, and a large video is late |
| **B. Upload early, YouTube publishes** (chosen) | Uploaded as private with a publish time | Works with the computer off and on time. Edits have to be made on YouTube too, which Posta does. Public videos only |
| C. Posta Relay | The person's Cloudflare Worker uploads it | Works for any visibility, but needs Cloudflare and a bucket, and is the most work. Can follow later |

The owner chose B on 2026-12-22: it has to work with the computer off.

## What the person sees

```
YouTube settings
  Title *              [ How I plan a week of posts      ]
  Who can watch *      ( Public ▾ )
  Made for kids? *     ( Choose ▾ )   Yes / No
  Tags                 [ planning, social media          ]
  Altered or AI content that looks real   [ ]

  YouTube publishes this at 09:00 on 24 Dec. Your computer can be off
  once the upload has finished.
```

- The post's text is the description, and may be empty.
- "Made for kids" has no default: the answer is a legal declaration, so Posta doesn't guess *(Claude's call; Postiz sends "no")*.
- Tags are one text field, separated by commas *(Claude's call)*.
- The thumbnail is the picture chosen as the video's cover, the control other platforms already use. Picking a video frame isn't offered for YouTube.
- The composer says "This will be a Short" or "This will be a regular video", from the video's shape and length. There is no setting: YouTube decides. Over 15 minutes, it adds that the channel must be phone-verified.
- The preview shows the player, title, channel name and the start of the description.

## Which side sends it

| Post | Sent by |
|---|---|
| Public, 15 minutes or more ahead | YouTube. Posta starts the upload as soon as it is scheduled |
| Public, sooner, or "post now" | This computer |
| Unlisted or private | This computer, at its time. The composer says the computer must be on |

The 15 minutes leaves room for the upload *(Claude's call)*. The furthest a post can be handed over is one year *(Claude's call; Google documents no limit)*.

## Editing and deleting a scheduled video

| The person | What Posta does |
|---|---|
| Changes the title, description, tags, AI label, made for kids or thumbnail | Changes it on YouTube, then in Posta |
| Changes the time | Moves the publish time on YouTube, then in Posta. "Post now" makes it public |
| Changes the video file | Deletes the upload from YouTube and uploads the new file |
| Makes it unlisted, private or a draft | Deletes the upload from YouTube. The post goes back to this computer |
| Deletes it, or presses Undo after scheduling | Deletes it from YouTube, then from Posta |
| Does any of these **during the upload** | Stops the upload first, then saves or deletes. After an edit the upload starts again |

Rules:

- **YouTube first.** Posta saves the change only when YouTube confirms it. Offline or refused: nothing changes, and the person is told why.
- **An unclear answer is settled by reading the video**, not by assuming.
- **Posta reads the video before every change.** Google clears details left out of a change, so Posta sends back everything it read, with the edit applied. The AI label can't be read back, so it always comes from the post. If the video is already public, the edit is refused and the post becomes published.
- **Already gone from YouTube** counts as deleted.
- Stopping an upload means sending no more bytes: no video exists until the last one. If the last byte had already landed, the video is deleted.
- Calendar drags, the CLI and the MCP server follow the same path.

**Published posts are unchanged.** Deleting one in Posta removes Posta's record only, as on every platform.

**Wrong text to fix.** The MCP server and local API say a deleted scheduled post "is then not sent". For posts Facebook or Mastodon hold that is false: the platform still publishes them. They get correct wording, in the app too.

## How it works

One new provider, `crates/posta-core/src/providers/youtube.rs`, following `docs/PROVIDER-GUIDE.md`.

**Sign-in.** Desktop client, any-port loopback, PKCE S256, `access_type=offline` and `prompt=consent`. One scope, `youtube.force-ssl`, which covers uploading, reading, changing and deleting (Postiz asks for eight). Google's screen will say that Posta can edit and delete videos; the guide explains why. `channels.list?mine=true` gives the channel; its id is the account's `external_id`. One sign-in gives one channel, the one picked on Google's screen. No channel: a sentence saying to create one first.

**Upload.** Google's resumable upload, as Postiz does it. No video exists until the last byte arrives, and the upload session can always be asked what happened, so an unclear answer is resolved by asking and never by sending again.

1. `publish_with` opens the session with the details, and returns `Pending` with the session address and size. For a held post: `privacyStatus: private` and `publishAt`.
2. `check_status` asks the session: finished, or the byte to continue from.
3. `finalize` sends 8 MB pieces for up to 4 minutes, then returns to the scheduler. The file is never read whole into memory.
4. After the last byte, `check_status` reads the video's upload and processing state. If YouTube rejected it (for example too long, a duplicate, or an unreadable file), the post fails with the reason. If YouTube is still processing after 10 minutes, the video is taken as accepted.
5. The thumbnail is set after processing. If YouTube refuses it, the post still counts as sent, with a visible note saying to set it in YouTube Studio.

The answer `308` means "send more" and must not be treated as a redirect or an error.

**Core changes.**

1. *Handing over in stages.* Today only a platform that answers at once can hold a post: a `Pending` hand-over ends as "published" when the upload finishes, and `check_status`/`finalize` don't know the scheduled time. They get the scheduled time, and a held post that completes early becomes "scheduled, held by the platform".
2. *Changing a held post.* Two new optional provider methods, change and cancel. `update_post`, `save_thread`, `move_post` and `delete_post` use them. Platforms without them keep today's refusal.
3. *Stopping an upload.* A post being uploaded can be taken back, which today's code refuses. It must be safe against the last piece landing at the same moment.
4. *Checking at the time.* Held posts are marked published today without asking. For YouTube, Posta reads the video when its time comes, or at the next start: public → published; a later time set in YouTube Studio → the post moves; deleted or rejected → failed, with the reason; can't be reached → still scheduled, asked again. Facebook and Mastodon keep today's behaviour.

**No connection, sleep or a closed app.** The upload waits and continues where it stopped.

- A held post keeps trying until its time. A lost connection never makes it fail early or need review.
- A post sent from this computer stops after 30 minutes without progress and fails with "Try again".
- **Overdue:** if a held post's time has passed by more than the person's late window and the upload isn't complete, Posta stops and treats it as late: it asks before sending. This applies whenever the upload resumes, not only at start.
- **Posta always asks the session first.** If the video turns out to exist, Posta finishes that post and never uploads again.
- **Expired session (404):** Posta uploads again by itself only when it knows the last piece was never sent. Otherwise the post needs review.

**While uploading**, the post shows as being sent, with progress, and a note to keep the computer on until it finishes.

**CLI.** `posta post create --now` with no app or daemon running carries on until the upload is done, and shows progress. For a scheduled post with nothing running, it says the upload starts when Posta runs.

**Errors.** Postiz's texts for quota, title, description, tags and thumbnail, reworded to Posta's style. The daily upload limit names the reset time (midnight Pacific). An expired sign-in asks to reconnect and mentions the "Testing" cause.

**App.** Name, colour, mark and notes in `platforms.tsx`; a `YouTubePreview`; mock data; all new text in the 15 languages.

**Guide.** `docs/guides/youtube.md` and its `steps.json` entry: create a Google project, turn on YouTube Data API v3, set up the consent screen, create a Desktop client, copy the id and secret. It has to move the app out of "Testing", and explain the "Google hasn't verified this app" screen. The exact labels are checked in the live console while writing it.

**Docs to correct.** `PLATFORM-RULES.md`, `PLATFORM-STATUS.md`, `STATUS.md`, `POSTIZ-GAP.md`, `CONTRACT.md`, and `PLAN.md` line 75, which says Telegram has shipped.

## How we know it works

- Tests against a stand-in server: sign-in and refresh, each visibility, the 15-minute line, an upload in pieces, a stop and restart in the middle, an unclear last answer, a rejected video, a refused thumbnail, quota, and a held post staying "scheduled" until its time. Every row of the editing table, including offline, refused and unclear answers, and a delete racing the last piece. An edit never loses details YouTube holds. Each result of the check at publish time.
- Facebook and Mastodon hand-over tests still pass unchanged, apart from the corrected delete wording.
- Live, on the owner's channel: a private upload, then a public video scheduled 20 minutes ahead **with the computer off at its time**. Then one scheduled video edited and moved, and one deleted, both checked in YouTube Studio. Until that has run, the docs say "not run live".
- The composer, preview and setup checked in the running app.

The live test needs the owner to create the Google app and sign in.

## Left to the builder

Module layout, exact wording, polling intervals, how the thumbnail note is stored, and test structure.
