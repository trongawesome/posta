// Generated from worker.ts by build.mjs. Do not edit.
// Posta Relay: a Cloudflare Worker that holds scheduled posts and publishes
// them at their time while Posta isn't running. It interprets "plans" the
// Posta core compiles (crates/posta-core/src/relay/plan.rs); it knows
// nothing about any platform. The rules are in docs/CONTRACT.md, "Posta
// Relay". No dependencies. Built to worker.js by build.mjs (type stripping
// only) and embedded in Posta.
//
// Licence: AGPL-3.0-only, as the rest of Posta.

export const VERSION = 1;

/** Subrequests one run may send (the free plan allows 50 per invocation). */
export const RUN_BUDGET = 40;
/** A request whose time is further off than this is refused (seconds). */
const SKEW_SECONDS = 300;
/** How long a taken-back plan id is remembered, so a hold that arrives
 * late is refused (ms). */
const GONE_TTL_MS = 7 * 24 * 3600_000;
/** How long a nonce is remembered (seconds). */
const NONCE_TTL_SECONDS = 600;
/** Refresh a lease's access token when it expires within this (seconds). */
const LEASE_MARGIN_SECONDS = 300;
/** Runs a step that waits for the next run may take. */
const MAX_TRIES = 3;
/** Wait before a step is tried again at a later run (ms). */
const RETRY_LATER_MS = 60_000;
/** A request with no answer after this is given up (ms). */
const FETCH_TIMEOUT_MS = 60_000;
const FINISHED = ["done", "failed", "unknown", "late"];

/** Replaced by tests (time, network, waits). */
export const hooks = {
  now: ()         => Date.now(),
  fetch: (url        , init     )               => fetch(url, init),
  sleep: (ms        )                => new Promise((r) => setTimeout(r, ms)),
};

// ------------------------------------------------------------------ Worker

export default {
  async fetch(request         , env     )                    {
    const url = new URL(request.url);
    if (request.method !== "POST" || !url.pathname.startsWith("/v1/")) {
      return new Response("Not found", { status: 404 });
    }
    return relayStub(env).fetch(request);
  },
  async scheduled(_controller     , env     , ctx     )                {
    const run = relayStub(env).fetch(
      new Request("https://relay.internal/internal/run", { method: "POST" }),
    );
    if (ctx && ctx.waitUntil) ctx.waitUntil(run);
    await run;
  },
};

function relayStub(env     )      {
  return env.RELAY.get(env.RELAY.idFromName("posta"));
}

// ------------------------------------------------------------------ helpers

const enc = new TextEncoder();
const dec = new TextDecoder();

function hex(buf                          )         {
  const b = buf instanceof Uint8Array ? buf : new Uint8Array(buf);
  let s = "";
  for (const x of b) s += x.toString(16).padStart(2, "0");
  return s;
}

function unhex(s        )                    {
  if (!/^[0-9a-f]*$/.test(s) || s.length % 2) return null;
  const out = new Uint8Array(s.length / 2);
  for (let i = 0; i < out.length; i++) out[i] = parseInt(s.slice(i * 2, i * 2 + 2), 16);
  return out;
}

function b64decode(s        )             {
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function b64encode(b            )         {
  let s = "";
  for (const x of b) s += String.fromCharCode(x);
  return btoa(s);
}

async function sha256hex(text        )                  {
  return hex(await crypto.subtle.digest("SHA-256", enc.encode(text)));
}

function randomId()         {
  return hex(crypto.getRandomValues(new Uint8Array(16)));
}

function iso(ms        )         {
  return new Date(ms).toISOString();
}

function json(value     , status = 200)           {
  return new Response(JSON.stringify(value), {
    status,
    headers: { "content-type": "application/json" },
  });
}

/** A value at a JSON pointer, or undefined. */
export function pointer(v     , p        )      {
  if (p === "" || p === "/") return v;
  let cur = v;
  for (const raw of p.split("/").slice(1)) {
    const k = raw.replace(/~1/g, "/").replace(/~0/g, "~");
    if (cur === null || typeof cur !== "object" || !(k in cur)) return undefined;
    cur = cur[k];
  }
  return cur;
}

/** A readable message from a platform's error answer (as http.rs). */
export function platformMessage(body        )         {
  try {
    const v = JSON.parse(body);
    for (const p of [
      "/message",
      "/error_description",
      "/error",
      "/detail",
      "/error/error_user_msg",
      "/error/message",
      "/error_message",
    ]) {
      const m = pointer(v, p);
      if (typeof m === "string" && m.trim()) return m.trim();
    }
  } catch {
    // not JSON
  }
  const s = body.slice(0, 300);
  return s || "no details";
}

/** Hides token-like fields before a platform's answer is kept. */
function scrub(text        )         {
  return text.replace(
    /"([^"]*(token|secret|password|jwt|key)[^"]*)"\s*:\s*"[^"]*"/gi,
    '"$1":"[hidden]"',
  );
}

// --------------------------------------------------------------- templates

