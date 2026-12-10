// The relay Worker under Node, with fake storage, network and time. Every
// publish-at-most-once rule of docs/CONTRACT.md ("Posta Relay") has a test
// here. Run by `pnpm test` in apps/desktop.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import test, { beforeEach } from "node:test";
import { fileURLToPath } from "node:url";

import worker, { PostaRelay, RUN_BUDGET, VERSION, hooks } from "../worker.js";
import { FakeBucket, FakeStorage, randomKey, replyOk, signedHeaders, tick } from "./fakes.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const T0 = Date.parse("2026-03-01T12:00:00Z");
let now = T0;
let nonceN = 0;

/** A fake platform: `routes[path]` answers (a function or a list used in
 * turn). `calls.arrived(n)` resolves once `n` requests have arrived (tests
 * wait on that signal, never on a count of ticks). */
function platform(routes) {
  const calls = [];
  const waiters = [];
  calls.arrived = (n) =>
    new Promise((resolve) => {
      if (calls.length >= n) resolve();
      else waiters.push({ n, resolve });
    });
  hooks.fetch = async (url, init) => {
    const u = new URL(url);
    calls.push({ path: u.pathname, method: init.method, body: init.body, headers: init.headers });
    for (const w of waiters.filter((x) => calls.length >= x.n)) {
      waiters.splice(waiters.indexOf(w), 1);
      w.resolve();
    }
    const r = routes[u.pathname];
    const answer = typeof r === "function" ? await r(init, calls) : Array.isArray(r) ? r.shift() : r;
    if (!answer) throw new Error(`no route for ${u.pathname}`);
    if (answer.throw) throw new Error(answer.throw);
    if (answer.hang) return new Promise(() => {});
    return new Response(JSON.stringify(answer.json ?? {}), { status: answer.status ?? 200 });
  };
  return calls;
}

function setup(extraEnv = {}) {
  const storage = new FakeStorage();
  const env = { POSTA_RELAY_AUTH_KEY: randomKey(), POSTA_RELAY_DATA_KEY: randomKey(), ...extraEnv };
  const relay = new PostaRelay({ storage }, env);
  const call = async (path, payload, opts = {}) => {
    const body = JSON.stringify(payload ?? {});
    const nonce = opts.nonce ?? `nonce-${String(++nonceN).padStart(12, "0")}`;
    const headers = await signedHeaders(opts.key ?? env.POSTA_RELAY_AUTH_KEY, "POST", path, body, Math.floor((opts.time ?? now) / 1000), nonce);
    const resp = await (opts.relay ?? relay).fetch(new Request(`https://relay.test${path}`, { method: "POST", headers, body }));
    const text = await resp.text();
    return { status: resp.status, text, json: text ? JSON.parse(text) : null, nonce, signed: await replyOk(env.POSTA_RELAY_AUTH_KEY, nonce, text, resp.headers.get("x-posta-reply")) };
  };
  return { storage, env, relay, call, restart: () => new PostaRelay({ storage }, env) };
}

function step(name, effect, path, extra = {}) {
  return {
    name,
    effect,
    request: { method: "POST", url: `https://p.test${path}`, headers: [["Authorization", "Bearer {{auth.accessToken}}"]], body: { kind: "json", value: extra.body ?? { text: "{{postId}}" } } },
    extract: extra.extract ?? { id: "/id" },
    ...extra.more,
  };
}

function plan(id, segments, more = {}) {
  return {
    v: VERSION,
    planId: id,
    channelId: "ch1",
    publishAt: new Date(T0).toISOString(),
    lateUntil: new Date(T0 + 10 * 60_000).toISOString(),
    auth: { kind: "static" },
    secrets: { accessToken: "tok" },
    segments: segments.map((s, i) => ({
      postId: `${id}-${i}`,
      delayMinutes: s.delay ?? 0,
      steps: s.steps ?? [step("post", "publish", "/post")],
      release: { id: "{{v.id}}", url: "https://p.test/{{v.id}}", meta: null },
    })),
    ...more,
  };
}

async function results(call) {
  return (await call("/v1/results")).json;
}

beforeEach(() => {
  now = T0 - 60_000;
  hooks.now = () => now;
  hooks.sleep = async () => {};
});

