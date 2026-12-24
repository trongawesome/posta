# Pinterest

Written 2026-12-22. Status: the owner said "go with your plan" on 2026-12-22, possibly before reading this file. Nothing here is built. Calls marked *(Claude's call)* are open to correction. Built after YouTube, but doesn't depend on it.

## Why

The owner wants Posta to support the most popular platforms, and named YouTube and Pinterest.

## Goals

- Connect a Pinterest account with the person's own Pinterest app.
- Post a picture, a carousel of 2 to 5 pictures, or a video to a board, with a title, description and link.
- **A scheduled pin goes out with the computer off**, through Posta Relay. This is the owner's requirement.
- A scheduled pin can be edited and deleted until it goes out.
- A person whose app isn't approved yet can still try Posta with it, and is told plainly what that means.

## Non-goals (this round)

- Statistics, board sections, creating boards, product tags, pins made from a web address.
- Editing or deleting a published pin. Owner's decision for YouTube: published posts work as on the other platforms.
- Getting the person's app approved. Posta can't do it; the guide explains how.
- Connect with Posta (the shared-app route).

It does not hold up version 1.

## Anti-goals

- Letting someone schedule a month of pins and then learn that nobody can see them.
- The same pin twice.
- Asking people to paste a board number.

## The main limit: Pinterest has to approve the app

This is stricter than I told the owner on 2026-12-22. I said pins stay private until approval. In fact Pinterest **refuses** them on its normal address.

| | Trial app (new) | Standard app (approved) |
|---|---|---|
| Pins on Pinterest's normal address | Refused | Yes |
| Pins in Pinterest's test area (the "sandbox") | Yes, seen only by the account's owner | Not needed |
| Video pins | **Not possible** | Yes |
| Requests | 1,000 a day, 300 of them for creating | Much higher |

Standard access needs a privacy policy and a video showing the app signing in and creating a pin, even for a single user. Pinterest decides, and people report waiting weeks. So Posta has to work in the test area too: it is also how the person records that video.

## Constraints

Read on 2026-12-22, not tried live:

| Rule | Source |
|---|---|
| Trial and Standard access | [access tiers](https://developers.pinterest.com/docs/key-concepts/access-tiers/) |
| The test area has its own address (`api-sandbox.pinterest.com`) and its own sign-in; a sign-in for one doesn't work on the other. No video pins | [sandbox](https://developers.pinterest.com/docs/developer-tools/sandbox/) |
| A Trial app creating a pin on the normal address gets 403, code 29 | Reported by developers in [Pinterest's forum](https://community.pinterest.biz/t/frequently-asked-questions-pinterest-api/2083), not on a documentation page |
| 1,000 requests a day on Trial | [rate limits](https://developers.pinterest.com/docs/reference/rate-limits/) |
| Sign-in lasts 30 days, renewal 60 days; each renewal gives a new renewal key. The return address must match exactly | [sign-in](https://developers.pinterest.com/docs/getting-started/set-up-authentication-and-authorization/) |
| No way to give a pin a publish time | [API description](https://developers.pinterest.com/docs/api/v5/) 5.32.0 |
| Title 100, description 800, link 2,048, alt text 500 characters; 2 to 5 pictures in a carousel; JPEG and PNG | same |
| Apps registered since 14 September 2026 may be refused when reading boards of accounts that aren't business accounts | access tiers |

Pinterest doesn't state size or length limits for video, nor whether an old sign-in stops working after a renewal.

## Approaches

For the computer being off:

| | How | Trade-off |
|---|---|---|
| A. This computer only | Pins go out while Posta runs | Simplest, but misses the owner's requirement |
| **B. This computer, or the person's relay when they have one** (recommended) | As X, LinkedIn and Mastodon work today | Works with the computer off once the relay is set up. Needs a free Cloudflare account and a bucket |
| C. Pinterest holds the pin | As YouTube | Not possible: Pinterest has no publish time |

For apps that aren't approved:

| | How | Trade-off |
|---|---|---|
| A. Approved apps only | One way to connect | New people can't try it, or record the video Pinterest asks for |
| **B. Two ways to connect: "Pinterest" and "Pinterest test area"** (recommended) | The same choice Instagram already has | One more choice, but the difference is stated before connecting |
| C. Find out by itself | Try the normal address, fall back to the test area | The two need separate sign-ins, so it can't fall back quietly |

## What the person sees

```
Connect Pinterest
  ( ) My app has Standard access     Pins are public.
  ( ) My app has Trial access        Test area: only you see the pins.
                                     Pictures only, no video.
```

```
Pinterest settings
  Board *     ( Recipes ▾ )
  Title       [ Lemon cake in 20 minutes          ]
  Link        [ https://example.com/lemon-cake    ]
```

- The post's text is the description, up to 800 characters.
- Boards are read from Pinterest and chosen by name. No boards: a sentence saying to create one on Pinterest first.
- Alt text is the alt text of the first picture, or of the video.
- A test-area channel carries a "Test area" label wherever the channel is shown, and the composer repeats that only the owner sees the pin.
- Video cover: the picture chosen as the cover, or the chosen frame; otherwise the first frame.
- After approval, the person connects "Standard access". The test-area channel stays until they remove it; its scheduled pins aren't moved *(Claude's call: Posta says so, and Duplicate moves a post by hand)*.
- Postiz's dominant colour setting is left out *(Claude's call: hardly anyone knows what to put there)*.

## Which side sends it

| Post | Sent by |
|---|---|
| Any pin, no relay set up | This computer. The composer says it must be on |
| Pictures, relay set up with a bucket | The relay |
| Video up to 40 MB, relay set up with a bucket | The relay |
| Larger video | This computer, with the reason shown |

The 40 MB is the relay's memory: Pinterest takes a video only as a form upload, which the relay can't send in pieces. Mastodon has the same limit. Recurring posts, and posts less than 3 minutes ahead, stay on this computer, as for every platform.

The deployed relay doesn't need an update: everything here uses steps it already knows. Tests must confirm that before it is promised.

## Editing and deleting

Nothing exists on Pinterest before the pin's time, so what Posta does today is enough: edits and deletes happen here, and a pin the relay holds is taken back from it first. After publishing, deleting removes Posta's record only.

## How it works

One provider file, `crates/posta-core/src/providers/pinterest.rs`, registered twice: `pinterest` and `pinterest-sandbox`. They differ only in address, name and the video rule, and share the saved app id and secret.

**Sign-in.** `https://www.pinterest.com/oauth/`, back through Posta's sign-in page *(Claude's call: Pinterest wants an exact return address, and a page works whether or not it accepts a local one)*. The token address belongs to the chosen side. Permissions: `boards:read`, `boards:write`, `pins:read`, `pins:write`, `user_accounts:read`. Each renewal's new key is saved (Postiz keeps the old one).

**Pictures.** Sent inside the request as JPEG or PNG, so no bucket is needed. WebP is converted to JPEG. GIF is refused, because Pinterest's API doesn't list it. Carousel pictures must be the same size (Postiz's rule).

**Video.** Register the upload, send the file, wait until Pinterest has processed it, then create the pin.

**Creating the pin is never repeated.** Pinterest has no way to recognise a repeat. An unclear answer means the post needs review.

**Relay.** The same steps as a plan. The relay renews the sign-in itself, as for X and TikTok, because the renewal key changes each time.

**Errors.** Postiz's texts, reworded. Code 29 gets its own: "Pinterest hasn't given this app Standard access yet. Until it does, connect it as Trial access".

**Guide.** `docs/guides/pinterest.md` and `steps.json`: start with a business account; create the app (its name can't contain "Pinterest"); return address; connect as Trial; record the video; ask for Standard access; connect again.

**App and docs.** Name, colour, mark, a preview, mock data, 15 languages, and the platform documents.

## How we know it works

- Tests against a stand-in server: both sides, renewal, boards over several pages, each kind of pin, every limit, an unclear create, failed processing, code 29.
- The relay's real Worker, run locally against stand-ins: a picture, a carousel, a video, and a pin edited and deleted while the relay holds it.
- Live, on the owner's account: a picture in the test area, from this computer and through the relay with the computer off. **Public pins and video can only be tried after Pinterest approves the owner's app.** Until then the docs say "not run live" for them.
- The screens checked in the running app.

## Left to the builder

Module layout, exact wording, polling intervals and test structure.
