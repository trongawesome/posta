// In-memory stand-in for posta-core, used when the UI runs in a plain browser
// (`pnpm dev`). It takes and returns the same shapes as the Tauri commands and
// follows the core's rules where the UI can notice them (status changes, the
// late window, what can be edited). A small timer plays the scheduler.
//
// Add `?empty` to the URL to start with no channels (first-run screen).
//
// Platforms: Bluesky, Mastodon and Mock match what posta-core really has
// today. X, LinkedIn, Facebook, Instagram and TikTok are mocked the way the
// core's browser sign-in (begin_connect / finish_connect) works for them.
// Commands use the core's names and shapes; api.ts maps them for the screens.

import { addDays, setHours, setMinutes, startOfWeek, subDays, subHours } from "date-fns";
import { PostaError } from "./errors";
import { countStored } from "./text";
import type {
  AccountOption,
  AppCredentialStatus,
  Attempt,
  BucketConfig,
  Channel,
  ConnectOutcome,
  ConnectStart,
  LateAction,
  Media,
  MediaRef,
  NewPost,
  Post,
  PostPatch,
  PostStatus,
  ProviderInfo,
  SchedulerStatus,
  SendFrom,
  SettingField,
  ThreadEdit,
} from "./types";

const uuid = () => crypto.randomUUID();
const iso = (d: Date) => d.toISOString();
const delay = (ms = 120) => new Promise((r) => setTimeout(r, ms));

// ---------------------------------------------------------------- providers

/** A setting field in the core's shape. */
function sf(key: string, label: string, kind: SettingField["kind"], extra: Partial<SettingField> = {}): SettingField {
  return { key, label, kind, required: false, hint: null, options: [], optionsTool: null, defaultValue: null, maxLength: null, ...extra };
}
const opts = (...pairs: [string, string][]) => pairs.map(([value, label]) => ({ value, label }));

function redirectFor(provider: string): string {
  switch (provider) {
    case "x":
      return "http://127.0.0.1:17321/callback";
    case "tiktok":
    case "facebook":
      return "http://localhost:17321/callback";
    default:
      // LinkedIn and Instagram want https: a small bounce page hands the code back to the app.
      return "https://posta.undivided.app/oauth/";
  }
}

/** The 0.2 additions every provider has, with the core's defaults. */
function base(p: Pick<ProviderInfo, "id" | "name" | "authKind" | "fields" | "maxLength" | "supportsThreads" | "supportsMedia"> & Partial<ProviderInfo>): ProviderInfo {
  return {
    editor: "normal",
    settingsFields: [],
    tools: [],
    platformScheduling: null,
    needsMediaHost: false,
    accountSelection: false,
    oauth: p.authKind === "oauth" ? { redirectUri: redirectFor(p.id), anyPort: false, scopes: [] } : null,
    ...p,
  };
}

const app = (idLabel: string, secretLabel?: string): ProviderInfo["fields"] => [
  { key: "client_id", label: idLabel, kind: "text", hint: null, defaultValue: null, required: true },
  ...(secretLabel ? [{ key: "client_secret", label: secretLabel, kind: "password" as const, hint: null, defaultValue: null, required: true }] : []),
];

const providers: ProviderInfo[] = [
  base({
    id: "bluesky",
    name: "Bluesky",
    authKind: "fields",
    maxLength: 300,
    supportsThreads: true,
    supportsMedia: true,
    fields: [
      { key: "service", label: "Service", kind: "text", hint: "https://bsky.social unless you use another server", defaultValue: "https://bsky.social", required: false },
      { key: "identifier", label: "Handle or email", kind: "text", hint: "for example you.bsky.social", required: true },
      { key: "password", label: "App password", kind: "password", hint: "Create one in Bluesky under Settings > Privacy and security > App passwords", required: true },
    ],
  }),
  base({
    id: "mastodon",
    name: "Mastodon",
    authKind: "fields",
    maxLength: 500,
    supportsThreads: true,
    supportsMedia: true,
    fields: [
      { key: "instanceUrl", label: "Instance address", kind: "text", hint: "for example https://mastodon.social", required: true },
      { key: "accessToken", label: "Access token", kind: "password", hint: "Preferences > Development > New application, with read and write scopes", required: true },
    ],
    settingsFields: [
      sf("visibility", "Visibility", "select", { defaultValue: "public", options: opts(["public", "Public"], ["unlisted", "Quiet public"], ["private", "Followers only"]) }),
      sf("spoiler", "Content warning", "text", { hint: "Optional. Readers see this first and tap to show the post." }),
    ],
  }),
  base({
    id: "x",
    name: "X",
    authKind: "oauth",
    maxLength: 280,
    supportsThreads: true,
    supportsMedia: true,
    fields: app("Client ID"),
    settingsFields: [
      sf("whoCanReply", "Who can reply", "select", {
        defaultValue: "everyone",
        options: opts(["everyone", "Everyone"], ["following", "Accounts you follow"], ["mentionedUsers", "Only accounts you mention"]),
      }),
    ],
  }),
  base({
    id: "linkedin",
    name: "LinkedIn",
    authKind: "oauth",
    maxLength: 3000,
    supportsThreads: false,
    supportsMedia: true,
    fields: app("Client ID", "Client secret"),
    settingsFields: [sf("visibility", "Who can see this post", "select", { defaultValue: "PUBLIC", options: opts(["PUBLIC", "Anyone"], ["CONNECTIONS", "Connections only"]) })],
  }),
  base({
    id: "facebook",
    name: "Facebook Page",
    authKind: "oauth",
    maxLength: 63206,
    supportsThreads: false,
    supportsMedia: true,
    fields: app("App ID", "App secret"),
    accountSelection: true,
    platformScheduling: { minLeadMinutes: 10, maxLeadMinutes: 30 * 24 * 60 },
  }),
  base({
    id: "instagram",
    name: "Instagram",
    authKind: "oauth",
    maxLength: 2200,
    supportsThreads: false,
    supportsMedia: true,
    fields: app("Instagram App ID", "Instagram app secret"),
    accountSelection: true,
    needsMediaHost: true,
    settingsFields: [
      sf("postType", "Post as", "select", { defaultValue: "post", options: opts(["post", "Post"], ["reel", "Reel"], ["story", "Story"]) }),
      sf("collaborators", "Collaborators", "text", { hint: "Up to 3 usernames, separated by commas" }),
    ],
  }),
  base({
    id: "tiktok",
    name: "TikTok",
    authKind: "oauth",
    maxLength: 2200,
    supportsThreads: false,
    supportsMedia: true,
    fields: app("Client key", "Client secret"),
    // TikTok's posting-screen rules: no default privacy, everything off.
    settingsFields: [
      sf("privacy", "Who can see this video", "select", {
        required: true,
        hint: "Until TikTok reviews your app, posts can only be private (Only me).",
        options: opts(["PUBLIC_TO_EVERYONE", "Everyone"], ["MUTUAL_FOLLOW_FRIENDS", "Friends"], ["FOLLOWER_OF_CREATOR", "Followers"], ["SELF_ONLY", "Only me"]),
      }),
      sf("allowComment", "Allow comments", "checkbox", { defaultValue: false }),
      sf("allowDuet", "Allow Duet", "checkbox", { defaultValue: false }),
      sf("allowStitch", "Allow Stitch", "checkbox", { defaultValue: false }),
      sf("board", "Playlist", "select", { optionsTool: "playlists", hint: "Optional. The list comes from your TikTok account." }),
    ],
    tools: [{ name: "playlists", description: "The account's playlists, as {value, label}" }],
  }),
  base({
    // The core registers this one only with POSTA_ENABLE_MOCK=1.
    id: "mock",
    name: "Mock (testing)",
    authKind: "fields",
    maxLength: 500,
    supportsThreads: true,
    supportsMedia: true,
    fields: [{ key: "name", label: "Account name", kind: "text", hint: "Any name; nothing is sent anywhere", required: true }],
  }),
];