class TemplateError extends Error {}

function lookup(name        , scope     )      {
  if (name === "now") return iso(hooks.now());
  if (name === "postId") return scope.postId;
  if (name.startsWith("secret.")) {
    const k = name.slice(7);
    if (!(k in scope.secrets)) throw new TemplateError(`missing secret ${k}`);
    return scope.secrets[k];
  }
  if (name === "auth.accessToken" || name === "auth.refreshToken") {
    const v = name === "auth.accessToken" ? scope.accessToken : scope.refreshToken;
    if (typeof v !== "string") throw new TemplateError(`missing ${name}`);
    return v;
  }
  let m = /^v\.(.+)$/.exec(name);
  if (m) {
    if (!(m[1] in scope.vars)) throw new TemplateError(`missing value ${m[1]}`);
    return scope.vars[m[1]];
  }
  m = /^s(\d+)\.(.+)$/.exec(name);
  if (m) {
    const seg = scope.segVars[Number(m[1])];
    if (!seg || !(m[2] in seg)) throw new TemplateError(`missing value ${name}`);
    return seg[m[2]];
  }
  throw new TemplateError(`unknown placeholder ${name}`);
}

export function fillText(t        , scope     )         {
  return t.replace(/\{\{([^}]+)\}\}/g, (_, n) => {
    const v = lookup(n, scope);
    return typeof v === "string" ? v : JSON.stringify(v);
  });
}

export function fillJson(v     , scope     )      {
  if (typeof v === "string") {
    const whole = /^\{\{([^}]+)\}\}$/.exec(v);
    if (whole) return lookup(whole[1], scope);
    return fillText(v, scope);
  }
  if (Array.isArray(v)) return v.map((x) => fillJson(x, scope));
  if (v && typeof v === "object") {
    const out      = {};
    for (const [k, x] of Object.entries(v)) out[k] = fillJson(x, scope);
    return out;
  }
  return v;
}

async function buildRequest(req     , scope     , plan     , env     )               {
  const url = fillText(req.url, scope);
  const headers      = {};
  for (const [k, t] of req.headers || []) headers[k] = fillText(t, scope);
  const init      = { method: req.method, headers };
  const body = req.body || { kind: "none" };
  if (body.kind === "json") {
    init.body = JSON.stringify(fillJson(body.value, scope));
    headers["content-type"] = "application/json";
  } else if (body.kind === "form") {
    const f = new URLSearchParams();
    for (const [k, t] of body.fields) f.append(k, fillText(t, scope));
    init.body = f.toString();
    headers["content-type"] = "application/x-www-form-urlencoded";
  } else if (body.kind === "media") {
    const obj = await mediaObject(plan, body.index, env);
    init.body = obj.body;
    headers["content-type"] = plan.media[body.index].mime;
  } else if (body.kind === "multipart") {
    const form = new FormData();
    for (const part of body.parts) {
      if (part.media !== undefined && part.media !== null) {
        const obj = await mediaObject(plan, part.media, env);
        const bytes = await obj.arrayBuffer();
        const mime = plan.media[part.media].mime;
        form.append(part.name, new Blob([bytes], { type: mime }), part.filename || "upload");
      } else {
        form.append(part.name, fillText(part.value || "", scope));
      }
    }
    init.body = form;
  }
  return { url, init };
}

async function mediaObject(plan     , index        , env     )               {
  const m = (plan.media || [])[index];
  if (!m) throw new TemplateError(`no media ${index}`);
  if (!env.MEDIA) throw new TemplateError("no media bucket is bound to the relay");
  const obj = await env.MEDIA.get(m.key);
  if (!obj) throw new TemplateError(`media ${m.key} is not in the bucket`);
  return obj;
}

// ------------------------------------------------------------ classifying

              
                  
                                       
                                  
                                     
                        

const RATE_TEXTS = ["rate_limit_exceeded", "Rate limit", "RateLimitExceeded"];

/** The rules of providers/http.rs for one answer. */
export function classify(step     , status        , text        )          {
  const creating = step.effect !== "safe";
  if ((status >= 200 && status < 300) || (step.accept || []).includes(status)) {
    return { kind: "ok" };
  }
  if (creating && status >= 500) {
    return { kind: "unknown", detail: `HTTP ${status}: ${platformMessage(text)}` };
  }
  const rule = (step.classify || []).find(
    (r     ) =>
      (r.status === undefined || r.status === null || r.status === status) &&
      (r.contains === undefined || r.contains === null || text.includes(r.contains)),
  );
  if (rule) {
    switch (rule.as) {
      case "unclear":
        return creating
          ? { kind: "unknown", detail: platformMessage(text) }
          : { kind: "later", detail: platformMessage(text) };
      case "retry":
        return { kind: "later", detail: rule.message || platformMessage(text) };
      case "bad":
        return { kind: "failed", error: { kind: "platform", message: rule.message || platformMessage(text) } };
      case "disconnect":
        return { kind: "failed", error: { kind: "disconnected", message: rule.message || platformMessage(text) } };
      case "refresh":
        return { kind: "refresh" };
    }
  }
  const rate = status === 429 || RATE_TEXTS.some((t) => text.includes(t));
  if (rate) {
    if (step.effect === "publish") return { kind: "failed", error: { kind: "rate_limited", status } };
    return { kind: "later", detail: `HTTP ${status}` };
  }
  if (status === 401) return { kind: "refresh" };
  if (!creating && status >= 500) return { kind: "later", detail: `HTTP ${status}` };
  return { kind: "failed", error: { kind: "platform", status, message: platformMessage(text) } };
}

