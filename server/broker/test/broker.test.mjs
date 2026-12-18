// The broker under Node, with a fake KV and a fake platform. The rule tests
// are the security boundary: Posta's app secrets may only be used for the
// user's own sign-in (design: docs/superpowers/specs/2026-12-18-connect-with-posta-broker-design.md).
import assert from "node:assert/strict";
import test, { beforeEach } from "node:test";

import worker, { DAILY_LIMIT, PLACEHOLDER, hooks, sha256 } from "../worker.ts";

const REDIRECT = "https://posta.undivided.app/oauth/";
const SECRETS = {
  META_APP_SECRET: "meta-secret-1",
  INSTAGRAM_APP_SECRET: "ig-secret-2",
  THREADS_APP_SECRET: "threads-secret-3",
  TIKTOK_CLIENT_SECRET: "tiktok-secret-4",
  LINKEDIN_CLIENT_SECRET: "linkedin-secret-5",
};
const IDS = {
  META_APP_ID: "111",
  INSTAGRAM_APP_ID: "222",
  THREADS_APP_ID: "333",
  TIKTOK_CLIENT_KEY: "tk444",
  LINKEDIN_CLIENT_ID: "li555",
};
const ADMIN = "admin-token-xyz";

class FakeKV {
  constructor() {
    this.m = new Map();
  }
  async get(k) {
    return this.m.has(k) ? this.m.get(k) : null;
  }
  async put(k, v) {
    this.m.set(k, v);
  }
}

let env;
let calls;
let answer;
let licence;

const b64 = (s) => Buffer.from(s).toString("base64");

beforeEach(async () => {
  env = { LICENCES: new FakeKV(), ADMIN_TOKEN: ADMIN, REDIRECT_URI: REDIRECT, ...SECRETS, ...IDS };
  calls = [];
  answer = () => new Response(JSON.stringify({ access_token: "user-token", expires_in: 3600 }), { status: 200, headers: { "content-type": "application/json" } });
  hooks.fetch = async (url, init) => {
    let body = init.body;
    if (body instanceof FormData) body = Object.fromEntries(body);
    calls.push({ url, method: init.method, headers: init.headers, body });
    return answer(url, init);
  };
  hooks.now = () => Date.parse("2026-12-18T10:00:00Z");
  licence = await createLicence("test");
});

async function createLicence(kind) {
  const res = await worker.fetch(
    new Request("https://posta.undivided.app/broker/admin/licences", {
      method: "POST",
      headers: { Authorization: `Bearer ${ADMIN}`, "Content-Type": "application/json" },
      body: JSON.stringify({ action: "create", kind }),
    }),
    env,
  );
  assert.equal(res.status, 200);
  return (await res.json()).licence;
}

async function forward(req) {
  const res = await worker.fetch(
    new Request("https://posta.undivided.app/broker/forward", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ licence, ...req }),
    }),
    env,
  );
  return { status: res.status, json: await res.json() };
}

const form = (pairs) => ({
  headers: { "content-type": "application/x-www-form-urlencoded", accept: "application/json" },
  body: b64(new URLSearchParams(pairs).toString()),
});

async function multipart(pairs) {
  const fd = new FormData();
  for (const [k, v] of Object.entries(pairs)) fd.append(k, v);
  const r = new Request("https://x.invalid/", { method: "POST", body: fd });
  return { headers: { "content-type": r.headers.get("content-type") }, body: Buffer.from(await r.arrayBuffer()).toString("base64") };
}

function metaCodeUrl(extra = {}) {
  const u = new URL("https://graph.facebook.com/v27.0/oauth/access_token");
  const q = { client_id: IDS.META_APP_ID, redirect_uri: REDIRECT, client_secret: PLACEHOLDER, code: "abc", ...extra };
  for (const [k, v] of Object.entries(q)) u.searchParams.set(k, v);
  return u.toString();
}

// ------------------------------------------------------- allowed requests

test("Meta code swap: the secret goes in the query and the answer comes back", async () => {
  const r = await forward({ method: "GET", url: metaCodeUrl() });
  assert.equal(r.status, 200);
  assert.equal(r.json.status, 200);
  assert.deepEqual(JSON.parse(r.json.body), { access_token: "user-token", expires_in: 3600 });
  assert.equal(calls.length, 1);
  const sent = new URL(calls[0].url);
  assert.equal(sent.searchParams.get("client_secret"), SECRETS.META_APP_SECRET);
  assert.equal(sent.searchParams.get("code"), "abc");
  assert.equal(calls[0].method, "GET");
});

test("Meta long-lived swap (fb_exchange_token) is forwarded", async () => {
  const u = new URL("https://graph.facebook.com/v27.0/oauth/access_token");
  for (const [k, v] of Object.entries({ grant_type: "fb_exchange_token", client_id: IDS.META_APP_ID, client_secret: PLACEHOLDER, fb_exchange_token: "short" })) u.searchParams.set(k, v);
  const r = await forward({ method: "GET", url: u.toString() });
  assert.equal(r.json.status, 200);
});