test("worker.js is worker.ts without types", async () => {
  const { build, lf } = await import(join(here, "..", "build.mjs"));
  // Compared without regard to line endings (a Windows checkout without
  // .gitattributes); the Rust test `the_embedded_worker_has_unix_line_endings`
  // checks the bytes that are deployed.
  assert.equal(lf(readFileSync(join(here, "..", "worker.js"), "utf8")), build(), "run node crates/posta-core/relay/build.mjs");
  const rs = readFileSync(join(here, "..", "..", "src", "relay", "mod.rs"), "utf8");
  assert.match(rs, new RegExp(`RELAY_VERSION: u32 = ${VERSION};`));
});

test("only signed POST /v1/ requests are answered, without CORS", async () => {
  const { env, call } = setup();
  const stub = { fetch: async () => new Response("inner") };
  const e = { ...env, RELAY: { idFromName: () => "id", get: () => stub } };
  for (const [m, p] of [["GET", "/v1/ping"], ["POST", "/"], ["OPTIONS", "/v1/ping"], ["GET", "/"]]) {
    const r = await worker.fetch(new Request(`https://relay.test${p}`, { method: m }), e);
    assert.equal(r.status, 404);
    assert.equal(r.headers.get("access-control-allow-origin"), null);
  }
  const ok = await call("/v1/ping");
  assert.equal(ok.status, 200);
  assert.ok(ok.signed, "the reply is signed");
  assert.equal(ok.json.version, VERSION);
});

test("wrong signature is refused", async () => {
  const { call, storage } = setup();
  const r = await call("/v1/hold", { plan: plan("a", [{}]) }, { key: randomKey() });
  assert.equal(r.status, 401);
  assert.equal(r.text, "");
  assert.equal(storage.map.size, 0, "nothing was stored");
});

test("replayed request is refused", async () => {
  const { call, restart } = setup();
  const first = await call("/v1/ping", {}, { nonce: "replayed-nonce-0001" });
  assert.equal(first.status, 200);
  assert.equal((await call("/v1/ping", {}, { nonce: "replayed-nonce-0001" })).status, 401);
  // Also after a restart (the nonce is in storage).
  assert.equal((await call("/v1/ping", {}, { nonce: "replayed-nonce-0001", relay: restart() })).status, 401);
  // And a request too far from now.
  assert.equal((await call("/v1/ping", {}, { time: now - 400_000 })).status, 401);
});

test("hold is idempotent by planId", async () => {
  const { call, storage } = setup();
  const p = plan("a", [{}]);
  assert.equal((await call("/v1/hold", { plan: p })).json.result, "held");
  assert.equal((await call("/v1/hold", { plan: p })).json.result, "held");
  assert.equal([...storage.map.keys()].filter((k) => k.startsWith("plan:")).length, 1);
  // Secrets and text are not stored in the clear.
  const raw = JSON.stringify([...storage.map.values()]);
  assert.ok(!raw.includes("tok") && !raw.includes("a-0"), raw);
  assert.equal((await call("/v1/hold", { plan: { ...p, v: 99 } })).json.result, "refused");
});

test("progress is written before and after each step", async () => {
  const { call, relay, storage } = setup();
  const calls = platform({ "/one": { json: { id: "x1" } }, "/two": { json: { id: "x2" } } });
  await call("/v1/hold", { plan: plan("a", [{ steps: [step("one", "safe", "/one", { extract: { first: "/id" } }), step("two", "publish", "/two")] }]) });
  now = T0;
  const before = storage.log.length;
  await relay.run();
  assert.deepEqual(calls.map((c) => c.path), ["/one", "/two"]);
  const states = storage.log.slice(before).filter(([k]) => k === "plan:a").map(([, v]) => v.state);
  // claim, sending one, done one, sending two, done two, segment, done
  assert.ok(states.length >= 6, String(states));
  assert.equal(states[0], "running");
  assert.equal(states.at(-1), "done");
  const r = await results(call);
  assert.equal(r.plans[0].segments[0].state, "published");
  assert.deepEqual(r.plans[0].segments[0].release, { id: "x2", url: "https://p.test/x2", meta: null });
});

test("5xx on a creating step is unknown and never sent again", async () => {
  const { call, relay } = setup();
  const calls = platform({ "/post": { status: 502, json: { message: "bad gateway" } } });
  await call("/v1/hold", { plan: plan("a", [{}, {}]) });
  now = T0;
  await relay.run();
  await relay.run();
  now += 3_600_000;
  await relay.run();
  assert.equal(calls.length, 1, "sent once");
  const r = await results(call);
  assert.equal(r.plans[0].state, "unknown");
  assert.deepEqual(r.plans[0].segments.map((s) => s.state), ["unknown", "not_sent"]);
});

