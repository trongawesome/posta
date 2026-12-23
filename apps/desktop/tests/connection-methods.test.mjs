// A platform with several ways to connect (Instagram, Pinterest) is one
// platform wherever platforms are listed. Run: pnpm test.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { listed, methodsOf } from "../src/lib/connectionMethods.ts";

const way = (id, group, rank) => ({ id, name: id, connectionMethod: group ? { group, rank } : undefined });
const all = [way("bluesky"), way("instagram", "instagram", 1), way("instagram-facebook", "instagram", 2), way("instagram-unified", "instagram", 0), way("pinterest", "pinterest", 0), way("pinterest-sandbox", "pinterest", 1)];
const ids = (l) => l.map((p) => p.id);

test("each platform is listed once, however many ways it has to connect", () => {
  assert.deepEqual(ids(listed(all)), ["bluesky", "instagram", "pinterest"]);
});

test("without its main way, a platform is listed by its first one", () => {
  assert.deepEqual(ids(listed([way("instagram-facebook", "instagram", 2), way("instagram-unified", "instagram", 0)])), ["instagram-unified"]);
});

test("a platform's ways to connect come in order", () => {
  assert.deepEqual(ids(methodsOf(all[1], all)), ["instagram-unified", "instagram", "instagram-facebook"]);
  assert.deepEqual(ids(methodsOf(all[0], all)), ["bluesky"]);
});

test("the first screen's sentence names the platforms its cards show", () => {
  const note = readFileSync(new URL("../src/screens/FirstRun.tsx", import.meta.url), "utf8");
  assert.match(note, /<FirstRunNote providers=\{listed\(providers \?\? \[\]\)\} \/>/);
});
