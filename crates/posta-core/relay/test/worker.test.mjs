// The relay Worker under Node, with fake storage, network and time. Every
// publish-at-most-once rule of docs/CONTRACT.md ("Posta Relay") has a test
// here. Run by `pnpm test` in apps/desktop.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import test, { beforeEach } from "node:test";
import { fileURLToPath } from "node:url";

import worker, { MEDIA_LINK_TTL_MS, PostaRelay, RUN_BUDGET, VERSION, hooks, mediaLink } from "../worker.js";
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
  const { call, relay } = setup({ MEDIA: new FakeBucket({ "posta/relay/a/0.png": "PNGDATA" }) });
  const calls = platform({ "/upload": { json: { id: "m1" } }, "/post": { json: { id: "p1" } } });
  const up = { name: "upload", effect: "safe", request: { method: "POST", url: "https://p.test/upload", headers: [], body: { kind: "multipart", parts: [{ name: "file", media: 0, filename: "a.png" }, { name: "alt", value: "hi" }] } }, extract: { media: "/id" } };
  const p = plan("a", [{ steps: [up, step("post", "publish", "/post", { body: { media: ["{{v.media}}"] } })] }], { media: [{ key: "posta/relay/a/0.png", mime: "image/png" }] });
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

// ------------------------------------------------------------------ media

const KEY = "posta/relay/a/0.jpg";

function bytesOf(n) {
  const b = new Uint8Array(n);
  for (let i = 0; i < n; i++) b[i] = (i * 7 + 3) % 251;
  return b;
}

async function get(env, url, headers = {}, method = "GET") {
  return worker.fetch(new Request(url, { method, headers }), env);
}

test("media links: the object at the right signature, until the link runs out", async () => {
  for (const size of [0, 1, 1000, 1024 * 1024 + 3]) {
    const bytes = bytesOf(size);
    const { env } = setup({ MEDIA: new FakeBucket({ [KEY]: { bytes, type: "image/jpeg" } }) });
    now = T0;
    const exp = Math.floor((now + MEDIA_LINK_TTL_MS) / 1000);
    const link = await mediaLink(env, "https://relay.test", KEY, exp);
    const ok = await get(env, link);
    assert.equal(ok.status, 200, `size ${size}`);
    assert.equal(ok.headers.get("content-type"), "image/jpeg");
    assert.equal(ok.headers.get("content-length"), String(size));
    assert.equal(ok.headers.get("cache-control"), "private, no-store");
    assert.deepEqual(new Uint8Array(await ok.arrayBuffer()), bytes);
    const head = await get(env, link, {}, "HEAD");
    assert.equal(head.status, 200);
    assert.equal(head.headers.get("content-length"), String(size));
  }
  const bytes = bytesOf(100);
  const { env } = setup({ MEDIA: new FakeBucket({ [KEY]: { bytes, type: "image/jpeg" }, "posta/other/x.jpg": "secret" }) });
  now = T0;
  const exp = Math.floor((now + MEDIA_LINK_TTL_MS) / 1000);
  const link = await mediaLink(env, "https://relay.test", KEY, exp);
  // A wrong signature, another key under it, a changed expiry: the same 404.
  const bad = new URL(link);
  bad.searchParams.set("s", "0".repeat(64));
  assert.equal((await get(env, bad.toString())).status, 404);
  const later = new URL(link);
  later.searchParams.set("e", String(exp + 3600));
  assert.equal((await get(env, later.toString())).status, 404);
  const other = await mediaLink(env, "https://relay.test", "posta/other/x.jpg", exp);
  assert.equal((await get(env, other)).status, 404, "only keys under posta/relay/ are served");
  const { env: env2 } = setup({ MEDIA: env.MEDIA });
  const foreign = await mediaLink(env2, "https://relay.test", KEY, exp);
  assert.equal((await get(env, foreign)).status, 404, "a link signed with another relay's key");
  assert.equal((await get(env, "https://relay.test/m/x")).status, 404);
  // Ranges, as a platform fetching a video asks.
  let r = await get(env, link, { range: "bytes=10-19" });
  assert.equal(r.status, 206);
  assert.equal(r.headers.get("content-range"), "bytes 10-19/100");
  assert.deepEqual(new Uint8Array(await r.arrayBuffer()), bytes.slice(10, 20));
  r = await get(env, link, { range: "bytes=-5" });
  assert.equal(r.headers.get("content-range"), "bytes 95-99/100");
  r = await get(env, link, { range: "bytes=90-" });
  assert.deepEqual(new Uint8Array(await r.arrayBuffer()), bytes.slice(90));
  assert.equal((await get(env, link, { range: "bytes=200-300" })).status, 416);
  assert.equal((await get(env, link, { range: "bytes=5-1" })).status, 416);
  assert.equal((await get(env, link, { range: "lines=1-2" })).status, 416);
  // Run out: refused.
  now = exp * 1000 + 1;
  assert.equal((await get(env, link)).status, 404);
  // A missing object.
  delete env.MEDIA.objects[KEY];
  now = T0;
  assert.equal((await get(env, link)).status, 404);
  // No bucket bound.
  assert.equal((await get({ ...env, MEDIA: undefined }, link)).status, 404);
});

