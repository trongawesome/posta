// Generated from worker.ts by build.mjs. Do not edit.
// Posta Relay: a Cloudflare Worker that holds scheduled posts and publishes
// them at their time while Posta isn't running. It interprets "plans" the
// Posta core compiles (crates/posta-core/src/relay/plan.rs); it knows
// nothing about any platform. The rules are in docs/CONTRACT.md, "Posta
// Relay". No dependencies. Built to worker.js by build.mjs (type stripping
// only) and embedded in Posta.
//
// Licence: AGPL-3.0-only, as the rest of Posta.

export const VERSION = 4;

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
/** A request whose body is a file from the bucket (a video of up to 64 MB
 * pushed to TikTok, or one chunk of a larger one) gets longer; a run may
 * last 15 minutes. */
const MEDIA_FETCH_TIMEOUT_MS = 300_000;
/** Bytes one run pushes in chunks (version 4): no more than a version 3
 * run pushes in its one PUT. At least one chunk goes in every run; the
 * rest goes at the next run, at once. */
export const RUN_UPLOAD_BYTES = 64_000_000;
const FINISHED = ["done", "failed", "unknown", "late"];
/** A media link the relay mints is valid this long (ms). Platforms that
 * fetch media (Instagram, Threads) do so while a container is processed,
 * which a plan waits for over at most about half an hour. */
export const MEDIA_LINK_TTL_MS = 3600_000;
/** Bucket objects the relay may serve or delete (the desktop uploads a
 * plan's media under `posta/relay/<planId>/`). */
const MEDIA_PREFIX = "posta/relay/";
/** Polling over several runs: at most this many runs, at least this far
 * apart (seconds). */
const MAX_POLL_RUNS = 30;
const MIN_RUN_WAIT_SECONDS = 60;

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
    if ((request.method === "GET" || request.method === "HEAD") && url.pathname.startsWith("/m/")) {
      return serveMedia(request, env);
    }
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

// ------------------------------------------------------------ media links
//
// Platforms that fetch media from a web address (Instagram, Threads) get a
// link to this Worker, minted when the step is sent:
//   <relay>/m/<base64url(key)>/<file name>?e=<expiry, Unix seconds>&s=<hex HMAC>
// The HMAC is over "media\n<key>\n<expiry>" with the relay's auth key (the
// "media" prefix keeps it apart from request and reply signatures). The
// Worker checks it and the expiry itself and streams the object from the
// bound R2 bucket; nothing else is served, and every refusal is the same
// plain 404. No bucket credentials are needed or stored.

