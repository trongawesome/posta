// Generated from worker.ts by build.mjs. Do not edit.
// Posta Relay: a Cloudflare Worker that holds scheduled posts and publishes
// them at their time while Posta isn't running. It interprets "plans" the
// Posta core compiles (crates/posta-core/src/relay/plan.rs); it knows
// nothing about any platform. The rules are in docs/CONTRACT.md, "Posta
// Relay". No dependencies. Built to worker.js by build.mjs (type stripping
// only) and embedded in Posta.
//
// Licence: AGPL-3.0-only, as the rest of Posta.

export const VERSION = 8;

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
  // `{{v.video|uri}}`: the value percent-encoded like `encodeURIComponent`,
  // for an address (LinkedIn's video URN in /rest/videos/{urn}, version 8).
  if (name.endsWith("|uri")) {
    const v = lookup(name.slice(0, -4), scope);
    return encodeURIComponent(typeof v === "string" ? v : JSON.stringify(v));
  }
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
    // A part of the file whose bytes an earlier answer named (LinkedIn's
    // video `uploadInstructions`, version 8): `range.first` to
    // `range.last`, both included.
    if (!range && body.range) range = partRange(body.range, scope, plan, body.index);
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
    // The file's type, unless the plan names one (LinkedIn's upload
    // addresses take application/octet-stream).
    if (!Object.keys(headers).some((k) => k.toLowerCase() === "content-type")) headers["content-type"] = plan.media[body.index].mime;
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

/** The bytes `first` to `last` (both included) of media `index`, filled in
 * from values an earlier answer gave (version 8). */