/** An Instagram-like plan: a container made from a media link, its status
 * polled over several runs, then one publish. */
function containerPlan(id, more = {}) {
  const container = {
    name: "container",
    effect: "safe",
    request: { method: "POST", url: "https://p.test/container", headers: [], body: { kind: "json", value: { image_url: "{{media.0.url}}" } } },
    extract: { c: "/id" },
  };
  const status = {
    name: "ready",
    effect: "safe",
    request: { method: "GET", url: "https://p.test/status/{{v.c}}", headers: [], body: { kind: "none" } },
    poll: { until: { pointer: "/status_code", in: ["FINISHED"] }, failIf: { pointer: "/status_code", in: ["ERROR", "EXPIRED"] }, attempts: 1, waitSeconds: 0, runs: more.runs ?? 5, runWaitSeconds: 60 },
  };
  const publish = step("publish", "publish", "/publish", { body: { creation_id: "{{v.c}}" } });
  return plan(id, [{ steps: [container, status, publish] }], {
    media: [{ key: `posta/relay/${id}/0.jpg`, mime: "image/jpeg", size: 4 }],
    mediaBase: "https://relay.test",
  });
}

/** A platform that fetches the media link when a container is made, as
 * Instagram does; `statuses` answer the status checks in turn. */
function instagram(env, statuses, publish = { json: { id: "media-1" } }) {
  const fetched = [];
  const calls = platform({
    "/container": async (init) => {
      const url = JSON.parse(init.body).image_url;
      const r = await get(env, url);
      fetched.push({ status: r.status, bytes: r.status === 200 ? new Uint8Array(await r.arrayBuffer()) : null, url });
      return r.status === 200 ? { json: { id: "c1" } } : { status: 400, json: { error: { message: "Media download has failed" } } };
    },
    "/status/c1": () => ({ json: { status_code: statuses.shift() ?? "IN_PROGRESS" } }),
    "/publish": typeof publish === "function" ? publish : () => publish,
  });
  return { calls, fetched };
}

test("a container is polled over several runs and published once; its media leave the bucket", async () => {
  const bucket = new FakeBucket({ "posta/relay/a/0.jpg": { bytes: "JPEG", type: "image/jpeg" } });
  const { call, relay, env } = setup({ MEDIA: bucket });
  const { calls, fetched } = instagram(env, ["IN_PROGRESS", "IN_PROGRESS", "FINISHED"]);
  await call("/v1/hold", { plan: containerPlan("a") });
  now = T0;
  await relay.run();
  assert.equal(fetched.length, 1);
  assert.equal(fetched[0].status, 200);
  assert.equal(new TextDecoder().decode(fetched[0].bytes), "JPEG");
  assert.equal((await results(call)).states.a, "waiting");
  // The same minute: nothing asked again.
  await relay.run();
  assert.equal(calls.filter((c) => c.path === "/status/c1").length, 1);
  now += 61_000;
  await relay.run();
  assert.equal((await results(call)).states.a, "waiting");
  now += 61_000;
  await relay.run();
  const r = await results(call);
  assert.equal(r.plans[0].state, "done");
  assert.equal(r.plans[0].segments[0].release.id, "media-1");
  assert.deepEqual(calls.map((c) => c.path), ["/container", "/status/c1", "/status/c1", "/status/c1", "/publish"]);
  assert.equal(calls.filter((c) => c.path === "/container").length, 1, "the container is made once");
  assert.equal(bucket.objects["posta/relay/a/0.jpg"], undefined, "media deleted once the plan is final");
  assert.ok(bucket.calls.some(([op, keys]) => op === "delete" && keys.includes("posta/relay/a/0.jpg")));
});