test("a thrown fetch on a creating step is unknown", async () => {
  const { call, relay } = setup();
  const calls = platform({ "/post": { throw: "connection reset" } });
  await call("/v1/hold", { plan: plan("a", [{}]) });
  now = T0;
  await relay.run();
  await relay.run();
  assert.equal(calls.length, 1);
  assert.equal((await results(call)).plans[0].state, "unknown");
});

test("a safe step that fails for a moment waits for the next run", async () => {
  const { call, relay } = setup();
  const calls = platform({ "/read": [{ status: 503 }, { json: { id: "r" } }], "/post": { json: { id: "p" } } });
  await call("/v1/hold", { plan: plan("a", [{ steps: [step("read", "safe", "/read"), step("post", "publish", "/post")] }]) });
  now = T0;
  await relay.run();
  assert.deepEqual(calls.map((c) => c.path), ["/read"]);
  now += 61_000;
  await relay.run();
  assert.deepEqual(calls.map((c) => c.path), ["/read", "/read", "/post"]);
  assert.equal((await results(call)).plans[0].state, "done");
});

test("rate limits: a publish fails, a deduplicated publish is sent again later", async () => {
  const { call, relay } = setup();
  const calls = platform({ "/post": { status: 429 }, "/dedup": [{ status: 429 }, { json: { id: "d" } }] });
  await call("/v1/hold", { plan: plan("a", [{}]) });
  await call("/v1/hold", { plan: plan("b", [{ steps: [step("post", "publish_dedup", "/dedup")] }]) });
  now = T0;
  await relay.run();
  now += 61_000;
  await relay.run();
  const r = await results(call);
  const byId = Object.fromEntries(r.plans.map((p) => [p.planId, p]));
  assert.equal(byId.a.segments[0].state, "failed");
  assert.equal(byId.a.segments[0].error.kind, "rate_limited");
  assert.equal(byId.b.segments[0].state, "published");
  assert.equal(calls.filter((c) => c.path === "/post").length, 1);
});

test("crash between steps resumes", async () => {
  const { call, storage, relay, restart } = setup();
  const calls = platform({ "/one": { json: { id: "1" } }, "/two": { json: { id: "2" } } });
  await call("/v1/hold", { plan: plan("a", [{ steps: [step("one", "publish", "/one", { extract: { first: "/id" } }), step("two", "safe", "/two")] }]) });
  now = T0;
  // Puts: claim, sending one, [done one] -> the storage stops after "done one".
  storage.failPutAfter = storage.puts + 3;
  await assert.rejects(relay.run());
  storage.failPutAfter = null;
  assert.deepEqual(calls.map((c) => c.path), ["/one"]);
  const fresh = restart();
  await fresh.run(); // recovers: last step done, waits for the next run
  await fresh.run();
  assert.deepEqual(calls.map((c) => c.path), ["/one", "/two"], "step one is not sent again");
  assert.equal((await results(call)).plans[0].state, "done");
});

test("crash during a creating step is unknown", async () => {
  const { call, relay, restart } = setup();
  const calls = platform({ "/post": { hang: true } });
  await call("/v1/hold", { plan: plan("a", [{}]) });
  now = T0;
  relay.run(); // never finishes: the instance is gone mid-request
  // Waits for the request itself (a count of ticks raced the real
  // crypto on slower machines, and the run then sent during later tests).
  await calls.arrived(1);
  const fresh = restart();
  await fresh.run();
  await fresh.run();
  assert.equal(calls.length, 1, "never sent again");
  const r = await results(call);
  assert.equal(r.plans[0].state, "unknown");
});

/** Stops the `n`-th storage operation from now. `stopped` is true when
 * something got there, false when `done` (the work under test) finished
 * first. */
function pauseAt(storage, n, done) {
  const p = storage.pauseAt((_op, _key, i) => i === n);
  const stopped = Promise.race([p.reached.then(() => true), done.then(() => false, () => false)]).then((hit) => {
    if (!hit) p.cancel(); // nothing got there: the stop must not catch a later caller
    return hit;
  });
  return { stopped, release: p.release };
}

