// In-memory stand-in for posta-core, used when the UI runs in a plain browser
// (`pnpm dev`). It takes and returns the same shapes as the Tauri commands and
// follows the core's rules where the UI can notice them (status changes, the
// late window, what can be edited). A small timer plays the scheduler.
//
// Add `?empty` to the URL to start with no channels (first-run screen).
//
// Platforms: Bluesky, Mastodon and Mock match what posta-core really has
// today. X, LinkedIn, Facebook, Instagram and TikTok are mocked the way the
// planned OAuth sign-in will work (see the "not in core yet" part of api.ts).

import { addDays, setHours, setMinutes, startOfWeek, subDays, subHours } from "date-fns";
import type {
  Attempt,
  Channel,
  LateAction,
  Media,
  MediaRef,
  NewPost,
  Post,
  PostPatch,
  PostStatus,
  ProviderInfo,
  PickableAccount,
  SchedulerStatus,
  SendFrom,
  SettingField,
  SignInResult,
  SignInSession,
  StorageSettings,
  ThreadEdit,
} from "./types";

const uuid = () => crypto.randomUUID();
const iso = (d: Date) => d.toISOString();
const delay = (ms = 120) => new Promise((r) => setTimeout(r, ms));

// ---------------------------------------------------------------- providers

const providers: ProviderInfo[] = [
  {
    id: "bluesky",
    name: "Bluesky",
    authKind: "fields",
    maxLength: 300,
    supportsThreads: true,
    supportsMedia: true,
    fields: [
      { key: "service", label: "Service", kind: "text", hint: "https://bsky.social unless you use another server" },
      { key: "identifier", label: "Handle or email", kind: "text", hint: "for example you.bsky.social" },
      { key: "password", label: "App password", kind: "password", hint: "Create one in Bluesky under Settings > Privacy and security > App passwords" },
    ],
  },
  {
    id: "mastodon",
    name: "Mastodon",
    authKind: "fields",
    maxLength: 500,
    supportsThreads: true,
    supportsMedia: true,
    fields: [
      { key: "instanceUrl", label: "Instance address", kind: "text", hint: "for example https://mastodon.social" },
      { key: "accessToken", label: "Access token", kind: "password", hint: "Preferences > Development > New application, with read and write scopes" },
    ],
  },
  {
    id: "x",
    name: "X",
    authKind: "oauth",
    maxLength: 280,
    supportsThreads: true,
    supportsMedia: true,
    fields: [{ key: "clientId", label: "Client ID", kind: "text", hint: "Keys and tokens > OAuth 2.0 Client ID and Client Secret" }],
  },
  {
    id: "linkedin",
    name: "LinkedIn",
    authKind: "oauth",
    maxLength: 3000,
    supportsThreads: false,
    supportsMedia: true,
    fields: [
      { key: "clientId", label: "Client ID", kind: "text", hint: "On the Auth tab of your LinkedIn app" },
      { key: "clientSecret", label: "Primary client secret", kind: "password", hint: "Also on the Auth tab" },
    ],
  },
  {
    id: "facebook",
    name: "Facebook Page",
    authKind: "oauth",
    maxLength: 63206,
    supportsThreads: false,
    supportsMedia: true,
    fields: [
      { key: "appId", label: "App ID", kind: "text", hint: "App settings > Basic" },
      { key: "appSecret", label: "App secret", kind: "password", hint: "App settings > Basic, click Show" },
    ],
  },
  {
    id: "instagram",
    name: "Instagram",
    authKind: "oauth",
    maxLength: 2200,
    supportsThreads: false,
    supportsMedia: true,
    fields: [
      { key: "appId", label: "App ID", kind: "text", hint: "App settings > Basic" },
      { key: "appSecret", label: "App secret", kind: "password", hint: "App settings > Basic, click Show" },
    ],
  },
  {
    id: "tiktok",
    name: "TikTok",
    authKind: "oauth",
    maxLength: 2200,
    supportsThreads: false,
    supportsMedia: true,
    fields: [
      { key: "clientKey", label: "Client key", kind: "text", hint: "On your app’s page in TikTok for Developers" },
      { key: "clientSecret", label: "Client secret", kind: "password", hint: "Next to the client key" },
    ],
  },
  {
    // The core registers this one only with POSTA_ENABLE_MOCK=1.
    id: "mock",
    name: "Mock (testing)",
    authKind: "fields",
    maxLength: 500,
    supportsThreads: true,
    supportsMedia: true,
    fields: [{ key: "name", label: "Account name", kind: "text", hint: "Any name; nothing is sent anywhere" }],
  },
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

export function sendFromFor(provider: string): SendFrom {
  // Facebook can hold a scheduled post on its side; the rest need this computer awake.
  return provider === "facebook" ? "platform" : "this_computer";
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
    sendFrom: sendFromFor(ch.provider),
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

// ---------------------------------------------------------------- sign-in, hosting, settings (not in core yet)

function redirectFor(provider: string): string {
  switch (provider) {
    case "x":
      return "http://127.0.0.1:17321/callback";
    case "tiktok":
    case "facebook":
      return "http://localhost:17321/callback";
    default:
      // LinkedIn and Instagram want https: a small bounce page hands the code back to the app.
      return "https://oauth.posta.example/return";
  }
}

function accountsFor(provider: string): PickableAccount[] {
  if (provider === "facebook")
    return [
      { id: "page-1", name: "Lindqvist Studio", username: null, kind: "Facebook Page" },
      { id: "page-2", name: "Winter Market Collective", username: null, kind: "Facebook Page" },
    ];
  if (provider === "instagram")
    return [
      { id: "ig-1", name: "Lindqvist Studio", username: "lindqvist.studio", kind: "Instagram professional account" },
      { id: "ig-2", name: "Maya makes", username: "maya.makes", kind: "Instagram professional account" },
    ];
  return [];
}

interface MockSession {
  id: string;
  provider: string;
  fields: Record<string, string>;
  reconnect: string | null;
  timer?: ReturnType<typeof setTimeout>;
  outcome?: { ok: SignInResult } | { error: string };
  waiters: { resolve: (r: SignInResult) => void; reject: (e: Error) => void }[];
}

const sessions = new Map<string, MockSession>();

function settled(o: NonNullable<MockSession["outcome"]>): SignInResult {
  if ("error" in o) throw new Error(o.error);
  return structuredClone(o.ok);
}

/** Adds a channel, or updates the one being reconnected. */
function connect(provider: string, name: string, username: string | null, reconnect: string | null): Channel {
  const existing = channels.find((c) => (reconnect ? c.id === reconnect : c.provider === provider && c.name === name && c.username === username));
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
  const p = providers.find((x) => x.id === s.provider)!;
  const values = Object.values(s.fields).join(" ").toLowerCase();
  if (values.includes("wrong") || values.includes("invalid")) {
    s.outcome = { error: `${p.name} said the app keys aren’t valid. Check that you copied the whole ${p.fields[0].label.toLowerCase()}, with no spaces at the ends.` };
  } else if (accountsFor(p.id).length) {
    s.outcome = { ok: { kind: "choose", accounts: accountsFor(p.id) } };
  } else {
    const names: Record<string, [string, string]> = { x: ["Maya Lindqvist", "maya_builds"], linkedin: ["Maya Lindqvist", "maya-lindqvist"], tiktok: ["Lindqvist Studio", "lindqvist.studio"] };
    const [name, username] = names[p.id] ?? [`${p.name} account`, ""];
    s.outcome = { ok: { kind: "connected", channel: structuredClone(connect(p.id, name, username || null, s.reconnect)) } };
  }
  const o = s.outcome;
  s.waiters.splice(0).forEach((w) => ("error" in o ? w.reject(new Error(o.error)) : w.resolve(structuredClone(o.ok))));
}

let storage: StorageSettings | null = null;

function checkStorage(st: StorageSettings, secretSaved: boolean) {
  if (!/^https?:\/\//.test(st.endpoint.trim())) throw new Error("The endpoint should be a web address starting with https://");
  if (!st.bucket.trim()) throw new Error("Bucket name is missing.");
  if (!st.accessKey.trim()) throw new Error("Access key is missing.");
  if (!st.secretKey.trim() && !secretSaved) throw new Error("Secret key is missing.");
  if (st.publicUrl?.trim() && !/^https:\/\//.test(st.publicUrl.trim())) throw new Error("The public address must start with https://, or Instagram won’t fetch from it.");
}

/** Per-post options each provider asks for. TikTok follows its posting-screen rules: no default privacy, everything off. */
const POST_SETTINGS: Record<string, SettingField[]> = {
  tiktok: [
    {
      key: "privacy",
      label: "Who can see this video",
      kind: "select",
      required: true,
      placeholder: "Choose who can see it",
      hint: "While your TikTok app is unreviewed, only Only me works.",
      options: [
        { value: "PUBLIC_TO_EVERYONE", label: "Everyone" },
        { value: "MUTUAL_FOLLOW_FRIENDS", label: "Friends" },
        { value: "FOLLOWER_OF_CREATOR", label: "Followers" },
        { value: "SELF_ONLY", label: "Only me" },
      ],
    },
    { key: "allowComment", label: "Allow comments", kind: "toggle", default: false },
    { key: "allowDuet", label: "Allow Duet", kind: "toggle", default: false },
    { key: "allowStitch", label: "Allow Stitch", kind: "toggle", default: false },
    {
      key: "discloseCommercial",
      label: "Disclose commercial content",
      kind: "toggle",
      default: false,
      hint: "Turn on if this video promotes a brand, product or service.",
    },
    { key: "yourBrand", label: "Your brand", kind: "checkbox", default: false, showIf: "discloseCommercial", hint: "You are promoting yourself or your own business. TikTok labels it Promotional content." },
    { key: "brandedContent", label: "Branded content", kind: "checkbox", default: false, showIf: "discloseCommercial", hint: "You are promoting another brand or a third party. TikTok labels it Paid partnership." },
  ],
  x: [
    {
      key: "whoCanReply",
      label: "Who can reply",
      kind: "select",
      default: "everyone",
      options: [
        { value: "everyone", label: "Everyone" },
        { value: "following", label: "Accounts you follow" },
        { value: "mentionedUsers", label: "Only accounts you mention" },
      ],
    },
  ],
  linkedin: [
    {
      key: "visibility",
      label: "Who can see this post",
      kind: "select",
      default: "PUBLIC",
      options: [
        { value: "PUBLIC", label: "Anyone" },
        { value: "CONNECTIONS", label: "Connections only" },
      ],
    },
  ],
  instagram: [
    {
      key: "postType",
      label: "Post as",
      kind: "select",
      default: "post",
      options: [
        { value: "post", label: "Post" },
        { value: "reel", label: "Reel" },
        { value: "story", label: "Story" },
      ],
    },
    { key: "collaborators", label: "Collaborators", kind: "text", hint: "Up to 3 usernames, separated by commas" },
  ],
  mastodon: [
    {
      key: "visibility",
      label: "Visibility",
      kind: "select",
      default: "public",
      options: [
        { value: "public", label: "Public" },
        { value: "unlisted", label: "Quiet public" },
        { value: "private", label: "Followers only" },
      ],
    },
    { key: "spoiler", label: "Content warning", kind: "text", hint: "Optional. Readers see this first and tap to show the post." },
  ],
};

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
    const plans: { ch: Channel; content: string; settings: unknown }[] = [];
    for (const channelId of args.channelIds) {
      const ch = channels.find((c) => c.id === channelId);
      if (!ch) throw new Error(`Could not find channel ${channelId}. It may have been deleted.`);
      const info = providers.find((p) => p.id === ch.provider);
      if (!info) throw new Error(`Unknown provider \`${ch.provider}\``);
      const override = args.perChannel?.[channelId];
      const content = override?.content ?? args.content;
      if (thread.length && !info.supportsThreads) throw new Error(`${info.name} does not support threads`);
      if (status !== "draft") {
        for (const text of [content, ...thread.map((t) => t.content)]) {
          if ([...text].length > info.maxLength) throw new Error(`${info.name}: posts can be at most ${info.maxLength} characters`);
        }
      }
      plans.push({ ch, content, settings: override?.settings ?? {} });
    }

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
        sendFrom: sendFromFor(ch.provider),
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

  // -------------------------------------------------------------- not in core yet

  async oauth_redirect_uri(args: { provider: string }): Promise<string> {
    await delay(60);
    return redirectFor(args.provider);
  },

  async start_sign_in(args: { provider: string; fields: Record<string, string>; reconnectChannelId?: string | null }): Promise<SignInSession> {
    await delay(300);
    const p = providers.find((x) => x.id === args.provider);
    if (!p || p.authKind !== "oauth") throw new Error(`${args.provider} doesn’t use browser sign-in`);
    for (const f of p.fields) if (!args.fields[f.key]?.trim()) throw new Error(`${f.label} is missing.`);
    const id = uuid();
    const redirectUri = redirectFor(p.id);
    const session: MockSession = { id, provider: p.id, fields: args.fields, reconnect: args.reconnectChannelId ?? null, waiters: [] };
    sessions.set(id, session);
    // The mock "browser" comes back on its own after a few seconds.
    session.timer = setTimeout(() => settleSession(session), 6_000);
    return { id, redirectUri, authorizeUrl: `https://auth.example/${p.id}/authorize?client_id=${encodeURIComponent(Object.values(args.fields)[0])}&redirect_uri=${encodeURIComponent(redirectUri)}` };
  },

  async wait_for_sign_in(args: { sessionId: string }): Promise<SignInResult> {
    const s = sessions.get(args.sessionId);
    if (!s) throw new Error("This sign-in has ended. Start again.");
    if (s.outcome) return settled(s.outcome);
    return new Promise<SignInResult>((resolve, reject) => s.waiters.push({ resolve, reject }));
  },

  async finish_sign_in_from_url(args: { sessionId: string; url: string }): Promise<SignInResult> {
    await delay(400);
    const s = sessions.get(args.sessionId);
    if (!s) throw new Error("This sign-in has ended. Start again.");
    if (!/[?&]code=/.test(args.url)) {
      throw new Error("That address has no sign-in code in it. After you approve Posta, copy the whole address from the browser’s address bar.");
    }
    settleSession(s);
    return settled(s.outcome!);
  },

  async cancel_sign_in(args: { sessionId: string }): Promise<void> {
    const s = sessions.get(args.sessionId);
    if (!s) return;
    clearTimeout(s.timer);
    sessions.delete(s.id);
    s.waiters.forEach((w) => w.reject(new Error("Sign-in cancelled.")));
  },

  async choose_account(args: { sessionId: string; accountId: string }): Promise<Channel> {
    await delay(500);
    const s = sessions.get(args.sessionId);
    if (!s) throw new Error("This sign-in has ended. Start again.");
    const acct = accountsFor(s.provider).find((a) => a.id === args.accountId);
    if (!acct) throw new Error("That account is no longer available. Sign in again.");
    sessions.delete(s.id);
    return structuredClone(connect(s.provider, acct.name, acct.username ?? null, s.reconnect));
  },

  async storage_settings(): Promise<StorageSettings | null> {
    await delay();
    return storage ? { ...storage, secretKey: "" } : null;
  },

  async save_storage_settings(args: { settings: StorageSettings }): Promise<void> {
    await delay(300);
    checkStorage(args.settings, !!storage);
    storage = { ...args.settings, secretKey: args.settings.secretKey || storage?.secretKey || "" };
  },

  async test_storage(args: { settings: StorageSettings }): Promise<{ message: string }> {
    await delay(1_200);
    const st = { ...args.settings, secretKey: args.settings.secretKey || storage?.secretKey || "" };
    checkStorage(st, false);
    const all = Object.values(st).join(" ").toLowerCase();
    if (all.includes("wrong") || all.includes("denied")) {
      throw new Error(`The bucket refused the test upload: access denied (403). Check that the access key can write to ${st.bucket}.`);
    }
    const base = st.publicUrl?.trim() || `${st.endpoint.replace(/\/$/, "")}/${st.bucket}`;
    return { message: `Uploaded a test file, fetched it from ${base}/posta-test.jpg and deleted it.` };
  },

  async post_settings_fields(args: { provider: string }): Promise<SettingField[]> {
    await delay(60);
    return structuredClone(POST_SETTINGS[args.provider] ?? []);
  },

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