test("a container that never finishes fails after its runs, with nothing published", async () => {
  const { call, relay, env } = setup({ MEDIA: new FakeBucket({ "posta/relay/a/0.jpg": "JPEG" }) });
  const { calls } = instagram(env, []);
  await call("/v1/hold", { plan: containerPlan("a", { runs: 3 }) });
  now = T0;
  for (let i = 0; i < 6; i++) {
    await relay.run();
    now += 61_000;
  }
  const r = await results(call);
  assert.equal(r.plans[0].state, "failed");
  assert.match(r.plans[0].segments[0].error.message, /did not finish in time/);
  assert.equal(calls.filter((c) => c.path === "/status/c1").length, 3);
  assert.equal(calls.filter((c) => c.path === "/publish").length, 0);
});

test("a container in error fails without publishing", async () => {
  const { call, relay, env } = setup({ MEDIA: new FakeBucket({ "posta/relay/a/0.jpg": "JPEG" }) });
  const { calls } = instagram(env, ["ERROR"]);
  await call("/v1/hold", { plan: containerPlan("a") });
  now = T0;
  await relay.run();
  assert.equal((await results(call)).plans[0].state, "failed");
  assert.equal(calls.filter((c) => c.path === "/publish").length, 0);
});

test("a publish answering 5xx is unknown and never sent again", async () => {
  const { call, relay, env } = setup({ MEDIA: new FakeBucket({ "posta/relay/a/0.jpg": "JPEG" }) });
  const { calls } = instagram(env, ["FINISHED"], { status: 502, json: { error: { message: "bad gateway" } } });
  await call("/v1/hold", { plan: containerPlan("a") });
  now = T0;
  await relay.run();
  now += 120_000;
  await relay.run();
  const r = await results(call);
  assert.equal(r.plans[0].state, "unknown");
  assert.equal(calls.filter((c) => c.path === "/publish").length, 1);
});

test("a missing media object: the platform can't fetch it and nothing is published", async () => {
  const { call, relay, env } = setup({ MEDIA: new FakeBucket({}) });
  const { calls, fetched } = instagram(env, ["FINISHED"]);
  await call("/v1/hold", { plan: containerPlan("a") });
  now = T0;
  await relay.run();
  assert.equal(fetched[0].status, 404);
  assert.equal((await results(call)).plans[0].state, "failed");
  assert.equal(calls.filter((c) => c.path === "/publish").length, 0);
});

test("links are minted at each run: one from an earlier run may have run out", async () => {
  const { call, relay, env } = setup({ MEDIA: new FakeBucket({ "posta/relay/a/0.jpg": "JPEG" }) });
  let first = true;
  const links = [];
  platform({
    // The first attempt is refused for a while (a 5xx on a safe step is
    // tried again at a later run).
    "/container": async (init) => {
      links.push(JSON.parse(init.body).image_url);
      if (first) {
        first = false;
        return { status: 503 };
      }
      const r = await get(env, links.at(-1));
      return r.status === 200 ? { json: { id: "c1" } } : { status: 400 };
    },
    "/status/c1": { json: { status_code: "FINISHED" } },
    "/publish": { json: { id: "m1" } },
  });
  const p = containerPlan("a");
  // A late window of two hours.
  p.lateUntil = new Date(T0 + 2 * 3600_000).toISOString();
  await call("/v1/hold", { plan: p });
  now = T0;
  await relay.run();
  // Past the first link's hour, inside the late window.
  now += MEDIA_LINK_TTL_MS + 1000;
  assert.equal((await get(env, links[0])).status, 404, "the first link ran out");
  await relay.run();
  assert.notEqual(links[1], links[0]);
  assert.equal((await results(call)).plans[0].state, "done");
});