test("double cron sends once, at every point a second run can come in", async () => {
  // A run stopped at each of its storage operations in turn; meanwhile a
  // second cron run and the alarm arrive. One post, once.
  for (let n = 0; ; n++) {
    const { call, relay, storage } = setup();
    const calls = platform({ "/post": { json: { id: "1" } } });
    await call("/v1/hold", { plan: plan("a", [{}]) });
    now = T0;
    const first = relay.run();
    const { stopped, release } = pauseAt(storage, n, first);
    const reached = await stopped;
    const others = Promise.all([relay.run(), relay.alarm()]);
    release();
    await Promise.all([first, others]);
    assert.equal(calls.length, 1, `stopped at operation ${n}`);
    assert.equal((await results(call)).plans[0].state, "done");
    if (!reached) break;
  }
});

test("take racing a run: exactly one wins, at every point", async () => {
  for (let n = 0; ; n++) {
    const { call, relay, storage } = setup();
    const calls = platform({ "/post": { json: { id: "1" } } });
    await call("/v1/hold", { plan: plan("a", [{}]) });
    now = T0;
    const run = relay.run();
    const { stopped, release } = pauseAt(storage, n, run);
    const reached = await stopped;
    // The take is answered while the run is stopped (it needs no run).
    const take = await call("/v1/take", { planIds: ["a"] });
    release();
    await run;
    const answer = take.json.results.a;
    if (answer === "returned") assert.equal(calls.length, 0, `operation ${n}: given back and sent`);
    else {
      assert.ok(["started", "finished"].includes(answer), answer);
      assert.equal(calls.length, 1);
    }
    if (!reached) break;
  }
});

test("hold racing a run: the post goes out once, as the relay last accepted it", async () => {
  for (let n = 0; ; n++) {
    const { call, relay, storage } = setup();
    const calls = platform({ "/post": (init) => ({ json: { id: JSON.parse(init.body).text } }) });
    const v1 = plan("a", [{ steps: [step("post", "publish", "/post", { body: { text: "v1" } })] }]);
    const v2 = plan("a", [{ steps: [step("post", "publish", "/post", { body: { text: "v2" } })] }]);
    await call("/v1/hold", { plan: v1 });
    now = T0;
    const run = relay.run();
    const { stopped, release } = pauseAt(storage, n, run);
    const reached = await stopped;
    const held = (await call("/v1/hold", { plan: v2 })).json;
    release();
    await run;
    await relay.run(); // a replaced plan goes at the next run
    assert.equal(calls.length, 1, `operation ${n}`);
    const sent = JSON.parse(calls[0].body).text;
    assert.equal(sent, held.result === "held" ? "v2" : "v1", `operation ${n}: ${JSON.stringify(held)}`);
    if (!reached) break;
  }
});

test("late cron sends nothing", async () => {
  const { call, relay } = setup();
  const calls = platform({});
  await call("/v1/hold", { plan: plan("a", [{}, {}]) });
  now = T0 + 11 * 60_000;
  await relay.run();
  assert.equal(calls.length, 0);
  const r = await results(call);
  assert.equal(r.plans[0].state, "late");
  assert.deepEqual(r.plans[0].segments.map((s) => s.state), ["late", "late"]);
});


test("take returns a held plan and refuses one that started", async () => {
  const { call, relay } = setup();
  platform({ "/post": [{ json: { id: "1" } }, { status: 503 }] });
  await call("/v1/hold", { plan: plan("a", [{}]) });
  assert.equal((await call("/v1/take", { planIds: ["a", "zzz"] })).json.results.a, "returned");
  // A hold of a taken-back id that arrives late is refused.
  assert.equal((await call("/v1/hold", { plan: plan("a", [{}]) })).json.reason, "taken back");
  assert.equal((await call("/v1/hold", { plan: plan("zzz", [{}]) })).json.reason, "taken back");
  await call("/v1/hold", { plan: plan("b", [{}, { delay: 30 }]) });
  now = T0;
  await relay.run(); // first post published, the reply waits 30 minutes
  const t = (await call("/v1/take", { planIds: ["b", "zzz"] })).json.results;
  assert.equal(t.b, "started");
  assert.equal(t.zzz, "unknown_post");
});

test("threads chain values of earlier posts and wait for their delay", async () => {
  const { call, relay } = setup();
  const calls = platform({ "/post": (init, all) => ({ json: { id: `id${all.length}` } }) });
  const p = plan("a", [{}, { delay: 5, steps: [step("post", "publish", "/post", { body: { reply: "{{s0.id}}" } })] }]);
  await call("/v1/hold", { plan: p });
  now = T0;
  await relay.run();
  assert.equal(calls.length, 1);
  now += 5 * 60_000 + 1000;
  await relay.run();
  assert.equal(JSON.parse(calls[1].body).reply, "id1");
  const r = await results(call);
  assert.deepEqual(r.plans[0].segments.map((s) => s.release.id), ["id1", "id2"]);
  // Acknowledged results are gone.
  await call("/v1/ack", { planIds: ["a"] });
  assert.equal((await results(call)).plans.length, 0);
});

