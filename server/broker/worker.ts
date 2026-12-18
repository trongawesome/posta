// Posta's sign-in broker: the server side of "Connect with Posta"
// (docs/superpowers/specs/2026-12-18-connect-with-posta-broker-design.md).
//
// A channel connected with Posta's own platform app keeps the placeholder
// PLACEHOLDER where the app secret would be. Posta sends each request that
// carries it here instead of to the platform. The broker checks the licence,
// matches the request against RULES (the only requests Posta's app secrets
// may be used for), puts the secret in, sends it on, and returns the
// platform's answer. It stores no tokens and logs no bodies.
//
// Routes (under /broker, see cloudflare.config.ts):
//   POST /broker/forward          { licence, method, url, headers, body }
//   POST /broker/admin/licences   Authorization: Bearer ADMIN_TOKEN
//   GET  /broker/health

export const PLACEHOLDER = "{{posta.secret}}";
export const VERSION = 1;
/** Forwards per licence per UTC day. Generous: a channel needs a few a day. */
export const DAILY_LIMIT = 1000;
/** Largest forwarded body (sign-in forms are a few hundred bytes). */
export const MAX_BODY = 64 * 1024;

export interface Env {
  LICENCES: KVLike;
  ADMIN_TOKEN: string;
  /** Posta's sign-in page, the only redirect_uri allowed. */
  REDIRECT_URI: string;
  META_APP_ID?: string;
  META_APP_SECRET?: string;
  INSTAGRAM_APP_ID?: string;
  INSTAGRAM_APP_SECRET?: string;
  THREADS_APP_ID?: string;
  THREADS_APP_SECRET?: string;
  TIKTOK_CLIENT_KEY?: string;
  TIKTOK_CLIENT_SECRET?: string;
  LINKEDIN_CLIENT_ID?: string;
  LINKEDIN_CLIENT_SECRET?: string;
}

export interface KVLike {
  get(key: string): Promise<string | null>;
  put(key: string, value: string, opts?: { expirationTtl?: number }): Promise<void>;
}

/** Replaced in tests. */
export const hooks = {
  fetch: (url: string, init: RequestInit): Promise<Response> => fetch(url, init),
  now: (): number => Date.now(),
};

// ------------------------------------------------------------------ rules

/** Which app's ID and secret a rule uses. */
const APPS = {
  meta: { id: "META_APP_ID", secret: "META_APP_SECRET" },
  instagram: { id: "INSTAGRAM_APP_ID", secret: "INSTAGRAM_APP_SECRET" },
  threads: { id: "THREADS_APP_ID", secret: "THREADS_APP_SECRET" },
  tiktok: { id: "TIKTOK_CLIENT_KEY", secret: "TIKTOK_CLIENT_SECRET" },
  linkedin: { id: "LINKEDIN_CLIENT_ID", secret: "LINKEDIN_CLIENT_SECRET" },
} as const;
type AppName = keyof typeof APPS;

/** `code`: Meta's code swap, which has a `code` and no `grant_type`.
 * `revoke`: TikTok's revoke, which has neither. */
type Grant = string;

interface Rule {
  app: AppName;
  method: "GET" | "POST";
  host: string;
  path: RegExp;
  /** Allowed `grant_type` values, or the special `code` / `revoke`. */
  grants: Grant[];
  /** The parameter that names the app (`client_id`, `client_key`). */
  idParam: string;
}

/** The only requests Posta's app secrets are used for. Never add
 * `client_credentials` or any grant that returns an app token: that would
 * hand the caller control of Posta's app. Paths come from the providers in
 * crates/posta-core/src/providers. */
export const RULES: Rule[] = [
  // Facebook Pages and Instagram through Facebook Login (facebook.rs
  // exchange_long_lived; instagram_unified.rs exchange_code).
  { app: "meta", method: "GET", host: "graph.facebook.com", path: /^\/v\d+\.\d+\/oauth\/access_token$/, grants: ["code", "fb_exchange_token"], idParam: "client_id" },
  // Instagram Login (instagram.rs): code swap, then the long-lived token.
  { app: "instagram", method: "POST", host: "api.instagram.com", path: /^\/oauth\/access_token$/, grants: ["authorization_code"], idParam: "client_id" },
  { app: "instagram", method: "GET", host: "graph.instagram.com", path: /^\/(v\d+\.\d+\/)?access_token$/, grants: ["ig_exchange_token"], idParam: "client_id" },
  // Threads (threads.rs).
  { app: "threads", method: "POST", host: "graph.threads.net", path: /^\/(v\d+\.\d+\/)?oauth\/access_token$/, grants: ["authorization_code"], idParam: "client_id" },
  { app: "threads", method: "GET", host: "graph.threads.net", path: /^\/(v\d+\.\d+\/)?access_token$/, grants: ["th_exchange_token"], idParam: "client_id" },
  // TikTok (tiktok.rs): sign-in, refresh, revoke.
  { app: "tiktok", method: "POST", host: "open.tiktokapis.com", path: /^\/v2\/oauth\/token\/$/, grants: ["authorization_code", "refresh_token"], idParam: "client_key" },
  { app: "tiktok", method: "POST", host: "open.tiktokapis.com", path: /^\/v2\/oauth\/revoke\/$/, grants: ["revoke"], idParam: "client_key" },
  // LinkedIn (linkedin.rs): sign-in and refresh.
  { app: "linkedin", method: "POST", host: "www.linkedin.com", path: /^\/oauth\/v2\/accessToken$/, grants: ["authorization_code", "refresh_token"], idParam: "client_id" },
];