test("double cron while polling publishes once", async () => {
  const { call, relay, env } = setup({ MEDIA: new FakeBucket({ "posta/relay/a/0.jpg": "JPEG" }) });
  const { calls } = instagram(env, ["IN_PROGRESS", "FINISHED", "FINISHED", "FINISHED"]);
  await call("/v1/hold", { plan: containerPlan("a") });
  now = T0;
  await relay.run();
  now += 61_000;
  await Promise.all([relay.run(), relay.run(), relay.alarm()]);
  assert.equal(calls.filter((c) => c.path === "/publish").length, 1);
  assert.equal((await results(call)).plans[0].state, "done");
});

test("a take-back while polling returns the plan and its media leave the bucket", async () => {
  const bucket = new FakeBucket({ "posta/relay/a/0.jpg": "JPEG" });
  const { call, relay, env } = setup({ MEDIA: bucket });
  const { calls } = instagram(env, ["IN_PROGRESS"]);
  await call("/v1/hold", { plan: containerPlan("a") });
  now = T0;
  await relay.run();
  const take = await call("/v1/take", { planIds: ["a"] });
  assert.equal(take.json.results.a, "returned");
  assert.equal(bucket.objects["posta/relay/a/0.jpg"], undefined);
  now += 61_000;
  await relay.run();
  assert.equal(calls.filter((c) => c.path === "/publish").length, 0);
});

test("a sign-in refused while waiting fails the post, with nothing published", async () => {
  const { call, relay, env } = setup({ MEDIA: new FakeBucket({ "posta/relay/a/0.jpg": "JPEG" }) });
  const { calls } = instagram(env, ["IN_PROGRESS"]);
  await call("/v1/hold", { plan: containerPlan("a") });
  now = T0;
  await relay.run();
  // The token ran out (or was revoked) between runs.
  platform({ "/status/c1": { status: 401, json: { error: { message: "Error validating access token" } } } });
  now += 61_000;
  await relay.run();
  const r = await results(call);
  assert.equal(r.plans[0].state, "failed");
  assert.equal(r.plans[0].segments[0].error.kind, "disconnected");
  assert.equal(calls.filter((c) => c.path === "/publish").length, 0);
});

test("a media body is streamed from the bucket with its type and length", async () => {
  const bytes = bytesOf(300_000);
  const { call, relay } = setup({ MEDIA: new FakeBucket({ "posta/relay/a/0.png": { bytes, type: "image/png" } }) });
  let got = null;
  const calls = platform({
    "/blob": async (init) => {
      got = { type: init.headers["content-type"], bytes: new Uint8Array(await new Response(init.body).arrayBuffer()) };
      return { json: { blob: { ref: "b1" } } };
    },
    "/post": { json: { id: "p1" } },
  });
  const up = { name: "upload", effect: "safe", request: { method: "POST", url: "https://p.test/blob", headers: [], body: { kind: "media", index: 0 } }, extract: { blob: "/blob" } };
  const p = plan("a", [{ steps: [up, step("post", "publish", "/post", { body: { image: "{{v.blob}}" } })] }], {
    media: [{ key: "posta/relay/a/0.png", mime: "image/png", size: bytes.length }],
  });
  await call("/v1/hold", { plan: p });
  now = T0;
  await relay.run();
  assert.equal(got.type, "image/png");
  assert.deepEqual(got.bytes, bytes);
  assert.deepEqual(JSON.parse(calls[1].body).image, { ref: "b1" });
});

test("a missing object for an upload fails before anything is published", async () => {
  const { call, relay } = setup({ MEDIA: new FakeBucket({}) });
  const calls = platform({ "/blob": { json: { blob: {} } }, "/post": { json: { id: "p1" } } });
  const up = { name: "upload", effect: "safe", request: { method: "POST", url: "https://p.test/blob", headers: [], body: { kind: "media", index: 0 } }, extract: { blob: "/blob" } };
  const p = plan("a", [{ steps: [up, step("post", "publish", "/post")] }], { media: [{ key: "posta/relay/a/0.png", mime: "image/png" }] });
  await call("/v1/hold", { plan: p });
  now = T0;
  await relay.run();
  const r = await results(call);
  assert.equal(r.plans[0].state, "failed");
  assert.equal(r.plans[0].segments[0].error.kind, "template");
  assert.equal(calls.length, 0);
});

