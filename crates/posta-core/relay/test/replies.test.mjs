// Comment replies at the relay (version 5; docs/CONTRACT.md, "Comment
// replies at the relay (0.24)"): one reply per comment, ever, through
// double runs, crashes and stale instances; the desktop's matching, read
// from the fixture the Rust tests read too.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import test, { beforeEach } from "node:test";
import { fileURLToPath } from "node:url";

import { PostaRelay, REPLY_LIMITS, hooks, keywordMatches, planCheck, parseComments, words } from "../worker.js";
import { FakeStorage, randomKey, replyOk, signedHeaders } from "./fakes.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const T0 = Date.parse("2026-03-01T12:00:00Z");
let now = T0;
let nonceN = 0;

beforeEach(() => {
  now = T0;
  hooks.now = () => now;
  hooks.sleep = async () => {};
});

const ERRORS = {
  unclearTexts: ["An unknown error occurred"],
  blocked: [368],
  blockedSub: [2207051],
  rate: [4, 17, 32, 613, 80002],
  token: 190,
  tokenExpiredSub: [463],
  tokenExpiredText: "session has expired",
  permission: [10],
  permissionRange: [200, 299],
  gone: [[100, 33]],
};

const WATCH = {
  v: 1,
  read: { url: "https://graph.test/v27.0/17841/media", query: [["fields", "id,permalink,timestamp,comments"], ["limit", "10"]], token: "bearer" },
  reply: { url: "https://graph.test/v27.0/{commentId}/replies", method: "POST", token: "bearer", messageParam: "message" },
  ownId: "17841",
  ownUsername: "shop",
  channelUsername: "shop",
  errors: ERRORS,
  auth: { kind: "static" },
};

const RULES = [
  { id: "r1", position: 0, createdAt: new Date(T0 - 86400_000).toISOString(), enabled: true, since: new Date(T0 - 86400_000).toISOString(), keywords: ["price"], reply: "Sent you the price!" },
];

/** The media list Instagram answers with: comments as [id, text, minutes ago]. */
function media(comments) {
  return {
    data: [
      {
        id: "m1",
        permalink: "https://www.instagram.com/p/m1/",
        timestamp: new Date(T0 - 86400_000).toISOString().replace(".000Z", "+0000"),
        comments: { data: comments.map(([id, text, ago = 1]) => ({ id, text, timestamp: new Date(now - ago * 60_000).toISOString().replace(".000Z", "+0000"), username: `fan_${id}`, from: { id: `u${id}`, username: `fan_${id}` } })) },
      },
    ],
  };
}

/** A fake Graph API: the media list is `state.comments`; replies answer
 * with `state.reply(commentId, n)` (default: a new id). Waiters on the
 * number of replies sent let tests act at exact points. */
function graph(state) {
  const calls = [];
  const waiters = [];
  calls.arrived = (n) =>
    new Promise((resolve) => {
      if (calls.length >= n) resolve();
      else waiters.push({ n, resolve });
    });
  hooks.fetch = async (url, init) => {
    const u = new URL(url);
    const reply = u.pathname.endsWith("/replies");
    calls.push({ path: u.pathname, reply, message: u.searchParams.get("message"), auth: init.headers.Authorization });
    for (const w of waiters.filter((x) => calls.length >= x.n)) {
      waiters.splice(waiters.indexOf(w), 1);
      w.resolve();
    }
    let a;
    if (reply) {
      const cid = u.pathname.split("/").at(-2);
      a = state.reply ? await state.reply(cid, calls.filter((c) => c.reply).length) : { json: { id: `re_${cid}` } };
    } else {
      a = state.read ? await state.read() : { json: media(state.comments) };
    }
    if (a.throw) throw new Error(a.throw);
    if (a.hang) return new Promise(() => {});
    return new Response(JSON.stringify(a.json ?? {}), { status: a.status ?? 200 });
  };
  calls.replies = () => calls.filter((c) => c.reply);
  return calls;
}

function setup() {
  const storage = new FakeStorage();
  const env = { POSTA_RELAY_AUTH_KEY: randomKey(), POSTA_RELAY_DATA_KEY: randomKey() };
  const relay = new PostaRelay({ storage }, env);
  const call = async (path, payload, opts = {}) => {
    const body = JSON.stringify(payload ?? {});
    const nonce = `nonce-r-${String(++nonceN).padStart(12, "0")}`;
    const headers = await signedHeaders(env.POSTA_RELAY_AUTH_KEY, "POST", path, body, Math.floor(now / 1000), nonce);
    const resp = await (opts.relay ?? relay).fetch(new Request(`https://relay.test${path}`, { method: "POST", headers, body }));
    const text = await resp.text();
    assert.ok(await replyOk(env.POSTA_RELAY_AUTH_KEY, nonce, text, resp.headers.get("x-posta-reply")));
    return text ? JSON.parse(text) : null;
  };
  return { storage, env, relay, call, restart: () => new PostaRelay({ storage }, env) };
}

