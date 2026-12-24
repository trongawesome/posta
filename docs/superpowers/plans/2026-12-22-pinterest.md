# Pinterest Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Post pictures, carousels and videos to Pinterest boards from this computer, or through the person's relay with the computer off.

**Architecture:** One provider file registered twice, for Pinterest's normal address and its test area. Local sending puts pictures in the request, and uploads video first. A relay plan built from existing step kinds does the same in the person's Worker.

**Tech Stack:** Rust (posta-core, reqwest, wiremock), the relay Worker (TypeScript, `node --test`), React 19, TypeScript.

**Spec:** `docs/superpowers/specs/2026-12-22-pinterest-design.md`. The owner said "go with your plan" on 2026-12-22.

## Global Constraints

- Follow `docs/PROVIDER-GUIDE.md`. Tests never talk to Pinterest.
- Addresses: `https://api.pinterest.com/v5` for `pinterest`, `https://api-sandbox.pinterest.com/v5` for `pinterest-sandbox`, tokens included. Sign-in page for both: `https://www.pinterest.com/oauth/`.
- Creating a pin is `Effect::Publish` here and `StepEffect::Publish` at the relay: never sent twice.
- Limits: title 100, description 800, link 2,048, alt text 500; 1 picture, or 2 to 5 of the same size, or 1 video. Pictures go as `image/jpeg` or `image/png`. No video in the test area.
- Relay video limit 40 MB (41,943,040 bytes). No new relay version.
- Texts are coded `Msg`s in all 15 locales and `core-messages.json`.
- Every task ends green on `cargo test -p posta-core`, `cargo clippy -p posta-core --all-targets -- -D warnings`, `cargo fmt --all --check`; app and relay tasks also on `cd apps/desktop && pnpm test && pnpm exec tsc -b`.
- Commit only the task's files, never the owner's unrelated edits. Author email `26541725+trongawesome@users.noreply.github.com`; end messages with the session's Co-Authored-By line.

## Review Focus

1. **The app is on Trial but was connected as Standard.** Connecting works; only creating is refused (403, code 29). The post fails with the sentence about Trial access, and isn't retried. Task 2.
2. **The board was deleted or renamed after scheduling.** Deleted: the post fails naming the board as the problem. Renamed: it still goes out, since the number is stored. Task 2.
3. **More than one page of boards.** All are listed, not only the first 250. Task 1.
4. **The relay renews the sign-in while Posta also needs it.** The new key reaches both; the channel isn't disconnected. Task 4.
5. **Pinterest leaves one of the video upload's fields out, or adds one.** Here: whatever it sends is passed on. At the relay: the post fails before anything is published, and doesn't hang. Tasks 3 and 4.

## File structure

| File | Responsibility |
|---|---|
| `crates/posta-core/src/providers/pinterest.rs` (new) | Both providers, sending, relay plan |
| `crates/posta-core/tests/pinterest.rs` (new) | Local behaviour against a stand-in |
| `crates/posta-core/tests/relay_plan.rs`, `relay_e2e.rs` | The plan, and the real Worker |
| `crates/posta-core/relay/test/fakes.mjs` | A stand-in for Pinterest's upload address |
| `docs/guides/pinterest.md` (new) | Setup guide |

---

### Task 1: Sign-in, boards and settings

**Files:** Create `providers/pinterest.rs`, `tests/pinterest.rs`. Modify `providers/mod.rs` (`pinterest,` in `providers!`; let a module register several providers), `media_details.rs` (alt text 500, covers yes).

**Interfaces, produces:**

```rust
pub struct Pinterest { /* http, api: String, sign_in: String, sandbox: bool, redirect: RedirectStyle */ }
impl Pinterest { pub fn new(http: HttpClient) -> Self; pub fn sandbox(http: HttpClient) -> Self; /* test setters */ pub fn api(self, url: &str) -> Self; pub fn redirect(self, r: RedirectStyle) -> Self }
pub const MAX_CAROUSEL: usize = 5;
```

The `providers!` macro accepts `Vec<Arc<dyn Provider>>` or `Option` from `register` through `IntoIterator`, so no other module changes.

- `OAuthSpec`: `Pkce::None`, `RedirectStyle::sign_in_page()`, `TokenAuth::Basic`, `scope_separator` `","`, the five scopes. `refresh_with` stores the returned refresh token, or keeps the old one if none came.
- `connection_method`: group `pinterest`; labels "My app has Standard access" (rank 1) and "My app has Trial access" (rank 2), descriptions as the spec's sketch. `shares_app_with` of the sandbox is `pinterest`.
- Account: `GET /user_account`; `external_id` = `id`, name = `username`, picture = `profile_image`.
- Settings: `board` (Select, required, `options_tool("boards")`), `title` (100), `link` (2,048, `http` or `https`). Tool `boards`: `GET /boards?page_size=250`, following `bookmark`, at most 20 pages; options `{ value: id, label: name }`.
- `PINNER_DATA_ACCESS_DENIED` while listing boards: `Msg::PinterestNeedsBusiness`.
- `validate`: the limits above; a mix of picture and video refused; GIF refused; different sizes refused by naming both; video in the test area: `Msg::PinterestNoTestVideo`.