// ------------------------------------------------------------ the object

export class PostaRelay {
  ctx     ;
  env     ;
  storage     ;
  /** This instance; a running plan naming another one was interrupted. */
  instance = randomId();
  /** Plans a run or a take is working on in this instance. Entered
   * synchronously, before any await, so a run and a take of the same plan
   * never interleave. */
  inflight = new Set        ();
  /** Nonces seen by this instance (the storage keeps them across restarts). */
  nonces = new Set        ();
  /** Runs of this instance, one after another (cron, alarm, /v1/run): a
   * second run starts when the one before it has finished, so two runs
   * never read and claim the same plans side by side. Across instances
   * (a restart) the durable claim (`runner`) and `recover` apply. */
          runChain                = Promise.resolve();
          keys      = null;

  constructor(ctx     , env     ) {
    this.ctx = ctx;
    this.env = env;
    this.storage = ctx.storage;
  }

  async alarm()                {
    await this.run();
  }

  async fetch(request         )                    {
    const url = new URL(request.url);
    if (url.pathname === "/internal/run" && request.method === "POST") {
      await this.run();
      return new Response(null, { status: 204 });
    }
    if (request.method !== "POST" || !url.pathname.startsWith("/v1/")) {
      return new Response("Not found", { status: 404 });
    }
    const body = await request.text();
    const nonce = await this.authenticate(request, url.pathname, body);
    if (!nonce) return new Response(null, { status: 401 });
    let payload      = {};
    try {
      payload = body ? JSON.parse(body) : {};
    } catch {
      return this.reply(nonce, { error: "bad json" }, 400);
    }
    let out     ;
    switch (url.pathname) {
      case "/v1/ping":
        out = await this.ping();
        break;
      case "/v1/hold":
        out = await this.hold(payload);
        break;
      case "/v1/take":
        out = await this.take(payload);
        break;
      case "/v1/results":
        out = await this.results();
        break;
      case "/v1/ack":
        out = await this.ack(payload);
        break;
      case "/v1/lease/take":
        out = await this.takeLease(payload);
        break;
      case "/v1/run":
        await this.run();
        out = { ok: true };
        break;
      default:
        return new Response("Not found", { status: 404 });
    }
    return this.reply(nonce, out, 200);
  }

  // ---------------------------------------------------------------- keys

          async getKeys()               {
    if (this.keys) return this.keys;
    const auth = await crypto.subtle.importKey(
      "raw",
      b64decode(this.env.POSTA_RELAY_AUTH_KEY),
      { name: "HMAC", hash: "SHA-256" },
      false,
      ["sign", "verify"],
    );
    const data = await crypto.subtle.importKey(
      "raw",
      b64decode(this.env.POSTA_RELAY_DATA_KEY),
      { name: "AES-GCM" },
      false,
      ["encrypt", "decrypt"],
    );
    this.keys = { auth, data };
    return this.keys;
  }

          async seal(value     )               {
    const { data } = await this.getKeys();
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const ct = await crypto.subtle.encrypt(
      { name: "AES-GCM", iv },
      data,
      enc.encode(JSON.stringify(value)),
    );
    return { iv: b64encode(iv), ct: b64encode(new Uint8Array(ct)) };
  }

          async open(sealed     )               {
    const { data } = await this.getKeys();
    const pt = await crypto.subtle.decrypt(
      { name: "AES-GCM", iv: b64decode(sealed.iv) },
      data,
      b64decode(sealed.ct),
    );
    return JSON.parse(dec.decode(pt));
  }

  /** The request's nonce if its signature, time and nonce are good. */
          async authenticate(request         , path        , body        )                         {
    const time = request.headers.get("x-posta-time") || "";
    const nonce = request.headers.get("x-posta-nonce") || "";
    const sig = unhex(request.headers.get("x-posta-signature") || "");
    if (!/^\d{1,12}$/.test(time) || !/^[A-Za-z0-9-]{16,64}$/.test(nonce) || !sig) return null;
    const now = Math.floor(hooks.now() / 1000);
    if (Math.abs(now - Number(time)) > SKEW_SECONDS) return null;
    // Seen here, then in storage (restarts). Entered before any await.
    if (this.nonces.has(nonce)) return null;
    this.nonces.add(nonce);
    const { auth } = await this.getKeys();
    const msg = `${request.method}\n${path}\n${await sha256hex(body)}\n${time}\n${nonce}`;
    const ok = await crypto.subtle.verify("HMAC", auth, sig, enc.encode(msg));
    if (!ok) return null;
    if (await this.storage.get(`nonce:${nonce}`)) return null;
    await this.storage.put(`nonce:${nonce}`, (now + NONCE_TTL_SECONDS) * 1000);
    return nonce;
  }