function hand(more = {}) {
  return { channelId: "ch1", gen: 1, watch: WATCH, rules: RULES, token: "IGtoken-secret", seen: [], primed: true, claims: [], jobs: [], ...more };
}

/** Held, primed, with `c0` already seen. */
async function held(call, more = {}) {
  const r = await call("/v1/replies/hold", hand({ seen: ["c0"], ...more }));
  assert.equal(r.result, "held");
}

test("matching: the shared fixture gives what the desktop gives", () => {
  const fx = JSON.parse(readFileSync(join(here, "..", "..", "tests", "fixtures", "comment_matching.json"), "utf8"));
  for (const [k, v] of Object.entries(fx.limits)) assert.equal(REPLY_LIMITS[k], v, `limit ${k}`);
  for (const c of fx.words) assert.deepEqual(words(c.text), c.words, `words of ${JSON.stringify(c.text)}`);
  for (const c of fx.keywords) assert.equal(keywordMatches(c.keyword, c.text), c.matches, `${JSON.stringify(c.keyword)} in ${JSON.stringify(c.text)}`);
  for (const c of fx.checks) {
    const t = (x) => (x === null ? null : Date.parse(x));
    const m = parseComments(c.answer, c.ownId, c.ownUsername);
    const rules = c.rules.map((r) => ({ ...r, since: t(r.since), createdAt: t(r.createdAt) }));
    const seen = new Set(c.seen);
    const plan = planCheck(rules, m, (id) => seen.has(id), c.primed, t(c.now), c.channelUsername);
    assert.deepEqual(plan.seen, c.expect.seen, `${c.name}: seen`);
    assert.deepEqual(
      plan.replies.map((r) => [r.commentId, r.ruleId]),
      c.expect.replies,
      `${c.name}: replies`,
    );
  }
});

test("the first check primes: comments already there are not answered", async () => {
  const { call, relay } = setup();
  const state = { comments: [["c1", "price?"]] };
  const calls = graph(state);
  assert.equal((await call("/v1/replies/hold", hand({ primed: false }))).result, "held");
  await relay.run();
  assert.equal(calls.replies().length, 0, "primed, nothing answered");
  state.comments.push(["c2", "what's the PRICE"]);
  now += 5 * 60_000;
  await relay.run();
  assert.deepEqual(calls.replies().map((c) => [c.path, c.message]), [["/v27.0/c2/replies", "Sent you the price!"]]);
  assert.equal(calls[0].auth, "Bearer IGtoken-secret");
  now += 5 * 60_000;
  await relay.run();
  assert.equal(calls.replies().length, 1, "never twice");
  const res = await call("/v1/results");
  const r = res.replies[0];
  assert.equal(r.channelId, "ch1");
  const j = r.jobs.find((x) => x.commentId === "c2");
  assert.equal(j.state, "done");
  assert.equal(j.replyId, "re_c2");
  assert.equal(j.author, "fan_c2");
  assert.equal(j.text, "what's the PRICE");
  assert.equal(j.mediaUrl, "https://www.instagram.com/p/m1/");
});

test("checks come every five minutes, one read each", async () => {
  const { call, relay } = setup();
  const calls = graph({ comments: [] });
  await held(call);
  await relay.run();
  await relay.run();
  assert.equal(calls.length, 1);
  now += 4 * 60_000;
  await relay.run();
  assert.equal(calls.length, 1);
  now += 60_000;
  await relay.run();
  assert.equal(calls.length, 2);
});

/** Stops the `n`-th storage operation from now: `stopped` is true when
 * something got there, false when `done` finished first. */
function pauseAt(storage, n, done) {
  const p = storage.pauseAt((_op, _key, i) => i === n);
  const stopped = Promise.race([p.reached.then(() => true), done.then(() => false, () => false)]).then((hit) => {
    if (!hit) p.cancel();
    return hit;
  });
  return { stopped, release: p.release };
}

test("double runs answer once, at every point a second run can come in", async () => {
  for (let n = 0; ; n++) {
    const { call, relay, storage } = setup();
    const calls = graph({ comments: [["c1", "price"]] });
    await held(call);
    const first = relay.run();
    const { stopped, release } = pauseAt(storage, n, first);
    const reached = await stopped;
    const others = Promise.all([relay.run(), relay.alarm()]);
    release();
    await Promise.all([first, others]);
    assert.equal(calls.replies().length, 1, `stopped at operation ${n}`);
    if (!reached) break;
  }
});