test("Instagram Login code swap as a multipart form", async () => {
  const m = await multipart({ client_id: IDS.INSTAGRAM_APP_ID, client_secret: PLACEHOLDER, grant_type: "authorization_code", redirect_uri: REDIRECT, code: "c1" });
  const r = await forward({ method: "POST", url: "https://api.instagram.com/oauth/access_token", ...m });
  assert.equal(r.json.status, 200);
  assert.equal(calls[0].body.client_secret, SECRETS.INSTAGRAM_APP_SECRET);
  assert.equal(calls[0].body.code, "c1");
});

test("Instagram long-lived swap (ig_exchange_token) needs no client_id", async () => {
  const u = new URL("https://graph.instagram.com/access_token");
  for (const [k, v] of Object.entries({ grant_type: "ig_exchange_token", client_secret: PLACEHOLDER, access_token: "short" })) u.searchParams.set(k, v);
  const r = await forward({ method: "GET", url: u.toString() });
  assert.equal(r.json.status, 200);
  assert.equal(new URL(calls[0].url).searchParams.get("client_secret"), SECRETS.INSTAGRAM_APP_SECRET);
});

test("Threads code swap and th_exchange_token", async () => {
  const m = await multipart({ client_id: IDS.THREADS_APP_ID, client_secret: PLACEHOLDER, grant_type: "authorization_code", redirect_uri: REDIRECT, code: "c2" });
  assert.equal((await forward({ method: "POST", url: "https://graph.threads.net/oauth/access_token", ...m })).json.status, 200);
  const u = new URL("https://graph.threads.net/access_token");
  for (const [k, v] of Object.entries({ grant_type: "th_exchange_token", client_secret: PLACEHOLDER, access_token: "short" })) u.searchParams.set(k, v);
  assert.equal((await forward({ method: "GET", url: u.toString() })).json.status, 200);
});

test("TikTok refresh and revoke as URL-encoded forms", async () => {
  const refresh = form({ client_key: IDS.TIKTOK_CLIENT_KEY, client_secret: PLACEHOLDER, grant_type: "refresh_token", refresh_token: "rt" });
  assert.equal((await forward({ method: "POST", url: "https://open.tiktokapis.com/v2/oauth/token/", ...refresh })).json.status, 200);
  assert.equal(new URLSearchParams(calls[0].body).get("client_secret"), SECRETS.TIKTOK_CLIENT_SECRET);
  const revoke = form({ client_key: IDS.TIKTOK_CLIENT_KEY, client_secret: PLACEHOLDER, token: "at" });
  assert.equal((await forward({ method: "POST", url: "https://open.tiktokapis.com/v2/oauth/revoke/", ...revoke })).json.status, 200);
});

test("LinkedIn refresh with the secret in a Basic header", async () => {
  const f = form({ grant_type: "refresh_token", refresh_token: "rt" });
  f.headers.authorization = "Basic " + b64(`${IDS.LINKEDIN_CLIENT_ID}:${PLACEHOLDER}`);
  const r = await forward({ method: "POST", url: "https://www.linkedin.com/oauth/v2/accessToken", ...f });
  assert.equal(r.json.status, 200);
  assert.equal(calls[0].headers.Authorization, "Basic " + b64(`${IDS.LINKEDIN_CLIENT_ID}:${SECRETS.LINKEDIN_CLIENT_SECRET}`));
});

test("the platform's refusal comes back unchanged, as its own status", async () => {
  answer = () => new Response(JSON.stringify({ error: "invalid_grant" }), { status: 400 });
  const r = await forward({ method: "GET", url: metaCodeUrl() });
  assert.equal(r.status, 200);
  assert.equal(r.json.status, 400);
  assert.match(r.json.body, /invalid_grant/);
});

test("the secret is scrubbed from anything the platform echoes back", async () => {
  answer = (url) => new Response(`echo: ${url}`, { status: 400 });
  const r = await forward({ method: "GET", url: metaCodeUrl() });
  assert.ok(!r.json.body.includes(SECRETS.META_APP_SECRET));
  assert.match(r.json.body, /\[secret\]/);
});

// ------------------------------------------------------ refused requests

async function refused(req, code) {
  const r = await forward(req);
  assert.notEqual(r.status, 200, JSON.stringify(r.json));
  assert.equal(r.json.error, code);
  assert.equal(calls.length, 0, "nothing reached the platform");
}