          async reply(nonce        , value     , status        )                    {
    const body = JSON.stringify(value);
    const { auth } = await this.getKeys();
    const mac = await crypto.subtle.sign(
      "HMAC",
      auth,
      enc.encode(`reply\n${nonce}\n${await sha256hex(body)}`),
    );
    return new Response(body, {
      status,
      headers: { "content-type": "application/json", "x-posta-reply": hex(mac) },
    });
  }

  // ------------------------------------------------------------ endpoints

          async plans()                 {
    const m = await this.storage.list({ prefix: "plan:" });
    return [...m.values()];
  }

  async ping()               {
    const meta = (await this.storage.get("meta")) || {};
    const counts      = { held: 0, running: 0, waiting: 0, finished: 0 };
    let nextAt                = null;
    for (const r of await this.plans()) {
      if (FINISHED.includes(r.state)) counts.finished++;
      else counts[r.state] = (counts[r.state] || 0) + 1;
      if (!FINISHED.includes(r.state) && (nextAt === null || r.nextAt < nextAt)) nextAt = r.nextAt;
    }
    const leases = (await this.storage.list({ prefix: "lease:" })).size;
    return {
      version: VERSION,
      now: iso(hooks.now()),
      lastRun: meta.lastRun ? iso(meta.lastRun) : null,
      nextAt: nextAt === null ? null : iso(nextAt),
      ...counts,
      leases,
      usage: { day: meta.day || null, runs: meta.runs || 0, subrequests: meta.subrequests || 0 },
    };
  }

  async hold(p     )               {
    const plan = p && p.plan;
    const problem = checkPlan(plan);
    if (problem) return { result: "refused", reason: problem };
    const id = plan.planId;
    if (this.inflight.has(id)) return { result: "refused", reason: "started" };
    this.inflight.add(id);
    try {
      if (await this.storage.get(`gone:${id}`)) return { result: "refused", reason: "taken back" };
      const hash = await sha256hex(JSON.stringify(plan));
      const old = await this.storage.get(`plan:${id}`);
      if (old) {
        if (old.hash === hash) return { result: "held" };
        if (old.state !== "held") return { result: "refused", reason: "started" };
      }
      if (p.lease) {
        const r = await this.giveLease(p.lease, id);
        if (r) return { result: "refused", reason: r };
      }
      const now = hooks.now();
      await this.storage.put(`plan:${id}`, {
        id,
        channelId: plan.channelId,
        state: "held",
        hash,
        nextAt: Date.parse(plan.publishAt),
        sentCreating: false,
        runner: null,
        heldAt: now,
        sealed: await this.seal({
          plan,
          prog: { seg: 0, step: 0, stepState: null, vars: [], results: [], tries: 0, segStart: null },
        }),
      });
      await this.setAlarm();
      return { result: "held" };
    } finally {
      this.inflight.delete(id);
    }
  }

  /** Stores the lease a hold brings; `holding` is the plan being held (the
   * caller has it in `inflight`). */
          async giveLease(l     , holding        )                         {
    if (!l || typeof l.channelId !== "string" || typeof l.gen !== "number" || !l.tokens) {
      return "bad lease";
    }
    const key = `lease:${l.channelId}`;
    // The lease lock, taken before any await (as `takeLease`): a run checks
    // it before it claims a plan, so no run reads this channel's tokens
    // while they are replaced.
    if (this.inflight.has(key)) return "busy";
    this.inflight.add(key);
    try {
      const old = await this.storage.get(key);
      if (old && old.gen > l.gen) return "stale lease";
      if (old && old.gen === l.gen) return old.taken ? "stale lease" : null; // a repeated hold
      for (const r of await this.plans()) {
        if (r.id === holding && r.state === "held") continue;
        if (r.channelId === l.channelId && (r.state === "running" || this.inflight.has(r.id))) {
          return "busy";
        }
      }
      const sealed = await this.seal(l.tokens);
      await this.storage.put(key, { gen: l.gen, refreshed: false, sealed });
      return null;
    } finally {
      this.inflight.delete(key);
    }
  }

  async take(p     )               {
    const out      = {};
    for (const id of (p && p.planIds) || []) {
      if (this.inflight.has(id)) {
        out[id] = "started";
        continue;
      }
      this.inflight.add(id);
      try {
        const r = await this.storage.get(`plan:${id}`);
        if (!r) {
          // A hold of this id that is still on its way is refused.
          await this.storage.put(`gone:${id}`, hooks.now() + GONE_TTL_MS);
          out[id] = "unknown_post";
        } else if (FINISHED.includes(r.state)) out[id] = "finished";
        else if (r.state === "held" || (r.state === "waiting" && !r.sentCreating)) {
          await this.storage.put(`gone:${id}`, hooks.now() + GONE_TTL_MS);
          await this.storage.delete(`plan:${id}`);
          out[id] = "returned";
        } else out[id] = "started";
      } finally {
        this.inflight.delete(id);
      }
    }
    await this.setAlarm();
    return { results: out };
  }

