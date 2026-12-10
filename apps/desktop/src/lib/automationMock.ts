// Browser-preview versions of the automation commands (feeds, webhooks,
// the local HTTP API, media from a web address). Same shapes as the Rust
// side; nothing here touches the network except where noted.

import { PostaError } from "./errors";
import type { Feed, FeedCheck, FeedInput, LocalApiChange, LocalApiStatus, Media, Post, Webhook, WebhookDelivery, WebhookEvent, WebhookInput } from "./types";

interface Env {
  channelIds: () => string[];
  addMedia: (m: Media) => void;
  addDraft: (channelId: string, content: string) => Post;
  changed: () => void;
}

const uuid = () => crypto.randomUUID();
const iso = (d: Date) => d.toISOString();
const delay = (ms = 120) => new Promise((r) => setTimeout(r, ms));

const DEFAULT_TEMPLATE = "{title}\n\n{link}";
const MIN_INTERVAL = 15;
const MAX_INTERVAL = 1440;

function checkWebAddress(raw: string, what: string): URL {
  let u: URL;
  try {
    u = new URL(raw.trim());
  } catch {
    throw new PostaError("invalid", `The ${what} is not a web address. It should start with https://`);
  }
  if (u.protocol !== "http:" && u.protocol !== "https:") throw new PostaError("invalid", `The ${what} must start with http:// or https://`);
  return u;
}

const randomToken = () => "posta_" + Array.from(crypto.getRandomValues(new Uint8Array(32)), (b) => b.toString(16).padStart(2, "0")).join("");

