// What the app works out about a YouTube post: Short or regular video, how
// long the tags are, and how far an upload is. Run: pnpm test.

import { test } from "node:test";
import assert from "node:assert/strict";
import { isLocked, moveBlock, uploadPercent } from "../src/lib/uploads.ts";
import { tagsLength, uploadNote, videoKind } from "../src/lib/youtube.ts";

test("a tall video of three minutes is a Short", () => {
  assert.deepEqual(videoKind({ width: 1080, height: 1920, seconds: 180 }), { short: true, needsPhoneCheck: false });
});

test("a square video can be a Short", () => {
  assert.equal(videoKind({ width: 1080, height: 1080, seconds: 60 }).short, true);
});

test("a wide video is never a Short", () => {
  assert.equal(videoKind({ width: 1920, height: 1080, seconds: 60 }).short, false);
});

test("a tall video over three minutes is a regular video", () => {
  assert.equal(videoKind({ width: 1080, height: 1920, seconds: 181 }).short, false);
});

test("over 15 minutes the channel must be verified by phone", () => {
  assert.equal(videoKind({ width: 1920, height: 1080, seconds: 901 }).needsPhoneCheck, true);
  assert.equal(videoKind({ width: 1920, height: 1080, seconds: 900 }).needsPhoneCheck, false);
});

// As the core counts them (providers/youtube.rs tags_len).
test("tags are counted with their commas, and quotes around tags with spaces", () => {
  assert.equal(tagsLength(""), 0);
  assert.equal(tagsLength("clay, , glaze"), 10);
  assert.equal(tagsLength("winter market, clay"), 20);
  assert.equal(tagsLength("🏺"), 1);
});

test("an upload shows whole percents and never 100 before it is done", () => {
  assert.equal(uploadPercent({ sent: 0, total: 0 }), 0);
  assert.equal(uploadPercent({ sent: 4, total: 10 }), 40);
  assert.equal(uploadPercent({ sent: 999, total: 1000 }), 99);
  assert.equal(uploadPercent({ sent: 10, total: 10 }), 100);
});

const post = (o) => ({ status: "scheduled", ...o });

test("a post that is being uploaded can still be changed", () => {
  const upload = { sent: 4, total: 10 };
  assert.equal(isLocked(post({ status: "publishing", upload })), false);
  assert.equal(isLocked(post({ status: "publishing" })), true);
  assert.equal(isLocked(post({ status: "published" })), true);
  assert.equal(isLocked(post({})), false);
});

test("the editor follows the post while an upload goes on", () => {
  const opened = post({ status: "publishing", upload: { sent: 4, total: 10 } });
  assert.equal(isLocked(opened, post({ releaseUrl: "https://youtu.be/x" })), false, "YouTube holds it now");
  assert.equal(isLocked(opened, post({ status: "published" })), true, "it is live now");
  // A post opened while it waited keeps its form: the save says what happened.
  assert.equal(isLocked(post({}), post({ status: "publishing" })), false);
});

test("a held post moves only where the platform lets Posta move it", () => {
  const held = post({ releaseUrl: "https://youtu.be/x" });
  assert.equal(moveBlock(held, false), "held");
  assert.equal(moveBlock(held, true), null);
  assert.equal(moveBlock(post({ status: "publishing" }), true), "sending");
  assert.equal(moveBlock(post({ status: "publishing", upload: { sent: 1, total: 2 } }), true), null);
  assert.equal(moveBlock(post({ parentId: "p" }), true), "reply");
  assert.equal(moveBlock(post({ status: "published" }), true), "published");
  assert.equal(moveBlock(post({ status: "failed" }), true), "resend");
  assert.equal(moveBlock(post({ status: "draft" }), false), null);
});

// Which side has the video, and who can watch it before its time.
test("what happens to a scheduled video depends on who can watch it", () => {
  assert.equal(uploadNote("public", null), "composer.sendFrom.platformUploads");
  assert.equal(uploadNote(undefined, null), "composer.sendFrom.platformUploads"); // public is the default
  assert.equal(uploadNote("private", null), "composer.sendFrom.uploadsPrivate");
  assert.equal(uploadNote("unlisted", null), "composer.sendFrom.uploadsUnlisted");
});

test("a video that is on YouTube already isn't uploaded again", () => {
  assert.equal(uploadNote("public", "public"), "composer.sendFrom.platformHolds");
  assert.equal(uploadNote("private", "public"), "composer.sendFrom.holdsPrivate");
  assert.equal(uploadNote("unlisted", "unlisted"), "composer.sendFrom.holdsUnlisted");
});

// As the core does it (providers/youtube.rs can_change_held).
test("an unlisted video that changes audience is uploaded again", () => {
  assert.equal(uploadNote("public", "unlisted"), "composer.sendFrom.platformUploads");
  assert.equal(uploadNote("private", "unlisted"), "composer.sendFrom.uploadsPrivate");
});