  async results()               {
    const plans        = [];
    const states      = {};
    for (const r of await this.plans()) {
      states[r.id] = r.state;
      if (!FINISHED.includes(r.state)) continue;
      const { prog } = await this.open(r.sealed);
      plans.push({ planId: r.id, state: r.state, segments: prog.results });
    }
    const leases        = [];
    const m = await this.storage.list({ prefix: "lease:" });
    for (const [k, l] of m) {
      if (l.refreshed && !l.taken) leases.push({ channelId: k.slice(6), gen: l.gen, tokens: await this.open(l.sealed) });
    }
    return { plans, states, leases };
  }

  async ack(p     )               {
    let n = 0;
    for (const id of (p && p.planIds) || []) {
      const r = await this.storage.get(`plan:${id}`);
      if (r && FINISHED.includes(r.state)) {
        await this.storage.delete(`plan:${id}`);
        n++;
      }
    }
    for (const l of (p && p.leases) || []) {
      const key = `lease:${l.channelId}`;
      const cur = await this.storage.get(key);
      if (cur && cur.gen === l.gen && cur.refreshed && !cur.taken) {
        cur.refreshed = false;
        await this.storage.put(key, cur);
      }
    }
    // Leases the desktop has taken back and saved: forgotten here.
    for (const l of (p && p.takenLeases) || []) {
      const key = `lease:${l.channelId}`;
      const cur = await this.storage.get(key);
      if (cur && cur.gen === l.gen && cur.taken) await this.storage.delete(key);
    }
    return { acknowledged: n };
  }

  /** Gives the lease back to the desktop (refused while a plan of the
   * channel is running). The lease is marked taken, never used again, and
   * kept until the desktop acknowledges it (`takenLeases` in /v1/ack), so a
   * reply lost on the way is answered again with the same tokens. */
  async takeLease(p     )               {
    const ch = p && p.channelId;
    const key = `lease:${ch}`;
    const lockId = `lease:${ch}`;
    // The lock is taken before any await, then running plans are looked
    // for: a run checks this lock before it claims a plan of the channel,
    // so either the run sees the lock and leaves the plan for later, or
    // this sees the run's plan in `inflight` and answers busy. (Taking the
    // lock only after the look-up left a window in which a run could start
    // refreshing with the tokens being handed back.)
    if (this.inflight.has(lockId)) return { result: "busy" };
    this.inflight.add(lockId);
    try {
      for (const r of await this.plans()) {
        if (r.channelId === ch && (r.state === "running" || this.inflight.has(r.id))) {
          return { result: "busy" };
        }
      }
      const l = await this.storage.get(key);
      if (!l) return { result: "none" };
      const tokens = await this.open(l.sealed);
      if (!l.taken) {
        l.taken = true;
        await this.storage.put(key, l);
      }
      return { result: "returned", gen: l.gen, tokens };
    } finally {
      this.inflight.delete(lockId);
    }
  }

  // ------------------------------------------------------------------ runs

          async setAlarm()                {
    if (!this.storage.setAlarm) return;
    let next                = null;
    for (const r of await this.plans()) {
      if (!FINISHED.includes(r.state) && r.state !== "running") {
        if (next === null || r.nextAt < next) next = r.nextAt;
      }
    }
    if (next !== null) await this.storage.setAlarm(Math.max(next, hooks.now() + 1000));
  }

  /** One run: due plans are executed (each by one run only), plans left
   * running by an instance that is gone are recovered. Runs of this
   * instance go one after another. */
  run()                {
    const next = this.runChain.then(() => this.runOnce());
    this.runChain = next.catch(() => {});
    return next;
  }

          async runOnce()                {
    const budget = { left: RUN_BUDGET, used: 0 };
    const now = hooks.now();
    const records = (await this.plans()).sort((a, b) => a.nextAt - b.nextAt);
    for (const r of records) {
      if (budget.left <= 0) break;
      if (FINISHED.includes(r.state) || this.inflight.has(r.id)) continue;
      if (r.state === "running") {
        await this.recover(r.id);
        continue;
      }
      if (r.nextAt > now) continue;
      // The channel's sign-in is being handed back or replaced: later.
      // Checked and claimed with no await in between (see `takeLease`).
      if (this.inflight.has(`lease:${r.channelId}`)) continue;
      this.inflight.add(r.id);
      try {
        await this.execute(r.id, budget);
      } finally {
        this.inflight.delete(r.id);
      }
    }
    // Old tombstones and nonces.
    for (const [k, exp] of await this.storage.list({ prefix: "gone:" })) {
      if (exp < now) await this.storage.delete(k);
    }
    const nonces = await this.storage.list({ prefix: "nonce:" });
    for (const [k, exp] of nonces) {
      if (exp < now) {
        await this.storage.delete(k);
        this.nonces.delete(k.slice(6));
      }
    }
    const meta = (await this.storage.get("meta")) || {};
    const day = iso(now).slice(0, 10);
    if (meta.day !== day) {
      meta.day = day;
      meta.runs = 0;
      meta.subrequests = 0;
    }
    meta.lastRun = now;
    meta.runs = (meta.runs || 0) + 1;
    meta.subrequests = (meta.subrequests || 0) + budget.used;
    await this.storage.put("meta", meta);
    await this.setAlarm();
  }