export function findRule(method: string, url: URL): Rule | undefined {
  if (url.protocol !== "https:" || url.port !== "" || url.username || url.password) return undefined;
  return RULES.find((r) => r.method === method && r.host === url.hostname && r.path.test(url.pathname));
}

// ------------------------------------------------------------- the request

/** A forward request from Posta. `body` is base64, or absent. */
export interface ForwardIn {
  licence: string;
  method: string;
  url: string;
  headers?: Record<string, string>;
  body?: string | null;
}

class Refused extends Error {
  code: string;
  status: number;
  constructor(code: string, message: string, status = 400) {
    super(message);
    this.code = code;
    this.status = status;
  }
}

/** The request's parameters, wherever they are, and how to rebuild it with
 * the secret in. */
interface Parsed {
  params: Map<string, string>;
  /** The secret is the Basic password, not a parameter. */
  basic: { id: string } | null;
  rebuild(secret: string): { url: string; init: RequestInit };
}

function b64decode(s: string): Uint8Array {
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function header(h: Record<string, string>, name: string): string | undefined {
  const k = Object.keys(h).find((x) => x.toLowerCase() === name);
  return k === undefined ? undefined : h[k];
}

/** One value per name; a repeated name is refused (no smuggling a second
 * `grant_type` past the check). */
function single(entries: Iterable<[string, string]>): Map<string, string> {
  const m = new Map<string, string>();
  for (const [k, v] of entries) {
    if (m.has(k)) throw new Refused("repeated_parameter", `the parameter ${k} appears twice`);
    m.set(k, v);
  }
  return m;
}

async function parse(f: ForwardIn, url: URL): Promise<Parsed> {
  const headers = f.headers ?? {};
  const accept = header(headers, "accept") ?? "application/json";
  const auth = header(headers, "authorization");
  let basic: { id: string } | null = null;
  if (auth !== undefined) {
    const m = /^Basic ([A-Za-z0-9+/=]+)$/.exec(auth);
    if (!m) throw new Refused("bad_authorization", "only a Basic Authorization header with the placeholder is forwarded");
    const decoded = new TextDecoder().decode(b64decode(m[1]));
    const i = decoded.indexOf(":");
    if (i < 0 || decoded.slice(i + 1) !== PLACEHOLDER) {
      throw new Refused("bad_authorization", "the Basic password must be the placeholder");
    }
    basic = { id: decoded.slice(0, i) };
  }
  const withAuth = (h: Record<string, string>, secret: string) => {
    if (basic) h["Authorization"] = "Basic " + btoa(`${basic.id}:${secret}`);
    return h;
  };

  if (f.method === "GET") {
    if (f.body) throw new Refused("unexpected_body", "a GET request has no body");
    const params = single(url.searchParams);
    return {
      params,
      basic,
      rebuild(secret) {
        const u = new URL(url.toString());
        for (const [k, v] of params) if (v === PLACEHOLDER) u.searchParams.set(k, secret);
        return { url: u.toString(), init: { method: "GET", headers: withAuth({ Accept: accept }, secret) } };
      },
    };
  }

  if (url.search) throw new Refused("unexpected_query", "a POST request carries its parameters in the body");
  const raw = f.body ? b64decode(f.body) : new Uint8Array();
  if (raw.length > MAX_BODY) throw new Refused("too_large", "the request body is too large", 413);
  const type = header(headers, "content-type") ?? "";
  if (type.startsWith("application/x-www-form-urlencoded")) {
    const params = single(new URLSearchParams(new TextDecoder().decode(raw)));
    return {
      params,
      basic,
      rebuild(secret) {
        const out = new URLSearchParams();
        for (const [k, v] of params) out.append(k, v === PLACEHOLDER ? secret : v);
        return {
          url: url.toString(),
          init: { method: "POST", headers: withAuth({ "Content-Type": "application/x-www-form-urlencoded", Accept: accept }, secret), body: out.toString() },
        };
      },
    };
  }
  if (type.startsWith("multipart/form-data")) {
    const form = await new Request("https://broker.invalid/", { method: "POST", headers: { "Content-Type": type }, body: raw }).formData();
    const entries: [string, string][] = [];
    for (const [k, v] of form) {
      if (typeof v !== "string") throw new Refused("file_in_form", "files are not forwarded");
      entries.push([k, v]);
    }
    const params = single(entries);
    return {
      params,
      basic,
      rebuild(secret) {
        const out = new FormData();
        for (const [k, v] of params) out.append(k, v === PLACEHOLDER ? secret : v);
        // fetch sets the multipart Content-Type with its own boundary.
        return { url: url.toString(), init: { method: "POST", headers: withAuth({ Accept: accept }, secret), body: out } };
      },
    };
  }
  throw new Refused("unsupported_body", "the body must be a URL-encoded or multipart form");
}

/** Checks the parsed request against its rule. Returns nothing; throws
 * `Refused` with the reason. */
export function check(rule: Rule, p: Parsed, env: Env): void {
  const appId = env[APPS[rule.app].id];
  if (!appId || !env[APPS[rule.app].secret]) {
    throw new Refused("not_configured", "Connect with Posta is not set up for this platform yet", 503);
  }
  // The placeholder only where the secret goes: `client_secret`, or the
  // Basic password. Anywhere else would send the secret somewhere it could
  // come back (a redirect address, a state value).
  for (const [k, v] of p.params) {
    if (v.includes(PLACEHOLDER) && !(k === "client_secret" && v === PLACEHOLDER)) {
      throw new Refused("placeholder_misplaced", `the placeholder may only be the client_secret, not ${k}`);
    }
  }
  const inParams = p.params.get("client_secret") === PLACEHOLDER;
  if (inParams === !!p.basic) {
    throw new Refused("placeholder_missing", "the request must carry the placeholder exactly once");
  }
  // The secret only goes with Posta's own app ID.
  const id = p.basic ? p.basic.id : p.params.get(rule.idParam);
  if (id !== undefined && id !== appId) throw new Refused("wrong_app", "the request names another app");
  if (id === undefined && rule.grants.some((g) => g !== "ig_exchange_token" && g !== "th_exchange_token")) {
    throw new Refused("wrong_app", `the request must name Posta's app (${rule.idParam})`);
  }
  // The grant.
  const grant = p.params.get("grant_type");
  let kind: string;
  if (grant !== undefined) kind = grant;
  else if (rule.grants.includes("code") && p.params.has("code")) kind = "code";
  else if (rule.grants.includes("revoke")) kind = "revoke";
  else kind = "";
  if (!rule.grants.includes(kind) || kind === "client_credentials") {
    throw new Refused("grant_refused", `this request type is not forwarded (${grant ?? "none"})`, 403);
  }
  if (kind === "revoke" && !p.params.has("token")) throw new Refused("grant_refused", "a revoke names the token");
  // The only return address is Posta's sign-in page.
  const redirect = p.params.get("redirect_uri");
  if (redirect !== undefined && redirect !== env.REDIRECT_URI) {
    throw new Refused("wrong_redirect", "the redirect address is not Posta's sign-in page");
  }
  if ((kind === "code" || kind === "authorization_code") && redirect === undefined) {
    throw new Refused("wrong_redirect", "a code swap names Posta's sign-in page as redirect_uri");
  }
}

// ---------------------------------------------------------------- licences

export async function sha256(s: string): Promise<string> {
  const d = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s));
  return [...new Uint8Array(d)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

export interface Licence {
  status: "active" | "revoked";
  kind: "paid" | "reviewer" | "test";
  note?: string;
  created: string;
}

async function licenceFor(env: Env, key: unknown): Promise<{ hash: string; licence: Licence }> {
  if (typeof key !== "string" || !/^posta_[a-z2-7]{26}$/.test(key)) {
    throw new Refused("licence_invalid", "the licence key is not valid", 401);
  }
  const hash = await sha256(key);
  const raw = await env.LICENCES.get(`licence:${hash}`);
  const licence = raw ? (JSON.parse(raw) as Licence) : null;
  if (!licence) throw new Refused("licence_invalid", "the licence key is not valid", 401);
  if (licence.status !== "active") throw new Refused("licence_inactive", "the licence is no longer active", 402);
  return { hash, licence };
}

async function countForward(env: Env, hash: string): Promise<void> {
  const day = new Date(hooks.now()).toISOString().slice(0, 10);
  const k = `count:${hash}:${day}`;
  const n = Number((await env.LICENCES.get(k)) ?? "0");
  if (n >= DAILY_LIMIT) throw new Refused("rate_limited", "too many sign-in requests today for this licence", 429);
  await env.LICENCES.put(k, String(n + 1), { expirationTtl: 2 * 24 * 3600 });
}

/** A new licence key: `posta_` and 26 base32 letters (130 bits). */
export function newLicenceKey(): string {
  const alphabet = "abcdefghijklmnopqrstuvwxyz234567";
  const bytes = crypto.getRandomValues(new Uint8Array(26));
  return "posta_" + [...bytes].map((b) => alphabet[b & 31]).join("");
}

// ------------------------------------------------------------------ routes

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", "Cache-Control": "no-store" },
  });
}