- [ ] **Step 1: Write the failing tests**

```rust
sign_in_uses_basic_auth_and_comma_scopes
each_side_uses_its_own_token_address:      sandbox => /v5/oauth/token on the sandbox server only
refresh_saves_the_new_refresh_token
boards_come_from_every_page:               two pages => 251 options
denied_boards_ask_for_a_business_account
settings_are_checked:                      no board; title 101; text 801; link "ftp://x"; no media; 6 pictures; picture + video; GIF; 100x100 with 100x200 => one Err each
video_is_refused_in_the_test_area
```

- [ ] **Step 2:** Run `cargo test -p posta-core --test pinterest`. Expected: FAIL (no module).
- [ ] **Step 3:** Implement as above.
- [ ] **Step 4:** Run `cargo test -p posta-core`. Expected: PASS.
- [ ] **Step 5:** Commit: `Pinterest: sign-in, boards and checks`.

---

### Task 2: Picture pins

**Files:** Modify `providers/pinterest.rs`, `messages.rs`. Test in `tests/pinterest.rs`.

**Interfaces, produces:** `fn pin_body(post: &OutgoingPost, media_source: Value) -> Value`, used by Tasks 3 and 4 too; `fn classify(status: u16, body: &str) -> Option<Classified>`.

- One picture: `{"source_type":"image_base64","content_type","data"}`. Several: `{"source_type":"multiple_image_base64","items":[{"content_type","data"}]}`. WebP becomes JPEG with the existing image helper. Empty title, link and alt text are left out.
- `Release { id, url: "https://www.pinterest.com/pin/{id}/" }`.
- `classify`: Postiz's texts (`pinterest.provider.ts`, `handleErrors`); `code: 29` is `BadBody(Msg::PinterestTrialApp)`, checked **before** Postiz's "not permitted" text; "Something went wrong on our end" on a create is `Unknown`, not a retry (Postiz retries it).

- [ ] **Step 1: Write the failing tests**

```rust
one_picture_pin:               body == { board_id, title, description, link, alt_text, media_source }
carousel_pin:                  items.len() == 3, in order
webp_goes_as_jpeg
empty_fields_are_left_out
unclear_create_needs_review:   dropped answer and 500 => NeedsReview, creates == 1
trial_app_is_named:            403 code 29 => Failed, creates == 1
deleted_board_is_named
rate_limit_is_not_a_second_pin
```

- [ ] **Step 2:** Run `cargo test -p posta-core --test pinterest`. Expected: the new tests FAIL.
- [ ] **Step 3:** Implement `publish_with`.
- [ ] **Step 4:** Run `cargo test -p posta-core`. Expected: PASS.
- [ ] **Step 5:** Commit: `Pinterest: picture and carousel pins`.

---

### Task 3: Video pins

**Files:** Modify `providers/pinterest.rs`, `crates/posta-core/Cargo.toml` (reqwest feature `stream`). Test in `tests/pinterest.rs`.

**Interfaces, consumes:** `pin_body`. Pending data: `{ mediaId, pin, cover, attempting }`, where `pin` is `pin_body` without its media source and `cover` is a file path or a second.