  /** A plan left `running` by an instance that is gone (or a run that
   * threw): a creating step that may have gone out is unknown; otherwise
   * it waits for the next run. */
          async recover(id        )                {
    if (this.inflight.has(id)) return;
    this.inflight.add(id);
    try {
      const r = await this.storage.get(`plan:${id}`);
      if (!r || r.state !== "running") return;
      const s = await this.open(r.sealed);
      const { plan, prog } = s;
      const step = plan.segments[prog.seg] && plan.segments[prog.seg].steps[prog.step];
      if (prog.stepState === "sending" && step && step.effect !== "safe") {
        this.finishSegments(plan, prog, "unknown", {
          kind: "unknown",
          detail: "the relay stopped while this post was being sent",
        });
        r.state = "unknown";
      } else {
        prog.stepState = null;
        r.state = "waiting";
        r.nextAt = hooks.now();
      }
      r.runner = null;
      r.sealed = await this.seal(s);
      await this.storage.put(`plan:${id}`, r);
    } finally {
      this.inflight.delete(id);
    }
  }

          finishSegments(plan     , prog     , state        , error     )       {
    const at = iso(hooks.now());
    for (let i = prog.seg; i < plan.segments.length; i++) {
      prog.results.push({
        postId: plan.segments[i].postId,
        state: i === prog.seg ? state : state === "late" ? "late" : "not_sent",
        error: i === prog.seg ? error : undefined,
        at,
      });
    }
    prog.seg = plan.segments.length;
  }

