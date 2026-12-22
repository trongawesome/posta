// What the app works out about Pinterest: the test area, a pin's website, and
// lists of choices that come from the account. Run: pnpm test.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { firstWay, startingWay, isTestArea, linkDomain, noBoards, onlyTestArea, platformLabel } from "../src/lib/pinterest.ts";
import { choiceStore } from "../src/lib/choices.ts";

test("only the test area's channel is the test area", () => {
  assert.equal(isTestArea("pinterest-sandbox"), true);
  assert.equal(isTestArea("pinterest"), false);
  assert.equal(isTestArea(undefined), false);
});

test("both ways to connect are called Pinterest where a label says which it is", () => {
  assert.equal(platformLabel("pinterest-sandbox", "Pinterest test area"), "Pinterest");
  assert.equal(platformLabel("pinterest", "Pinterest"), "Pinterest");
  assert.equal(platformLabel("x", "X"), "X");
});

test("a card says test area only when none of its posts is public", () => {
  assert.equal(onlyTestArea(["pinterest-sandbox"]), true);
  assert.equal(onlyTestArea(["pinterest-sandbox", "x"]), false);
  assert.equal(onlyTestArea([]), false);
});

test("a pin shows its link's website, and nothing while the link is half typed", () => {
  assert.equal(linkDomain("https://www.example.com/mugs?ref=1"), "example.com");
  assert.equal(linkDomain(" http://shop.example.com "), "shop.example.com");
  assert.equal(linkDomain("example"), null);
  assert.equal(linkDomain("mailto:maya@example.com"), null);
  assert.equal(linkDomain(undefined), null);
});

const boards = [{ value: "1", label: "Mugs" }];
const settle = () => new Promise((r) => setTimeout(r, 0));

test("two places that need the same list ask the platform once", async () => {
  let asked = 0;
  const s = choiceStore(async () => (asked++, boards));
  s.ask("ch", "boards");
  s.ask("ch", "boards");
  assert.deepEqual(s.get("ch", "boards"), { options: null, error: null });
  await settle();
  assert.equal(asked, 1);
  assert.deepEqual(s.get("ch", "boards"), { options: boards, error: null });
});

test("a list a minute old is read again, and stays on the screen meanwhile", async () => {
  let now = 0;
  let asked = 0;
  const s = choiceStore(async () => (asked++, boards), () => now);
  s.ask("ch", "boards");
  await settle();
  now = 59_000;
  s.ask("ch", "boards");
  assert.equal(asked, 1);
  now = 61_000;
  s.ask("ch", "boards");
  assert.equal(asked, 2);
  assert.deepEqual(s.get("ch", "boards").options, boards);
});

test("a list that failed says why and can be asked for again", async () => {
  let fail = true;
  const s = choiceStore(async () => {
    if (fail) throw new Error("no answer");
    return boards;
  });
  let told = 0;
  const stop = s.subscribe(() => told++);
  s.ask("ch", "boards");
  await settle();
  assert.equal(s.get("ch", "boards").error.message, "no answer");
  fail = false;
  s.ask("ch", "boards", true);
  assert.deepEqual(s.get("ch", "boards"), { options: null, error: null }, "loading again");
  await settle();
  assert.deepEqual(s.get("ch", "boards"), { options: boards, error: null });
  assert.equal(told, 4);
  stop();
});

test("each channel has its own list", async () => {
  const s = choiceStore(async (channel) => [{ value: channel, label: channel }]);
  s.ask("a", "boards");
  s.ask("b", "boards");
  await settle();
  assert.equal(s.get("a", "boards").options[0].value, "a");
  assert.equal(s.get("b", "boards").options[0].value, "b");
});

test("connecting starts with Trial access, which every new app has, and with Standard access after that", () => {
  assert.equal(firstWay([]), "pinterest-sandbox");
  assert.equal(firstWay(["x", "youtube"]), "pinterest-sandbox");
  assert.equal(firstWay(["pinterest-sandbox"]), "pinterest");
  assert.equal(firstWay(["pinterest"]), "pinterest");
});

const guides = JSON.parse(readFileSync(new URL("../../../docs/guides/steps.json", import.meta.url), "utf8"));

test("the test area's guide has the command that makes a board, the same as the written guide", () => {
  const command = guides["pinterest-sandbox"].steps.map((s) => s.copy).find(Boolean);
  assert.match(command ?? "", /api-sandbox\.pinterest\.com\/v5\/boards/);
  assert.ok(readFileSync(new URL("../../../docs/guides/pinterest.md", import.meta.url), "utf8").includes(command));
});

test("without boards, the test area says where its boards come from", () => {
  assert.equal(noBoards("pinterest"), "composer.pinterest.noBoards");
  assert.equal(noBoards("pinterest-sandbox"), "testArea.noBoards");
});

test("the way to connect chosen at the start stays when the first channel arrives", () => {
  const way = startingWay();
  assert.equal(way(null), "pinterest-sandbox"); // channels not read yet
  assert.equal(way([]), "pinterest-sandbox");
  assert.equal(way(["pinterest-sandbox"]), "pinterest-sandbox"); // the sign-in just worked
  const back = startingWay();
  assert.equal(back(null), "pinterest-sandbox");
  assert.equal(back(["pinterest-sandbox"]), "pinterest");
});

test("sharing one app's keys doesn't call every app Meta's", () => {
  for (const l of ["en", "de", "ja", "ar"]) {
    const words = JSON.parse(readFileSync(new URL(`../src/i18n/locales/${l}.json`, import.meta.url), "utf8"));
    assert.doesNotMatch(words["channels.setup.sharedKeys"], /Meta/);
  }
});