test("a restart at every write never answers twice", async () => {
  for (let k = 0; ; k++) {
    const { call, relay, storage, restart } = setup();
    const calls = graph({ comments: [["c1", "price"], ["c2", "price please"]] });
    await held(call);
    storage.failPutAfter = storage.puts + k;
    let crashed = false;
    try {
      await relay.run();
    } catch {
      crashed = true;
    }
    storage.failPutAfter = null;
    const fresh = restart();
    now += 5 * 60_000;
    await fresh.run();
    now += 5 * 60_000;
    await fresh.run();
    const per = {};
    for (const c of calls.replies()) per[c.path] = (per[c.path] || 0) + 1;
    for (const [p, count] of Object.entries(per)) assert.equal(count, 1, `crash after ${k} puts: ${p}`);
    if (!crashed) {
      assert.equal(calls.replies().length, 2);
      break;
    }
  }
});

test("a reply cut off mid-request is unknown, never sent again", async () => {
  const { call, relay, restart } = setup();
  const calls = graph({ comments: [["c1", "price"]], reply: () => ({ hang: true }) });
  await held(call);
  relay.run(); // the instance is gone mid-request
  await calls.arrived(2);
  const fresh = restart();
  now += 5 * 60_000;
  await fresh.run();
  now += 5 * 60_000;
  await fresh.run();
  assert.equal(calls.replies().length, 1);
  const j = (await call("/v1/results", {}, { relay: fresh })).replies[0].jobs[0];
  assert.equal(j.state, "unknown");
});

test("5xx and unclear answers are unknown, never sent again", async () => {
  for (const a of [{ status: 500, json: { error: { message: "oops" } } }, { status: 400, json: { error: { message: "An unknown error occurred", code: 1 } } }, { throw: "connection reset" }, { json: {} }]) {
    const { call, relay } = setup();
    const calls = graph({ comments: [["c1", "price"]], reply: () => a });
    await held(call);
    await relay.run();
    now += 20 * 60_000;
    await relay.run();
    now += 20 * 60_000;
    await relay.run();
    assert.equal(calls.replies().length, 1, JSON.stringify(a));
    assert.equal((await call("/v1/results")).replies[0].jobs[0].state, "unknown");
  }
});

test("a reply the platform refuses fails at once and is not sent again", async () => {
  const { call, relay } = setup();
  const calls = graph({ comments: [["c1", "price"]], reply: () => ({ status: 400, json: { error: { message: "busy", is_transient: false, code: 2 } } }) });
  await held(call);
  await relay.run();
  const j = (await call("/v1/results")).replies[0].jobs[0];
  assert.equal(j.state, "failed", "a plain refusal fails at once");
  assert.equal(calls.replies().length, 1);
});

test("caps: 20 an hour and 100 a day, counted with the desktop's claims", async () => {
  const { call, relay } = setup();
  const comments = Array.from({ length: 30 }, (_, i) => [`c${i + 1}`, "price"]);
  const calls = graph({ comments });
  // The desktop sent 5 in the last hour.
  const claims = Array.from({ length: 5 }, (_, i) => new Date(now - (i + 1) * 60_000).toISOString());
  await held(call, { claims });
  for (let i = 0; i < 4; i++) {
    await relay.run();
    now += 60_000;
  }
  assert.equal(calls.replies().length, 15, "20 an hour, 5 of them already used");
  const capped = (await call("/v1/results")).replies[0].jobs.filter((j) => j.state === "waiting");
  assert.ok(capped.some((j) => j.outcome && j.outcome.kind === "cap_hour"));
  now += 3600_000;
  await relay.run();
  assert.equal(calls.replies().length, 25, "10 a run");
});

test("a rate limit pauses checks and replies for an hour", async () => {
  const { call, relay } = setup();
  const state = { comments: [], read: () => ({ status: 400, json: { error: { code: 4, message: "Application request limit reached" } } }) };
  const calls = graph(state);
  await held(call);
  await relay.run();
  assert.equal(calls.length, 1);
  const r = (await call("/v1/results")).replies[0];
  assert.equal(r.hold.kind, "rate");
  now += 30 * 60_000;
  await relay.run();
  assert.equal(calls.length, 1, "paused");
  delete state.read;
  now += 31 * 60_000;
  await relay.run();
  assert.equal(calls.length, 2);
});

test("a block pauses for a day; a sign-in error stops until a new sign-in", async () => {
  const { call, relay } = setup();
  const state = { comments: [], read: () => ({ status: 400, json: { error: { code: 190, error_subcode: 463, message: "Error validating access token: Session has expired" } } }) };
  const calls = graph(state);
  await held(call);
  await relay.run();
  const r = (await call("/v1/results")).replies[0];
  assert.equal(r.stop.kind, "signin");
  now += 3600_000;
  await relay.run();
  assert.equal(calls.length, 1, "stopped");
  delete state.read;
  assert.equal((await call("/v1/replies/update", { channelId: "ch1", gen: 1, token: "IGtoken-new" })).result, "updated");
  await relay.run();
  assert.equal(calls.length, 2);
  assert.equal(calls[1].auth, "Bearer IGtoken-new");
});

