// The calendar's cover groups (src/lib/coverGroups.ts): a post sent to several
// channels is one cover; its time line shows the status that needs you most.

import { test } from "node:test";
import assert from "node:assert/strict";
import { coverKind, dayDeck, failedCount, firstPick, groupMovable, groupPosts, statusCounts, worstStatus } from "../src/lib/coverGroups.ts";

let n = 0;
const post = (o = {}) => ({
  id: `p${++n}`,
  groupId: `g${n}`,
  channelId: "ig",
  content: "Hello",
  media: [],
  settings: null,
  status: "scheduled",
  publishAt: "2026-12-16T09:00:00.000Z",
  sendFrom: "this_computer",
  createdAt: "2026-12-01T00:00:00.000Z",
  updatedAt: "2026-12-01T00:00:00.000Z",
  ...o,
});
const ORDER = ["ig", "fb", "li", "x"];

test("groupPosts merges channels of one group", () => {
  const g = groupPosts([post({ groupId: "g", channelId: "ig" }), post({ groupId: "g", channelId: "fb" })], ORDER);
  assert.equal(g.length, 1);
  assert.equal(g[0].posts.length, 2);
  assert.equal(g[0].key, `g@${Math.floor(Date.parse("2026-12-16T09:00:00.000Z") / 60000)}`);
});

test("groupPosts splits a group by minute", () => {
  const g = groupPosts(
    [post({ groupId: "g", channelId: "ig" }), post({ groupId: "g", channelId: "fb", publishAt: "2026-12-16T09:30:00.000Z" })],
    ORDER,
  );
  assert.equal(g.length, 2);
});

test("groupPosts drops replies", () => {
  const g = groupPosts([post({ groupId: "g" }), post({ groupId: "g", parentId: "p1" })], ORDER);
  assert.equal(g.length, 1);
  assert.equal(g[0].posts.length, 1);
});

test("groupPosts orders by time, then channel order", () => {
  const g = groupPosts(
    [
      post({ groupId: "late", publishAt: "2026-12-16T12:00:00.000Z" }),
      post({ groupId: "early", channelId: "x" }),
      post({ groupId: "early", channelId: "fb" }),
      post({ groupId: "early", channelId: "ig" }),
    ],
    ORDER,
  );
  assert.deepEqual(g.map((x) => x.lead.groupId), ["early", "late"]);
  assert.deepEqual(g[0].posts.map((p) => p.channelId), ["ig", "fb", "x"]);
  assert.equal(g[0].lead.channelId, "ig");
});

test("groupPosts uses createdAt for an undated draft", () => {
  const g = groupPosts([post({ status: "draft", publishAt: null })], ORDER);
  assert.equal(g[0].at, "2026-12-01T00:00:00.000Z");
});

test("worstStatus picks failed over published", () => {
  assert.equal(worstStatus([post({ status: "published" }), post({ status: "failed" })]), "failed");
  assert.equal(worstStatus([post({ status: "scheduled" }), post({ status: "draft" })]), "draft");
});

test("mixed is true only when statuses differ", () => {
  const mixed = groupPosts([post({ groupId: "m", status: "published" }), post({ groupId: "m", channelId: "fb", status: "failed" })], ORDER);
  assert.equal(mixed[0].mixed, true);
  assert.equal(mixed[0].status, "failed");
  const same = groupPosts([post({ groupId: "s", status: "published" }), post({ groupId: "s", channelId: "fb", status: "published" })], ORDER);
  assert.equal(same[0].mixed, false);
});

test('coverKind is "text" without media', () => {
  assert.equal(coverKind(post()), "text");
  assert.equal(coverKind(post({ media: [{ id: "m", path: "/a.mp4", mime: "video/mp4" }] })), "video");
  assert.equal(coverKind(post({ media: [{ id: "m", path: "/a.jpg", mime: "image/jpeg" }] })), "image");
});

test("groupMovable is false when one post can't move", () => {
  const [g] = groupPosts([post({ groupId: "g" }), post({ groupId: "g", channelId: "fb", status: "published" })], ORDER);
  assert.equal(groupMovable(g, (p) => p.status !== "published"), false);
  const [h] = groupPosts([post({ groupId: "h" })], ORDER);
  assert.equal(groupMovable(h, (p) => p.status !== "published"), true);
});

test("failedCount counts failed channels", () => {
  const [g] = groupPosts([post({ groupId: "g", status: "published" }), post({ groupId: "g", channelId: "fb", status: "failed" })], ORDER);
  assert.equal(failedCount(g), 1);
});

test("statusCounts counts groups, not posts", () => {
  const groups = groupPosts(
    [
      post({ groupId: "a", status: "published" }),
      post({ groupId: "a", channelId: "fb", status: "published" }),
      post({ groupId: "a", channelId: "li", status: "published" }),
      post({ groupId: "b", status: "failed" }),
    ],
    ORDER,
  );
  assert.deepEqual(statusCounts(groups), { posted: 1, scheduled: 0, drafts: 0, needYou: 1 });
  const mixed = groupPosts([post({ groupId: "m", status: "published" }), post({ groupId: "m", channelId: "fb", status: "failed" })], ORDER);
  assert.deepEqual(statusCounts(mixed), { posted: 0, scheduled: 0, drafts: 0, needYou: 1 });
});

test("dayDeck caps lines and counts the rest", () => {
  const five = groupPosts([1, 2, 3, 4, 5].map((h) => post({ publishAt: `2026-12-16T0${h}:00:00.000Z` })), ORDER);
  const d = dayDeck(five, 3);
  assert.equal(d.shown.length, 3);
  assert.equal(d.more, 2);
  assert.equal(dayDeck(five.slice(0, 2), 3).more, 0);
});

test("firstPick chooses the next post to come, whatever the order", () => {
  const now = Date.parse("2026-12-16T12:00:00.000Z");
  const g = groupPosts(
    [
      post({ groupId: "past", publishAt: "2026-12-16T09:00:00.000Z" }),
      post({ groupId: "soon", publishAt: "2026-12-16T13:00:00.000Z" }),
      post({ groupId: "later", publishAt: "2026-12-20T10:00:00.000Z" }),
    ],
    ORDER,
  );
  const soon = g.find((x) => x.lead.groupId === "soon").key;
  assert.equal(firstPick(g, now), soon);
  assert.equal(firstPick([...g].reverse(), now), soon);
});

test("firstPick falls back to the latest past post, and null for none", () => {
  const now = Date.parse("2026-12-30T12:00:00.000Z");
  const g = groupPosts([post({ groupId: "a", publishAt: "2026-12-16T09:00:00.000Z" }), post({ groupId: "b", publishAt: "2026-12-18T09:00:00.000Z" })], ORDER);
  assert.equal(firstPick([...g].reverse(), now), g[1].key);
  assert.equal(firstPick([], now), null);
});