  /** Runs a plan from where it stands. The caller holds it in `inflight`. */
          async execute(id        , budget     )                {
    const key = `plan:${id}`;
    const r = await this.storage.get(key);
    if (!r || (r.state !== "held" && r.state !== "waiting")) return;
    const s = await this.open(r.sealed);
    const { plan, prog } = s;
    const now = hooks.now();
    const save = async (state        ) => {
      r.state = state;
      r.sealed = await this.seal(s);
      await this.storage.put(key, r);
    };
    // Late: nothing creating has gone out for this post and its time is
    // further back than the late window.
    const window = Date.parse(plan.lateUntil) - Date.parse(plan.publishAt);
    const due = prog.seg === 0 ? Date.parse(plan.publishAt) : prog.segStart;
    if (prog.step === 0 && due !== null && now > due + window) {
      this.finishSegments(plan, prog, "late", { kind: "late" });
      r.runner = null;
      await save(prog.results.some((x     ) => x.state === "published") ? "failed" : "late");
      return;
    }
    // Claimed: written before the first request (the output gate holds
    // the request until this write is confirmed).
    r.runner = this.instance;
    await save("running");

    const scope      = { secrets: plan.secrets || {}, vars: {}, segVars: prog.vars, postId: "" };
    let lease      = null;
    if (plan.auth && plan.auth.kind === "lease") {
      lease = await this.storage.get(`lease:${plan.channelId}`);
      if (!lease || lease.taken) {
        this.finishSegments(plan, prog, "failed", { kind: "lease_back" });
        r.runner = null;
        await save("failed");
        return;
      }
      const tokens = await this.open(lease.sealed);
      scope.accessToken = tokens.accessToken;
      scope.refreshToken = tokens.refreshToken;
      if (!tokens.expiresAt || tokens.expiresAt * 1000 - now < LEASE_MARGIN_SECONDS * 1000) {
        const v = await this.refresh(plan, lease, scope, budget);
        if (v) return this.stop(r, s, v, save);
      }
    } else {
      scope.accessToken = scope.secrets.accessToken;
    }

    while (prog.seg < plan.segments.length) {
      const seg = plan.segments[prog.seg];
      scope.postId = seg.postId;
      scope.vars = prog.vars[prog.seg] || (prog.vars[prog.seg] = {});
      if (prog.seg > 0 && prog.step === 0) {
        const start = prog.segStart;
        if (start !== null && start > hooks.now()) {
          r.runner = null;
          r.nextAt = start;
          await save("waiting");
          return;
        }
      }
      let segmentDone = false;
      while (!segmentDone && prog.step < seg.steps.length) {
        if (budget.left <= 0) {
          r.runner = null;
          r.nextAt = hooks.now();
          await save("waiting");
          return;
        }
        const step = seg.steps[prog.step];
        let built     ;
        try {
          built = await buildRequest(step.request, scope, plan, this.env);
        } catch (e     ) {
          return this.stop(r, s, { kind: "failed", error: { kind: "template", message: String(e.message || e) } }, save);
        }
        const creating = step.effect !== "safe";
        prog.stepState = "sending";
        if (creating) r.sentCreating = true;
        await save("running");
        let verdict          = { kind: "ok" };
        let answer      = null;
        let status = 0;
        let refreshed = false;
        for (let attempt = 0; ; attempt++) {
          const got = await this.send(built, budget);
          if (got.thrown) {
            verdict = step.optional
              ? { kind: "ok" }
              : creating
                ? { kind: "unknown", detail: got.thrown }
                : { kind: "later", detail: got.thrown };
            status = 0;
            answer = null;
            if (step.optional) status = -1;
            break;
          }
          status = got.status;
          verdict = classify(step, status, got.text);
          if (verdict.kind === "refresh") {
            if (lease && !refreshed && !creating) {
              refreshed = true;
              const v = await this.refresh(plan, lease, scope, budget);
              if (v) return this.stop(r, s, v, save);
              built = await buildRequest(step.request, scope, plan, this.env);
              continue;
            }
            if (lease && !refreshed && creating && status === 401) {
              // A 401 is a refusal: nothing was created.
              refreshed = true;
              const v = await this.refresh(plan, lease, scope, budget);
              if (v) return this.stop(r, s, v, save);
              built = await buildRequest(step.request, scope, plan, this.env);
              continue;
            }
            verdict = { kind: "failed", error: { kind: "disconnected", message: platformMessage(got.text) } };
          }
          if (verdict.kind === "ok") {
            try {
              answer = got.text ? JSON.parse(got.text) : null;
            } catch {
              answer = undefined;
            }
            if (step.poll && !step.optional) {
              const p = step.poll;
              const until = matches(answer, p.until);
              const fail = p.failIf && matches(answer, p.failIf);
              if (fail) {
                verdict = { kind: "failed", error: { kind: "platform", message: `status ${JSON.stringify(pointer(answer, p.failIf.pointer))}` } };
                break;
              }
              if (!until) {
                if (attempt + 1 >= Math.min(p.attempts, 10) || budget.left <= 0) {
                  const earlier = seg.steps.slice(0, prog.step).some((x     ) => x.effect !== "safe");
                  verdict = earlier || creating
                    ? { kind: "unknown", detail: "the platform did not finish in time" }
                    : { kind: "failed", error: { kind: "platform", message: "the platform did not finish in time" } };
                  break;
                }
                await hooks.sleep(Math.min(p.waitSeconds, 30) * 1000);
                continue;
              }
            }
          }
          break;
        }
        if (step.optional && verdict.kind !== "ok") verdict = { kind: "ok" };
        if (verdict.kind !== "ok") return this.stop(r, s, verdict, save);
        const isOk = status >= 200 && status < 300;
        // Values the step names. A creating step that succeeded without
        // them is unknown (the post may be live, its id unknown).
        if (status !== -1 && (isOk || !step.optional)) {
          for (const [name, p] of Object.entries(step.extract || {})) {
            const v = answer === undefined || answer === null ? undefined : pointer(answer, p          );
            if (v === undefined || v === null) {
              if (step.optional) continue;
              if (creating) {
                return this.stop(r, s, { kind: "unknown", detail: `the answer had no ${name}` }, save);
              }
              return this.stop(r, s, { kind: "failed", error: { kind: "unexpected", message: `the answer had no ${name}` } }, save);
            }
            scope.vars[name] = v;
          }
        }
        prog.stepState = null;
        prog.tries = 0;
        prog.step++;
        if (step.doneIf && status === step.doneIf.status) segmentDone = true;
        await save("running");
      }
      // The segment is published.
      let release     ;
      try {
        release = {
          id: fillText(seg.release.id, scope),
          url: fillText(seg.release.url, scope),
          meta: fillJson(seg.release.meta ?? null, scope),
        };
      } catch (e     ) {
        return this.stop(r, s, { kind: "unknown", detail: `no release: ${e.message || e}` }, save);
      }
      const at = hooks.now();
      prog.results.push({ postId: seg.postId, state: "published", release, at: iso(at) });
      prog.seg++;
      prog.step = 0;
      const next = plan.segments[prog.seg];
      prog.segStart = next ? at + next.delayMinutes * 60_000 : null;
      await save("running");
    }
    r.runner = null;
    await save("done");
  }