test("taking back deletes the sign-in and the rules, returns what the relay saw, and refuses a late hold", async () => {
  const { call, relay, storage } = setup();
  const calls = graph({ comments: [["c1", "price"], ["c2", "hello"]] });
  await held(call);
  await relay.run();
  assert.equal(calls.replies().length, 1);
  const t = await call("/v1/replies/take", { channelId: "ch1", gen: 1 });
  assert.equal(t.result, "returned");
  assert.deepEqual(t.seen.sort(), ["c0", "c1", "c2"]);
  assert.equal(t.jobs.length, 1);
  assert.equal(t.jobs[0].state, "done");
  assert.ok(!storage.map.has("rsecret:ch1"), "the sealed sign-in and rules are gone");
  assert.ok(![...storage.map.values()].some((v) => JSON.stringify(v).includes("IGtoken")), "never in the clear");
  // A repeated take answers the same.
  assert.deepEqual((await call("/v1/replies/take", { channelId: "ch1", gen: 1 })).seen.sort(), ["c0", "c1", "c2"]);
  now += 5 * 60_000;
  await relay.run();
  assert.equal(calls.length, 2, "no more checks");
  await call("/v1/ack", { takenReplies: [{ channelId: "ch1", gen: 1 }] });
  assert.deepEqual([...storage.map.keys()].filter((k) => /^(watch|rseen|rjob):/.test(k)), []);
  assert.equal((await call("/v1/replies/hold", hand())).result, "refused", "a hold of that hand-over arriving late");
  assert.equal((await call("/v1/replies/hold", hand({ gen: 2 }))).result, "held", "a new hand-over");
});

test("a take while the channel is being checked is busy", async () => {
  const { call, relay, storage } = setup();
  graph({ comments: [["c1", "price"]] });
  await held(call);
  const p = storage.pauseAt((op, key) => op === "put" && key.startsWith("rjob:"));
  const run = relay.run();
  await p.reached;
  assert.equal((await call("/v1/replies/take", { channelId: "ch1", gen: 1 })).result, "busy");
  p.release();
  await run;
  assert.equal((await call("/v1/replies/take", { channelId: "ch1", gen: 1 })).result, "returned");
});

test("a stale instance cannot send after the channel was taken back", async () => {
  const { call, relay, storage, restart } = setup();
  const calls = graph({ comments: [["c1", "price"]] });
  await held(call);
  // The old instance stops just before it reads the reply to claim it
  // (the second read of the sealed sign-in; the first is the run's).
  let n = 0;
  const p = storage.pauseAt((op, key) => op === "get" && key === "rsecret:ch1" && ++n === 2);
  const old = relay.run();
  await p.reached;
  const fresh = restart();
  assert.equal((await call("/v1/replies/take", { channelId: "ch1", gen: 1 }, { relay: fresh })).result, "returned");
  p.release();
  await old;
  assert.equal(calls.replies().length, 0);
});

test("turning a rule off cancels its waiting replies; the desktop's waiting replies are sent", async () => {
  const { call, relay } = setup();
  const calls = graph({ comments: [] });
  const job = { commentId: "c9", mediaId: "m1", mediaUrl: "https://www.instagram.com/p/m1/", author: "fan", text: "price", commentedAt: new Date(now - 60_000).toISOString(), ruleId: "r1", reply: "Sent you the price!", attempts: 0 };
  await held(call, { jobs: [job] });
  await relay.run();
  assert.deepEqual(calls.replies().map((c) => c.path), ["/v27.0/c9/replies"]);
  const { call: call2, relay: relay2 } = setup();
  const calls2 = graph({ comments: [] });
  await held(call2, { jobs: [job] });
  assert.equal((await call2("/v1/replies/update", { channelId: "ch1", gen: 1, rules: [{ ...RULES[0], enabled: false }] })).result, "updated");
  await relay2.run();
  assert.equal(calls2.replies().length, 0);
  assert.equal((await call2("/v1/results")).replies[0].jobs[0].state, "cancelled");
});

test("results are acknowledged; finished replies then leave the relay", async () => {
  const { call, relay, storage } = setup();
  graph({ comments: [["c1", "price"]] });
  await held(call);
  await relay.run();
  const r = (await call("/v1/results")).replies[0];
  assert.equal(r.jobs.length, 1);
  await call("/v1/ack", { replies: [{ channelId: "ch1", gen: 1, version: r.version }] });
  assert.equal((await call("/v1/results")).replies[0].jobs.length, 0);
  assert.equal([...storage.map.keys()].filter((k) => k.startsWith("rjob:")).length, 0);
  // Still seen: not answered again.
  now += 5 * 60_000;
  await relay.run();
  assert.equal((await call("/v1/results")).replies[0].jobs.length, 0);
});