function partRange(r     , scope     , plan     , index        )      {
  const size = ((plan.media || [])[index] || {}).size;
  const first = Number(fillText(String(r.first), scope));
  const last = Number(fillText(String(r.last), scope));
  if (!Number.isSafeInteger(first) || !Number.isSafeInteger(last) || first < 0 || last < first || !Number.isSafeInteger(size) || last >= size) {
    throw new TemplateError(`the platform asked for bytes ${first}-${last} of a ${size}-byte file`);
  }
  return { offset: first, length: last - first + 1 };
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

// ------------------------------------------------------- comment matching
//
// Keyword replies to comments (version 5; docs/CONTRACT.md, "Comment
// replies at the relay (0.24)"). The decisions are the desktop's
// (`crates/posta-core/src/comment_replies.rs`: `keyword_matches`,
// `first_match`, `plan_check`), made the same way here; one fixture file
// (`crates/posta-core/tests/fixtures/comment_matching.json`) is run by a
// Rust test and a Worker test, so the two can't drift.
//
// Words are found with the default word boundaries of Unicode's UAX #29,
// as the desktop's `unicode-segmentation` does, written out below. Not
// `Intl.Segmenter`: ICU, behind it, splits Chinese, Japanese, Thai, Lao,
// Khmer and Burmese with dictionaries, which UAX #29's default rules (and
// the desktop) do not, so "格" would match "価格" on the desktop and not at
// the relay, and the other way round for Thai. The Word_Break classes are
// derived from the Unicode properties JavaScript's regular expressions know
// (the derivation in UAX #29's table 3); where the derivation is not exact
// (a few format and prepend characters) the difference is listed in the
// contract.

/** Limits, the desktop's (`comment_replies.rs`; the fixture repeats them
 * and both tests check). */
export const REPLY_LIMITS = {
  checkEveryMinutes: 5,
  maxPosts: 10,
  postDays: 14,
  commentsPerPost: 50,
  maxCommentAgeHours: 72,
  perRun: 10,
  perHour: 20,
  perDay: 100,
  rateLimitPauseMinutes: 60,
  blockedPauseHours: 24,
  maxBackoffMinutes: 360,
  maxAttempts: 3,
  retryMinutes: 10,
};
/** Seen comments are kept this long at the relay: a comment seen this long
 * ago is older than `maxCommentAgeHours` and is never answered anyway. */
const SEEN_KEEP_MS = (REPLY_LIMITS.maxCommentAgeHours + 24) * 3600_000;
/** New replies one check queues (one atomic write holds at most 128 keys);
 * comments past this are not marked seen and are looked at next time. */
const MAX_NEW_PER_CHECK = 100;
/** A taken-back channel's leftovers are deleted after this if the desktop
 * never acknowledges them (ms). */
const TAKEN_KEEP_MS = 7 * 24 * 3600_000;
/** Seen comments kept per channel at most (the oldest go first; a value
 * stays far below the storage's limit). */
const MAX_SEEN = 20_000;
const FINISHED_REPLY = ["done", "failed", "unknown", "cancelled"];

const WB = {
  Other: 0, CR: 1, LF: 2, Newline: 3, Extend: 4, ZWJ: 5, RI: 6, Format: 7, Katakana: 8,
  Hebrew: 9, ALetter: 10, SingleQuote: 11, DoubleQuote: 12, MidNumLet: 13, MidLetter: 14,
  MidNum: 15, Numeric: 16, ExtendNumLet: 17, WSegSpace: 18,
};
const RE_EXTEND = /[\p{Grapheme_Extend}\p{Mc}\p{Emoji_Modifier}]/u;
const RE_KATAKANA = /[\p{Script=Katakana}〱-〵゛゜゠ーｰ]/u;
const RE_HEBREW = /[\p{Script=Hebrew}&&\p{Lo}]/v;
// Line_Break=Complex_Context (dictionary scripts): not ALetter in UAX #29.
const RE_SA = /[\p{Script=Thai}\p{Script=Lao}\p{Script=Myanmar}\p{Script=Khmer}\p{Script=Tai_Le}\p{Script=New_Tai_Lue}\p{Script=Tai_Tham}\p{Script=Tai_Viet}\p{Script=Ahom}]/u;
const RE_ALETTER_EXTRA = /[˂-˅˒-˗˞˟˭˯-˿׳꜠꜡꞉꞊꭛꭪꭫]/u;
const RE_ALPHA = /\p{Alphabetic}/u;
const RE_NOT_ALETTER = /[\p{Ideographic}\p{Script=Hiragana}]/u;
const RE_ALNUM = /[\p{Alphabetic}\p{N}]/u;
const RE_PICT = /\p{Extended_Pictographic}/u;
const MID_NUM_LET = new Set([0x2e, 0x2018, 0x2019, 0x2024, 0xfe52, 0xff07, 0xff0e]);
const MID_LETTER = new Set([0x3a, 0xb7, 0x387, 0x55f, 0x5f4, 0x2027, 0xfe13, 0xfe55, 0xff1a]);
const MID_NUM = new Set([0x2c, 0x3b, 0x37e, 0x589, 0x60c, 0x60d, 0x66c, 0x7f8, 0x2044, 0xfe10, 0xfe14, 0xfe50, 0xfe54, 0xff0c, 0xff1b]);
const WSEG = new Set([0x20, 0x1680, 0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006, 0x2008, 0x2009, 0x200a, 0x205f, 0x3000]);
// General_Category=Format characters that are Prepend (Grapheme_Cluster_Break):
// Format excludes them; their Word_Break is Numeric (the Arabic number signs)
// or Other.
const PREPEND_NUMERIC = new Set([0x600, 0x601, 0x602, 0x603, 0x604, 0x605, 0x6dd, 0x890, 0x891, 0x8e2, 0x110bd, 0x110cd]);
const PREPEND_OTHER = new Set([0x70f]);

function wbClass(ch        )         {
  const c = ch.codePointAt(0)          ;
  if (c === 0x0d) return WB.CR;
  if (c === 0x0a) return WB.LF;
  if (c === 0x0b || c === 0x0c || c === 0x85 || c === 0x2028 || c === 0x2029) return WB.Newline;
  if (c === 0x200d) return WB.ZWJ;
  if (RE_EXTEND.test(ch)) return WB.Extend;
  if (c >= 0x1f1e6 && c <= 0x1f1ff) return WB.RI;
  if (PREPEND_NUMERIC.has(c)) return WB.Numeric;
  if (PREPEND_OTHER.has(c)) return WB.Other;
  if (/\p{Cf}/u.test(ch) && c !== 0x200b && c !== 0x200c) return WB.Format;
  if (RE_KATAKANA.test(ch)) return WB.Katakana;
  if (RE_HEBREW.test(ch)) return WB.Hebrew;
  if ((RE_ALPHA.test(ch) || RE_ALETTER_EXTRA.test(ch)) && !RE_NOT_ALETTER.test(ch) && !RE_SA.test(ch)) return WB.ALetter;
  if (c === 0x27) return WB.SingleQuote;
  if (c === 0x22) return WB.DoubleQuote;
  if (MID_NUM_LET.has(c)) return WB.MidNumLet;
  if (MID_LETTER.has(c)) return WB.MidLetter;
  if (MID_NUM.has(c)) return WB.MidNum;
  if (/\p{Nd}/u.test(ch) || c === 0x66b) return WB.Numeric;
  if (/\p{Pc}/u.test(ch) || c === 0x202f) return WB.ExtendNumLet;
  if (WSEG.has(c)) return WB.WSegSpace;
  return WB.Other;
}

/** The text split at UAX #29's default word boundaries. */
export function wordSegments(text        )           {
  const cps = Array.from(text);
  const cls = cps.map(wbClass);
  const ign = (k        ) => cls[k] === WB.Extend || cls[k] === WB.Format || cls[k] === WB.ZWJ;
  const ah = (x        ) => x === WB.ALetter || x === WB.Hebrew;
  const midL = (x        ) => x === WB.MidLetter || x === WB.MidNumLet || x === WB.SingleQuote;
  const midN = (x        ) => x === WB.MidNum || x === WB.MidNumLet || x === WB.SingleQuote;
  const nl = (x        ) => x === WB.Newline || x === WB.CR || x === WB.LF;
  /** The class of the character before `i` once WB4 has folded marks into
   * their base (index too), or -1. */
  const before = (i        )         => {
    let k = i - 1;
    while (k >= 0 && ign(k)) {
      // WB4 does not apply after sot or a line break.
      if (k === 0 || nl(cls[k - 1])) return k;
      k--;
    }
    return k;
  };
  const after = (i        )         => {
    let k = i + 1;
    while (k < cps.length && ign(k)) k++;
    return k < cps.length ? k : -1;
  };
  const breakAt = (i        )          => {
    const a = cls[i - 1];
    const b = cls[i];
    if (a === WB.CR && b === WB.LF) return false; // WB3
    if (nl(a) || nl(b)) return true; // WB3a, WB3b
    if (a === WB.ZWJ && RE_PICT.test(cps[i])) return false; // WB3c
    if (a === WB.WSegSpace && b === WB.WSegSpace) return false; // WB3d
    if (b === WB.Extend || b === WB.Format || b === WB.ZWJ) return false; // WB4
    const ai = before(i);
    const A = ai >= 0 ? cls[ai] : -1;
    if (ai >= 0 && ign(ai)) return true; // marks at the start stand alone
    const ci = after(i);
    const C = ci >= 0 ? cls[ci] : -1;
    const a0i = ai >= 0 ? before(ai) : -1;
    const A0 = a0i >= 0 && !ign(a0i) ? cls[a0i] : -1;
    if (ah(A) && ah(b)) return false; // WB5
    if (ah(A) && midL(b) && ah(C)) return false; // WB6
    if (ah(A0) && midL(A) && ah(b)) return false; // WB7
    if (A === WB.Hebrew && b === WB.SingleQuote) return false; // WB7a
    if (A === WB.Hebrew && b === WB.DoubleQuote && C === WB.Hebrew) return false; // WB7b
    if (A0 === WB.Hebrew && A === WB.DoubleQuote && b === WB.Hebrew) return false; // WB7c
    if (A === WB.Numeric && b === WB.Numeric) return false; // WB8
    if (ah(A) && b === WB.Numeric) return false; // WB9
    if (A === WB.Numeric && ah(b)) return false; // WB10
    if (A0 === WB.Numeric && midN(A) && b === WB.Numeric) return false; // WB11
    if (A === WB.Numeric && midN(b) && C === WB.Numeric) return false; // WB12
    if (A === WB.Katakana && b === WB.Katakana) return false; // WB13
    if ((ah(A) || A === WB.Numeric || A === WB.Katakana || A === WB.ExtendNumLet) && b === WB.ExtendNumLet) return false; // WB13a
    if (A === WB.ExtendNumLet && (ah(b) || b === WB.Numeric || b === WB.Katakana)) return false; // WB13b
    if (A === WB.RI && b === WB.RI) {
      // WB15, WB16: regional indicators pair up.
      let n = 0;
      for (let k = ai; k >= 0 && (cls[k] === WB.RI || ign(k)); k = before(k)) if (cls[k] === WB.RI) n++;
      return n % 2 === 0;
    }
    return true; // WB999
  };
  const out           = [];
  let start = 0;
  for (let i = 1; i <= cps.length; i++) {
    if (i === cps.length || breakAt(i)) {
      if (i > start) out.push(cps.slice(start, i).join(""));
      start = i;
    }
  }
  return out;
}

/** Lower-cased words: segments with a letter or a number, as Rust's
 * `unicode_words` (`char::is_alphanumeric`). */
export function words(text        )           {
  return wordSegments(text)
    .filter((s) => RE_ALNUM.test(s))
    .map((s) => s.toLowerCase());
}

/** `comment_replies::keyword_matches`. */
export function keywordMatches(keyword        , text        )          {
  const k = words(keyword);
  if (k.length === 0) {
    // Rust's `trim` (White_Space), not JavaScript's (which also takes U+FEFF).
    const kk = keyword.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, "").toLowerCase();
    return kk !== "" && text.toLowerCase().includes(kk);
  }
  const t = words(text);
  for (let i = 0; i + k.length <= t.length; i++) {
    let ok = true;
    for (let j = 0; j < k.length && ok; j++) ok = t[i + j] === k[j];
    if (ok) return true;
  }
  return false;
}