1. `publish_with`: `POST /media {"media_type":"video"}`, then a form `POST` to `upload_url` with every entry of `upload_parameters` in the order given, and `file` last. The file is streamed, never read whole; this request's timeout is 25 minutes; no `Authorization` header. Both are `Effect::Safe`. Returns `Pending`.
2. `check_status`: `GET /media/{id}`. `registered`/`processing`: `Pending`. `failed`: `BadBody`. `succeeded`: `Ready` with `attempting: true`. If `attempting` is already set: `Unknown` (X's pattern, `x.rs`).
3. `finalize`: create with `{"source_type":"video_id","media_id"}` plus `cover_image_content_type` and `cover_image_data`, or `cover_image_key_frame_time` in whole seconds (0 without a choice).

- [ ] **Step 1: Write the failing tests**

```rust
video_is_uploaded_then_pinned:     every upload parameter passed on; no Authorization; the bytes match
an_extra_upload_parameter_is_passed_on
cover_picture_is_sent / chosen_frame_is_sent_in_seconds:  4200 ms => 4
failed_processing_fails_the_post:  creates == 0
interrupted_create_needs_review:   restart after finalize began => NeedsReview, creates == 1
```

- [ ] **Step 2:** Run `cargo test -p posta-core --test pinterest`. Expected: the new tests FAIL.
- [ ] **Step 3:** Implement the three stages.
- [ ] **Step 4:** Run `cargo test -p posta-core`. Expected: PASS.
- [ ] **Step 5:** Commit: `Pinterest: video pins`.

---

### Task 4: With the computer off

**Files:** Modify `providers/pinterest.rs` (`relay_plan`), `relay/test/fakes.mjs`. Test in `tests/relay_plan.rs`, `tests/relay_e2e.rs`.

**Interfaces, consumes:** `pin_body`; `relay::plan::{RelayInput, RelayParts, Step, StepEffect, Body, Part, Auth, TokenMap, media_url, poll_runs}`.

- `Auth::Lease`: refresh `POST {api}/oauth/token`, form `grant_type=refresh_token`, `refresh_token={{auth.refreshToken}}`, header `Authorization: Basic {{secret.basic}}` (as `x.rs` builds it).
- Pictures: `use_media(0, k, …)` with `MediaConvert::None` for JPEG and PNG, else `Jpeg`; sources `image_url` / `multiple_image_urls` with `media_url(i)`. One `Publish` step, `.extract("id", "/id")`.
- Video over 40 MB: `Msg::RelayMediaTooBig { platform: "Pinterest", limit: "40 MB" }`. Otherwise four steps:
  1. `register` (`Safe`), extracting `media_id`, `upload_url`, and each documented field of `/upload_parameters`: `Content-Type`, `key`, `policy`, `x-amz-algorithm`, `x-amz-credential`, `x-amz-date`, `x-amz-security-token`, `x-amz-signature`.
  2. `upload` (`Safe`): `POST {{v.upload_url}}`, `Body::Multipart` with those fields as templates and the media part `file` last; no bearer.
  3. `processed` (`Safe`): `GET /media/{{v.media_id}}`, `poll_runs(succeeded, failed, 30)`; `wait_minutes = 35`.
  4. `pin` (`Publish`): `cover_image_url` from `use_cover`, or the key frame time.
- `needed_version` must come out at 3 or lower. If a step needs more, stop and tell the owner: the spec promises no relay update.

- [ ] **Step 1: Write the failing tests**

```rust
// relay_plan.rs
picture_plan / carousel_plan / video_plan:  check(&plan) == Ok, plan.v <= 3
video_over_40_mb_stays_here:                Err naming "40 MB"
test_area_plan_uses_the_test_address:       refresh and create both on api-sandbox
// relay_e2e.rs, the real Worker
relay_sends_a_picture:                      creates == 1, image_url answers with the picture
relay_sends_a_video:                        the upload address got every field, then the file; creates == 1
relay_upload_without_a_documented_field_fails_before_the_pin:  creates == 0, post Failed
relay_unclear_create_needs_review:          creates == 1
relay_renewed_sign_in_comes_back:           Posta's stored refresh token == the relay's
edited_pin_goes_out_edited / deleted_pin_does_not_go_out
```

- [ ] **Step 2:** Run `cargo test -p posta-core --test relay_plan --test relay_e2e`. Expected: the new tests FAIL.
- [ ] **Step 3:** Implement `relay_plan`.
- [ ] **Step 4:** Run `cargo test -p posta-core` and `cd apps/desktop && pnpm test`. Expected: PASS, and `node crates/posta-core/relay/build.mjs --check` reports no change to the Worker.
- [ ] **Step 5:** Commit: `Pinterest pins go out through the relay`.

---

### Task 5: The app

**Files:** Modify `lib/platforms.tsx`, `components/Previews.tsx`, `lib/mock.ts`, `lib/composerMock.ts`, `lib/api.ts` (345), `screens/Composer.tsx`, the channel list and picker, 15 locales, all in `apps/desktop/src/`.

- Both ids use Pinterest's name, colour and mark. `pinterest-sandbox` has a "Test area" label in the channel list, the composer's picker, the calendar card and the post view. The composer adds "Only you can see this pin".
- Boards load in the settings, with loading, empty ("Create a board on Pinterest first") and failed (with Try again) states.
- `PinterestPreview`: the picture at its own shape, carousel dots, title, first lines of the description, the link's domain and the board.

- [ ] **Step 1:** Add the mock providers, channels and boards, and the screens.
- [ ] **Step 2:** Run `cd apps/desktop && pnpm test && pnpm exec tsc -b`. Expected: PASS, `i18n.test.mjs` included.
- [ ] **Step 3:** Check in the running Posta app (`make dev-app`): both ways to connect, boards in all three states, the label, the previews.
- [ ] **Step 4:** Commit: `Pinterest in the app`.

---

### Task 6: Guide, documents and the live test

**Files:** Create `docs/guides/pinterest.md`. Modify `docs/guides/{steps.json,README.md,relay.md}`, `PLATFORM-RULES.md`, `PLATFORM-STATUS.md`, `STATUS.md`, `POSTIZ-GAP.md`, `CONTRACT.md`, all in `docs/`.

- [ ] **Step 1:** Write the guide in the spec's order while going through Pinterest's site, so labels are real. It states the approval first, before any step.
- [ ] **Step 2:** Update the documents. Write "not run live" for everything not yet tried.
- [ ] **Step 3:** Commit: `Pinterest guide and documents`.
- [ ] **Step 4: With the owner**, who creates the Pinterest app and signs in: a picture in the test area from this computer, then one through the relay with the computer off. Record both.
- [ ] **Step 5: After Pinterest approves the owner's app:** a public picture, a carousel, a video from this computer, and a video through the relay. Record the results in `PLATFORM-STATUS.md`. Until then, video and public pins stay "not run live".