test("polling until a value is present (Mastodon media being processed)", async () => {
  const { call, relay } = setup();
  const calls = platform({
    "/media/9": [{ status: 206, json: { id: "9", url: null } }, { status: 200, json: { id: "9", url: "https://m.test/9.jpg" } }],
    "/post": { json: { id: "p1" } },
  });
  const wait = {
    name: "ready",
    effect: "safe",
    request: { method: "GET", url: "https://p.test/media/9", headers: [], body: { kind: "none" } },
    poll: { until: { pointer: "/url", present: true }, attempts: 1, waitSeconds: 0, runs: 5, runWaitSeconds: 60 },
  };
  await call("/v1/hold", { plan: plan("a", [{ steps: [wait, step("post", "publish", "/post")] }]) });
  now = T0;
  await relay.run();
  now += 61_000;
  await relay.run();
  assert.deepEqual(calls.map((c) => c.path), ["/media/9", "/media/9", "/post"]);
});

test("plans with media are refused outside their own folder or with a plain-http address", async () => {
  const { call } = setup();
  const bad = containerPlan("a");
  bad.media[0].key = "posta/relay/b/0.jpg";
  assert.equal((await call("/v1/hold", { plan: bad })).json.reason, "media must be under the plan's own folder");
  const http = containerPlan("a");
  http.mediaBase = "http://relay.test";
  assert.match((await call("/v1/hold", { plan: http })).json.reason, /https/);
  const creatingPoll = containerPlan("a");
  creatingPoll.segments[0].steps[2].poll = { until: { pointer: "/x", in: [1] }, attempts: 1, waitSeconds: 0, runs: 3 };
  assert.match((await call("/v1/hold", { plan: creatingPoll })).json.reason, /safe steps/);
  // A plan of version 1 (an older Posta) is still read.
  const old = plan("c", [{}]);
  old.v = 1;
  assert.equal((await call("/v1/hold", { plan: old })).json.result, "held");
});

// ------------------------------------------------- TikTok (version 3)
//
// FILE_UPLOAD as the core compiles it (providers/tiktok.rs `relay_plan`):
// init (creating: it opens the publish id), one PUT of the whole video
// streamed from the bucket to the upload_url init returned, then the
// publish status polled over runs.

const VIDEO = "posta/relay/t/0.mp4";
const VIDEO_BYTES = bytesOf(200_000);

function tiktokPlan(id = "t", more = {}) {
  const init = {
    name: "init",
    effect: "publish",
    request: {
      method: "POST",
      url: "https://p.test/v2/post/publish/video/init/",
      headers: [["Authorization", "Bearer {{auth.accessToken}}"]],
      body: { kind: "json", value: { post_info: { privacy_level: "SELF_ONLY" }, source_info: { source: "FILE_UPLOAD", video_size: "{{media.0.size}}", chunk_size: "{{media.0.size}}", total_chunk_count: 1 } } },
    },
    extract: { publish_id: "/data/publish_id", upload_url: "/data/upload_url" },
    classify: [{ contains: "unaudited_client_can_only_post_to_private_accounts", as: "bad", message: "set the account to private" }],
  };
  const upload = {
    name: "upload",
    effect: "upload",
    request: { method: "PUT", url: "{{v.upload_url}}", headers: [["Content-Range", "bytes 0-{{media.0.lastByte}}/{{media.0.size}}"]], body: { kind: "media", index: 0 } },
  };
  const status = {
    name: "status",
    effect: "safe",
    request: { method: "POST", url: "https://p.test/v2/post/publish/status/fetch/", headers: [["Authorization", "Bearer {{auth.accessToken}}"]], body: { kind: "json", value: { publish_id: "{{v.publish_id}}" } } },
    poll: { until: { pointer: "/data/status", in: ["PUBLISH_COMPLETE"] }, failIf: { pointer: "/data/status", in: ["FAILED"] }, failDetail: "/data/fail_reason", attempts: 2, waitSeconds: 5, runs: more.runs ?? 30, runWaitSeconds: 60 },
  };
  const p = plan(id, [{ steps: [init, upload, status] }], {
    media: [{ key: `posta/relay/${id}/0.mp4`, mime: "video/mp4", size: VIDEO_BYTES.length }],
    mediaBase: "https://relay.test",
    ...more.plan,
  });
  p.segments[0].release = { id: "{{v.publish_id}}", url: "https://www.tiktok.com/@ursula", meta: { publishId: "{{v.publish_id}}", provisional: true } };
  return p;
}