export function makeAutomationMock(env: Env) {
  const minutesAgo = (m: number) => iso(new Date(Date.now() - m * 60_000));
  const ids = env.channelIds();
  const sample: Feed[] = ids.length
    ? [
        {
          id: uuid(),
          url: "https://studio.example.com/journal/feed.xml",
          title: "Studio journal",
          channelIds: ids.slice(0, 2),
          template: "New on the journal: {title}\n\n{link}",
          mode: "draft",
          enabled: true,
          intervalMinutes: 60,
          checkedAt: minutesAgo(22),
          nextCheckAt: iso(new Date(Date.now() + 38 * 60_000)),
          failures: 0,
          lastError: null,
          note: null,
          postedCount: 3,
          lastPostedAt: minutesAgo(60 * 26),
          createdAt: minutesAgo(60 * 24 * 9),
          updatedAt: minutesAgo(22),
        },
      ]
    : [];
  let feeds: Feed[] = sample;
  let hooks: Webhook[] = [];
  const secrets = new Map<string, boolean>();
  const log = new Map<string, WebhookDelivery[]>();
  let deliveryId = 1;
  let api: LocalApiStatus = {
    enabled: false,
    port: 8765,
    running: false,
    address: null,
    error: null,
    hasToken: false,
  };

  const requireFeed = (id: string) => {
    const f = feeds.find((x) => x.id === id);
    if (!f) throw new PostaError("not_found", `Could not find feed ${id}. It may have been deleted.`);
    return f;
  };
  const requireHook = (id: string) => {
    const h = hooks.find((x) => x.id === id);
    if (!h) throw new PostaError("not_found", `Could not find webhook ${id}. It may have been deleted.`);
    return h;
  };
  const checkChannels = (channelIds: string[], required: boolean) => {
    if (required && channelIds.length === 0) throw new PostaError("invalid", "Choose at least one channel to post to");
    const known = new Set(env.channelIds());
    for (const c of channelIds) if (!known.has(c)) throw new PostaError("not_found", `Could not find channel ${c}. It may have been deleted.`);
  };
  const withLast = (h: Webhook): Webhook => ({
    ...structuredClone(h),
    lastDelivery: log.get(h.id)?.[0] ?? null,
  });

  return {
    async feeds(): Promise<Feed[]> {
      await delay(60);
      return structuredClone(feeds);
    },

    async save_feed(args: { feed: FeedInput }): Promise<Feed> {
      await delay(400);
      const a = args.feed;
      const url = checkWebAddress(a.url, "feed address").toString();
      checkChannels(a.channelIds, true);
      const interval = a.intervalMinutes ?? 60;
      if (interval < MIN_INTERVAL || interval > MAX_INTERVAL) throw new PostaError("invalid", `Check a feed every ${MIN_INTERVAL} to ${MAX_INTERVAL} minutes`);
      const template = a.template?.trim() ? a.template : DEFAULT_TEMPLATE;
      const now = iso(new Date());
      const existing = a.id ? requireFeed(a.id) : null;
      // In the preview, any address ending in .xml, /feed, /rss or .atom "is" a feed.
      if (!/(\.xml|\/feed\/?|\/rss\/?|\.atom|\.rss)$/i.test(new URL(url).pathname)) {
        throw new PostaError("invalid", "This address is not an RSS or Atom feed. (In the browser preview, use an address ending in /feed or .xml.)");
      }
      const f: Feed = existing
        ? {
            ...existing,
            url,
            channelIds: a.channelIds,
            template,
            mode: a.mode,
            enabled: a.enabled ?? existing.enabled,
            intervalMinutes: interval,
            updatedAt: now,
          }
        : {
            id: uuid(),
            url,
            title: new URL(url).hostname.replace(/^www\./, ""),
            channelIds: a.channelIds,
            template,
            mode: a.mode,
            enabled: a.enabled ?? true,
            intervalMinutes: interval,
            checkedAt: now,
            nextCheckAt: iso(new Date(Date.now() + interval * 60_000)),
            failures: 0,
            lastError: null,
            note: null,
            postedCount: 0,
            lastPostedAt: null,
            createdAt: now,
            updatedAt: now,
          };
      feeds = existing ? feeds.map((x) => (x.id === f.id ? f : x)) : [...feeds, f];
      return structuredClone(f);
    },

    async remove_feed(args: { id: string }): Promise<void> {
      await delay();
      requireFeed(args.id);
      feeds = feeds.filter((f) => f.id !== args.id);
    },

    /** In the preview, every check finds one new item. */
    async check_feed(args: { id: string }): Promise<FeedCheck> {
      await delay(600);
      const f = requireFeed(args.id);
      if (!f.enabled) throw new PostaError("invalid", "This feed is turned off. Turn it on to check it.");
      const title = "A new item from the preview";
      const link = `${new URL(f.url).origin}/journal/${Date.now()}`;
      const text = f.template.replaceAll("{title}", title).replaceAll("{link}", link).replaceAll("{summary}", "A short summary.");
      const posts = f.channelIds.map((c) => env.addDraft(c, text));
      const now = iso(new Date());
      Object.assign(f, {
        checkedAt: now,
        nextCheckAt: iso(new Date(Date.now() + f.intervalMinutes * 60_000)),
        failures: 0,
        lastError: null,
        postedCount: f.postedCount + 1,
        lastPostedAt: now,
        note: null,
      });
      env.changed();
      return {
        feed: structuredClone(f),
        notModified: false,
        newItems: 1,
        posts,
        skipped: 0,
      };
    },

    async webhooks(): Promise<Webhook[]> {
      await delay(60);
      return hooks.map(withLast);
    },

    async save_webhook(args: { webhook: WebhookInput }): Promise<Webhook> {
      await delay(300);
      const a = args.webhook;
      const u = checkWebAddress(a.url, "webhook address");
      const events = a.events.filter((e) => e !== "test");
      if (events.length === 0) throw new PostaError("invalid", "Choose at least one event to send");
      checkChannels(a.channelIds, false);
      if (a.secret && a.secret.length < 16) throw new PostaError("invalid", "The signing secret must be at least 16 characters");
      const now = iso(new Date());
      const existing = a.id ? requireHook(a.id) : null;
      const id = existing?.id ?? uuid();
      if (a.secret !== undefined && a.secret !== null) secrets.set(id, a.secret !== "");
      const h: Webhook = {
        id,
        name: a.name.trim() || u.hostname,
        url: u.toString(),
        events,
        channelIds: a.channelIds,
        enabled: a.enabled ?? existing?.enabled ?? true,
        hasSecret: secrets.get(id) ?? false,
        lastDelivery: null,
        createdAt: existing?.createdAt ?? now,
        updatedAt: now,
      };
      hooks = existing ? hooks.map((x) => (x.id === id ? h : x)) : [...hooks, h];
      return withLast(h);
    },

    async remove_webhook(args: { id: string }): Promise<void> {
      await delay();
      requireHook(args.id);
      hooks = hooks.filter((h) => h.id !== args.id);
      log.delete(args.id);
      secrets.delete(args.id);
    },

    /** The preview sends nothing: addresses on example.com "fail", others are "delivered". */
    async test_webhook(args: { id: string }): Promise<WebhookDelivery> {
      await delay(700);
      const h = requireHook(args.id);
      const fails = /(^|\.)example\.(com|org|net)$/.test(new URL(h.url).hostname);
      const now = iso(new Date());
      const d: WebhookDelivery = {
        id: deliveryId++,
        webhookId: h.id,
        deliveryId: uuid(),
        event: "test" satisfies WebhookEvent,
        postId: null,
        outcome: fails ? "failed" : "delivered",
        attempts: 1,
        statusCode: fails ? 404 : 200,
        message: fails ? "The receiver answered 404 Not Found." : null,
        createdAt: now,
        finishedAt: now,
      };
      log.set(h.id, [d, ...(log.get(h.id) ?? [])].slice(0, 20));
      return d;
    },

    async webhook_deliveries(args: { id: string }): Promise<WebhookDelivery[]> {
      await delay(60);
      requireHook(args.id);
      return structuredClone(log.get(args.id) ?? []);
    },

    async local_api_status(): Promise<LocalApiStatus> {
      await delay(60);
      return { ...api };
    },

    async set_local_api(args: { enabled: boolean; port?: number }): Promise<LocalApiChange> {
      await delay(250);
      const port = args.port ?? api.port;
      if (!Number.isInteger(port) || port < 1024 || port > 65535) throw new PostaError("invalid", "Choose a port from 1024 to 65535");
      let token: string | null = null;
      if (args.enabled && !api.hasToken) token = randomToken();
      api = {
        enabled: args.enabled,
        port,
        running: args.enabled,
        address: args.enabled ? `http://127.0.0.1:${port}` : null,
        error: null,
        hasToken: api.hasToken || !!token,
      };
      return { status: { ...api }, token };
    },

    async regenerate_local_api_token(): Promise<string> {
      await delay(200);
      api = { ...api, hasToken: true };
      return randomToken();
    },

    /** The preview makes a placeholder picture instead of downloading. */
    async upload_media_from_url(args: { url: string }): Promise<Media> {
      await delay(500);
      const u = checkWebAddress(args.url, "address");
      const name = u.pathname.split("/").pop() || "image";
      if (!/\.(png|jpe?g|gif|webp|mp4|mov)$/i.test(name)) throw new PostaError("invalid", "This address is not an image or a video. (In the browser preview, use one ending in .jpg, .png or .mp4.)");
      const video = /\.(mp4|mov)$/i.test(name);
      const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="900"><rect width="100%" height="100%" fill="#e8e6e1"/><text x="50%" y="50%" font-family="sans-serif" font-size="48" text-anchor="middle" fill="#6b6b68">${name.replace(/[<&>"]/g, "")}</text></svg>`;
      const m: Media = {
        id: uuid(),
        path: video ? name : `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`,
        mime: video ? "video/mp4" : "image/png",
        size: 48_000,
        width: video ? null : 1200,
        height: video ? null : 900,
        alt: null,
        name,
        createdAt: iso(new Date()),
      };
      env.addMedia(m);
      env.changed();
      return structuredClone(m);
    },
  };
}