/** A platform's time stamp, as `providers::parse_time`: RFC 3339, the Graph
 * API's `+0000`, or Unix seconds. Milliseconds, or null. */
export function parseTime(v     )                {
  if (typeof v === "number" && Number.isInteger(v)) return v * 1000;
  if (typeof v !== "string") return null;
  const s = v.trim();
  const m = /^(\d{4})-(\d\d)-(\d\d)[Tt](\d\d):(\d\d):(\d\d)(\.\d+)?([Zz]|[+-]\d\d:?\d\d)$/.exec(s);
  if (m) {
    // `%z` (no colon) takes no fraction; RFC 3339 needs the colon.
    if (m[7] && !/^[Zz]$|:/.test(m[8])) return null;
    let off = 0;
    if (!/^[Zz]$/.test(m[8])) {
      const sign = m[8][0] === "-" ? -1 : 1;
      const d = m[8].slice(1).replace(":", "");
      off = sign * (Number(d.slice(0, 2)) * 60 + Number(d.slice(2, 4)));
    }
    const ms = m[7] ? Math.floor(Number(`0${m[7]}`) * 1000) : 0;
    const t = Date.UTC(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +m[6], ms) - off * 60_000;
    return Number.isFinite(t) ? t : null;
  }
  if (/^[+-]?\d+$/.test(s)) return Number(s) * 1000;
  return null;
}

/** `comment_replies::first_match`: rules with `since` in ms. */
export function firstMatch(rules       , comment     )      {
  const made = comment.createdAt;
  if (made === null || made === undefined) return null;
  const sorted = [...rules].sort((a, b) => a.position - b.position || a.createdAt - b.createdAt);
  return sorted.find((r) => r.enabled && made >= r.since && r.keywords.some((k        ) => keywordMatches(k, comment.text))) || null;
}

/** `comment_replies::plan_check`. Times in ms. */
export function planCheck(rules       , media       , isSeen                         , primed         , now        , ownUsername               )      {
  const plan      = { seen: [], replies: [] };
  const taken = new Set        ();
  const oldestPost = now - REPLY_LIMITS.postDays * 86400_000;
  const oldestComment = now - REPLY_LIMITS.maxCommentAgeHours * 3600_000;
  const asciiLower = (s        ) => s.replace(/[A-Z]/g, (c) => c.toLowerCase());
  for (const m of media) {
    for (const c of m.comments) {
      if (isSeen(c.id) || taken.has(c.id)) continue;
      taken.add(c.id);
      plan.seen.push(c.id);
      if (!primed || (c.parentId !== null && c.parentId !== undefined) || c.own) continue;
      if (ownUsername && typeof c.author === "string" && asciiLower(ownUsername.replace(/^@+/, "")) === asciiLower(c.author)) continue;
      if (m.createdAt === null || m.createdAt === undefined || m.createdAt < oldestPost) continue;
      if (c.createdAt === null || c.createdAt === undefined) continue;
      if (c.createdAt < oldestComment) continue;
      const rule = firstMatch(rules, c);
      if (rule) {
        plan.replies.push({
          commentId: c.id,
          mediaId: m.id,
          mediaUrl: m.url,
          author: c.author ?? null,
          text: c.text,
          commentedAt: c.createdAt,
          ruleId: rule.id,
          reply: rule.reply,
        });
      }
    }
  }
  return plan;
}

/** The media list with nested comments (`instagram::parse_media_comments`),
 * at the pointers the watch names. */
export function parseComments(v     , ownId        , ownUsername        )        {
  const list = (x     ) => (x && Array.isArray(x.data) ? x.data : []);
  const str = (x     ) => (typeof x === "string" ? x : null);
  const asciiLower = (s        ) => s.replace(/[A-Z]/g, (c) => c.toLowerCase());
  const out        = [];
  for (const m of list(v)) {
    const id = str(m && m.id);
    if (id === null) continue;
    const comments        = [];
    for (const c of list(m.comments)) {
      const cid = str(c && c.id);
      if (cid === null) continue;
      const author = str(c.username) ?? str(c.from && c.from.username);
      const authorId = str(c.from && c.from.id);
      const own =
        (ownId !== "" && authorId === ownId) ||
        (ownUsername !== "" && author !== null && asciiLower(author) === asciiLower(ownUsername));
      const parent = str(c.parent_id);
      comments.push({
        id: cid,
        text: str(c.text) ?? "",
        author,
        authorId,
        createdAt: parseTime(c.timestamp),
        parentId: parent ? parent : null,
        own,
      });
    }
    out.push({ id, url: str(m.permalink) ?? "", createdAt: parseTime(m.timestamp), comments });
  }
  return out;
}

/** A Graph error on a comments read or a reply, in the desktop's terms
 * (`instagram::comment_error`); the codes come with the watch. */
export function commentError(errors     , status        , body        , publish         )      {
  let v      = null;
  try {
    v = JSON.parse(body);
  } catch {
    v = null;
  }
  const e = (v && v.error) || {};
  const code = Number.isInteger(e.code) ? e.code : null;
  const sub = Number.isInteger(e.error_subcode) ? e.error_subcode : null;
  const msg = platformMessage(body);
  const unclear = (errors.unclearTexts || []).some((t        ) => body.includes(t)) || e.is_transient === true;
  if (status >= 500 || unclear) {
    return publish ? { kind: "unknown", detail: `answered ${status}: ${msg}` } : { kind: "retry", detail: `answered ${status}: ${msg}` };
  }
  if ((errors.blocked || []).includes(code) || (errors.blockedSub || []).includes(sub)) return { kind: "blocked", detail: msg };
  if (status === 429 || (errors.rate || []).includes(code)) return { kind: "rate", detail: msg };
  if (code === errors.token) {
    return (errors.tokenExpiredSub || []).includes(sub) || msg.toLowerCase().includes(errors.tokenExpiredText || "\u0000")
      ? { kind: "signin", detail: msg }
      : { kind: "disconnected", detail: msg };
  }
  if (status === 401) return { kind: "signin", detail: msg };
  const pr = errors.permissionRange || [];
  if ((errors.permission || []).includes(code) || (code !== null && pr.length === 2 && code >= pr[0] && code <= pr[1]) || status === 403) {
    return { kind: "permission", detail: msg };
  }
  if ((errors.gone || []).some((g     ) => g[0] === code && g[1] === sub)) return { kind: "gone", detail: msg };
  return { kind: "refused", detail: msg };
}