/** A TikTok stand-in. `uploads` and `statuses` answer in turn (then 201 and
 * PUBLISH_COMPLETE); an upload answer may be `{hang: true}` (the instance
 * stops mid-upload). Each PUT's headers and bytes are kept. */
function tiktok({ init, uploads = [], statuses = [] } = {}) {
  const puts = [];
  let n = 0;
  const calls = platform({
    "/v2/post/publish/video/init/": init ?? (() => ({ json: { data: { publish_id: `v_pub_file~${++n}`, upload_url: `https://up.test/upload/${n}?sig=abc` }, error: { code: "ok" } } })),
    "/upload/1": async (req) => {
      const a = uploads.shift() ?? { status: 201 };
      if (a.hang) return a;
      puts.push({ headers: req.headers, streamed: typeof req.body?.getReader === "function", bytes: new Uint8Array(await new Response(req.body).arrayBuffer()) });
      return a;
    },
    "/v2/post/publish/status/fetch/": () => statuses.shift() ?? { json: { data: { status: "PUBLISH_COMPLETE" }, error: { code: "ok" } } },
  });
  const count = (p) => calls.filter((c) => c.path === p).length;
  return { calls, puts, inits: () => count("/v2/post/publish/video/init/"), uploads: () => count("/upload/1"), checks: () => count("/v2/post/publish/status/fetch/") };
}

const processing = (status = "PROCESSING_UPLOAD") => ({ json: { data: { status }, error: { code: "ok" } } });

function tiktokSetup() {
  const bucket = new FakeBucket({ [VIDEO]: { bytes: VIDEO_BYTES, type: "video/mp4" } });
  return { bucket, ...setup({ MEDIA: bucket }) };
}

test("TikTok: one init, the video streamed from the bucket in one PUT, the status polled over runs", async () => {
  const { call, relay, bucket } = tiktokSetup();
  const t = tiktok({ statuses: [processing(), processing(), processing("PUBLISH_COMPLETE")] });
  await call("/v1/hold", { plan: tiktokPlan() });
  now = T0;
  await relay.run();
  const init = JSON.parse(t.calls[0].body);
  assert.deepEqual(init.source_info, { source: "FILE_UPLOAD", video_size: VIDEO_BYTES.length, chunk_size: VIDEO_BYTES.length, total_chunk_count: 1 });
  assert.equal(t.puts.length, 1);
  assert.equal(t.puts[0].headers["Content-Range"], `bytes 0-${VIDEO_BYTES.length - 1}/${VIDEO_BYTES.length}`);
  assert.equal(t.puts[0].headers["content-type"], "video/mp4");
  assert.ok(t.puts[0].streamed, "the body is a stream from the bucket, not a copy in memory");
  assert.deepEqual(t.puts[0].bytes, VIDEO_BYTES);
  assert.equal(t.calls[1].method, "PUT");
  // Still processing after this run's two checks: it waits for a later run.
  assert.equal(t.checks(), 2);
  assert.equal((await results(call)).states.t, "waiting");
  now += 61_000;
  await relay.run();
  const r = await results(call);
  assert.equal(r.plans[0].state, "done");
  assert.deepEqual(r.plans[0].segments[0].release, { id: "v_pub_file~1", url: "https://www.tiktok.com/@ursula", meta: { publishId: "v_pub_file~1", provisional: true } });
  assert.equal(t.inits(), 1);
  assert.equal(t.uploads(), 1);
  assert.equal(bucket.objects[VIDEO], undefined, "the video leaves the bucket once the post is final");
});

test("TikTok: a crash after init resumes with the same publish id and never opens a second", async () => {
  const { call, storage, relay, restart } = tiktokSetup();
  const t = tiktok();
  await call("/v1/hold", { plan: tiktokPlan() });
  now = T0;
  // Puts: claim, sending init, [done init] -> the storage stops after it.
  storage.failPutAfter = storage.puts + 3;
  await assert.rejects(relay.run());
  storage.failPutAfter = null;
  assert.equal(t.inits(), 1);
  assert.equal(t.uploads(), 0);
  const fresh = restart();
  await fresh.run(); // recovers: init is done, the plan waits for the next run
  await fresh.run();
  assert.equal(t.inits(), 1, "init is never sent again");
  assert.equal(t.uploads(), 1, "the upload goes to the address init returned");
  assert.equal((await results(call)).plans[0].segments[0].release.id, "v_pub_file~1");
});

