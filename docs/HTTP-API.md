# Posta local HTTP API

A small JSON API for scripts and programs on the same computer as Posta.
It is **off by default**. Turn it on in **Settings → Automation → Local API**.

- It listens on `127.0.0.1` only (never `0.0.0.0` or another address), on
  port 8765 unless you choose another (1024 to 65535).
- It runs while the Posta desktop app is running. `posta daemon` and the
  MCP server do not start it.
- It serves the **workspace open in the app** only (see Settings →
  Workspaces). Each workspace has its own on/off setting, port and access
  key; after switching workspace, the API answers for the new one if it is
  turned on there. Other workspaces are not reachable through it.
- Every request needs the access key Posta made when you turned the API on:
  `Authorization: Bearer posta_…`. The key is kept in your system keychain
  and shown once. If you lose it, use **Make a new access key**; the old one
  stops working at once.

The examples below use a shell variable for the key:

```sh
export POSTA_KEY='posta_…'          # from Settings → Automation
export POSTA=http://127.0.0.1:8765  # or your port
```

## Safety rules

The API is for programs you run yourself. It refuses requests that look like
they come from somewhere else:

| Check | Refused with |
| --- | --- |
| No key, or a wrong key | `401 unauthorized` |
| `Host` header other than `127.0.0.1` or `localhost` (with this port) | `403 bad_host` (stops DNS rebinding: a web page whose own name points at 127.0.0.1) |
| Any `Origin` header | `403 origin_not_allowed` (browsers add it to requests from web pages, including CORS preflights; command-line tools and scripts don't) |

Changes follow the same rules as the MCP tools:

- A request that publishes now (`mode: "now"`) or within 15 minutes (a
  `publishAt` that close, or past), changes a scheduled post that goes out
  within 15 minutes, schedules again a failed, needs-attention or late post,
  or deletes a post (any status) needs a **confirmation token**. The first
  request is answered `409 confirm_required` and nothing is done; the error
  carries `confirmationToken` and `expiresInSeconds`:

  ```json
  { "error": { "code": "confirm_required",
               "message": "Nothing was done: this needs confirming because it publishes to the real account right away. …",
               "confirmationToken": "ct_…", "expiresInSeconds": 300 } }
  ```

  Send the **same** request again with `"confirmationToken": "ct_…"` in the
  body (for `DELETE`, as `?confirmationToken=ct_…` or in the body). The token
  is random, works once, for 5 minutes, and only for that method, path and
  body (other fields or values get a new `409` and a new token).
  `"confirm": true` (or `?confirm=true`) is still accepted but does nothing
  on its own.

  What this does and does not do: it makes every such change a second,
  deliberate request after the effect was spelled out, so a script that
  fires once by mistake changes nothing. It cannot prove that a person
  agreed: anything holding the access key can read the token and send it.
  A script that acts for a person should show them the message and send the
  token only after they agree.
- Posts that will publish are checked against every channel's rules first;
  every problem is returned (`400 invalid` with `problems`), nothing saved.
- Published posts and posts being sent can't be changed (`409 cannot_change`),
  except a published post's text through `edit-live`, which is always confirmed.
- Request bodies are at most 1 MB of JSON (100 MB for media). Unknown fields
  are refused, not ignored.
- Media from a web address never fetches this computer or a private network
  (`localhost`, `10.x`, `192.168.x`, `169.254.x`, `fc00::/7` and so on), also
  after following redirects.

## Errors

Every error is JSON:

```json
{ "error": { "code": "invalid", "message": "publishAt must be a time like 2026-12-24T09:00:00+01:00" } }
```

| Status | Codes |
| --- | --- |
| 400 | `invalid`, `media_host_required`, `data` |
| 401 | `unauthorized` |
| 403 | `bad_host`, `origin_not_allowed` |
| 404 | `not_found` |
| 409 | `confirm_required`, `cannot_change` |
| 413 | `too_large` |
| 502 | `provider_*`: the platform refused or could not be reached (listing, live edit) |
| 500 | anything else (`keychain`, `file`, `database`, …) |
| 503 | `busy`: more than 32 connections are open; try again in a moment |

For `database`, `file`, `keychain` and `data` errors the message is a
general sentence; the details are written to Posta's log only.

Connections: the request headers must arrive within 5 seconds, and a
connection with no request in progress is closed after 5 idle seconds.

## Endpoints

Times are ISO 8601 (RFC 3339), for example `2026-12-24T09:00:00+01:00`.
Posts, channels and media have the shapes in `docs/CONTRACT.md` (camelCase).

### `GET /v1`

```sh
curl -H "Authorization: Bearer $POSTA_KEY" $POSTA/v1
# {"name":"Posta","version":"0.1.0"}
```

### `GET /v1/channels`

The connected channels, with their ids.

```sh
curl -H "Authorization: Bearer $POSTA_KEY" $POSTA/v1/channels
```

### `GET /v1/scheduler`

Whether the scheduler is running, the next post's time and the number of
late posts.

```sh
curl -H "Authorization: Bearer $POSTA_KEY" $POSTA/v1/scheduler
```

### `GET /v1/free-slot?channelId=…`

The next time slot of these channels (repeat `channelId`; none: every channel
that is on) that no post is at yet.

```sh
curl -H "Authorization: Bearer $POSTA_KEY" "$POSTA/v1/free-slot?channelId=$CH"
# {"publishAt":"2026-12-11T09:00:00Z"}
```

### `GET /v1/posts`

A page of posts, latest time first. Query parameters (all optional): `from`,
`to` (times), `status` (`draft`, `scheduled`, `publishing`, `published`,
`failed`, `needs_review`), `channelId`, `tag`, `search` (words in the text,
channel name or tags), `needsAttention=true` (failed, needs review or late),
`rootsOnly=true`, `oldestFirst=true`, `limit` (1 to 500, default 50),
`offset`.

```sh
curl -H "Authorization: Bearer $POSTA_KEY" "$POSTA/v1/posts?status=scheduled&limit=20"
# {"items":[…],"total":3}
```

### `GET /v1/posts/{id}`

```sh
curl -H "Authorization: Bearer $POSTA_KEY" $POSTA/v1/posts/$ID
```

### `POST /v1/posts`

Creates one post per channel. Answers `201 {"posts": [...]}`.

| Field | |
| --- | --- |
| `channelIds` | required |
| `content` | required (can be empty for a draft) |
| `mode` | `"draft"` (default), `"schedule"` or `"now"` |
| `publishAt` | required for `"schedule"` |
| `mediaIds` | from `POST /v1/media` |
| `perChannel` | `{ "<channelId>": { "content": …, "settings": {…} } }` |
| `thread` | follow-up posts: `[{ "content": …, "media": [ids], "delayMinutes": 0 }]` |
| `tags` | tag names |
| `confirmationToken` | see the safety rules |

```sh
# A draft
curl -X POST -H "Authorization: Bearer $POSTA_KEY" -H "Content-Type: application/json" \
  -d '{"channelIds":["'$CH'"],"content":"Notes for Friday","mode":"draft"}' \
  $POSTA/v1/posts

# Scheduled
curl -X POST -H "Authorization: Bearer $POSTA_KEY" -H "Content-Type: application/json" \
  -d '{"channelIds":["'$CH'"],"content":"We open at 10 tomorrow.","mode":"schedule","publishAt":"2026-12-24T09:00:00+01:00","tags":["Hours"]}' \
  $POSTA/v1/posts

# Right now: the first request answers 409 with a confirmationToken ...
curl -X POST -H "Authorization: Bearer $POSTA_KEY" -H "Content-Type: application/json" \
  -d '{"channelIds":["'$CH'"],"content":"Live now!","mode":"now"}' \
  $POSTA/v1/posts
# ... and the same body with the token publishes it
curl -X POST -H "Authorization: Bearer $POSTA_KEY" -H "Content-Type: application/json" \
  -d '{"channelIds":["'$CH'"],"content":"Live now!","mode":"now","confirmationToken":"'$TOKEN'"}' \
  $POSTA/v1/posts
```

### `PATCH /v1/posts/{id}`

Changes a post that has not gone out. Fields (all optional): `content`,
`settings`, `mediaIds`, `publishAt`, `status` (`"draft"` or `"scheduled"`),
`confirmationToken` (see the safety rules). Answers `{"post": {...}}`.

```sh
curl -X PATCH -H "Authorization: Bearer $POSTA_KEY" -H "Content-Type: application/json" \
  -d '{"publishAt":"2026-12-24T10:00:00+01:00"}' $POSTA/v1/posts/$ID
```

### `DELETE /v1/posts/{id}`

Deletes the post and its follow-ups. Every delete needs a confirmation token
(the first request answers `409` with one). Deleting a published post removes
only Posta's record; it stays on the platform.

```sh
curl -X DELETE -H "Authorization: Bearer $POSTA_KEY" "$POSTA/v1/posts/$ID"   # 409, with a token
curl -X DELETE -H "Authorization: Bearer $POSTA_KEY" "$POSTA/v1/posts/$ID?confirmationToken=$TOKEN"
```

### `GET /v1/posts/{id}/platform-posts`

The latest posts of the post's account on its platform, newest first
(reads only; nothing changes). Query: `limit` (1-100, default 20),
`refresh=true` (read again; a listing is otherwise kept 15 minutes),
`goAhead=true` (needed on X, which bills every read: without it the answer
is `status: "needsGoAhead"` with the cost note and no read is made).
Answers a `PlatformPostList` (`docs/CONTRACT.md`, Additions 0.18):
`status` (`ok`, `notAvailable`, `needsPermission`, `needsGoAhead`),
`posts` (`id`, `url`, `text`, `createdAt`, `mediaThumb`, `matches`,
`linkedPostId`), `suggestion` (the one post that looks like this one) and
`canLink`.

### `POST /v1/posts/{id}/link`

Records that the post is the one already on the platform with
`{"remoteId": "…"}` (an `id` from the listing). The post becomes published
with that address; nothing is sent, and replies in its thread go out after
their wait. Always needs a confirmation token. Not for a post being sent or
handed to the platform's own scheduler, nor for a remote post already linked
to another post.

### `POST /v1/posts/{id}/not-sent`

"It did not go out", for a post needing review: `{"status": "draft"}` or
`{"status": "scheduled", "publishAt": "…"}`. Confirmed under the same rules
as `PATCH` (scheduling again needs a token).

### `POST /v1/posts/{id}/edit-live`

Changes the text of a published post on the platform:
`{"content": "…"}`. Mastodon (3.5 or later, replies too), LinkedIn (the
first post) and Facebook Page feed posts; other platforms answer
`400 invalid` with the reason. Always needs a confirmation token. It is sent
once: when the platform's answer is unclear the error says so and it is
not sent again.

```sh
curl -H "Authorization: Bearer $POSTA_KEY" "$POSTA/v1/posts/$ID/platform-posts"
curl -X POST -H "Authorization: Bearer $POSTA_KEY" -H "Content-Type: application/json" \
  -d '{"remoteId":"110"}' $POSTA/v1/posts/$ID/link        # 409, with a token
```

### `POST /v1/media`

Adds an image or video to the media library. The body is the file's bytes
(at most 100 MB); the type is read from the file itself.

```sh
curl -X POST -H "Authorization: Bearer $POSTA_KEY" --data-binary @photo.jpg $POSTA/v1/media
# {"id":"…","mime":"image/jpeg","size":48213,"width":1200,"height":900,…}
```

### `POST /v1/media/from-url`

Downloads an image or video from a public `http(s)` address into the
library. Refused: other schemes, pages that are not an image or video
(`Content-Type`), files over 100 MB, and addresses on this computer or a
private network.

```sh
curl -X POST -H "Authorization: Bearer $POSTA_KEY" -H "Content-Type: application/json" \
  -d '{"url":"https://example.com/photo.jpg"}' $POSTA/v1/media/from-url
```

## What the API can't do

It can't connect, reconnect or remove channels, read access tokens or the
storage bucket's keys, change settings, or change feeds and webhooks. Those
stay in the Posta app.