          async stop(r     , s     , v         , save                                  )                {
    const { plan, prog } = s;
    r.runner = null;
    if (v.kind === "later") {
      prog.tries = (prog.tries || 0) + 1;
      prog.stepState = null;
      if (prog.tries < MAX_TRIES) {
        r.nextAt = hooks.now() + RETRY_LATER_MS;
        await save("waiting");
        return;
      }
      this.finishSegments(plan, prog, "failed", { kind: "gave_up", detail: v.detail });
      await save("failed");
      return;
    }
    if (v.kind === "unknown") {
      this.finishSegments(plan, prog, "unknown", { kind: "unknown", detail: scrub(v.detail) });
      await save("unknown");
      return;
    }
    const error = v.kind === "failed" ? v.error : { kind: "platform", message: "refused" };
    if (error.message) error.message = scrub(error.message);
    this.finishSegments(plan, prog, "failed", error);
    await save("failed");
  }

          async send(built     , budget     )               {
    budget.left--;
    budget.used++;
    if (built.init.method === "NOOP") return { status: 200, text: "{}" };
    const ctl = new AbortController();
    const timer      = setTimeout(() => ctl.abort(), FETCH_TIMEOUT_MS);
    // Under Node (tests) a request that never answers must not keep the
    // process alive; Workers' timers have no `unref`.
    if (timer && typeof timer.unref === "function") timer.unref();
    try {
      const resp = await hooks.fetch(built.url, { ...built.init, signal: ctl.signal, redirect: "manual" });
      let text = "";
      try {
        text = await resp.text();
      } catch (e     ) {
        if (resp.status >= 200 && resp.status < 300) return { thrown: `unreadable answer: ${e.message || e}` };
      }
      return { status: resp.status, text };
    } catch (e     ) {
      return { thrown: String((e && e.message) || e) };
    } finally {
      clearTimeout(timer);
    }
  }

  /** Refreshes the lease's tokens; a verdict to stop with, or null. */
          async refresh(plan     , lease     , scope     , budget     )                          {
    const auth = plan.auth;
    const built = await buildRequest(auth.refresh, scope, plan, this.env);
    const got = await this.send(built, budget);
    if (got.thrown || got.status >= 500 || got.status === 429) {
      return { kind: "later", detail: got.thrown || `HTTP ${got.status}` };
    }
    if (got.status < 200 || got.status >= 300) {
      return { kind: "failed", error: { kind: "disconnected", message: platformMessage(got.text) } };
    }
    let v     ;
    try {
      v = JSON.parse(got.text);
    } catch {
      return { kind: "failed", error: { kind: "disconnected", message: "the token answer was not JSON" } };
    }
    const access = pointer(v, auth.map.accessToken);
    if (typeof access !== "string") {
      return { kind: "failed", error: { kind: "disconnected", message: "the platform did not return an access token" } };
    }
    const refresh = pointer(v, auth.map.refreshToken);
    const exp = Number(pointer(v, auth.map.expiresIn));
    const tokens = {
      accessToken: access,
      refreshToken: typeof refresh === "string" ? refresh : scope.refreshToken,
      expiresAt: Number.isFinite(exp) ? Math.floor(hooks.now() / 1000) + exp : null,
    };
    scope.accessToken = tokens.accessToken;
    scope.refreshToken = tokens.refreshToken;
    // Saved at once: the old refresh token may already be retired.
    // Sealed first, then read and written with nothing but storage in
    // between (the lease lock and `inflight` already keep takes out).
    const key = `lease:${plan.channelId}`;
    const sealed = await this.seal(tokens);
    const cur = (await this.storage.get(key)) || lease;
    cur.refreshed = true;
    cur.sealed = sealed;
    await this.storage.put(key, cur);
    return null;
  }
}

function matches(answer     , m     )          {
  if (!m) return false;
  const v = pointer(answer, m.pointer);
  return (m.in || []).some((x     ) => JSON.stringify(x) === JSON.stringify(v));
}

/** Why a plan can't be held, or null. */
export function checkPlan(plan     )                {
  if (!plan || typeof plan !== "object") return "no plan";
  if (plan.v !== VERSION) return `plan version ${plan.v} is not ${VERSION}`;
  if (typeof plan.planId !== "string" || !plan.planId) return "no planId";
  if (typeof plan.channelId !== "string") return "no channelId";
  if (!Number.isFinite(Date.parse(plan.publishAt)) || !Number.isFinite(Date.parse(plan.lateUntil))) {
    return "bad times";
  }
  if (!Array.isArray(plan.segments) || plan.segments.length === 0) return "no posts";
  for (const seg of plan.segments) {
    if (!Array.isArray(seg.steps) || seg.steps.length === 0) return "a post without steps";
    for (const st of seg.steps) {
      if (!["safe", "publish", "publish_dedup"].includes(st.effect)) return "bad effect";
      if (st.optional && st.effect !== "safe") return "only safe steps may be optional";
      if (!st.request || typeof st.request.url !== "string") return "bad request";
      if (st.request.method !== "NOOP" && !/^https:\/\//.test(st.request.url) && !/^http:\/\/127\.0\.0\.1[:/]/.test(st.request.url)) {
        return "requests must use https";
      }
    }
  }
  if (plan.auth && plan.auth.kind === "lease" && !plan.auth.refresh) return "a lease needs a refresh request";
  return null;
}