function refusal(e: Refused): Response {
  return json(e.status, { error: e.code, message: e.message });
}

/** Removes every copy of the secret from what goes back to Posta. */
function scrub(text: string, secret: string): string {
  return secret ? text.split(secret).join("[secret]") : text;
}

export async function forward(input: unknown, env: Env): Promise<Response> {
  if (!input || typeof input !== "object") throw new Refused("bad_request", "the request is not JSON");
  const f = input as ForwardIn;
  const { hash } = await licenceFor(env, f.licence);
  let url: URL;
  try {
    url = new URL(String(f.url));
  } catch {
    throw new Refused("bad_url", "the address is not valid");
  }
  const method = String(f.method).toUpperCase();
  const rule = findRule(method, url);
  if (!rule) throw new Refused("not_forwarded", `requests to ${url.hostname}${url.pathname} are not forwarded`, 403);
  const parsed = await parse({ ...f, method }, url);
  check(rule, parsed, env);
  await countForward(env, hash);
  const secret = env[APPS[rule.app].secret] as string;
  const { url: out, init } = parsed.rebuild(secret);
  let res: Response;
  try {
    res = await hooks.fetch(out, { ...init, redirect: "manual" });
  } catch {
    return json(502, { error: "platform_unreachable", message: "the platform could not be reached" });
  }
  const body = scrub(await res.text(), secret);
  return json(200, { status: res.status, contentType: res.headers.get("content-type") ?? "", body });
}