test("TikTok: a crash during init is unknown, and init is never sent again", async () => {
  const { call, relay, restart } = tiktokSetup();
  const t = tiktok({ init: { hang: true } });
  await call("/v1/hold", { plan: tiktokPlan() });
  now = T0;
  relay.run(); // never finishes: the instance is gone mid-request
  await t.calls.arrived(1);
  const fresh = restart();
  await fresh.run();
  now += 3_600_000;
  await fresh.run();
  assert.equal(t.inits(), 1);
  assert.equal(t.uploads(), 0);
  assert.equal((await results(call)).plans[0].state, "unknown");
});

test("TikTok: a crash mid-upload sends the video again to the same address; init once", async () => {
  for (const second of [{ status: 201 }, { status: 404, json: { error: { message: "no upload task" } } }]) {
    // The second PUT is accepted, or refused because the first had all
    // the bytes (then TikTok's status settles it).
    const { call, relay, restart } = tiktokSetup();
    const t = tiktok({ uploads: [{ hang: true }, second] });
    await call("/v1/hold", { plan: tiktokPlan() });
    now = T0;
    relay.run(); // stops for good during the PUT
    await t.calls.arrived(2);
    const fresh = restart();
    await fresh.run(); // recovers: the upload is to be sent again
    await fresh.run();
    assert.equal(t.inits(), 1, `init once (${second.status})`);
    assert.equal(t.uploads(), 2, "the upload, once more");
    assert.ok(t.calls.filter((c) => c.path === "/upload/1").every((c) => c.method === "PUT"));
    const r = await results(call);
    assert.equal(r.plans[0].state, "done", `published once (${second.status})`);
    assert.equal(r.plans[0].segments[0].release.id, "v_pub_file~1");
  }
});

test("TikTok: double cron tick at every point a second run can come in: one init, one upload", async () => {
  for (let n = 0; ; n++) {
    const { call, relay, storage } = tiktokSetup();
    const t = tiktok();
    await call("/v1/hold", { plan: tiktokPlan() });
    now = T0;
    const first = relay.run();
    const { stopped, release } = pauseAt(storage, n, first);
    const reached = await stopped;
    const others = Promise.all([relay.run(), relay.alarm()]);
    release();
    await Promise.all([first, others]);
    assert.equal(t.inits(), 1, `one init, stopped at operation ${n}`);
    assert.equal(t.uploads(), 1, `one upload, stopped at operation ${n}`);
    assert.equal((await results(call)).plans[0].state, "done");
    if (!reached) break;
  }
});

test("TikTok: an upload refused at its first send fails the post, and nothing is sent again", async () => {
  const { call, relay } = tiktokSetup();
  const t = tiktok({ uploads: [{ status: 403 }] });
  await call("/v1/hold", { plan: tiktokPlan() });
  now = T0;
  await relay.run();
  now += 61_000;
  await relay.run();
  const r = await results(call);
  assert.equal(r.plans[0].state, "failed");
  assert.match(r.plans[0].segments[0].error.message, /upload address expired/);
  assert.equal(t.inits(), 1);
  assert.equal(t.uploads(), 1);
  assert.equal(t.checks(), 0);
});

test("TikTok: an upload answering 5xx goes again at later runs, then TikTok's status settles it", async () => {
  const { call, relay } = tiktokSetup();
  const t = tiktok({ uploads: [{ status: 502 }, { status: 502 }, { status: 502 }] });
  await call("/v1/hold", { plan: tiktokPlan() });
  now = T0;
  for (let i = 0; i < 3; i++) {
    await relay.run();
    now += 61_000;
  }
  assert.equal(t.uploads(), 3, "three runs at most");
  const r = await results(call);
  assert.equal(r.plans[0].state, "done", "TikTok had the video all the same");
  assert.equal(t.inits(), 1);
});

test("TikTok: a post TikTok says failed is failed with its reason", async () => {
  const { call, relay } = tiktokSetup();
  const t = tiktok({ statuses: [{ json: { data: { status: "FAILED", fail_reason: "file_format_check_failed" }, error: { code: "ok" } } }] });
  await call("/v1/hold", { plan: tiktokPlan() });
  now = T0;
  await relay.run();
  const r = await results(call);
  assert.equal(r.plans[0].state, "failed");
  assert.match(r.plans[0].segments[0].error.message, /FAILED.*file_format_check_failed/);
  assert.equal(t.inits(), 1);
});