// ---------------------------------------------------------------- media

function swatch(a: string, b: string, label: string, w = 1200, h = 900) {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">
<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${a}"/><stop offset="1" stop-color="${b}"/></linearGradient></defs>
<rect width="${w}" height="${h}" fill="url(#g)"/>
<circle cx="${w * 0.72}" cy="${h * 0.34}" r="${h * 0.16}" fill="#fff" fill-opacity=".35"/>
<path d="M0 ${h * 0.78} Q ${w * 0.3} ${h * 0.6} ${w * 0.55} ${h * 0.76} T ${w} ${h * 0.7} V ${h} H 0Z" fill="#000" fill-opacity=".12"/>
<text x="${w * 0.06}" y="${h * 0.14}" font-family="system-ui,sans-serif" font-size="${h * 0.06}" fill="#fff" fill-opacity=".8">${label}</text>
</svg>`;
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

const now = new Date();
const weekStart = startOfWeek(now, { weekStartsOn: 1 });
const at = (dayOffset: number, h: number, m = 0) => setMinutes(setHours(addDays(weekStart, dayOffset), h), m);

let media: Media[] = [
  { id: uuid(), path: swatch("#F4C9A8", "#D98E73", "studio-morning.jpg"), mime: "image/jpeg", size: 482_113, width: 1200, height: 900, alt: "Morning light in the studio", createdAt: iso(subDays(now, 0)) },
  { id: uuid(), path: swatch("#B9D3E8", "#6C93B8", "launch-teaser.png"), mime: "image/png", size: 1_204_551, width: 1200, height: 900, alt: null, createdAt: iso(subDays(now, 0)) },
  { id: uuid(), path: swatch("#CFE3C4", "#7FA66E", "workshop-1.jpg"), mime: "image/jpeg", size: 655_020, width: 1200, height: 900, alt: "Workshop table with prototypes", createdAt: iso(subDays(now, 2)) },
  { id: uuid(), path: swatch("#E5D4F0", "#9A7DB8", "team-photo.jpg"), mime: "image/jpeg", size: 903_774, width: 1200, height: 900, alt: null, createdAt: iso(subDays(now, 2)) },
  { id: uuid(), path: "/sample/demo-clip.mp4", mime: "video/mp4", size: 7_529, width: 640, height: 360, alt: null, createdAt: iso(subDays(now, 9)) },
  { id: uuid(), path: "/sample/vertical-clip.mp4", mime: "video/mp4", size: 17_968, width: 360, height: 640, alt: null, createdAt: iso(subDays(now, 9)) },
  { id: uuid(), path: swatch("#F6E7A6", "#D9B75B", "newsletter-cover.png"), mime: "image/png", size: 342_600, width: 1200, height: 900, alt: null, createdAt: iso(subDays(now, 9)) },
];

const toRef = (m: Media): MediaRef => ({ id: m.id, path: m.path, mime: m.mime, alt: m.alt ?? null });

// ---------------------------------------------------------------- channels

const emptyStart = typeof window !== "undefined" && new URLSearchParams(window.location.search).has("empty");

let channels: Channel[] = emptyStart
  ? []
  : [
      { id: uuid(), provider: "x", name: "Maya Lindqvist", username: "maya_builds", avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 40)) },
      { id: uuid(), provider: "linkedin", name: "Maya Lindqvist", username: "maya-lindqvist", avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 40)) },
      { id: uuid(), provider: "facebook", name: "Lindqvist Studio", username: null, avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 21)) },
      { id: uuid(), provider: "instagram", name: "Lindqvist Studio", username: "lindqvist.studio", avatarUrl: null, disabled: false, needsReconnect: true, createdAt: iso(subDays(now, 21)) },
      { id: uuid(), provider: "bluesky", name: "Maya", username: "maya.bsky.social", avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 12)) },
      { id: uuid(), provider: "tiktok", name: "Lindqvist Studio", username: "lindqvist.studio", avatarUrl: null, disabled: true, needsReconnect: false, createdAt: iso(subDays(now, 5)) },
    ];

const infoOf = (provider: string) => providers.find((p) => p.id === provider);

/** Where a scheduled root post is sent from (the core's plan_send_from). */
function planSendFrom(provider: string, publishAt: string | null | undefined, hasThread: boolean): SendFrom {
  const ps = infoOf(provider)?.platformScheduling;
  if (!publishAt || !ps || hasThread) return "this_computer";
  return new Date(publishAt).getTime() - Date.now() >= ps.minLeadMinutes * 60_000 ? "platform" : "this_computer";
}

// ---------------------------------------------------------------- posts

function seedPost(channelIdx: number, content: string, when: Date, status: PostStatus, mediaIdx: number[] = [], extra: Partial<Post> = {}): Post {
  const ch = channels[channelIdx];
  return {
    id: uuid(),
    groupId: uuid(),
    channelId: ch.id,
    parentId: null,
    content,
    media: mediaIdx.map((i) => toRef(media[i])),
    settings: {},
    status,
    publishAt: iso(when),
    publishedAt: status === "published" ? iso(when) : null,
    releaseUrl: status === "published" ? "https://example.com/post" : null,
    error: null,
    sendFrom: status === "scheduled" ? planSendFrom(ch.provider, iso(when), false) : "this_computer",
    createdAt: iso(subDays(when, 2)),
    updatedAt: iso(subDays(when, 1)),
    ...extra,
  };
}

let posts: Post[] = emptyStart
  ? []
  : [
      seedPost(0, "Shipping the new export flow today. Two clicks instead of seven, and it finally remembers your last folder.", at(0, 9, 30), "published", [1]),
      seedPost(1, "Three things I learned running our first in-person workshop: start with the mess, let people touch the prototype early, and end ten minutes before you think you should.", at(0, 12), "published", [2]),
      seedPost(2, "We’re open late on Thursday for the winter market. Come say hello and see the new ceramics line.", at(1, 10), "published", [0]),
      seedPost(0, "Small thread on how we price custom commissions, since a few of you asked.", at(1, 16, 15), "failed", [], { error: "X rejected the request: the access token has expired. Reconnect the channel and try again." }),
      seedPost(1, "Hiring: we’re looking for a part-time studio assistant, two days a week. Details on the website.", at(2, 8, 45), "published"),
      seedPost(0, "Behind the scenes from this week’s photo shoot.", subHours(now, 2), "scheduled", [3]),
      seedPost(2, "Gift cards are back for the holidays, available in the shop and online.", at(3, 11), "scheduled", [6]),
      seedPost(0, "Quick poll: would you rather see more process videos or finished pieces?", at(3, 17, 30), "scheduled"),
      seedPost(1, "Reflecting on a year of running a small studio. Notes on what worked, what didn’t, and what we’re changing in January.", at(4, 9), "scheduled", [2, 3]),
      seedPost(0, "Friday studio playlist is up. Mostly piano, some rain.", at(4, 15), "draft"),
      seedPost(2, "Closed Saturday for inventory. Back Sunday at 10.", at(5, 9), "scheduled"),
      seedPost(1, "Draft: what a good client brief looks like, with an example you can copy.", at(6, 10, 30), "draft", [6]),
      seedPost(4, "Late opening tonight, see you at the market.", at(2, 18), "needs_review", [], { error: "The connection dropped after the post was sent. Posta can’t tell whether Bluesky received it. Check your profile, then send it again or mark it as done." }),
      seedPost(3, "New glaze tests from the kiln this morning.", at(4, 12), "scheduled", [0]),
      seedPost(5, "Ten seconds of wheel throwing, slowed down.", at(5, 16), "draft", [5]),
    ].map((p) => {
      // Keep seeded statuses consistent with the real clock.
      const t = new Date(p.publishAt!).getTime();
      if (p.status === "scheduled" && t < Date.now() - 3 * 60 * 60 * 1000) return { ...p, status: "published" as const, publishedAt: p.publishAt };
      if (p.status === "published" && t > Date.now()) return { ...p, status: "scheduled" as const, publishedAt: null, releaseUrl: null };
      return p;
    });

// A scheduled X thread: a root and two replies, 15 and 30 minutes apart.
function seedThread(channelIdx: number, when: Date, parts: string[], gap = 15) {
  if (emptyStart) return;
  const root = seedPost(channelIdx, parts[0], when, "scheduled");
  const made = [root];
  parts.slice(1).forEach((text, i) => {
    const prev = made[made.length - 1];
    made.push({ ...root, id: uuid(), parentId: prev.id, content: text, media: [], publishAt: iso(new Date(when.getTime() + (i + 1) * gap * 60_000)) });
  });
  posts = [...posts, ...made];
}
seedThread(0, at(5, 14), [
  "How we price custom commissions, the short version:",
  "1. Materials and kiln time, at cost. 2. Our hours at a fixed studio rate. 3. A small buffer for the pieces that crack.",
  "We send the breakdown with every quote. Nobody has ever asked us to hide it.",
]);

// The core's attempt log, per post id.
const attemptLog = new Map<string, Attempt[]>();
for (const p of posts) {
  if (p.status === "failed")
    attemptLog.set(p.id, [
      { attempt: 1, outcome: "retry", message: "X answered 503 (service unavailable). Trying again in 1 minute." },
      { attempt: 2, outcome: "retry", message: "X answered 503 (service unavailable). Trying again in 5 minutes." },
      { attempt: 3, outcome: "failed", message: p.error ?? "Failed" },
    ]);
  if (p.status === "needs_review") attemptLog.set(p.id, [{ attempt: 1, outcome: "unknown", message: "The connection closed before Bluesky answered." }]);
  if (p.status === "published") attemptLog.set(p.id, [{ attempt: 1, outcome: "ok", message: null }]);
}

// ---------------------------------------------------------------- settings and rules

const LATE_KEY = "posta.mock.lateWindowMinutes";

/** Minutes late a post may be and still be sent without asking (core default 10). */
let lateWindowMinutes = (() => {
  try {
    const v = Number(localStorage.getItem(LATE_KEY));
    return Number.isFinite(v) && v > 0 ? v : 10;
  } catch {
    return 10;
  }
})();

/** Posts the user chose to send although they are late. */
const lateOk = new Set<string>();

const dueAt = (p: Post) => (p.publishAt ? new Date(p.publishAt).getTime() : null);
const parentPublished = (p: Post) => !p.parentId || posts.find((x) => x.id === p.parentId)?.status === "published";

const isLate = (p: Post) => {
  const t = dueAt(p);
  return p.status === "scheduled" && t !== null && !lateOk.has(p.id) && parentPublished(p) && t < Date.now() - lateWindowMinutes * 60_000;
};

/** Ids of the replies after `id` in its thread, in order. */
function descendants(id: string): string[] {
  const out: string[] = [];
  let cur = id;
  for (;;) {
    const next = posts.find((p) => p.parentId === cur);
    if (!next) return out;
    out.push(next.id);
    cur = next.id;
  }
}

function requirePost(id: string) {
  const p = posts.find((x) => x.id === id);
  if (!p) throw new Error(`Could not find post ${id}. It may have been deleted.`);
  return p;
}

function requireChannel(id: string) {
  const c = channels.find((x) => x.id === id);
  if (!c) throw new PostaError("not_found", `Could not find channel ${id}. It may have been deleted.`);
  return c;
}

function refsFor(ids: string[] = []): MediaRef[] {
  return ids.map((id) => {
    const m = media.find((x) => x.id === id);
    if (!m) throw new Error(`Could not find media ${id}. It may have been deleted.`);
    return toRef(m);
  });
}

// ---------------------------------------------------------------- change events

const listeners = new Set<() => void>();

/** Mock stand-in for the `posta://changed` event. */
export function onMockChange(cb: () => void): () => void {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

const changed = () => listeners.forEach((cb) => cb());

/** Plays the scheduler: sends due posts that are not too late. */
function schedulerTick() {
  const now = Date.now();
  let any = false;
  for (const p of posts) {
    const t = dueAt(p);
    if (p.status !== "scheduled" || t === null || t > now || !parentPublished(p)) continue;
    if (isLate(p)) continue;
    // A turned-off channel sends nothing; its posts wait.
    if (channels.find((c) => c.id === p.channelId)?.disabled) continue;
    const stamp = iso(new Date());
    Object.assign(p, { status: "published", publishedAt: stamp, releaseUrl: "https://example.com/post", error: null, updatedAt: stamp });
    const log = attemptLog.get(p.id) ?? [];
    attemptLog.set(p.id, [...log, { attempt: log.length + 1, outcome: "ok", message: null }]);
    lateOk.delete(p.id);
    any = true;
  }
  if (any) changed();
}

if (typeof window !== "undefined") setInterval(schedulerTick, 2_000);

// ---------------------------------------------------------------- sign-in, hosting, validation

function accountsFor(provider: string): AccountOption[] {
  if (provider === "facebook")
    return [
      { id: "page-1", name: "Lindqvist Studio", username: null },
      { id: "page-2", name: "Winter Market Collective", username: null },
    ];
  if (provider === "instagram")
    return [
      { id: "ig-1", name: "Lindqvist Studio", username: "lindqvist.studio" },
      { id: "ig-2", name: "Maya makes", username: "maya.makes" },
    ];
  return [];
}

interface MockSession {
  id: string;
  provider: string;
  fields: Record<string, unknown>;
  state: string;
  timer?: ReturnType<typeof setTimeout>;
  outcome?: { ok: ConnectOutcome } | { error: PostaError };
  waiters: { resolve: (r: ConnectOutcome) => void; reject: (e: Error) => void }[];
}

const sessions = new Map<string, MockSession>();
/** App credentials saved per provider after a sign-in (core: oauth-app:<provider>). */
const savedApps = new Map<string, Record<string, unknown>>();

function settled(o: NonNullable<MockSession["outcome"]>): ConnectOutcome {
  if ("error" in o) throw o.error;
  return structuredClone(o.ok);
}

function endedSession(): PostaError {
  return new PostaError("not_found", "Could not find this sign-in session. It may have been deleted.");
}

/** Adds a channel, or updates the one of the same account (that is how a channel is reconnected). */
function connect(provider: string, name: string, username: string | null): Channel {
  const existing = channels.find((c) => c.provider === provider && c.name === name && c.username === username);
  if (existing) {
    existing.needsReconnect = false;
    return existing;
  }
  const ch: Channel = { id: uuid(), provider, name, username, avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(new Date()) };
  channels = [...channels, ch];
  return ch;
}

/** The browser came back: decide what the sign-in gave. */
function settleSession(s: MockSession) {
  if (s.outcome) return;
  clearTimeout(s.timer);
  const p = infoOf(s.provider)!;
  const values = Object.values(s.fields).join(" ").toLowerCase();
  if (values.includes("wrong") || values.includes("invalid")) {
    s.outcome = { error: new PostaError("provider_bad_body", `${p.name} said the app keys aren’t valid. Check that you copied the whole ${p.fields[0].label.toLowerCase()}, with no spaces at the ends.`) };
  } else if (p.accountSelection) {
    savedApps.set(p.id, s.fields);
    s.outcome = { ok: { status: "chooseAccount", sessionId: s.id, accounts: accountsFor(p.id) } };
  } else {
    savedApps.set(p.id, s.fields);
    const names: Record<string, [string, string]> = { x: ["Maya Lindqvist", "maya_builds"], linkedin: ["Maya Lindqvist", "maya-lindqvist"], tiktok: ["Lindqvist Studio", "lindqvist.studio"] };
    const [name, username] = names[p.id] ?? [`${p.name} account`, ""];
    s.outcome = { ok: { status: "connected", channel: structuredClone(connect(p.id, name, username || null)) } };
    sessions.delete(s.id);
  }
  const o = s.outcome;
  s.waiters.splice(0).forEach((w) => ("error" in o ? w.reject(o.error) : w.resolve(structuredClone(o.ok))));
  if ("error" in o) sessions.delete(s.id);
}

let bucket: BucketConfig | null = null;

function checkBucket(c: BucketConfig) {
  if (c.endpoint.trim() && !/^https?:\/\//.test(c.endpoint.trim())) throw new PostaError("invalid", "The endpoint should be a web address starting with https://");
  if (!c.region.trim()) throw new PostaError("invalid", "Enter the region (auto for Cloudflare R2)");
  if (!c.bucket.trim()) throw new PostaError("invalid", "Enter the bucket name");
  if (!c.accessKeyId.trim()) throw new PostaError("invalid", "Enter the access key ID");
  if (!c.secretAccessKey.trim()) throw new PostaError("invalid", "Enter the secret access key");
  if (c.publicBaseUrl?.trim() && !/^https:\/\//.test(c.publicBaseUrl.trim())) throw new PostaError("invalid", "The public address must start with https://, or Instagram won’t fetch from it");
}

/** The core's check_settings: required, number, on/off, known choice, length. */
function checkSettings(fields: SettingField[], settings: Record<string, unknown>): string | null {
  for (const f of fields) {
    const v = settings[f.key];
    const empty = v === undefined || v === null || (typeof v === "string" && !v.trim()) || (Array.isArray(v) && !v.length);
    if (empty) {
      if (f.required) return `${f.label} is required`;
      continue;
    }
    if (f.kind === "number" && typeof v !== "number") return `${f.label} must be a number`;
    if (f.kind === "checkbox" && typeof v !== "boolean") return `${f.label} must be on or off`;
    if (f.kind === "select" && f.options.length && !f.options.some((o) => o.value === String(v))) return `${f.label} has an unknown choice \`${String(v)}\``;
    if (f.maxLength && typeof v === "string" && [...v].length > f.maxLength) return `${f.label} can be at most ${f.maxLength} characters`;
  }
  return null;
}

/** The checks create_post runs for posts that will be sent (the core's plan_posts). */
function checkPost(args: NewPost, scheduled: boolean) {
  if (!args.channelIds.length) throw new PostaError("invalid", "Pick at least one channel");
  const thread = args.thread ?? [];
  const rootMedia = refsFor(args.media);
  const threadMedia = thread.map((t) => refsFor(t.media));
  const hasMedia = rootMedia.length > 0 || threadMedia.some((m) => m.length > 0);
  for (const channelId of args.channelIds) {
    const ch = channels.find((c) => c.id === channelId);
    if (!ch) throw new PostaError("not_found", `Could not find channel ${channelId}. It may have been deleted.`);
    const info = infoOf(ch.provider);
    if (!info) throw new PostaError("invalid", `Unknown platform \`${ch.provider}\``);
    const override = args.perChannel?.[channelId];
    const content = override?.content ?? args.content;
    if (thread.length && !info.supportsThreads) throw new PostaError("invalid", `${info.name} does not support threads`);
    if (hasMedia && !info.supportsMedia) throw new PostaError("invalid", `${info.name} does not support media`);
    if (!scheduled) continue;
    if (hasMedia && info.needsMediaHost && !bucket)
      throw new PostaError("media_host_required", `${info.name} fetches media from a web address. Connect a storage bucket in Settings first`);
    const problem = checkSettings(info.settingsFields, (override?.settings ?? {}) as Record<string, unknown>);
    if (problem) throw new PostaError("invalid", `${info.name}: ${problem}`);
    for (const text of [content, ...thread.map((t) => t.content)]) {
      const n = countStored(text);
      if (n > info.maxLength) throw new PostaError("invalid", `${info.name}: posts can be at most ${info.maxLength} characters (this one has ${n})`);
    }
  }
}

// ---------------------------------------------------------------- commands

export const mock = {
  async providers(): Promise<ProviderInfo[]> {
    await delay();
    return structuredClone(providers);
  },

  async channels(): Promise<Channel[]> {
    await delay();
    return structuredClone(channels);
  },

  async add_channel(args: { provider: string; fields: Record<string, string> }): Promise<Channel> {
    await delay(900);
    const p = providers.find((x) => x.id === args.provider);
    if (!p) throw new Error(`Unknown provider \`${args.provider}\``);
    for (const f of p.fields) {
      if (!args.fields[f.key]?.trim()) throw new Error(`${f.label} is missing.`);
    }
    const values = Object.values(args.fields).join(" ").toLowerCase();
    if (values.includes("wrong") || values.includes("invalid")) {
      throw new Error(`${p.name} did not accept these details. Check that you copied the whole value, with no spaces at the ends.`);
    }
    const first = args.fields[p.fields[0].key];
    let name = `${p.name} account`;
    let username: string | null = null;
    if (p.id === "mock") {
      name = first;
      username = first.toLowerCase();
    } else if (p.id === "bluesky") {
      username = args.fields.identifier;
      name = username.split(".")[0];
    }
    const existing = channels.find((c) => c.provider === p.id && c.name === name && c.username === username);
    if (existing) {
      // Connecting the same account again is how a channel is reconnected.
      existing.needsReconnect = false;
      return structuredClone(existing);
    }
    const ch: Channel = { id: uuid(), provider: p.id, name, username, avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(new Date()) };
    channels = [...channels, ch];
    return structuredClone(ch);
  },

  async remove_channel(args: { id: string }): Promise<void> {
    await delay();
    if (!channels.some((c) => c.id === args.id)) throw new Error(`Could not find channel ${args.id}. It may have been deleted.`);
    channels = channels.filter((c) => c.id !== args.id);
    posts = posts.filter((p) => p.channelId !== args.id);
  },

  async create_post(args: NewPost): Promise<Post[]> {
    await delay(300);
    if (!args.channelIds.length) throw new Error("Pick at least one channel");
    const now = new Date();
    let status: PostStatus;
    let publishAt: string | null;
    if (args.mode === "draft") {
      status = "draft";
      publishAt = args.publishAt ?? null;
    } else if (args.mode === "now") {
      status = "scheduled";
      publishAt = iso(now);
    } else {
      if (!args.publishAt) throw new Error("A scheduled post needs publishAt");
      if (new Date(args.publishAt).getTime() < now.getTime() - lateWindowMinutes * 60_000) throw new Error("PublishAt is in the past");
      status = "scheduled";
      publishAt = args.publishAt;
    }
    const thread = args.thread ?? [];
    const rootMedia = refsFor(args.media);
    const threadMedia = thread.map((t) => refsFor(t.media));

    // Validate everything before writing anything.
    checkPost(args, status !== "draft");
    const plans = args.channelIds.map((channelId) => {
      const ch = channels.find((c) => c.id === channelId)!;
      const override = args.perChannel?.[channelId];
      return { ch, content: override?.content ?? args.content, settings: override?.settings ?? {} };
    });

    const groupId = uuid();
    const stamp = iso(now);
    const created: Post[] = [];
    for (const { ch, content, settings } of plans) {
      const root: Post = {
        id: uuid(),
        groupId,
        channelId: ch.id,
        parentId: null,
        content,
        media: rootMedia,
        settings,
        status,
        publishAt,
        publishedAt: null,
        releaseUrl: null,
        error: null,
        sendFrom: status === "scheduled" && args.mode !== "now" ? planSendFrom(ch.provider, publishAt, thread.length > 0) : "this_computer",
        createdAt: stamp,
        updatedAt: stamp,
      };
      created.push(root);
      let parent = root;
      let at = publishAt ? new Date(publishAt).getTime() : null;
      thread.forEach((item, i) => {
        at = at === null ? null : at + (item.delayMinutes ?? 0) * 60_000;
        const child: Post = {
          ...root,
          id: uuid(),
          parentId: parent.id,
          content: item.content,
          media: threadMedia[i],
          settings: {},
          publishAt: at === null ? null : iso(new Date(at)),
          sendFrom: "this_computer",
        };
        created.push(child);
        parent = child;
      });
    }
    posts = [...posts, ...created];
    setTimeout(schedulerTick, 1_500);
    return structuredClone(created);
  },

  async update_post(args: { id: string; patch: PostPatch }): Promise<Post> {
    await delay(200);
    const p = requirePost(args.id);
    const patch = args.patch;
    if (p.status === "publishing" || p.status === "published") throw new Error(`A ${p.status} post can't be edited`);
    if (patch.status && patch.status !== "draft" && patch.status !== "scheduled") throw new Error("Status can only be set to draft or scheduled");
    const publishAt = patch.publishAt ?? p.publishAt ?? null;
    if (patch.status === "scheduled" && !publishAt) throw new Error("A scheduled post needs publishAt");
    const next: Post = {
      ...p,
      content: patch.content ?? p.content,
      settings: patch.settings ?? p.settings,
      media: patch.media ? refsFor(patch.media) : p.media,
      publishAt,
      updatedAt: iso(new Date()),
    };
    // Like the core: a post set to be sent is checked again, and gets its sendFrom.
    if ((patch.status ?? p.status) === "scheduled" && !p.parentId) {
      checkPost(
        {
          channelIds: [p.channelId],
          content: next.content,
          media: next.media.map((m) => m.id),
          perChannel: { [p.channelId]: { settings: next.settings } },
          publishAt,
          mode: "schedule",
        },
        true,
      );
      next.sendFrom = planSendFrom(requireChannel(p.channelId).provider, publishAt, descendants(p.id).length > 0);
    }
    if (patch.publishAt) lateOk.delete(p.id);
    posts = posts.map((x) => (x.id === p.id ? next : x));
    // Replies keep their wait after the post before them.
    if (patch.publishAt && p.publishAt && !p.parentId) {
      const delta = new Date(patch.publishAt).getTime() - new Date(p.publishAt).getTime();
      for (const id of descendants(p.id)) {
        const x = requirePost(id);
        if (x.publishAt && x.status !== "published" && x.status !== "publishing") x.publishAt = iso(new Date(new Date(x.publishAt).getTime() + delta));
      }
    }
    if (patch.status) {
      for (const id of [p.id, ...descendants(p.id)]) {
        const x = requirePost(id);
        if (x.status === "published" || x.status === "publishing") continue;
        Object.assign(x, { status: patch.status, error: null });
        lateOk.delete(id);
      }
    }
    setTimeout(schedulerTick, 1_500);
    return structuredClone(requirePost(p.id));
  },

  async delete_post(args: { id: string }): Promise<void> {
    await delay();
    const p = requirePost(args.id);
    if (p.status === "publishing") throw new Error("The post is being sent right now");
    const gone = new Set([p.id, ...descendants(p.id)]);
    posts = posts.filter((x) => !gone.has(x.id));
  },

  async get_post(args: { id: string }): Promise<Post> {
    await delay();
    return structuredClone(requirePost(args.id));
  },

  async list_posts(args: { from?: string | null; to?: string | null; status?: PostStatus | null }): Promise<Post[]> {
    await delay();
    const from = args.from ? new Date(args.from).getTime() : -Infinity;
    const to = args.to ? new Date(args.to).getTime() : Infinity;
    return structuredClone(
      posts.filter((p) => {
        const t = new Date(p.publishAt ?? p.createdAt).getTime();
        return t >= from && t <= to && (!args.status || p.status === args.status);
      }),
    );
  },

  async import_media(args: { path: string; mime?: string; size?: number }): Promise<Media> {
    await delay(250);
    const m: Media = {
      id: uuid(),
      path: args.path,
      mime: args.mime ?? "image/png",
      size: args.size ?? 0,
      width: null,
      height: null,
      alt: null,
      createdAt: iso(new Date()),
    };
    media = [m, ...media];
    return structuredClone(m);
  },

  async list_media(): Promise<Media[]> {
    await delay();
    return structuredClone(media);
  },

  async delete_media(args: { id: string }): Promise<void> {
    await delay();
    if (!media.some((m) => m.id === args.id)) throw new Error(`Could not find media ${args.id}. It may have been deleted.`);
    media = media.filter((m) => m.id !== args.id);
  },

  async scheduler_status(): Promise<SchedulerStatus> {
    await delay(60);
    const upcoming = posts
      .filter((p) => p.status === "scheduled" && parentPublished(p) && !isLate(p) && p.publishAt)
      .map((p) => p.publishAt!)
      .sort();
    return { running: true, nextPostAt: upcoming[0] ?? null, lateCount: posts.filter(isLate).length };
  },

  async late_posts(): Promise<Post[]> {
    await delay();
    return structuredClone(posts.filter(isLate));
  },

  async resolve_late(args: { id: string; action: LateAction }): Promise<Post> {
    await delay(400);
    const p = requirePost(args.id);
    if (p.status !== "scheduled") throw new Error(`The post is ${p.status.replace("_", " ")}, not scheduled`);
    const stamp = iso(new Date());
    if (args.action === "send") {
      lateOk.add(p.id);
      p.updatedAt = stamp;
      setTimeout(schedulerTick, 1_500);
    } else {
      for (const id of [p.id, ...descendants(p.id)]) Object.assign(requirePost(id), { status: "draft", updatedAt: stamp });
    }
    return structuredClone(requirePost(p.id));
  },

  async late_window_minutes(): Promise<number> {
    await delay(60);
    return lateWindowMinutes;
  },

  async set_channel_disabled(args: { id: string; disabled: boolean }): Promise<Channel> {
    await delay();
    const ch = channels.find((c) => c.id === args.id);
    if (!ch) throw new Error(`Could not find channel ${args.id}. It may have been deleted.`);
    ch.disabled = args.disabled;
    if (!args.disabled) setTimeout(schedulerTick, 1_500);
    return structuredClone(ch);
  },

  async attempts(args: { id: string }): Promise<Attempt[]> {
    await delay();
    requirePost(args.id);
    return structuredClone(attemptLog.get(args.id) ?? []);
  },

  // -------------------------------------------------------------- posta-core 0.2

  async begin_connect(args: { provider: string; appFields: Record<string, unknown> }): Promise<ConnectStart> {
    await delay(300);
    const p = infoOf(args.provider);
    if (!p) throw new PostaError("invalid", `Unknown platform \`${args.provider}\``);
    if (p.authKind !== "oauth") throw new PostaError("invalid", `${p.name} connects with fields, not through the browser`);
    // Empty values fall back to the ones saved from an earlier sign-in.
    const fields: Record<string, unknown> = { ...(savedApps.get(p.id) ?? {}) };
    for (const [k, v] of Object.entries(args.appFields ?? {})) if (typeof v === "string" && v.trim()) fields[k] = v;
    for (const f of p.fields) {
      const v = fields[f.key];
      if (f.required !== false && !(typeof v === "string" && v.trim())) throw new PostaError("invalid", `Enter the ${f.label.toLowerCase()} of your ${p.name} app`);
    }
    const id = uuid();
    const state = uuid().replace(/-/g, "");
    const redirectUri = redirectFor(p.id);
    const session: MockSession = { id, provider: p.id, fields, state, waiters: [] };
    sessions.set(id, session);
    // The mock "browser" comes back on its own after a few seconds.
    session.timer = setTimeout(() => settleSession(session), 6_000);
    return {
      sessionId: id,
      redirectUri,
      authUrl: `https://auth.example/${p.id}/authorize?client_id=${encodeURIComponent(String(fields.client_id ?? ""))}&redirect_uri=${encodeURIComponent(redirectUri)}&state=${state}`,
    };
  },

  async finish_connect(args: { sessionId: string }): Promise<ConnectOutcome> {
    const s = sessions.get(args.sessionId);
    if (!s) throw endedSession();
    if (s.outcome) return settled(s.outcome);
    return new Promise<ConnectOutcome>((resolve, reject) => s.waiters.push({ resolve, reject }));
  },

  async finish_connect_with_url(args: { sessionId: string; url: string }): Promise<ConnectOutcome> {
    await delay(400);
    const s = sessions.get(args.sessionId);
    if (!s) throw endedSession();
    const state = /[?&]state=([^&#]*)/.exec(args.url)?.[1];
    if (state !== s.state) throw new PostaError("connect", "That address is not from this sign-in (the state does not match)");
    if (!/[?&]code=/.test(args.url)) throw new PostaError("connect", "The platform sent no sign-in code");
    settleSession(s);
    return settled(s.outcome!);
  },

  async cancel_connect(args: { sessionId: string }): Promise<void> {
    const s = sessions.get(args.sessionId);
    if (!s) return;
    clearTimeout(s.timer);
    sessions.delete(s.id);
    s.waiters.forEach((w) => w.reject(new PostaError("connect", "The sign-in was cancelled")));
  },

  async choose_accounts(args: { sessionId: string; accountIds: string[] }): Promise<Channel[]> {
    await delay(500);
    if (!args.accountIds.length) throw new PostaError("invalid", "Pick at least one account");
    const s = sessions.get(args.sessionId);
    if (!s) throw endedSession();
    if (!s.outcome || "error" in s.outcome) throw new PostaError("invalid", "This sign-in has not finished yet");
    const out: Channel[] = [];
    for (const id of args.accountIds) {
      const acct = accountsFor(s.provider).find((a) => a.id === id);
      if (!acct) throw new PostaError("invalid", `Account ${id} is not one of the choices`);
      out.push(structuredClone(connect(s.provider, acct.name, acct.username ?? null)));
    }
    sessions.delete(s.id);
    return out;
  },

  async oauth_app(args: { provider: string }): Promise<AppCredentialStatus> {
    await delay(60);
    const p = infoOf(args.provider);
    if (!p) throw new PostaError("invalid", `Unknown platform \`${args.provider}\``);
    const saved = savedApps.get(p.id);
    const fields: Record<string, unknown> = {};
    for (const f of p.fields) if (saved && f.kind !== "password" && saved[f.key] !== undefined) fields[f.key] = saved[f.key];
    return { provider: p.id, configured: !!saved, fields };
  },

  async media_bucket(): Promise<BucketConfig | null> {
    await delay();
    return bucket ? { ...bucket, secretAccessKey: "" } : null;
  },

  async set_media_bucket(args: { config: BucketConfig }): Promise<BucketConfig> {
    await delay(300);
    const c = { ...args.config, secretAccessKey: args.config.secretAccessKey || bucket?.secretAccessKey || "" };
    checkBucket(c);
    bucket = c;
    return { ...c, secretAccessKey: "" };
  },

  async test_media_bucket(args: { config?: BucketConfig | null }): Promise<string> {
    await delay(1_200);
    if (!args.config && !bucket) throw new PostaError("media_host_required", "No storage bucket is set up");
    const c = args.config ? { ...args.config, secretAccessKey: args.config.secretAccessKey || bucket?.secretAccessKey || "" } : bucket!;
    checkBucket(c);
    const all = Object.values(c).join(" ").toLowerCase();
    if (all.includes("wrong") || all.includes("denied")) {
      throw new PostaError("invalid", `The bucket refused the test upload: access denied (403). Check that the access key can write to ${c.bucket}`);
    }
    const root = c.publicBaseUrl?.trim() || `${(c.endpoint || "https://s3.amazonaws.com").replace(/\/$/, "")}/${c.bucket}`;
    return `${root}/posta-check-${uuid().slice(0, 8)}.txt`;
  },

  async clear_media_bucket(): Promise<void> {
    await delay();
    bucket = null;
  },

  async validate_post(args: NewPost): Promise<void> {
    await delay(80);
    // Like the core: a draft is checked as if it were being scheduled.
    const schedule = args.mode === "schedule" || (args.mode === "draft" && !!args.publishAt);
    if (schedule && !args.publishAt) throw new PostaError("invalid", "A scheduled post needs publishAt");
    if (schedule && new Date(args.publishAt!).getTime() < Date.now() - lateWindowMinutes * 60_000) throw new PostaError("invalid", "PublishAt is in the past");
    checkPost(args, true);
  },

  async predict_send_from(args: NewPost): Promise<Record<string, SendFrom>> {
    await delay(60);
    const out: Record<string, SendFrom> = {};
    for (const id of args.channelIds) {
      const ch = channels.find((c) => c.id === id);
      if (!ch) throw new PostaError("not_found", `Could not find channel ${id}. It may have been deleted.`);
      const scheduled = args.mode !== "now" && !!args.publishAt;
      out[id] = planSendFrom(ch.provider, scheduled ? args.publishAt : null, (args.thread ?? []).length > 0);
    }
    return out;
  },

  async run_provider_tool(args: { channelId: string; tool: string; input?: unknown }): Promise<unknown> {
    await delay(300);
    const ch = channels.find((c) => c.id === args.channelId);
    if (!ch) throw new PostaError("not_found", `Could not find channel ${args.channelId}. It may have been deleted.`);
    const info = infoOf(ch.provider)!;
    if (!info.tools.some((t) => t.name === args.tool)) throw new PostaError("invalid", `${info.name} has no tool \`${args.tool}\``);
    return [
      { value: "pl-1", label: "Studio process" },
      { value: "pl-2", label: "Finished pieces" },
    ];
  },

  /** Mock only: the core has no command to add replies to a saved thread or change their wait. */
  async save_thread(args: { rootId: string; items: ThreadEdit[] }): Promise<void> {
    await delay(200);
    const root = requirePost(args.rootId);
    if (root.parentId) throw new Error("Pick the first post of the thread");
    const replies = descendants(root.id).map(requirePost);
    if (replies.some((r) => r.status === "published" || r.status === "publishing")) throw new Error("Part of this thread is already published, so it can’t be changed");
    const ch = channels.find((c) => c.id === root.channelId);
    const info = providers.find((p) => p.id === ch?.provider);
    if (args.items.length && !info?.supportsThreads && args.items.length > 1) throw new Error(`${info?.name ?? "This platform"} takes one first comment, not a thread`);
    const keep = new Set(args.items.map((i) => i.id).filter(Boolean));
    posts = posts.filter((p) => !(replies.some((r) => r.id === p.id) && !keep.has(p.id)));
    let prev = root;
    let t = root.publishAt ? new Date(root.publishAt).getTime() : null;
    const stamp = iso(new Date());
    for (const item of args.items) {
      t = t === null ? null : t + item.delayMinutes * 60_000;
      const fields = { parentId: prev.id, content: item.content, media: refsFor(item.media), publishAt: t === null ? null : iso(new Date(t)), status: root.status, error: null, updatedAt: stamp };
      const existing = item.id ? posts.find((p) => p.id === item.id) : undefined;
      if (existing) {
        Object.assign(existing, fields);
        prev = existing;
      } else {
        const created: Post = { ...root, ...fields, id: uuid(), settings: {}, createdAt: stamp, publishedAt: null, releaseUrl: null };
        posts = [...posts, created];
        prev = created;
      }
    }
  },

  async set_late_window_minutes(args: { minutes: number }): Promise<void> {
    await delay(60);
    if (args.minutes < 0) throw new Error("The window can't be negative");
    lateWindowMinutes = args.minutes;
    try {
      localStorage.setItem(LATE_KEY, String(args.minutes));
    } catch {
      // Not persisted; fine for the preview.
    }
  },
};