function sameText(a: string, b: string): boolean {
  if (!a || a.length !== b.length) return false;
  let d = 0;
  for (let i = 0; i < a.length; i++) d |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return d === 0;
}

/** Create or revoke a licence key by hand (reviewer, test and invite
 * keys). */
export async function admin(req: Request, env: Env): Promise<Response> {
  const auth = req.headers.get("authorization") ?? "";
  if (!sameText(auth, `Bearer ${env.ADMIN_TOKEN}`)) return json(401, { error: "unauthorized" });
  const b = (await req.json().catch(() => null)) as Record<string, unknown> | null;
  if (!b) throw new Refused("bad_request", "the request is not JSON");
  if (b.action === "create") {
    const kind = b.kind;
    if (kind !== "paid" && kind !== "reviewer" && kind !== "test") throw new Refused("bad_kind", "kind is paid, reviewer or test");
    const key = newLicenceKey();
    const hash = await sha256(key);
    const licence: Licence = { status: "active", kind, created: new Date(hooks.now()).toISOString() };
    if (typeof b.note === "string") licence.note = b.note.slice(0, 200);
    await env.LICENCES.put(`licence:${hash}`, JSON.stringify(licence));
    return json(200, { licence: key, hash });
  }
  if (b.action === "revoke") {
    const hash = typeof b.licence === "string" ? await sha256(b.licence) : b.hash;
    if (typeof hash !== "string") throw new Refused("bad_request", "name the licence or its hash");
    const raw = await env.LICENCES.get(`licence:${hash}`);
    if (!raw) return json(404, { error: "not_found" });
    const licence = JSON.parse(raw) as Licence;
    licence.status = "revoked";
    await env.LICENCES.put(`licence:${hash}`, JSON.stringify(licence));
    return json(200, { hash, status: "revoked" });
  }
  throw new Refused("bad_action", "action is create or revoke");
}

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    const { pathname } = new URL(req.url);
    try {
      if (req.method === "GET" && pathname === "/broker/health") return json(200, { ok: true, version: VERSION });
      if (req.method === "POST" && pathname === "/broker/forward") {
        const input = await req.json().catch(() => null);
        return await forward(input, env);
      }
      if (req.method === "POST" && pathname === "/broker/admin/licences") return await admin(req, env);
      return json(404, { error: "not_found" });
    } catch (e) {
      if (e instanceof Refused) return refusal(e);
      return json(500, { error: "internal", message: "the broker failed" });
    }
  },
};
