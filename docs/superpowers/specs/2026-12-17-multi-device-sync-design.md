# One workspace on several computers: live sync through the relay

Status: approved by the owner (2026-12-17; the section "Check against the code, 2026-12-22" on 2026-12-22). Nothing here is built.

## Why

Posta is one person's app on one computer today: posts, media and settings sit in the workspace folder (`posta.db`, `media/`), sign-ins in that computer's keychain. The owner's users switch between a work and a home computer during the week, or travel with another laptop. They need the same workspace on each: the same channels, posts and calendar, editable on whichever computer they are at.

The fix must keep Posta's promise from `docs/POSITIONING.md`: nothing of the user's sits on a Posta server. So sync goes through the user's own Posta Relay (their Cloudflare account), which already stores data, holds encrypted sign-ins and decides who may renew a sign-in.

## Goals

- One workspace on two or three computers (typical: work, home, a travel laptop), usually one person's; a few trusted people may share one (see the follow-up below).
- Edit on any computer, including offline; changes reach the others within about a minute when both are online.
- Every scheduled post goes out exactly once, whichever computers are on, asleep or offline.
- Channels connected once work on every computer, including X and TikTok, whose sign-ins rotate.
- Free: runs inside Cloudflare's free plan for one person.

## Non-goals

- Roles and permissions. A few trusted people may share a workspace by joining with the pairing code, but everyone can do everything; enforced roles, approvals that bind, and client preview links need a server and stay a paid idea.
- Phones or a browser version.
- Several people or windows editing the same post at the same moment (live co-editing).
- Moving to a new computer without a relay. Export and import is a separate, smaller piece of work.
- Paid sync on Posta's servers. It should reuse this protocol later, but is not designed here.

## Anti-goals (a failure even if it works)

- A post published twice, or not at all because each computer thought the other would send it.
- An edit lost without the user being told and without a way to get it back.
- Post text, media or sign-ins readable by Cloudflare or anyone with access to the Cloudflare account but not the user's computers.
- Any Posta-run server in the path.
- Setup that a non-technical user can't finish: the second computer must join with one code, not a repeat of every platform's developer-app setup.

## Constraints

- Cloudflare free plan (figures in `docs/CONTRACT.md`, "Cloudflare facts"): Durable Objects 100,000 requests, 100,000 rows written and 5 M rows read a day, 5 GB stored; R2 10 GB-month; Worker 10 ms CPU per request (work happens in the object).
- A computer syncs only while Posta (the app or `posta daemon`) runs.
- The relay is one Worker `posta-relay` per Cloudflare account, one Durable Object `PostaRelay` named `posta`. Media go through the R2 bucket bound to the relay.
- Sign-in renewal: X and TikTok rotate refresh tokens; only one side may renew (the existing lease, `relay_leases`).
- The relay already has two keys that Cloudflare also holds (`POSTA_RELAY_AUTH_KEY`, `POSTA_RELAY_DATA_KEY`). Those can't protect synced data from Cloudflare.

## Approaches considered

1. **Live sync of records through the relay (chosen by the owner, 2026-12-17).** Each computer pushes its changes to the relay and pulls the others' every minute. Conflicting offline edits: the later edit wins, the other is kept. Handles the common case of a work computer left asleep with unsynced edits; the largest build.
2. **Hand the workspace over.** One computer active at a time; opening Posta elsewhere takes the workspace. No conflicts, much simpler, but a sleeping computer that holds the workspace forces "wait, or lose its edits", which happens every week in the owner's scenario. Rejected.
3. **Workspace in iCloud or Dropbox.** Rejected: file sync corrupts a live SQLite database, and sign-ins would sit in that cloud.

## The design

### 1. Joining: one pairing code

- **Turn on sync** (Settings, on a computer whose relay is set up with an R2 bucket bound): Posta makes a **sync key** (32 random bytes), saved in this computer's keychain and never sent to Cloudflare. Everything synced is encrypted with it (AES-256-GCM) on the computer before it leaves.
- **Add another computer** shows a pairing code: one string (and a QR image) holding the relay's address, the relay's auth key, the Cloudflare token Posta uses for the relay, the workspace's sync id and the sync key. It says plainly that the code opens the whole workspace and should be typed or scanned, not emailed.
- **Join a synced workspace** on the new computer: paste or scan the code. Posta creates a **new workspace** for it (never merges into an existing local workspace), downloads everything, and asks the computer's name (shown to the other computers, default from the OS).
- Each computer gets a device id (random) and a name; the relay keeps the list with last-seen times.

### 2. What syncs

Synced, as whole records:

| Synced | Notes |
|---|---|
| Channels (`channels`) and their sign-ins | Sign-ins are synced encrypted with the sync key, so a channel connected once works everywhere |
| Other workspace secrets: developer-app keys (`oauth-app:<platform>`), webhook secrets, link shortener key, email password | Synced encrypted; renewing X and TikTok needs the app's client values on whichever computer holds the lease |
| Posts (`posts`), as one record per group (the post and its thread on each channel) | Includes status, `publish_at`, results (`published_at`, `release_*`) |
| Media rows (`media`) and files | Files go to R2 (section 4) |
| Workspace settings | Time zone, bucket, feeds, webhooks, link shortener, notifications, email, comment-reply rules |
| Templates, signatures, sets, tags, post tags, series, customers, short links, channel organisation | |

Not synced (stay on each computer): the scheduler's `jobs` log, claims, `hosted_media` bookkeeping, `mention_cache`, the scheduler lock, the local API's port and key, the AI choice and its keys (AI is each computer's own: a local model on one may not exist on another), the theme (global per computer today), the window state.

Builder's call: the exact table list after reading `db.rs`, using this rule: content the person made or chose for the workspace syncs; anything about this computer, its programs or its in-flight work does not.

### 3. How changes move

- Every synced record carries `sync_id` (its existing id), a **version stamp** (hybrid logical clock: wall time plus a counter plus the device id, so stamps from different computers always order) and a deleted flag.
- A local write to a synced table also writes the record's new stamp and queues it in an **outbox** (same transaction, through `db::write_tx`).
- **Push**: when the outbox is not empty, at most once every 10 seconds, the computer sends the queued records (encrypted blobs with their table, id, stamp, deleted flag; the relay sees only those four) in batches. The relay stores the latest blob per record, refuses one older than what it holds, and gives every accepted change a sequence number.
- **Pull**: every minute (the scheduler's existing tick) and at start, `changes since <last seq>`. The computer decrypts and applies each record whose stamp is newer than its own.
- **Conflicts.** A record changed here and not yet pushed, when a newer version arrives from another computer: the newer one wins, the local one is saved as a **previous version** (kept 30 days), and the post shows "Changed on <computer name> at <time>" with **See previous version** (restore puts it back as a new edit). Never silent.
- Deletes are tombstones, kept at the relay for 90 days. A computer that has not synced for longer than that does a full resync (download everything, keep its unpushed edits as previous versions).
- **Sending state is its own record, apart from content.** Each post group syncs as two records: its content (text, media, settings, `publish_at`) and its sending state (status, `published_at`, `release_*`, error). Sending state only moves forward (scheduled, then sending, then published, failed or needs review; only an explicit action such as Retry or Reschedule moves it back, and that is a new edit). A content edit never changes sending state, so an old offline edit can't put a published post back to scheduled. A content edit that arrives for a post that is already sending or sent is kept as a previous version with the notice, not applied (changing a live post stays the explicit "edit on the platform" action).
- **Results from the relay.** The relay can't encrypt with the sync key, so it keeps each result until every registered computer has read it (a read position per device, not one acknowledgement). Each computer turns a result into the sending-state record; applying the same result twice changes nothing. Sign-ins the relay renewed come home the same way, and are saved by whichever computer takes the lease next. A result is deleted once every device has read it, or after 90 days (a computer away longer does a full resync).

### 4. Media

- When a media row syncs, its file goes to the R2 bucket bound to the relay, encrypted with the sync key, at `posta/sync/<sync id>/<sha-256 of the file>` (same file, one copy). Uploaded from the computer through R2's S3 interface, as media already are.
- Other computers download a file when it is needed: on opening the post, or as soon as a post using it is scheduled (so it can be sent from there). Drafts' files are fetched on demand.
- Publishing still uses the existing short-lived `posta/relay/<planId>/` copies, unencrypted, because platforms must fetch them; those are made from the local file at hand-over, as today.
- A file no record uses for 30 days is deleted from `posta/sync/`.

### 5. Exactly one sender

This is the core safety rule: **a post is sent only by whoever holds its claim at the relay.**

- **One claim table at the relay** for every way a post can be sent: handed to the relay, or sent by a computer. A claim is keyed by post group and content version and names its holder (`relay` or `device:<id>`). Hand-over and a computer's send both take a claim with a compare-and-set, so either blocks the other. The per-computer sending fields on `posts` (`handed_off`, `relay_state`, `relay_plan`, `claim_owner`, `relay_note`) stay local; other computers learn who holds a post from the claim, shown as "Sending from …".
- Relayable posts are handed to the relay as today, under that claim: the first computer to hand over wins; a second hold for the same version is refused ("already held"). A post edited after hand-over is taken back and handed over again at the new version, from whichever computer made the edit.
- Posts that need a computer (LinkedIn carousels, TikTok photos, recurring posts, and the rest listed in `CONTRACT.md` "What is relayed"): one computer is the workspace's **sender**, recorded at the relay. The sender renews its claim every minute while running. If it hasn't renewed for 3 minutes, the next running computer takes over. Before sending such a post, the sender claims it at the relay (compare-and-set on post group and version); a refused claim means another computer has it.
- Without the relay (no internet), nothing synced is sent. Posts past their time then follow the existing late rule (10 minutes, then "needs review"). On a plane nothing could be sent anyway.
- The existing per-folder scheduler lock still stops the app and `posta daemon` on one computer from both sending.
- **Other background work runs only on the sender:** feeds, plugs, webhooks, email and notifications about sends, and creating the next occurrence of a recurring post. Automatic comment replies keep their own rule (one answerer per channel: the relay or one computer), extended with device ids like the lease. Without this, every computer would import the same feed items, fire the same webhooks and reply to the same comment.

### 6. Sign-in renewal

- The lease (`relay_leases`) gains a device: its owner is `relay` or `device:<id>`. Taking a lease is a compare-and-set at the relay, so only one computer, or the relay, renews a channel's sign-in.
- After renewing, the new sign-in is synced (encrypted) to every computer, so whoever takes the lease next has the latest refresh token.
- A computer that needs a sign-in it doesn't hold the lease for asks the relay to hand the lease over, exactly as the desktop does from the relay today.

### 7. What the person sees

Settings, Sync:

```
Sync                                   On · last synced 12 seconds ago
This computer      Work MacBook (sender)
Other computers    Home iMac           seen 2 hours ago
                   Travel laptop       seen 9 days ago
                                       [Add another computer]  [Remove…]
Waiting to sync    3 changes (offline)
```

- In the calendar and composer, a post changed elsewhere shows the "Changed on…" notice from section 3.
- A post another computer is sending shows "Sending from Home iMac" instead of offering Send now.
- Setup follows the guide rule in memory: the Sync guide shows what Posta already knows (relay set up, bucket bound, version) with a check, and a link only for what is missing.

### 8. Removing a computer

- **Remove this computer**: deletes the local copy of the workspace and its keychain entries, and tells the relay to forget the device.
- **Remove a lost computer** (from another computer): the relay forgets the device, Posta makes a new relay auth key and a new sync key, re-encrypts everything at the relay under the new key, and shows a new pairing code for the remaining computers to rejoin with. The lost computer keeps the copy it already had, and the screen says so; channel sign-ins should be reconnected, and Posta offers to do it.
- **The Cloudflare token is rolled by hand, guided** (owner's decision, 2026-12-17). The pairing code carries the Cloudflare token, and rotating Posta's keys does not take it from the lost computer. The removal flow is a step-by-step guide like the other setup guides: open the token's page in Cloudflare's dashboard (link prefilled), roll or delete it, create a new one from the prefilled template, paste it. Posta verifies it before moving on, and the new pairing code carries the new token. Rejected: a token per computer (cleaner revoking, but a Cloudflare step on every join).

### 9. Fitting the free plan

Rough budget for three computers, each running 10 hours a day: pulls 3 × 600 = 1,800 requests; pushes batched every 10 s at most while editing, a few hundred; the relay's own cron and sends as today. Well under 100,000 requests and 100,000 rows written. Text records are small; media are the storage cost, in R2's 10 GB. The Settings usage estimate adds sync's requests.

### 10. Relay changes

A new relay version adds: the device list, the change store (latest blob per record plus a sequence number), tombstones, the sender claim, per-post claims for computer-sent posts, device-aware leases. Sync requires that version; Settings offers **Update relay** as it does for other versions. Synced records live in the same `posta` Durable Object as plans, in their own tables.
Every new relay table carries the workspace's sync id, so one relay can serve several synced workspaces.

## Follow-up after sync: a simple trusted team

Not part of this build; a small piece on top of it (owner, 2026-12-17):

- Joining asks for the person's name as well as the computer's, so notices read "Changed by Anna" and "Sending from Anna's laptop".
- A **Needs approval** checkbox on a post: it does not send until someone clicks **Approve** (a field on the post's synced record, recording who approved). If its time passes unapproved it goes to the existing "needs review" list instead of sending.
- No roles, no per-person permissions, no comments. Removing a person uses the lost-computer flow.


- Live sync through the user's own relay (approach 1), for one person switching between work, home and a travel laptop (2026-12-17).
- Removing a lost computer includes a guided manual roll of the Cloudflare token; one token is shared by all computers (2026-12-17).
- Relay sync is free and open source; sync on Posta's servers is the paid version, reusing this protocol (2026-12-17). Recorded in `docs/FREE-AND-PAID.md`.
- A few trusted people may share a workspace through sync, with no roles; the approval checkbox is a follow-up after sync (2026-12-17).
- Design approved by the owner (2026-12-17).

## Calls made in this design (the owner can overrule)

- Whole-record sync with "later edit wins, earlier kept as a previous version", not field-by-field merging: simpler and enough for one person.
- Sign-ins sync, encrypted with the sync key, instead of reconnecting on each computer (reconnecting breaks X and TikTok on the other computers).
- A sync key Cloudflare never sees, separate from the relay's existing keys.
- Joining creates a new workspace; two existing workspaces are never merged.
- AI settings and keys stay per computer.
- Removing a lost computer rotates Posta's keys and re-pairs the rest.
- Sending state syncs apart from content and only moves forward; a stale edit never reschedules a sent post (builder check, 2026-12-17).
- The relay keeps results until every computer has read them.
- One claim table at the relay for relay and computer sends.
- Feeds, plugs, webhooks, send notifications and recurring-post creation run only on the sender.
- Developer-app keys and other workspace secrets sync, encrypted.
- One relay can serve several synced workspaces.

## Left to the builder

- The exact synced-table list (rule in section 2), the HLC format, batch sizes, and how records are grouped into blobs.
- Migrations adding stamps and the outbox to existing databases.
- The pairing code's format and QR encoding.
- How the relay stores changes within the Durable Object's SQLite.
- Tests: two or three Posta cores against the relay Worker under Node (as the relay's tests run today), covering offline edits on both, the sender going to sleep mid-send, lease hand-over for X, a lost computer, and a 90-day-stale computer.

## Check against the code, 2026-12-22 (approved by the owner 2026-12-22)

The approved design above still fits: no sync code exists, no database step was added since the plan, and the relay is still version 8. The check found gaps between this design, its plan and the code. The first can cause double posting and must be settled before building.

### A. Automation could act twice when the sender changes

Section 5 runs feeds, like rules and recurring posts on the sender only, and the sender role moves after 3 minutes. What stops Posta doing something twice is kept in local tables: `feed_items` (feed items already used), `plug_watch` and `plug_jobs` (reposts and replies already made), `reply_jobs` (comments already answered). Section 2 and the plan's list of synced kinds include none of them. A new sender would import the same feed items and repost the same posts again.

Syncing those tables alone isn't enough: a computer can act, then sleep before it pushes.

**Proposal**: every automatic action takes a claim at the relay before it happens, as posts do.

| Action | Claim key |
|---|---|
| Post made from a feed item | feed id + item key |
| Like rule, or another account's repost or comment | post id + action + acting channel |
| Reply to an Instagram comment | comment id |
| Next copy of a recurring post | series id + date |

- A refused claim means it was already done, so skip it. A claim whose outcome is unknown is never repeated.
- No connection to the relay means no automatic action.
- Finished-action records also sync, so every computer shows the same activity.
- Claims are kept at least as long as the item can come up again. The builder sets the period for each kind and adds the rows to the free-plan budget in section 9.
- A computer that becomes a channel's comment answerer first marks existing comments as seen. Comments made during the change may go unanswered, but none is answered twice.

### B. Rules missing from the plan's synced kinds

Section 2 lists feeds, webhooks and comment-reply rules as settings, but they are tables of their own, and like rules aren't listed at all. **Proposal**: add `Feed`, `Webhook`, `PlugRule` and `ReplyRule`. Fetch times, error counts and webhook delivery logs stay local; a webhook retry waiting on a computer stays with that computer.

### C. Computers on different Posta versions

Neither document covers it. An older Posta could drop fields it doesn't know and send the record back without them. **Proposal**: each record carries a format number. A computer that meets a newer one stops syncing and sending, and says "Update Posta on this computer to keep syncing".

### D. Assistant conversations

They aren't mentioned, and can be 2 MB each. **Proposal**: they stay on each computer, like the AI settings.

### E. Connect with Posta (parked)

Channels signed in through Posta's own app can't be handed to the relay, so the sender posts them. Their licence key joins the synced secrets when that feature is taken up.

### F. MCP servers left running during an update

An assistant may keep an old `posta-mcp` open while the app updates the database. Its writes must then fail with "Restart your assistant", never skip the sync queue.

### Effect on the plan

A changes tasks 4, 8 and 9; B changes tasks 2 to 4; C changes tasks 3 to 6. The plan has not been changed. Update it after the owner approves this section.
