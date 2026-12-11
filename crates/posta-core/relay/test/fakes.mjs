// Stand-ins for the Durable Object storage, R2 and the desktop's signing,
// shared by the Worker tests and the end-to-end harness.
import { webcrypto } from "node:crypto";

const subtle = globalThis.crypto?.subtle ?? webcrypto.subtle;
const enc = new TextEncoder();

/** Yields to other events, as an await on real storage would. */
export const tick = () => new Promise((r) => setImmediate(r));

/** The Durable Object storage API the relay uses (get, put, delete, list,
 * setAlarm), over a Map that outlives an instance (a restart). Every call
 * yields, so tests see the interleavings that real awaits allow. */
export class FakeStorage {
  constructor() {
    this.map = new Map();
    this.alarm = null;
    this.puts = 0;
    /** Throw on every put after this many (a crash). */
    this.failPutAfter = null;
    /** Every put, in order: [key, value]. */
    this.log = [];
    /** Storage operations so far, in order: [op, key or prefix]. */
    this.ops = [];
    this.gates = [];
  }
  /** Stops the first later operation for which `match(op, key, n)` is true
   * (`n` counts operations from now) until `release()` is called:
   * `{reached, release}`, `reached` resolving when it has stopped there.
   * Tests use it to put another event exactly at that point. */
  pauseAt(match) {
    let reached;
    let release;
    const g = {
      match,
      from: this.ops.length,
      reached: new Promise((r) => (reached = r)),
      released: new Promise((r) => (release = r)),
    };
    g.hit = reached;
    this.gates.push(g);
    const cancel = () => {
      const i = this.gates.indexOf(g);
      if (i >= 0) this.gates.splice(i, 1);
    };
    return { reached: g.reached, release, cancel };
  }
  async gate(op, key) {
    await tick();
    this.ops.push([op, key]);
    const n = this.ops.length - 1;
    const g = this.gates.find((x) => x.match(op, key, n - x.from));
    if (g) {
      this.gates.splice(this.gates.indexOf(g), 1);
      g.hit();
      await g.released;
    }
  }
  /** `get(key)`, or `get([keys])` (at most 128) for a Map of those found. */
  async get(k) {
    if (Array.isArray(k)) {
      if (k.length > 128) throw new Error("get: more than 128 keys");
      await this.gate("get", k.join(","));
      const out = new Map();
      for (const x of k) if (this.map.has(x)) out.set(x, structuredClone(this.map.get(x)));
      return out;
    }
    await this.gate("get", k);
    const v = this.map.get(k);
    return v === undefined ? undefined : structuredClone(v);
  }
  /** `put(key, value)`, or `put({key: value, ...})` (at most 128, all or
   * none: one put as far as `failPutAfter` goes). */
  async put(k, v) {
    const entries = typeof k === "string" ? [[k, v]] : Object.entries(k);
    if (entries.length > 128) throw new Error("put: more than 128 entries");
    await this.gate("put", entries.map(([x]) => x).join(","));
    this.puts++;
    if (this.failPutAfter !== null && this.puts > this.failPutAfter) {
      throw new Error("storage stopped (simulated crash)");
    }
    for (const [x, y] of entries) {
      this.map.set(x, structuredClone(y));
      this.log.push([x, structuredClone(y)]);
    }
  }
  /** `delete(key)`, or `delete([keys])` (at most 128) for the count. */
  async delete(k) {
    if (Array.isArray(k)) {
      if (k.length > 128) throw new Error("delete: more than 128 keys");
      await this.gate("delete", k.join(","));
      let n = 0;
      for (const x of k) if (this.map.delete(x)) n++;
      return n;
    }
    await this.gate("delete", k);
    return this.map.delete(k);
  }
  async list({ prefix }) {
    await this.gate("list", prefix);
    return new Map(
      [...this.map]
        .filter(([k]) => k.startsWith(prefix))
        .sort(([a], [b]) => (a < b ? -1 : 1))
        .map(([k, v]) => [k, structuredClone(v)]),
    );
  }
  async setAlarm(t) {
    this.alarm = t;
  }
  async getAlarm() {
    return this.alarm;
  }
}

/** An R2 bucket binding: `get(key, {range})`, `head`, `put`, `delete`.
 * Objects are strings, byte arrays, or `{bytes, type}`. Every call is
 * counted in `calls`. */
export class FakeBucket {
  constructor(objects = {}) {
    this.objects = objects;
    this.calls = [];
  }
  entry(key) {
    const o = this.objects[key];
    if (o === undefined) return null;
    if (typeof o === "string") return { bytes: enc.encode(o), type: undefined };
    if (o instanceof Uint8Array) return { bytes: o, type: undefined };
    return { bytes: typeof o.bytes === "string" ? enc.encode(o.bytes) : o.bytes, type: o.type };
  }
  meta(key, e) {
    return {
      key,
      size: e.bytes.byteLength,
      httpEtag: `"etag-${key.length}"`,
      httpMetadata: e.type ? { contentType: e.type } : {},
    };
  }
  async head(key) {
    await tick();
    this.calls.push(["head", key]);
    const e = this.entry(key);
    return e ? this.meta(key, e) : null;
  }
  async get(key, opts = {}) {
    await tick();
    this.calls.push(["get", key, opts.range ?? null]);
    const e = this.entry(key);
    if (!e) return null;
    let bytes = e.bytes;
    const r = opts.range;
    if (r) {
      const size = bytes.byteLength;
      const start = r.suffix !== undefined ? Math.max(0, size - r.suffix) : r.offset;
      if (start >= size) throw new Error("The requested range is not satisfiable (10039)");
      const end = r.length !== undefined ? Math.min(size, start + r.length) : size;
      bytes = bytes.slice(start, end);
    }
    const copy = new Uint8Array(bytes);
    return {
      ...this.meta(key, e),
      range: r ?? undefined,
      body: new Blob([copy]).stream(),
      arrayBuffer: async () => copy.buffer.slice(0),
    };
  }
  async put(key, value, opts = {}) {
    await tick();
    this.calls.push(["put", key]);
    this.objects[key] = { bytes: value, type: opts.httpMetadata?.contentType };
  }
  async delete(keys) {
    await tick();
    this.calls.push(["delete", keys]);
    for (const k of Array.isArray(keys) ? keys : [keys]) delete this.objects[k];
  }
}

export function b64(bytes) {
  return Buffer.from(bytes).toString("base64");
}

export function randomKey() {
  return b64(webcrypto.getRandomValues(new Uint8Array(32)));
}

async function hexDigest(text) {
  return Buffer.from(await subtle.digest("SHA-256", enc.encode(text))).toString("hex");
}

async function hmacHex(keyB64, text) {
  const key = await subtle.importKey(
    "raw",
    Buffer.from(keyB64, "base64"),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  return Buffer.from(await subtle.sign("HMAC", key, enc.encode(text))).toString("hex");
}

/** Headers of a signed desktop request (as relay/client.rs signs). */
export async function signedHeaders(keyB64, method, path, body, timeSecs, nonce) {
  const msg = `${method}\n${path}\n${await hexDigest(body)}\n${timeSecs}\n${nonce}`;
  return {
    "x-posta-time": String(timeSecs),
    "x-posta-nonce": nonce,
    "x-posta-signature": await hmacHex(keyB64, msg),
    "content-type": "application/json",
  };
}

/** Whether a reply carries the relay's signature for `nonce`. */
export async function replyOk(keyB64, nonce, body, header) {
  return header === (await hmacHex(keyB64, `reply\n${nonce}\n${await hexDigest(body)}`));
}