/** Why a comment watch can't be held, or null. */
export function checkWatch(w     )                {
  if (!w || typeof w !== "object") return "no watch";
  if (w.v !== 1) return `watch version ${w.v} is not 1`;
  for (const k of ["read", "reply"]) {
    const r = w[k];
    if (!r || typeof r.url !== "string" || !isSafeUrl(r.url)) return "requests must use https";
    if (r.token !== "bearer" && r.token !== "query") return "bad token place";
  }
  if (!w.reply.url.includes("{commentId}")) return "the reply needs the comment";
  if (!w.errors || typeof w.errors !== "object") return "no error codes";
  const a = w.auth || {};
  if (a.kind === "lease") {
    if (!a.refresh || typeof a.refresh.url !== "string" || !isSafeUrl(a.refresh.url)) return "a lease needs a refresh request";
  } else if (a.kind !== "static") return "bad auth";
  return null;
}

/** A watch request's address with its query and the token. */
function watchRequest(r     , token        , vars     , extra                          = [])      {
  let url = r.url;
  for (const [k, v] of Object.entries(vars)) url = url.split(`{${k}}`).join(encodeURIComponent(String(v)));
  const u = new URL(url);
  for (const [k, v] of r.query || []) u.searchParams.append(k, v);
  for (const [k, v] of extra) u.searchParams.append(k, v);
  const headers      = {};
  if (r.token === "bearer") headers.Authorization = `Bearer ${token}`;
  else u.searchParams.append("access_token", token);
  return { url: u.toString(), init: { method: r.method || "GET", headers }, streamed: false };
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
      case "/v1/replies/hold":
        out = await this.holdWatch(payload);
        break;
      case "/v1/replies/update":
        out = await this.updateWatch(payload);
        break;
      case "/v1/replies/take":
        out = await this.takeWatch(payload);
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
    let watching = 0;
    for (const w of (await this.storage.list({ prefix: "watch:" })).values()) if (!w.taken) watching++;
    return {
      version: VERSION,
      now: iso(hooks.now()),
      lastRun: meta.lastRun ? iso(meta.lastRun) : null,
      nextAt: nextAt === null ? null : iso(nextAt),
      ...counts,
      leases,
      watching,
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
    return { plans, states, leases, replies: await this.watchResults() };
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
    for (const a of (p && p.replies) || []) await this.ackWatch(a);
    for (const t of (p && p.takenReplies) || []) await this.forgetWatch(t);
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
    // A comment check of the channel in progress uses its sign-in.
    if (this.inflight.has(`watch:${ch}`)) return { result: "busy" };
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
    // Comments on the channels whose replies the relay answers.
    await this.runWatches(budget, now);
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
    // A post published in several creating steps (Instagram stories, one
    // `media_publish` each, version 7): how many of them went out before it
    // stopped, so the person knows what is live.
    const seg = plan.segments[prog.seg];
    if (seg && error && typeof error === "object" && (state === "unknown" || state === "failed")) {
      const publishes = seg.steps.filter((x     ) => x.effect === "publish" || x.effect === "publish_dedup");
      if (publishes.length > 1) {
        error.publishes = publishes.length;
        error.published = seg.steps.slice(0, prog.step).filter((x     ) => x.effect === "publish" || x.effect === "publish_dedup").length;
      }
    }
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
        if (step.waitSeconds > 0) {
          // Version 8: the step goes no sooner than `waitSeconds` after the
          // step before it (LinkedIn processes an image it can't be asked
          // about). The time is kept, so a crash or a double run waits too.
          const key = `${prog.seg}:${prog.step}`;
          if (prog.waitFor !== key) {
            prog.waitFor = key;
            prog.waitUntil = hooks.now() + step.waitSeconds * 1000;
            await save("running");
          }
          if (hooks.now() < prog.waitUntil) {
            prog.stepState = null;
            r.runner = null;
            r.nextAt = prog.waitUntil;
            await save("waiting");
            return;
          }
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
        // The answer's headers (version 6: `extractHeaders`).
        let headers      = null;
        for (let attempt = 0; ; attempt++) {
          const got = await this.send(built, budget);
          headers = got.headers || null;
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
          // Values LinkedIn gives only in a header (`x-restli-id`), version 6.
          for (const [name, h] of Object.entries(step.extractHeaders || {})) {
            const raw = headers && isOk ? headers.get((h       ).header) : null;
            if (raw === undefined || raw === null || raw === "") {
              if (step.optional) continue;
              if (creating) {
                return this.stop(r, s, { kind: "unknown", detail: `the answer had no ${(h       ).header} header` }, save);
              }
              return this.stop(r, s, { kind: "failed", error: { kind: "unexpected", message: `the answer had no ${(h       ).header} header` } }, save);
            }
            // `unquote` (version 8): an ETag without its quotes and weak
            // mark, as LinkedIn's finalizeUpload wants the part ids.
            const value = (h       ).unquote ? raw.replace(/^W\//, "").replace(/^"(.*)"$/, "$1") : raw;
            scope.vars[name] = (h       ).uri ? encodeURIComponent(value) : value;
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
    // Also a creating step after another one of the same post (the next of
    // several Instagram stories, version 7): the earlier one is live, so a
    // refusal now leaves the post partly published, not failed.
    const afterCreating =
      !!cur &&
      (cur.effect === "safe" || cur.effect === "publish" || cur.effect === "publish_dedup") &&
      seg.steps.slice(0, prog.step).some((x     ) => x.effect === "publish" || x.effect === "publish_dedup" || (cur.effect === "safe" && x.effect !== "safe"));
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
    if (built.init.method === "NOOP") return { status: 200, text: "{}", headers: new Headers() };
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
      return { status: resp.status, text, headers: resp.headers };
    } catch (e     ) {
      return { thrown: String((e && e.message) || e) };
    } finally {
      clearTimeout(timer);
    }
  }

  // ------------------------------------------------------ comment replies
  //
  // `watch:<ch>`: a channel whose comments the relay answers: {gen, taken,
  // primed, nextCheckAt, pausedUntil, failures, stop, claims (times replies
  // were claimed, for the caps), version, acked}. `rsecret:<ch>`: sealed
  // {watch, rules, token}, deleted by a take. A taken record stays until
  // the desktop acknowledges. `rseen:<ch>`: {ids: {commentId: seenAt}}.
  // `rjob:<ch>:<commentId>`: one reply, ever: {state, attempts, claimedAt,
  // nextAt, runner, v, ruleId, commentedAt, outcome, sealed: {author, text,
  // reply, mediaId, mediaUrl}}. `rgone:<ch>`: {gen, exp}, a hand-over taken
  // back (a hold of that generation or older arriving late is refused).

  /** Holds a channel's comment replies (the desktop's hand-over). */
  async holdWatch(p     )               {
    const ch = p && p.channelId;
    if (typeof ch !== "string" || !ch || !Number.isInteger(p.gen)) return { result: "refused", reason: "bad hand-over" };
    const problem = checkWatch(p.watch);
    if (problem) return { result: "refused", reason: problem };
    if (typeof p.token !== "string" || !p.token) return { result: "refused", reason: "no sign-in" };
    if (!Array.isArray(p.rules)) return { result: "refused", reason: "no rules" };
    const lock = `watch:${ch}`;
    if (this.inflight.has(lock)) return { result: "refused", reason: "busy" };
    this.inflight.add(lock);
    try {
      const gone = await this.storage.get(`rgone:${ch}`);
      if (gone && gone.gen >= p.gen) return { result: "refused", reason: "taken back" };
      const old = await this.storage.get(lock);
      if (old && old.gen > p.gen) return { result: "refused", reason: "taken back" };
      if (old && old.gen === p.gen) return old.taken ? { result: "refused", reason: "taken back" } : { result: "held" };
      const now = hooks.now();
      // The desktop's seen comments and the replies it had not sent yet.
      // Jobs first, then the seen set, then the record: a hold cut off
      // halfway is sent again whole and finds what is already here.
      const seenRec = (await this.storage.get(`rseen:${ch}`)) || { ids: {} };
      for (const id of p.seen || []) if (typeof id === "string" && !seenRec.ids[id]) seenRec.ids[id] = now;
      const jobs = (p.jobs || []).filter((j     ) => j && typeof j.commentId === "string" && typeof j.reply === "string");
      for (let i = 0; i < jobs.length; i += 64) {
        const part = jobs.slice(i, i + 64);
        const keys = part.map((j     ) => `rjob:${ch}:${j.commentId}`);
        const have = await this.storage.get(keys);
        const put      = {};
        for (const [k, j] of part.map((j     , n        ) => [keys[n], j])) {
          seenRec.ids[j.commentId] = seenRec.ids[j.commentId] || now;
          if (have.get(k)) continue;
          put[k] = await this.newJob(j, Number(j.attempts) || 0, now);
        }
        if (Object.keys(put).length) await this.storage.put(put);
      }
      await this.storage.put(`rseen:${ch}`, seenRec);
      const claims = (p.claims || []).map((t     ) => Date.parse(t)).filter((t        ) => Number.isFinite(t) && t > now - 86400_000);
      await this.storage.put(lock, {
        gen: p.gen,
        taken: false,
        heldAt: now,
        primed: !!p.primed,
        nextCheckAt: now,
        pausedUntil: null,
        failures: 0,
        stop: null,
        checkedAt: null,
        claims: [...(old && !old.taken ? old.claims || [] : []), ...claims],
        version: 1,
        acked: 0,
        tokenExpiresAt: p.tokenExpiresAt ? Date.parse(p.tokenExpiresAt) : null,
      });
      // The sign-in and rules in a key of their own, which only a hold or an
      // update writes and a take deletes: no run's write of the record can
      // bring them back.
      await this.storage.put(`rsecret:${ch}`, await this.seal({ watch: p.watch, rules: p.rules, token: p.token }));
      await this.storage.delete(`rgone:${ch}`);
      return { result: "held" };
    } finally {
      this.inflight.delete(lock);
    }
  }

          async newJob(j     , attempts        , now        )               {
    return {
      commentId: j.commentId,
      state: "waiting",
      attempts,
      claimedAt: null,
      nextAt: j.nextAt ? Date.parse(j.nextAt) || null : null,
      runner: null,
      v: 0,
      ruleId: j.ruleId ?? null,
      commentedAt: typeof j.commentedAt === "number" ? j.commentedAt : Date.parse(j.commentedAt) || null,
      createdAt: now,
      outcome: null,
      sealed: await this.seal({
        author: j.author ?? null,
        text: j.text ?? "",
        reply: j.reply,
        mediaId: j.mediaId ?? null,
        mediaUrl: j.mediaUrl ?? null,
      }),
    };
  }

  /** New rules or a new sign-in for a held channel. Replies waiting on a
   * rule that is now off or gone are cancelled. */
  async updateWatch(p     )               {
    const ch = p && p.channelId;
    const lock = `watch:${ch}`;
    if (this.inflight.has(lock)) return { result: "refused", reason: "busy" };
    this.inflight.add(lock);
    try {
      const w = await this.storage.get(lock);
      const sealed = await this.storage.get(`rsecret:${ch}`);
      if (!w || w.taken || w.gen !== p.gen || !sealed) return { result: "refused", reason: "not held" };
      const s = await this.open(sealed);
      if (Array.isArray(p.rules)) s.rules = p.rules;
      if (p.watch) {
        const problem = checkWatch(p.watch);
        if (problem) return { result: "refused", reason: problem };
        s.watch = p.watch;
      }
      if (typeof p.token === "string" && p.token && p.token !== s.token) {
        s.token = p.token;
        w.tokenExpiresAt = p.tokenExpiresAt ? Date.parse(p.tokenExpiresAt) : null;
        // A new sign-in: a stop for the old one no longer applies.
        w.stop = null;
      }
      const on = new Set(s.rules.filter((r     ) => r.enabled).map((r     ) => r.id));
      const now = hooks.now();
      const put      = {};
      for (const [k, j] of await this.storage.list({ prefix: `rjob:${ch}:` })) {
        if (j.state === "waiting" && j.ruleId && !on.has(j.ruleId)) {
          j.state = "cancelled";
          j.outcome = { kind: "rule_off" };
          j.v = ++w.version;
          j.updatedAt = now;
          put[k] = j;
        }
      }
      put[lock] = w;
      put[`rsecret:${ch}`] = await this.seal(s);
      await this.putMany(put);
      return { result: "updated" };
    } finally {
      this.inflight.delete(lock);
    }
  }

  /** Writes up to any number of keys, 128 at a time (each batch atomic). */
          async putMany(entries     )                {
    const keys = Object.keys(entries);
    for (let i = 0; i < keys.length; i += 128) {
      const part      = {};
      for (const k of keys.slice(i, i + 128)) part[k] = entries[k];
      await this.storage.put(part);
    }
  }

  /** Gives a channel's comment replies back to the desktop: the sign-in
   * and rules are deleted at once; the seen comments and the replies come
   * back (again, unchanged, if the answer is lost) until the desktop
   * acknowledges them (`takenReplies` in /v1/ack). */
  async takeWatch(p     )               {
    const ch = p && p.channelId;
    if (typeof ch !== "string" || !ch) return { result: "refused", reason: "bad channel" };
    const lock = `watch:${ch}`;
    // A check or a reply of this channel in progress: try again shortly.
    if (this.inflight.has(lock)) return { result: "busy" };
    this.inflight.add(lock);
    try {
      const now = hooks.now();
      const w = await this.storage.get(lock);
      if (!w || (Number.isInteger(p.gen) && w.gen < p.gen)) {
        // A hold of this generation still on its way is refused.
        const gen = Number.isInteger(p.gen) ? p.gen : w ? w.gen : 0;
        await this.storage.put(`rgone:${ch}`, { gen, exp: now + GONE_TTL_MS });
        if (w) await this.forgetAll(ch);
        return { result: "none" };
      }
      const put      = {};
      const jobs        = [];
      for (const [k, j] of await this.storage.list({ prefix: `rjob:${ch}:` })) {
        if (j.state === "sending") {
          // Claimed by an instance that is gone: it may have gone out.
          j.state = "unknown";
          j.outcome = { kind: "unknown", detail: "the relay stopped while this reply was being sent" };
          j.v = ++w.version;
          j.updatedAt = now;
          put[k] = j;
        }
        jobs.push(await this.jobOut(j));
      }
      if (!w.taken) {
        w.taken = true;
        w.takenAt = now;
      }
      put[lock] = w;
      await this.putMany(put);
      // The sign-in and the rules leave now.
      await this.storage.delete(`rsecret:${ch}`);
      const seen = (await this.storage.get(`rseen:${ch}`)) || { ids: {} };
      return {
        result: "returned",
        gen: w.gen,
        primed: !!w.primed,
        seen: Object.keys(seen.ids),
        claims: (w.claims || []).map(iso),
        jobs,
      };
    } finally {
      this.inflight.delete(lock);
    }
  }

  /** A job as the desktop gets it. */
          async jobOut(j     )               {
    const s = await this.open(j.sealed);
    return {
      commentId: j.commentId,
      state: j.state,
      attempts: j.attempts,
      claimedAt: j.claimedAt ? iso(j.claimedAt) : null,
      nextAt: j.nextAt ? iso(j.nextAt) : null,
      ruleId: j.ruleId,
      commentedAt: j.commentedAt ? iso(j.commentedAt) : null,
      createdAt: j.createdAt ? iso(j.createdAt) : null,
      replyId: j.replyId ?? null,
      outcome: j.outcome,
      v: j.v,
      ...s,
    };
  }

          async forgetAll(ch        )                {
    const keys = [`watch:${ch}`, `rseen:${ch}`, `rsecret:${ch}`, ...(await this.storage.list({ prefix: `rjob:${ch}:` })).keys()];
    for (let i = 0; i < keys.length; i += 128) await this.storage.delete(keys.slice(i, i + 128));
  }

  /** The desktop has saved what a take returned: forgotten here. */
          async forgetWatch(t     )                {
    const ch = t && t.channelId;
    const lock = `watch:${ch}`;
    if (typeof ch !== "string" || this.inflight.has(lock)) return;
    this.inflight.add(lock);
    try {
      const w = await this.storage.get(lock);
      if (!w || !w.taken || w.gen !== t.gen) return;
      await this.storage.put(`rgone:${ch}`, { gen: w.gen, exp: hooks.now() + GONE_TTL_MS });
      await this.forgetAll(ch);
    } finally {
      this.inflight.delete(lock);
    }
  }

  /** What changed since the desktop last acknowledged, per held channel. */
          async watchResults()                 {
    const out        = [];
    for (const [k, w] of await this.storage.list({ prefix: "watch:" })) {
      if (w.taken) continue;
      const ch = k.slice(6);
      const jobs        = [];
      if (w.version > w.acked) {
        for (const j of (await this.storage.list({ prefix: `rjob:${ch}:` })).values()) {
          if (j.v > w.acked) jobs.push(await this.jobOut(j));
        }
      }
      out.push({
        channelId: ch,
        gen: w.gen,
        version: w.version,
        primed: !!w.primed,
        checkedAt: w.checkedAt ? iso(w.checkedAt) : null,
        nextCheckAt: w.nextCheckAt ? iso(w.nextCheckAt) : null,
        pausedUntil: w.pausedUntil ? iso(w.pausedUntil) : null,
        failures: w.failures || 0,
        stop: w.stop,
        hold: w.hold || null,
        jobs,
      });
    }
    return out;
  }

  /** The desktop has saved results up to `version`: finished replies up to
   * it are deleted (their comments stay seen). */
          async ackWatch(a     )                {
    const ch = a && a.channelId;
    const lock = `watch:${ch}`;
    if (typeof ch !== "string" || this.inflight.has(lock)) return;
    this.inflight.add(lock);
    try {
      const w = await this.storage.get(lock);
      if (!w || w.taken || w.gen !== a.gen || !(a.version > w.acked)) return;
      w.acked = Math.min(a.version, w.version);
      const drop           = [];
      for (const [k, j] of await this.storage.list({ prefix: `rjob:${ch}:` })) {
        if (FINISHED_REPLY.includes(j.state) && j.v <= w.acked) drop.push(k);
      }
      await this.storage.put(lock, w);
      for (let i = 0; i < drop.length; i += 128) await this.storage.delete(drop.slice(i, i + 128));
    } finally {
      this.inflight.delete(lock);
    }
  }

  /** Every held channel: a check when it is due, then its due replies
   * (at most `perRun` in all). */
          async runWatches(budget     , now        )                {
    const sent = { n: 0 };
    for (const [k, w0] of await this.storage.list({ prefix: "watch:" })) {
      const ch = k.slice(6);
      if (w0.taken) {
        if (w0.takenAt && w0.takenAt < now - TAKEN_KEEP_MS) await this.forgetAll(ch);
        continue;
      }
      const lock = `watch:${ch}`;
      if (this.inflight.has(lock)) continue;
      this.inflight.add(lock);
      try {
        await this.runWatch(ch, budget, sent);
      } finally {
        this.inflight.delete(lock);
      }
    }
    for (const [k, g] of await this.storage.list({ prefix: "rgone:" })) {
      if (g.exp < now) await this.storage.delete(k);
    }
  }

          async runWatch(ch        , budget     , sent     )                {
    const key = `watch:${ch}`;
    let w = await this.storage.get(key);
    if (!w || w.taken) return;
    const now = hooks.now();
    // Replies left `sending` by an instance that is gone (this channel's
    // lock is held, so none of this instance is in progress): they may
    // have gone out, so they are unknown, never sent again.
    const jobs = await this.storage.list({ prefix: `rjob:${ch}:` });
    const put      = {};
    for (const [jk, j] of jobs) {
      if (j.state === "sending") {
        j.state = "unknown";
        j.outcome = { kind: "unknown", detail: "the relay stopped while this reply was being sent" };
        j.v = ++w.version;
        j.updatedAt = now;
        put[jk] = j;
      } else if (j.state === "waiting" && j.commentedAt && j.commentedAt < now - REPLY_LIMITS.maxCommentAgeHours * 3600_000) {
        j.state = "cancelled";
        j.outcome = { kind: "too_old" };
        j.v = ++w.version;
        j.updatedAt = now;
        put[jk] = j;
      }
    }
    if (Object.keys(put).length) {
      put[key] = w;
      await this.putMany(put);
    }
    const sealed = await this.storage.get(`rsecret:${ch}`);
    if (!sealed || w.stop) return;
    const s = await this.open(sealed);
    if (w.tokenExpiresAt && w.tokenExpiresAt <= now) {
      w.stop = { kind: "signin", detail: "the sign-in expired" };
      w.version++;
      await this.storage.put(key, w);
      return;
    }
    if (w.pausedUntil && w.pausedUntil > now) return;
    // A check, when due. Claimed (the next one is due later) before the
    // request: a second run finds it not due.
    if ((w.nextCheckAt === null || w.nextCheckAt <= now) && budget.left >= 2) {
      w.nextCheckAt = now + REPLY_LIMITS.checkEveryMinutes * 60_000;
      w.checkedAt = now;
      await this.storage.put(key, w);
      w = await this.check(ch, w, s, budget, now);
      if (!w || w.stop || (w.pausedUntil && w.pausedUntil > now)) return;
    }
    // Due replies, oldest first.
    const due = [...(await this.storage.list({ prefix: `rjob:${ch}:` })).entries()]
      .filter(([, j]) => j.state === "waiting" && (!j.nextAt || j.nextAt <= now))
      .sort(([, a], [, b]) => a.createdAt - b.createdAt);
    for (const [jk] of due) {
      if (sent.n >= REPLY_LIMITS.perRun || budget.left < 1) return;
      const r = await this.sendReply(ch, jk, s, budget);
      if (r === "sent") sent.n++;
      if (r === "stop") return;
    }
  }

  /** Reads the comments and queues the replies (`planCheck`). Returns the
   * record as saved. */
          async check(ch        , w     , s     , budget     , now        )               {
    const key = `watch:${ch}`;
    const watch = s.watch;
    const got = await this.send(watchRequest(watch.read, s.token, {}), budget);
    let fail      = null;
    let v      = null;
    if (got.thrown) fail = { kind: "retry", detail: got.thrown };
    else if (got.status < 200 || got.status >= 300) fail = commentError(watch.errors, got.status, got.text, false);
    else {
      try {
        v = JSON.parse(got.text);
      } catch {
        fail = { kind: "retry", detail: "the answer could not be read" };
      }
    }
    // Read again: a take or an update may have come in while the request
    // was out.
    const cur = await this.storage.get(key);
    if (!cur || cur.taken || cur.gen !== w.gen) return null;
    w = cur;
    if (fail) {
      this.holdFor(w, fail, now);
      w.version++;
      await this.storage.put(key, w);
      return w;
    }
    const media = parseComments(v, watch.ownId || "", watch.ownUsername || "");
    const seenRec = (await this.storage.get(`rseen:${ch}`)) || { ids: {} };
    // Seen comments are forgotten once too old to be answered.
    for (const [id, t] of Object.entries(seenRec.ids)) if ((t          ) < now - SEEN_KEEP_MS) delete seenRec.ids[id];
    const rules = (s.rules || []).map((r     ) => ({ ...r, since: Date.parse(r.since), createdAt: Date.parse(r.createdAt) }));
    const plan = planCheck(rules, media, (id) => !!seenRec.ids[id], !!w.primed, now, watch.channelUsername || null);
    // At most MAX_NEW_PER_CHECK replies are queued; the comments past them
    // are not marked seen and come up at the next check.
    let replies = plan.replies;
    const left = new Set        ();
    if (replies.length > MAX_NEW_PER_CHECK) {
      for (const r of replies.slice(MAX_NEW_PER_CHECK)) left.add(r.commentId);
      replies = replies.slice(0, MAX_NEW_PER_CHECK);
    }
    // Jobs first (a comment already queued keeps its job), then the seen
    // set and the record.
    for (let i = 0; i < replies.length; i += 64) {
      const part = replies.slice(i, i + 64);
      const keys = part.map((r     ) => `rjob:${ch}:${r.commentId}`);
      const have = await this.storage.get(keys);
      const put      = {};
      for (let n = 0; n < part.length; n++) {
        if (have.get(keys[n])) continue;
        const job = await this.newJob(part[n], 0, now);
        job.v = ++w.version;
        put[keys[n]] = job;
      }
      if (Object.keys(put).length) await this.storage.put(put);
    }
    for (const id of plan.seen) if (!left.has(id)) seenRec.ids[id] = now;
    const all = Object.entries(seenRec.ids);
    if (all.length > MAX_SEEN) {
      all.sort((a     , b     ) => a[1] - b[1]);
      for (const [id] of all.slice(0, all.length - MAX_SEEN)) delete seenRec.ids[id];
    }
    // The record as it is now (an update may have come in), with this
    // check's outcome.
    const last = await this.storage.get(key);
    if (!last || last.taken || last.gen !== w.gen) return null;
    last.primed = true;
    last.failures = 0;
    last.pausedUntil = null;
    last.hold = null;
    last.version = Math.max(last.version, w.version) + 1;
    await this.storage.put({ [`rseen:${ch}`]: seenRec, [key]: last });
    return last;
  }

  /** Pauses or stops the channel after an error, as the desktop does. */
          holdFor(w     , e     , now        )       {
    if (e.kind === "permission" || e.kind === "signin" || e.kind === "disconnected") {
      w.stop = { kind: e.kind, detail: e.detail };
    } else if (e.kind === "rate") {
      w.pausedUntil = now + REPLY_LIMITS.rateLimitPauseMinutes * 60_000;
      w.nextCheckAt = w.pausedUntil;
      w.hold = { kind: "rate", detail: e.detail, minutes: REPLY_LIMITS.rateLimitPauseMinutes };
    } else if (e.kind === "blocked") {
      w.pausedUntil = now + REPLY_LIMITS.blockedPauseHours * 3600_000;
      w.nextCheckAt = w.pausedUntil;
      w.hold = { kind: "blocked", detail: e.detail, hours: REPLY_LIMITS.blockedPauseHours };
    } else {
      w.failures = (w.failures || 0) + 1;
      const wait = Math.min(REPLY_LIMITS.checkEveryMinutes * 2 ** Math.min(w.failures, 10), REPLY_LIMITS.maxBackoffMinutes);
      w.nextCheckAt = now + wait * 60_000;
      w.hold = { kind: "read", detail: e.detail };
    }
  }

  /** Claims one reply within the caps and sends it: "sent", "skip", or
   * "stop" (the channel can't reply now). */
          async sendReply(ch        , jk        , s     , budget     )                  {
    const key = `watch:${ch}`;
    const now = hooks.now();
    const [w, j, held] = await Promise.all([this.storage.get(key), this.storage.get(jk), this.storage.get(`rsecret:${ch}`)]);
    if (!w || w.taken || w.stop || !held || !j || j.state !== "waiting") return "skip";
    if (j.ruleId && !(s.rules || []).some((r     ) => r.id === j.ruleId && r.enabled)) return "skip";
    w.claims = (w.claims || []).filter((t        ) => t > now - 86400_000);
    const inHour = w.claims.filter((t        ) => t > now - 3600_000).length;
    const cap = w.claims.length >= REPLY_LIMITS.perDay ? "day" : inHour >= REPLY_LIMITS.perHour ? "hour" : null;
    if (cap) {
      if (!j.outcome || j.outcome.kind !== `cap_${cap}`) {
        j.outcome = { kind: `cap_${cap}` };
        j.v = ++w.version;
        await this.storage.put({ [jk]: j, [key]: w });
      }
      return "stop";
    }
    // The claim is the record: written (with the cap's count) before the
    // platform is called; the output gate holds the request until then.
    j.state = "sending";
    j.attempts++;
    j.claimedAt = now;
    j.runner = this.instance;
    j.outcome = null;
    w.claims.push(now);
    await this.storage.put({ [jk]: j, [key]: w });
    const { reply } = await this.open(j.sealed);
    const built = watchRequest(s.watch.reply, s.token, { commentId: j.commentId }, [[s.watch.reply.messageParam || "message", reply]]);
    const got = await this.send(built, budget);
    let out     ;
    if (got.thrown) out = { kind: "unknown", detail: got.thrown };
    else if (got.status >= 200 && got.status < 300) {
      let id      = null;
      try {
        id = JSON.parse(got.text).id;
      } catch {
        id = null;
      }
      out = typeof id === "string" ? { kind: "done", id } : { kind: "unknown", detail: "the platform accepted the reply but returned no id" };
    } else out = commentError(s.watch.errors, got.status, got.text, true);
    // Saved only if this claim still stands (a take or a newer instance
    // may have settled it as unknown meanwhile).
    const [w2, cur] = await Promise.all([this.storage.get(key), this.storage.get(jk)]);
    if (!cur || cur.state !== "sending" || cur.runner !== this.instance) return "sent";
    cur.runner = null;
    cur.updatedAt = hooks.now();
    let stop = false;
    switch (out.kind) {
      case "done":
        cur.state = "done";
        cur.replyId = out.id;
        break;
      case "permission":
      case "signin":
      case "disconnected":
      case "rate":
        // Refused before anything was posted: waits for the account.
        cur.state = "waiting";
        cur.attempts = Math.max(cur.attempts - 1, 0);
        cur.claimedAt = null;
        cur.outcome = { kind: "account" };
        stop = true;
        break;
      case "retry":
        if (cur.attempts < REPLY_LIMITS.maxAttempts) {
          cur.state = "waiting";
          cur.nextAt = hooks.now() + REPLY_LIMITS.retryMinutes * 60_000;
          cur.outcome = { kind: "retry", detail: out.detail, attempt: cur.attempts, max: REPLY_LIMITS.maxAttempts };
        } else {
          cur.state = "failed";
          cur.outcome = { kind: "retry", detail: out.detail };
        }
        break;
      case "unknown":
        cur.state = "unknown";
        cur.outcome = out;
        break;
      default:
        // blocked, gone, refused
        cur.state = "failed";
        cur.outcome = out;
        stop = out.kind === "blocked";
    }
    const ww = w2 && !w2.taken && w2.gen === w.gen ? w2 : null;
    if (ww) {
      if (out.kind === "rate" || out.kind === "blocked" || out.kind === "permission" || out.kind === "signin" || out.kind === "disconnected") {
        this.holdFor(ww, out, hooks.now());
      }
      if (cur.state === "waiting" && cur.claimedAt === null) {
        // Not posted: it does not count toward the caps.
        const i = ww.claims.lastIndexOf(j.claimedAt);
        if (i >= 0) ww.claims.splice(i, 1);
      }
      cur.v = ++ww.version;
      await this.storage.put({ [jk]: cur, [key]: ww });
    } else {
      cur.v = (cur.v || 0) + 1;
      await this.storage.put(jk, cur);
    }
    return stop ? "stop" : "sent";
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
      if (st.extractHeaders !== undefined && st.extractHeaders !== null) {
        // Version 6: values read from the answer's headers.
        if (plan.v < 6 || typeof st.extractHeaders !== "object" || Array.isArray(st.extractHeaders)) return "bad header values";
        for (const h of Object.values(st.extractHeaders)) {
          if (!h || typeof (h       ).header !== "string" || !/^[A-Za-z0-9-]+$/.test((h       ).header)) return "bad header values";
        }
        if (st.effect === "upload") return "an upload reads no headers";
      }
      // Version 8: a wait before the step, a part of a file named by an
      // earlier answer, an ETag without its quotes.
      if (st.waitSeconds !== undefined && st.waitSeconds !== null) {
        if (plan.v < 8 || !Number.isInteger(st.waitSeconds) || st.waitSeconds < 0 || st.waitSeconds > 3600) return "bad wait";
      }
      const mb = st.request.body || {};
      if (mb.kind === "media" && mb.range !== undefined && mb.range !== null) {
        if (plan.v < 8 || st.chunks || typeof mb.range.first !== "string" || typeof mb.range.last !== "string") return "bad part of a file";
      }
      if (st.extractHeaders && Object.values(st.extractHeaders).some((h     ) => h && h.unquote) && plan.v < 8) return "bad header values";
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