test("an optional look-up that finds the earlier record ends the post (Bluesky)", async () => {
  const { call, relay } = setup();
  const calls = platform({ "/get": { json: { uri: "at://u", cid: "c" } }, "/create": { json: { uri: "x", cid: "y" } } });
  const look = { ...step("existing", "safe", "/get", { extract: { uri: "/uri", cid: "/cid" } }), optional: true, doneIf: { status: 200 } };
  const p = plan("a", [{ steps: [look, step("create", "publish_dedup", "/create", { extract: { uri: "/uri", cid: "/cid" } })] }]);
  p.segments[0].release = { id: "{{v.uri}}", url: "", meta: { cid: "{{v.cid}}" } };
  await call("/v1/hold", { plan: p });
  now = T0;
  await relay.run();
  assert.deepEqual(calls.map((c) => c.path), ["/get"]);
  assert.deepEqual((await results(call)).plans[0].segments[0].release, { id: "at://u", url: "", meta: { cid: "c" } });
});

test("refresh under lease", async () => {
  const { call, relay } = setup();
  const calls = platform({
    "/token": (init) => ({ json: { access_token: "new-at", refresh_token: "new-rt", expires_in: 7200, body: String(init.body) } }),
    "/post": (init) => ({ json: { id: init.headers.Authorization } }),
  });
  const p = plan("a", [{}], {
    auth: { kind: "lease", refresh: { method: "POST", url: "https://p.test/token", headers: [], body: { kind: "form", fields: [["grant_type", "refresh_token"], ["refresh_token", "{{auth.refreshToken}}"]] } }, map: { accessToken: "/access_token", refreshToken: "/refresh_token", expiresIn: "/expires_in" } },
    secrets: {},
  });
  const lease = { channelId: "ch1", gen: 1, tokens: { accessToken: "old-at", refreshToken: "old-rt", expiresAt: Math.floor(T0 / 1000) + 60 } };
  assert.equal((await call("/v1/hold", { plan: p, lease })).json.result, "held");
  now = T0;
  await relay.run();
  assert.equal(calls[0].path, "/token");
  assert.match(String(calls[0].body), /refresh_token=old-rt/);
  const r = await results(call);
  assert.equal(r.plans[0].segments[0].release.id, "Bearer new-at");
  assert.deepEqual(r.leases, [{ channelId: "ch1", gen: 1, tokens: { accessToken: "new-at", refreshToken: "new-rt", expiresAt: Math.floor(T0 / 1000) + 7200 } }]);
  // Taking the lease back hands over the rotated token and ends the relay's use of it.
  const back = (await call("/v1/lease/take", { channelId: "ch1" })).json;
  assert.equal(back.tokens.refreshToken, "new-rt");
  // A lost reply: asked again, the same tokens; after the ack, nothing.
  assert.equal((await call("/v1/lease/take", { channelId: "ch1" })).json.tokens.refreshToken, "new-rt");
  assert.equal((await results(call)).leases.length, 0, "a taken lease is not reported");
  await call("/v1/ack", { takenLeases: [{ channelId: "ch1", gen: 1 }] });
  assert.equal((await call("/v1/lease/take", { channelId: "ch1" })).json.result, "none");
  // A hold sent again with the lease it already gave back can't revive it.
  await call("/v1/hold", { plan: { ...p, planId: "z" }, lease: { ...lease, gen: 2 } });
  await call("/v1/lease/take", { channelId: "ch1" });
  assert.equal((await call("/v1/hold", { plan: { ...p, planId: "y" }, lease: { ...lease, gen: 2 } })).json.reason, "stale lease");
});