test("TikTok: a status that never ends, or can't be read, after the upload is unknown", async () => {
  {
    const { call, relay } = tiktokSetup();
    const t = tiktok({ statuses: Array.from({ length: 20 }, () => processing()) });
    await call("/v1/hold", { plan: tiktokPlan("t", { runs: 3 }) });
    now = T0;
    for (let i = 0; i < 5; i++) {
      await relay.run();
      now += 61_000;
    }
    assert.equal((await results(call)).plans[0].state, "unknown", "the video may be live");
    assert.equal(t.inits(), 1);
  }
  {
    const { call, relay } = tiktokSetup();
    tiktok({ statuses: [{ status: 400, json: { error: { code: "invalid_publish_id", message: "bad id" } } }] });
    await call("/v1/hold", { plan: tiktokPlan() });
    now = T0;
    await relay.run();
    assert.equal((await results(call)).plans[0].state, "unknown", "not failed: the video went up");
  }
});

test("TikTok: an init refusal keeps TikTok's explanation and nothing is uploaded", async () => {
  const { call, relay } = tiktokSetup();
  const t = tiktok({ init: { status: 403, json: { error: { code: "unaudited_client_can_only_post_to_private_accounts", message: "x" } } } });
  await call("/v1/hold", { plan: tiktokPlan() });
  now = T0;
  await relay.run();
  const r = await results(call);
  assert.equal(r.plans[0].state, "failed");
  assert.equal(r.plans[0].segments[0].error.message, "set the account to private");
  assert.equal(t.uploads(), 0);
});

test("TikTok: an upload address that is not https is refused before any byte goes out", async () => {
  const { call, relay } = tiktokSetup();
  const t = tiktok({ init: { json: { data: { publish_id: "v1", upload_url: "http://up.test/upload/1" } } } });
  await call("/v1/hold", { plan: tiktokPlan() });
  now = T0;
  await relay.run();
  const r = await results(call);
  assert.equal(r.plans[0].state, "failed");
  assert.equal(r.plans[0].segments[0].error.kind, "template");
  assert.equal(t.uploads(), 0);
});

test("TikTok: the sign-in stays at the relay while a video is halfway", async () => {
  const { call, relay } = tiktokSetup();
  tiktok({ statuses: [processing(), processing()] });
  const auth = { kind: "lease", refresh: { method: "POST", url: "https://p.test/token", headers: [], body: { kind: "none" } }, map: { accessToken: "/a", refreshToken: "/r", expiresIn: "/e" } };
  const lease = { channelId: "ch1", gen: 1, tokens: { accessToken: "at", refreshToken: "rt", expiresAt: Math.floor(T0 / 1000) + 7200 } };
  await call("/v1/hold", { plan: tiktokPlan("t", { plan: { auth, secrets: {} } }), lease });
  now = T0;
  await relay.run();
  assert.equal((await results(call)).states.t, "waiting");
  // Halfway (the video went up, its status not known): the desktop can't
  // take the sign-in back, and the post never comes back to be sent again.
  assert.equal((await call("/v1/lease/take", { channelId: "ch1" })).json.result, "busy");
  now += 61_000;
  await relay.run();
  assert.equal((await results(call)).plans[0].state, "done");
  assert.equal((await call("/v1/lease/take", { channelId: "ch1" })).json.result, "returned");
});

test("upload steps: only in version 3, after the step that opened them, before a polled status", async () => {
  const { call } = tiktokSetup();
  const noPoll = tiktokPlan("a");
  delete noPoll.segments[0].steps[2].poll;
  assert.match((await call("/v1/hold", { plan: noPoll })).json.reason, /followed by a status/);
  const first = tiktokPlan("b");
  first.segments[0].steps.shift();
  assert.match((await call("/v1/hold", { plan: first })).json.reason, /after the step that opened it/);
  const old = tiktokPlan("c");
  old.v = 2;
  assert.equal((await call("/v1/hold", { plan: old })).json.result, "refused", "a version 2 plan has no upload steps");
  assert.equal((await call("/v1/hold", { plan: tiktokPlan("d") })).json.result, "held");
});