test("client_credentials (an app token) is never forwarded", async () => {
  const u = new URL("https://graph.facebook.com/v27.0/oauth/access_token");
  for (const [k, v] of Object.entries({ grant_type: "client_credentials", client_id: IDS.META_APP_ID, client_secret: PLACEHOLDER })) u.searchParams.set(k, v);
  await refused({ method: "GET", url: u.toString() }, "grant_refused");
  await refused({ method: "POST", url: "https://open.tiktokapis.com/v2/oauth/token/", ...form({ client_key: IDS.TIKTOK_CLIENT_KEY, client_secret: PLACEHOLDER, grant_type: "client_credentials" }) }, "grant_refused");
});

test("other hosts, paths, schemes and ports are refused", async () => {
  await refused({ method: "GET", url: metaCodeUrl().replace("graph.facebook.com", "evil.example") }, "not_forwarded");
  await refused({ method: "GET", url: metaCodeUrl().replace("/oauth/access_token", "/me") }, "not_forwarded");
  await refused({ method: "GET", url: metaCodeUrl().replace("https:", "http:") }, "not_forwarded");
  await refused({ method: "GET", url: metaCodeUrl().replace("graph.facebook.com", "graph.facebook.com:8443") }, "not_forwarded");
  await refused({ method: "POST", url: metaCodeUrl() }, "not_forwarded");
});

test("the placeholder anywhere but client_secret is refused", async () => {
  await refused({ method: "GET", url: metaCodeUrl({ state: PLACEHOLDER }) }, "placeholder_misplaced");
  await refused({ method: "GET", url: metaCodeUrl({ code: `x${PLACEHOLDER}` }) }, "placeholder_misplaced");
});

test("a request without the placeholder is refused", async () => {
  await refused({ method: "GET", url: metaCodeUrl({ client_secret: "mine" }) }, "placeholder_missing");
});

test("a redirect other than Posta's sign-in page is refused", async () => {
  await refused({ method: "GET", url: metaCodeUrl({ redirect_uri: "https://evil.example/" }) }, "wrong_redirect");
  const u = new URL(metaCodeUrl());
  u.searchParams.delete("redirect_uri");
  await refused({ method: "GET", url: u.toString() }, "wrong_redirect");
});

test("another app's ID is refused", async () => {
  await refused({ method: "GET", url: metaCodeUrl({ client_id: "999" }) }, "wrong_app");
  const f = form({ grant_type: "refresh_token", refresh_token: "rt" });
  f.headers.authorization = "Basic " + b64(`other:${PLACEHOLDER}`);
  await refused({ method: "POST", url: "https://www.linkedin.com/oauth/v2/accessToken", ...f }, "wrong_app");
});

test("a repeated parameter is refused", async () => {
  await refused({ method: "GET", url: metaCodeUrl() + "&grant_type=client_credentials&grant_type=fb_exchange_token" }, "repeated_parameter");
});

test("an unknown, revoked or missing licence is refused", async () => {
  licence = "posta_" + "a".repeat(26);
  await refused({ method: "GET", url: metaCodeUrl() }, "licence_invalid");
  licence = "not-a-key";
  await refused({ method: "GET", url: metaCodeUrl() }, "licence_invalid");
  licence = await createLicence("paid");
  const res = await worker.fetch(
    new Request("https://posta.undivided.app/broker/admin/licences", {
      method: "POST",
      headers: { Authorization: `Bearer ${ADMIN}` },
      body: JSON.stringify({ action: "revoke", licence }),
    }),
    env,
  );
  assert.equal(res.status, 200);
  await refused({ method: "GET", url: metaCodeUrl() }, "licence_inactive");
});

test("a platform without a configured app is refused, not forwarded with nothing", async () => {
  delete env.TIKTOK_CLIENT_SECRET;
  await refused({ method: "POST", url: "https://open.tiktokapis.com/v2/oauth/token/", ...form({ client_key: IDS.TIKTOK_CLIENT_KEY, client_secret: PLACEHOLDER, grant_type: "refresh_token", refresh_token: "r" }) }, "not_configured");
});

test("the daily limit per licence", async () => {
  const hash = await sha256(licence);
  await env.LICENCES.put(`count:${hash}:2026-12-18`, String(DAILY_LIMIT));
  await refused({ method: "GET", url: metaCodeUrl() }, "rate_limited");
});

// ------------------------------------------------------------- licences

test("licences are stored by hash only", async () => {
  const keys = [...env.LICENCES.m.keys()];
  assert.ok(keys.every((k) => !k.includes(licence)));
  assert.ok(keys.includes(`licence:${await sha256(licence)}`));
});

test("the admin route needs the admin token", async () => {
  const res = await worker.fetch(
    new Request("https://posta.undivided.app/broker/admin/licences", {
      method: "POST",
      headers: { Authorization: "Bearer wrong" },
      body: JSON.stringify({ action: "create", kind: "paid" }),
    }),
    env,
  );
  assert.equal(res.status, 401);
});

test("health answers without a licence", async () => {
  const res = await worker.fetch(new Request("https://posta.undivided.app/broker/health"), env);
  assert.equal(res.status, 200);
});