test("lease take refused while running; a plan without its lease sends nothing", async () => {
  const { call, relay } = setup();
  let release;
  const calls = platform({ "/post": () => new Promise((r) => { release = () => r({ json: { id: "1" } }); }) });
  const auth = { kind: "lease", refresh: { method: "POST", url: "https://p.test/token", headers: [], body: { kind: "none" } }, map: { accessToken: "/a", refreshToken: "/r", expiresIn: "/e" } };
  const lease = { channelId: "ch1", gen: 1, tokens: { accessToken: "at", refreshToken: "rt", expiresAt: Math.floor(T0 / 1000) + 7200 } };
  await call("/v1/hold", { plan: plan("a", [{}], { auth, secrets: {} }), lease });
  now = T0;
  const run = relay.run();
  await calls.arrived(1);
  assert.equal((await call("/v1/lease/take", { channelId: "ch1" })).json.result, "busy");
  release();
  await run;
  assert.equal((await call("/v1/lease/take", { channelId: "ch1" })).json.result, "returned");
  await call("/v1/hold", { plan: plan("b", [{}], { auth, secrets: {} }) });
  await relay.run();
  assert.equal(calls.length, 1, "nothing sent without the lease");
  const r = (await results(call)).plans.find((p) => p.planId === "b");
  assert.equal(r.segments[0].error.kind, "lease_back");
});

test("media come from the bound bucket", async () => {
  const { call, relay } = setup({ MEDIA: new FakeBucket({ "k/1.png": "PNGDATA" }) });
  const calls = platform({ "/upload": { json: { id: "m1" } }, "/post": { json: { id: "p1" } } });
  const up = { name: "upload", effect: "safe", request: { method: "POST", url: "https://p.test/upload", headers: [], body: { kind: "multipart", parts: [{ name: "file", media: 0, filename: "a.png" }, { name: "alt", value: "hi" }] } }, extract: { media: "/id" } };
  const p = plan("a", [{ steps: [up, step("post", "publish", "/post", { body: { media: ["{{v.media}}"] } })] }], { media: [{ key: "k/1.png", mime: "image/png" }] });
  await call("/v1/hold", { plan: p });
  now = T0;
  await relay.run();
  const form = calls[0].body;
  assert.equal(await form.get("file").text(), "PNGDATA");
  assert.equal(form.get("alt"), "hi");
  assert.deepEqual(JSON.parse(calls[1].body).media, ["m1"]);
});

test("one run sends at most the subrequest budget and continues later", async () => {
  const { call, relay } = setup();
  const calls = platform({ "/post": (i, all) => ({ json: { id: String(all.length) } }) });
  const many = Array.from({ length: RUN_BUDGET + 5 }, () => ({}));
  await call("/v1/hold", { plan: plan("a", many) });
  now = T0;
  await relay.run();
  assert.equal(calls.length, RUN_BUDGET);
  await relay.run();
  assert.equal(calls.length, RUN_BUDGET + 5);
});

test("a lease handed back while a run starts is never refreshed by the relay too", async () => {
  // The take is stopped just before it reads the lease, after it looked
  // for running plans; a run comes in there. Before the fix the run started
  // refreshing with the very refresh token being handed back (X rotates
  // it, so one of the two sides was left with a dead one).
  const { call, relay, storage } = setup();
  let finishToken;
  const calls = platform({
    "/token": () => new Promise((r) => { finishToken = () => r({ json: { a: "new-at", r: "new-rt", e: 7200 } }); }),
    "/post": { json: { id: "1" } },
  });
  const auth = { kind: "lease", refresh: { method: "POST", url: "https://p.test/token", headers: [], body: { kind: "form", fields: [["refresh_token", "{{auth.refreshToken}}"]] } }, map: { accessToken: "/a", refreshToken: "/r", expiresIn: "/e" } };
  // Runs out within the margin: a run would refresh first.
  const lease = { channelId: "ch1", gen: 1, tokens: { accessToken: "at", refreshToken: "old-rt", expiresAt: Math.floor(T0 / 1000) + 60 } };
  await call("/v1/hold", { plan: plan("a", [{}], { auth, secrets: {} }), lease });
  now = T0;
  const stop = storage.pauseAt((op, key) => op === "get" && key === "lease:ch1");
  const take = call("/v1/lease/take", { channelId: "ch1" });
  await stop.reached;
  const run = relay.run();
  // Either the run gets to the platform (it got in) or it ends without.
  await Promise.race([calls.arrived(1), run]);
  stop.release();
  const back = (await take).json;
  if (finishToken) finishToken();
  await run;
  assert.equal(back.result, "returned");
  assert.equal(back.tokens.refreshToken, "old-rt");
  assert.equal(calls.filter((c) => c.path === "/token").length, 0, "the relay used the refresh token it was handing back");
  // The plan comes back to the desktop with nothing sent.
  await relay.run();
  assert.equal(calls.length, 0);
  assert.equal((await results(call)).plans[0].segments[0].error.kind, "lease_back");
});