function b64url(text        )         {
  return b64encode(enc.encode(text)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function unb64url(s        )                {
  try {
    const std = s.replace(/-/g, "+").replace(/_/g, "/");
    return dec.decode(b64decode(std + "=".repeat((4 - (std.length % 4)) % 4)));
  } catch {
    return null;
  }
}

async function mediaKeyOf(env     )               {
  return crypto.subtle.importKey(
    "raw",
    b64decode(env.POSTA_RELAY_AUTH_KEY),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign", "verify"],
  );
}

/** A link to `key` valid until `expires` (Unix seconds). */
export async function mediaLink(env     , base        , key        , expires        )                  {
  const k = await mediaKeyOf(env);
  const sig = await crypto.subtle.sign("HMAC", k, enc.encode(`media\n${key}\n${expires}`));
  const name = key.split("/").pop() || "media";
  return `${base.replace(/\/+$/, "")}/m/${b64url(key)}/${encodeURIComponent(name)}?e=${expires}&s=${hex(sig)}`;
}

/** A single `bytes=` range: an R2 range, or "bad" when it can't be read. */
export function parseRange(h               )      {
  if (!h) return null;
  const m = /^bytes=(\d*)-(\d*)$/.exec(h.trim());
  if (!m || (m[1] === "" && m[2] === "")) return "bad";
  if (m[1] === "") return { suffix: Number(m[2]) };
  const offset = Number(m[1]);
  if (m[2] === "") return { offset };
  const end = Number(m[2]);
  if (end < offset) return "bad";
  return { offset, length: end - offset + 1 };
}

async function serveMedia(request         , env     )                    {
  const notFound = () => new Response("Not found", { status: 404 });
  if (!env.MEDIA) return notFound();
  const url = new URL(request.url);
  const m = /^\/m\/([A-Za-z0-9_-]{1,700})(?:\/[^/]{0,200})?$/.exec(url.pathname);
  const e = url.searchParams.get("e") || "";
  const sig = unhex(url.searchParams.get("s") || "");
  if (!m || !/^\d{1,12}$/.test(e) || !sig || sig.length !== 32) return notFound();
  const key = unb64url(m[1]);
  if (!key || !key.startsWith(MEDIA_PREFIX) || key.includes("..")) return notFound();
  if (Number(e) * 1000 < hooks.now()) return notFound();
  const ok = await crypto.subtle.verify("HMAC", await mediaKeyOf(env), sig, enc.encode(`media\n${key}\n${e}`));
  if (!ok) return notFound();
  const range = parseRange(request.headers.get("range"));
  if (range === "bad") return new Response(null, { status: 416 });
  let obj     ;
  try {
    obj =
      request.method === "HEAD"
        ? await env.MEDIA.head(key)
        : await env.MEDIA.get(key, range ? { range } : undefined);
  } catch {
    // R2 refuses a range past the end (error 10039).
    return new Response(null, { status: 416 });
  }
  if (!obj) return notFound();
  const headers = new Headers({
    "content-type": (obj.httpMetadata && obj.httpMetadata.contentType) || "application/octet-stream",
    "accept-ranges": "bytes",
    "cache-control": "private, no-store",
    "x-content-type-options": "nosniff",
  });
  if (obj.httpEtag) headers.set("etag", obj.httpEtag);
  if (request.method === "HEAD") {
    headers.set("content-length", String(obj.size));
    return new Response(null, { status: 200, headers });
  }
  if (range) {
    const size = obj.size;
    const start = range.suffix !== undefined ? Math.max(0, size - range.suffix) : range.offset;
    const end = range.length !== undefined ? Math.min(size, start + range.length) - 1 : size - 1;
    if (start >= size) return new Response(null, { status: 416, headers: { "content-range": `bytes */${size}` } });
    headers.set("content-range", `bytes ${start}-${end}/${size}`);
    headers.set("content-length", String(end - start + 1));
    return new Response(obj.body, { status: 206, headers });
  }
  headers.set("content-length", String(obj.size));
  return new Response(obj.body, { status: 200, headers });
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
  let m = /^media\.(\d+)\.(url|size|mime|lastByte)$/.exec(name);
  if (m) {
    const i = Number(m[1]);
    if (m[2] === "url") {
      const u = (scope.mediaLinks || [])[i];
      if (typeof u !== "string") throw new TemplateError(`no link for media ${i}`);
      return u;
    }
    if (m[2] === "lastByte") {
      // The last byte's offset, for a Content-Range of the whole file
      // (version 3).
      const size = ((scope.media || [])[i] || {}).size;
      if (!Number.isInteger(size) || size < 1) throw new TemplateError(`no size for media ${i}`);
      return size - 1;
    }
    const item = (scope.media || [])[i];
    if (!item || item[m[2]] === undefined || item[m[2]] === null) throw new TemplateError(`no ${m[2]} for media ${i}`);
    return item[m[2]];
  }
  // One chunk of a chunked upload (version 4): its first and last byte.
  m = /^chunk\.(first|last)$/.exec(name);
  if (m) {
    if (!scope.chunk) throw new TemplateError(`${name} outside a chunked upload`);
    return scope.chunk[m[1]];
  }
  m = /^v\.(.+)$/.exec(name);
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

/** The request a step sends. `range` (one chunk, version 4): only those
 * bytes of a `media` body are read from the bucket and sent. */
async function buildRequest(req     , scope     , plan     , env     , range      )               {
  const url = fillText(req.url, scope);
  // An address taken from an answer (TikTok's upload_url, version 3) is
  // checked once it is known, as plain ones are when the plan is held.
  if (req.method !== "NOOP" && !isSafeUrl(url)) throw new TemplateError("requests must use https");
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
    // Streamed from the bucket to the platform, with its length.
    const obj = await mediaObject(plan, body.index, env, range);
    // An R2 object's `size` is the whole object's, also for a ranged read.
    const size = range ? range.length : obj.size ?? plan.media[body.index].size;
    if (typeof (globalThis       ).FixedLengthStream === "function" && typeof size === "number") {
      const fixed = new (globalThis       ).FixedLengthStream(size);
      obj.body.pipeTo(fixed.writable).catch(() => {});
      init.body = fixed.readable;
    } else {
      init.body = obj.body;
      init.duplex = "half";
    }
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
  return { url, init, streamed: body.kind === "media" };
}

/** https, or the local address tests use. */
function isSafeUrl(url        )          {
  return /^https:\/\//.test(url) || /^http:\/\/127\.0\.0\.1[:/]/.test(url);
}

/** A request address that is exactly one value taken from an earlier
 * answer (`{{v.upload_url}}`, version 3). */
const VAR_URL = /^\{\{v\.[A-Za-z0-9_]+\}\}$/;

async function mediaObject(plan     , index        , env     , range      )               {
  const m = (plan.media || [])[index];
  if (!m) throw new TemplateError(`no media ${index}`);
  if (!env.MEDIA) throw new TemplateError("no media bucket is bound to the relay");
  const obj = await env.MEDIA.get(m.key, range ? { range } : undefined);
  if (!obj) throw new TemplateError(`media ${m.key} is not in the bucket`);
  return obj;
}

/** The byte ranges `[first, end)` of a chunked upload (version 4): `count`
 * chunks of `chunkSize` bytes, the last one carrying the rest of the file.
 * TikTok's media transfer guide: "The value of total_chunk_count should be
 * equal to video_size divided by chunk_size, rounded down to the nearest
 * integer", and the final chunk "can be greater than chunk_size ... to
 * accommodate any trailing bytes". `null` when the numbers don't agree. */
export function chunkRanges(size     , chunkSize     , count     )                                 {
  for (const n of [size, chunkSize, count]) if (!Number.isSafeInteger(n) || n < 1) return null;
  if (Math.floor(size / chunkSize) !== count) return null;
  const out                          = [];
  for (let k = 0; k < count; k++) out.push([k * chunkSize, k === count - 1 ? size : (k + 1) * chunkSize]);
  return out;
}

// ------------------------------------------------------------ classifying

              
                  
                                       
                                  
                                     
                       
                                                                     
                
                                       

/** An `upload` step (version 3): a file pushed to an upload that a
 * creating step opened earlier in the segment (TikTok's `upload_url`). It
 * creates nothing by itself and is tied to that step's id, so sending it
 * again can't make a second post. A refusal of the first send fails the
 * post (the upload never completed, so nothing is published); a refusal of
 * a send made again (after a crash or a 5xx) may only mean the earlier one
 * arrived, so the platform's status settles it. `null` status: no answer. */
export function classifyUpload(step     , status               , text        , resent         )          {
  if (status === null) return { kind: "later", detail: text };
  if ((status >= 200 && status < 300) || (step.accept || []).includes(status)) return { kind: "ok" };
  if (status === 401) return { kind: "refresh" };
  if (status === 429 || status >= 500) return { kind: "later", detail: `HTTP ${status}` };
  if (resent) return { kind: "settle", detail: `HTTP ${status}` };
  const why      = {
    403: "the upload address expired before the file was sent",
    416: "the upload did not match what the platform expected",
  };
  return {
    kind: "failed",
    error: { kind: "platform", status, message: why[status] || `the upload was refused (HTTP ${status}): ${platformMessage(text)}` },
  };
}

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
        // Bucket keys (paths under the plan id, not secret), deleted when
        // the plan is final or taken back.
        media: (plan.media || []).map((m     ) => m.key),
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
          // Held, or between runs before anything people see was sent
          // (uploads, containers, polling): it comes back.
          await this.storage.put(`gone:${id}`, hooks.now() + GONE_TTL_MS);
          await this.storage.delete(`plan:${id}`);
          await this.dropMedia(r, null);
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
        // Also a plan waiting on the platform after something creating
        // was sent (a TikTok video being processed): it still needs the
        // sign-in to learn how it ended.
        if (
          r.channelId === ch &&
          (r.state === "running" || this.inflight.has(r.id) || (r.state === "waiting" && r.midway))
        ) {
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
    // Media of finished plans leave the bucket (the desktop deletes them
    // too when the results come home; deleting twice is harmless).
    for (const r of await this.plans()) {
      if (FINISHED.includes(r.state) && (r.media || []).length && !r.mediaDropped && budget.left > 0) {
        if (await this.dropMedia(r, budget)) {
          // Read again: an ack may have removed the record meanwhile.
          const cur = await this.storage.get(`plan:${r.id}`);
          if (cur) {
            cur.mediaDropped = true;
            await this.storage.put(`plan:${r.id}`, cur);
          }
        }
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
      if (prog.stepState === "sending" && step && step.effect === "upload") {
        // An upload cut off: sent again to the same upload address (it
        // can't become a second post); a refusal then is settled by the
        // platform's status.
        prog.stepState = null;
        prog.resent = true;
        r.state = "waiting";
        r.nextAt = hooks.now();
      } else if (prog.stepState === "sending" && step && step.effect !== "safe") {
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

  /** Deletes the plan's objects from the bound bucket (one subrequest).
   * True when they are gone or there is nothing to do. */
          async dropMedia(r     , budget     )                   {
    const keys = (r.media || []).filter((k     ) => typeof k === "string" && k.startsWith(MEDIA_PREFIX));
    if (!keys.length || !this.env.MEDIA) return true;
    if (budget) {
      budget.left--;
      budget.used++;
    }
    try {
      await this.env.MEDIA.delete(keys);
      return true;
    } catch {
      return false;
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
      // A post halfway: a creating step of it was sent and it is not
      // finished (a TikTok video sent, its status not yet known).
      const seg = plan.segments[prog.seg];
      r.midway = !!seg && seg.steps.slice(0, prog.step).some((x     ) => x.effect !== "safe");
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

    const scope      = { secrets: plan.secrets || {}, vars: {}, segVars: prog.vars, postId: "", media: plan.media || [] };
    // Fresh links for this run: a link made earlier (or on the desktop)
    // may have run out.
    if (plan.mediaBase && scope.media.length) {
      const exp = Math.floor((hooks.now() + MEDIA_LINK_TTL_MS) / 1000);
      scope.mediaLinks = [];
      for (const m of scope.media) scope.mediaLinks.push(await mediaLink(this.env, plan.mediaBase, m.key, exp));
    }
    let lease      = null;
    if (plan.auth && plan.auth.kind === "lease") {
      lease = await this.storage.get(`lease:${plan.channelId}`);
      if (!lease || lease.taken) {
        r.runner = null;
        if (r.midway) {
          // Halfway (a TikTok video sent, its status not yet known): it
          // must not come back to be sent again from the computer.
          this.finishSegments(plan, prog, "unknown", { kind: "unknown", detail: "the sign-in was taken back while the platform was still working on this post" });
          await save("unknown");
          return;
        }
        this.finishSegments(plan, prog, "failed", { kind: "lease_back" });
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
        if (step.effect === "upload" && step.chunks) {
          // A file in chunks (version 4), each chunk's outcome kept.
          const out = await this.sendChunks(r, s, step, scope, budget, lease, save);
          if (out === "stopped") return;
          // "next": every chunk was taken; "settle": unclear whether the
          // final chunk arrived, so the status (polled) settles it.
          prog.stepState = null;
          prog.tries = 0;
          prog.pollRuns = 0;
          prog.resent = false;
          prog.probe = false;
          prog.chunk = 0;
          prog.step++;
          await save("running");
          continue;
        }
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
        // Taken before the request: an upload address its answer brings is
        // counted from no later than this (TikTok's lasts an hour).
        const sentAt = hooks.now();
        let verdict          = { kind: "ok" };
        let answer      = null;
        let status = 0;
        let refreshed = false;
        for (let attempt = 0; ; attempt++) {
          const got = await this.send(built, budget);
          if (step.effect === "upload") {
            // No answer, a 5xx, a 429: sent again at the next run (see
            // `classifyUpload`).
            status = got.thrown ? 0 : got.status;
            verdict = classifyUpload(step, got.thrown ? null : got.status, got.thrown || got.text, !!prog.resent);
            if (verdict.kind === "refresh") {
              if (lease && !refreshed) {
                refreshed = true;
                const v = await this.refresh(plan, lease, scope, budget);
                if (v) return this.stop(r, s, v, save);
                built = await buildRequest(step.request, scope, plan, this.env);
                continue;
              }
              verdict = { kind: "failed", error: { kind: "disconnected", message: platformMessage(got.text || "") } };
            }
            answer = null;
            break;
          }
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
                // The platform says it failed: nothing was published.
                const why = p.failDetail ? pointer(answer, p.failDetail) : undefined;
                const message = `status ${JSON.stringify(pointer(answer, p.failIf.pointer))}${typeof why === "string" && why ? ` (${why})` : ""}`;
                verdict = { kind: "failed", error: { kind: "platform", message, final: true } };
                break;
              }
              if (!until) {
                if (attempt + 1 >= Math.min(p.attempts, 10) || budget.left <= 0) {
                  // Polling over several runs: the step is asked again at
                  // a later run (its state is stored; nothing is held
                  // between runs), up to `runs` runs in all.
                  const runs = Math.min(p.runs || 1, MAX_POLL_RUNS);
                  const done = (prog.pollRuns || 0) + 1;
                  if (done < runs && !creating) {
                    prog.pollRuns = done;
                    prog.stepState = null;
                    r.runner = null;
                    r.nextAt = hooks.now() + Math.max(p.runWaitSeconds || 0, MIN_RUN_WAIT_SECONDS) * 1000;
                    await save("waiting");
                    return;
                  }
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
        if (step.effect === "upload" && verdict.kind === "later") {
          if ((prog.tries || 0) + 1 < MAX_TRIES) {
            prog.resent = true;
            return this.stop(r, s, verdict, save);
          }
          // Out of tries: the bytes may have arrived all the same.
          verdict = { kind: "settle", detail: verdict.detail };
        }
        if (verdict.kind === "settle") {
          // Unclear whether the upload completed: the next step (the
          // platform's status, polled) settles it. Nothing is sent again.
          prog.stepState = null;
          prog.tries = 0;
          prog.pollRuns = 0;
          prog.resent = false;
          prog.step++;
          await save("running");
          continue;
        }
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
        prog.pollRuns = 0;
        prog.resent = false;
        if (step.effect === "publish" || step.effect === "publish_dedup") prog.openedAt = sentAt;
        prog.step++;
        if (step.doneIf && status === step.doneIf.status) segmentDone = true;
        await save("running");
      }
      // The segment is published.
      let release     ;
      try {
        let url        ;
        try {
          url = fillText(seg.release.url, scope);
        } catch (e) {
          // An optional look-up of the address found nothing.
          if (typeof seg.release.urlFallback !== "string") throw e;
          url = fillText(seg.release.urlFallback, scope);
        }
        release = {
          id: fillText(seg.release.id, scope),
          url,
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

  /** A chunked `upload` (version 4): the file's chunks in order, each one
   * PUT of a range read from the bucket, the next chunk's number written
   * after each one is taken, so a crash or a later run goes on from there
   * and the step that opened the upload is never sent again.
   *
   * The platform publishes only once the final chunk is in (TikTok's media
   * transfer guide: 201 "All parts are uploaded. TikTok will start the
   * posting process"), so until the final chunk has been sent anything that
   * ends the upload ends it with nothing published (failed). A chunk whose
   * answer is unclear (no answer, 5xx, 429) is sent again at a later run,
   * three sends at most (TikTok, 5xx: "You should retry submitting this
   * chunk"). A range the platform already has is refused with 416
   * ("Content-Range does not reflect the actual upload progress"), never
   * taken twice: a 416 on a send made again means the earlier send arrived,
   * and the next chunk goes, which TikTok takes only if it holds exactly
   * the bytes before it (a 416 on a first send fails the post). For the
   * final chunk sent again, a refusal or running out of sends goes to the
   * status step instead: the earlier send may have completed the upload.
   * Chunks start only while the upload address lasts (`withinSeconds` from
   * the opening step, less the time one chunk may take).
   *
   * "next": all chunks taken; "settle": the status step decides; "stopped":
   * the plan was saved as waiting or final. */
          async sendChunks(r     , s     , step     , scope     , budget     , lease     , save                                  )                  {
    const { plan, prog } = s;
    const body = step.request.body || {};
    const ranges = chunkRanges(((plan.media || [])[body.index] || {}).size, step.chunks.size, step.chunks.count);
    const stopWith = async (v         ) => {
      await this.stop(r, s, v, save);
      return "stopped";
    };
    const nothingPublished = (message        ) => stopWith({ kind: "failed", error: { kind: "platform", message: `${message}; nothing was published` } });
    if (!ranges) return nothingPublished("the chunks do not match the file");
    if (typeof prog.openedAt !== "number") prog.openedAt = hooks.now();
    const deadline = prog.openedAt + step.chunks.withinSeconds * 1000;
    let moved = 0;
    let refreshed = false;
    for (;;) {
      const k = prog.chunk || 0;
      if (k >= ranges.length) return "next";
      const last = k === ranges.length - 1;
      // The final chunk went out before and its outcome is unclear.
      const finalMayBeIn = last && !!prog.resent;
      const [first, end] = ranges[k];
      if (hooks.now() + MEDIA_FETCH_TIMEOUT_MS > deadline) {
        if (finalMayBeIn) return "settle";
        return nothingPublished(`the upload address ran out (it lasts ${Math.round(step.chunks.withinSeconds / 60)} minutes) before the whole file was sent`);
      }
      if (budget.left < 2 || (moved > 0 && moved + (end - first) > RUN_UPLOAD_BYTES)) {
        // The rest at the next run, at once (the alarm).
        prog.stepState = null;
        r.runner = null;
        r.nextAt = hooks.now();
        await save("waiting");
        return "stopped";
      }
      // The ranged read from the bucket is a subrequest too.
      budget.left--;
      budget.used++;
      let built     ;
      scope.chunk = { first, last: end - 1 };
      try {
        built = await buildRequest(step.request, scope, plan, this.env, { offset: first, length: end - first });
      } catch (e     ) {
        if (finalMayBeIn) return "settle";
        return stopWith({ kind: "failed", error: { kind: "template", message: `${e.message || e}; nothing was published` } });
      } finally {
        scope.chunk = null;
      }
      prog.stepState = "sending";
      await save("running");
      const got = await this.send(built, budget);
      const status = got.thrown ? null : got.status;
      if (status !== null && ((status >= 200 && status < 300) || (step.accept || []).includes(status))) {
        prog.chunk = k + 1;
        prog.resent = false;
        prog.probe = false;
        prog.tries = 0;
        prog.stepState = null;
        moved += end - first;
        await save("running");
        continue;
      }
      prog.stepState = null;
      if (status === 401) {
        // A refusal: the chunk was not taken. Once per run, under a lease.
        if (lease && !refreshed) {
          refreshed = true;
          const v = await this.refresh(plan, lease, scope, budget);
          if (v) return stopWith(v);
          continue;
        }
        return stopWith({ kind: "failed", error: { kind: "disconnected", message: platformMessage(got.text || "") } });
      }
      if (status === null || status === 429 || status >= 500) {
        prog.resent = true;
        prog.probe = false;
        prog.tries = (prog.tries || 0) + 1;
        if (prog.tries < MAX_TRIES) {
          r.runner = null;
          r.nextAt = hooks.now() + RETRY_LATER_MS;
          await save("waiting");
          return "stopped";
        }
        if (last) return "settle";
        return nothingPublished(`part of the file was not taken after ${MAX_TRIES} tries (${status === null ? got.thrown : `HTTP ${status}`})`);
      }
      if (prog.resent && last) return "settle";
      if (prog.resent && status === 416) {
        prog.chunk = k + 1;
        prog.resent = false;
        prog.probe = true;
        prog.tries = 0;
        await save("running");
        continue;
      }
      const why      = {
        403: "the upload address expired before the whole file was sent",
        404: "the platform no longer knows this upload",
        416: "the platform's count of the bytes it has did not match what was sent",
      };
      return nothingPublished(why[status] || `a part of the file was refused (HTTP ${status}): ${platformMessage(got.text || "")}`);
    }
  }

          async stop(r     , s     , v         , save                                  )                {
    const { plan, prog } = s;
    r.runner = null;
    // A safe step after a creating step of the same post (TikTok's status,
    // after the video went up) that can't go on: the post may be live, so
    // it is unknown, unless the platform itself said it failed.
    const seg = plan.segments[prog.seg];
    const cur = seg && seg.steps[prog.step];
    const afterCreating =
      !!cur && cur.effect === "safe" && seg.steps.slice(0, prog.step).some((x     ) => x.effect !== "safe");
    if (v.kind === "later") {
      prog.tries = (prog.tries || 0) + 1;
      prog.stepState = null;
      if (prog.tries < MAX_TRIES) {
        r.nextAt = hooks.now() + RETRY_LATER_MS;
        await save("waiting");
        return;
      }
      if (afterCreating) {
        this.finishSegments(plan, prog, "unknown", { kind: "unknown", detail: scrub(v.detail) });
        await save("unknown");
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
    const final = !!error.final;
    delete error.final;
    if (afterCreating && !final) {
      this.finishSegments(plan, prog, "unknown", { kind: "unknown", detail: error.message || error.kind });
      await save("unknown");
      return;
    }
    this.finishSegments(plan, prog, "failed", error);
    await save("failed");
  }

          async send(built     , budget     )               {
    budget.left--;
    budget.used++;
    if (built.init.method === "NOOP") return { status: 200, text: "{}" };
    const ctl = new AbortController();
    const timer      = setTimeout(() => ctl.abort(), built.streamed ? MEDIA_FETCH_TIMEOUT_MS : FETCH_TIMEOUT_MS);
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
  // `present`: any value but null (Mastodon's media `url` once processed).
  if (m.present) return v !== undefined && v !== null;
  return (m.in || []).some((x     ) => JSON.stringify(x) === JSON.stringify(v));
}

/** Why a plan can't be held, or null. */
export function checkPlan(plan     )                {
  if (!plan || typeof plan !== "object") return "no plan";
  // Plans without media stay at version 1, so an older Posta's plans are
  // still read.
  if (!Number.isInteger(plan.v) || plan.v < 1 || plan.v > VERSION) return `plan version ${plan.v} is not 1 to ${VERSION}`;
  if (typeof plan.planId !== "string" || !plan.planId) return "no planId";
  if (typeof plan.channelId !== "string") return "no channelId";
  if (!Number.isFinite(Date.parse(plan.publishAt)) || !Number.isFinite(Date.parse(plan.lateUntil))) {
    return "bad times";
  }
  if (!Array.isArray(plan.segments) || plan.segments.length === 0) return "no posts";
  for (const seg of plan.segments) {
    if (!Array.isArray(seg.steps) || seg.steps.length === 0) return "a post without steps";
    for (const [i, st] of seg.steps.entries()) {
      if (!["safe", "publish", "publish_dedup", "upload"].includes(st.effect)) return "bad effect";
      if (st.optional && st.effect !== "safe") return "only safe steps may be optional";
      if (!st.request || typeof st.request.url !== "string") return "bad request";
      // An address taken from an earlier answer is checked when it is
      // filled in (version 3).
      if (st.request.method !== "NOOP" && !isSafeUrl(st.request.url) && !(plan.v >= 3 && VAR_URL.test(st.request.url))) {
        return "requests must use https";
      }
      if (st.effect === "upload") {
        if (plan.v < 3) return "bad effect";
        // Only the platform's status can say how an unclear upload ended.
        const next = seg.steps[i + 1];
        if (st.poll || !next || !next.poll) return "an upload must be followed by a status that is polled";
        if (!seg.steps.slice(0, i).some((x     ) => x.effect === "publish" || x.effect === "publish_dedup")) {
          return "an upload must come after the step that opened it";
        }
      }
      if (st.chunks !== undefined && st.chunks !== null) {
        // Version 4: the file in chunks, checked against its size now.
        if (plan.v < 4 || st.effect !== "upload") return "only an upload of a version 4 plan is sent in chunks";
        const body = st.request.body || {};
        const m = body.kind === "media" && Array.isArray(plan.media) ? plan.media[body.index] : null;
        if (!m || !chunkRanges(m.size, st.chunks.size, st.chunks.count)) return "the chunks do not match the file";
        const within = st.chunks.withinSeconds;
        if (!Number.isInteger(within) || within * 1000 <= MEDIA_FETCH_TIMEOUT_MS) return "a chunked upload needs the time its address lasts";
      }
      if (st.poll && (st.poll.runs || 0) > MAX_POLL_RUNS) return "too many polling runs";
      if (st.poll && st.poll.runs > 1 && st.effect !== "safe") return "only safe steps may poll over several runs";
    }
  }
  const media = plan.media || [];
  if (!Array.isArray(media)) return "bad media";
  for (const m of media) {
    if (!m || typeof m.key !== "string" || !m.key.startsWith(`${MEDIA_PREFIX}${plan.planId}/`) || m.key.includes("..")) {
      return "media must be under the plan's own folder";
    }
  }
  if (plan.mediaBase !== undefined && plan.mediaBase !== null) {
    if (typeof plan.mediaBase !== "string" || (!/^https:\/\//.test(plan.mediaBase) && !/^http:\/\/127\.0\.0\.1[:/]/.test(plan.mediaBase))) {
      return "the relay's address must use https";
    }
  }
  if (plan.auth && plan.auth.kind === "lease" && !plan.auth.refresh) return "a lease needs a refresh request";
  return null;
}
