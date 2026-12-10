// Browser-preview versions of the 0.16 commands (plug_commands.rs).
// Nothing is sent anywhere: like counts are made up.

import { PostaError } from "./errors";
import { mockStore } from "./mock";
import type { PlatformPlugs, PlugActivity, PlugQuery, PlugRule, PlugRuleInput, PostPlug } from "./plugTypes";

const delay = (ms = 150) => new Promise((r) => setTimeout(r, ms));
const uuid = () => crypto.randomUUID();

const SUPPORT: PlatformPlugs[] = [
  {
    provider: "x",
    name: "X",
    likeRepost: true,
    likeReply: true,
    othersRepost: true,
    othersComment: false,
    readCost: "X charges your developer app for every read. Each check of a post's likes is one read",
    maxChecks: 3,
    checkEveryHours: 6,
  },
  { provider: "linkedin", name: "LinkedIn", likeRepost: false, likeReply: false, othersRepost: true, othersComment: true, maxChecks: 3, checkEveryHours: 6 },
  { provider: "bluesky", name: "Bluesky", likeRepost: true, likeReply: true, othersRepost: false, othersComment: false, maxChecks: 3, checkEveryHours: 6 },
  {
    provider: "threads",
    name: "Threads",
    likeRepost: false,
    likeReply: true,
    othersRepost: false,
    othersComment: false,
    maxChecks: 3,
    checkEveryHours: 6,
    likesPermission: { option: "analytics", label: "Statistics", permissions: ["threads_manage_insights"] },
  },
];

const LIMIT: Record<string, number> = { x: 280, bluesky: 300, threads: 500, linkedin: 1250 };

const firstX = () => mockStore.channels().find((c) => c.provider === "x");
let rules: PlugRule[] = (() => {
  const x = firstX();
  if (!x) return [];
  const t = new Date(Date.now() - 10 * 86_400_000).toISOString();
  return [{ id: uuid(), channelId: x.id, plug: "repost", likes: 25, text: null, enabled: true, since: t, createdAt: t, updatedAt: t }];
})();
const cancelled = new Set<string>();

function providerOf(channelId: string) {
  const ch = mockStore.channels().find((c) => c.id === channelId);
  if (!ch) throw new PostaError("not_found", "Could not find this channel. It may have been removed.");
  return ch.provider;
}

/** What the core shows for a watched post: a check due, or done. */
function watched(postId: string): PlugActivity[] {
  const post = mockStore.post(postId);
  if (!post || post.parentId || post.status !== "published" || !post.publishedAt) return [];
  return rules
    .filter((r) => r.enabled && r.channelId === post.channelId && post.publishedAt! >= r.since)
    .map((r, i) => {
      const id = `w-${r.id}-${post.id}`;
      const pub = new Date(post.publishedAt!).getTime();
      const hours = (Date.now() - pub) / 3_600_000;
      const checks = Math.min(3, Math.max(0, Math.floor(hours / 6)));
      const likes = 8 + ((post.id.charCodeAt(0) + i) % 30);
      const base = { id, source: "likes" as const, plug: r.plug, postId: post.id, channelId: r.channelId, ruleId: r.id, threshold: r.likes, maxChecks: 3, text: r.text ?? undefined };
      if (cancelled.has(id)) return { ...base, state: "cancelled" as const, checks, message: "Cancelled" };
      if (checks > 0 && likes >= r.likes)
        return { ...base, state: "done" as const, checks, likes, updatedAt: new Date(pub + checks * 6 * 3_600_000).toISOString(), resultUrl: r.plug === "reply" ? "https://example.com/reply" : undefined };
      if (checks >= 3) return { ...base, state: "ended" as const, checks, likes, message: `The post had ${likes} of ${r.likes} likes after 3 checks` };
      return { ...base, state: "watching" as const, checks, likes: checks ? likes : undefined, nextAt: new Date(pub + (checks + 1) * 6 * 3_600_000).toISOString() };
    });
}

function choices(settings: unknown): PostPlug[] {
  const v = (settings as Record<string, unknown> | null)?.plugs;
  return Array.isArray(v) ? (v as PostPlug[]) : [];
}

function ofPost(postId: string): PlugActivity[] {
  const post = mockStore.post(postId);
  if (!post) throw new PostaError("not_found", "Could not find this post.");
  const out = watched(postId);
  if (post.parentId) return out;
  for (const pl of choices(post.settings)) {
    for (const ch of pl.channelIds) {
      const id = `j-${post.id}-${pl.plug}-${ch}`;
      const due = post.publishedAt ? new Date(new Date(post.publishedAt).getTime() + pl.delayMinutes * 60_000) : null;
      const base = { id: post.status === "published" ? id : "", source: "post" as const, plug: pl.plug, postId: post.id, channelId: ch, checks: 0, maxChecks: 0, delayMinutes: pl.delayMinutes, text: pl.text ?? undefined };
      if (post.status === "failed" || post.status === "needs_review") out.push({ ...base, state: "cancelled", message: "The post was not published" });
      else if (post.status !== "published") out.push({ ...base, state: "planned" });
      else if (cancelled.has(id)) out.push({ ...base, state: "cancelled", message: "Cancelled" });
      else if (due && due.getTime() <= Date.now()) out.push({ ...base, state: "done", updatedAt: due.toISOString() });
      else out.push({ ...base, state: "waiting", nextAt: due?.toISOString() });
    }
  }
  return out;
}

export const plugMock = {
  async plug_support(_: Record<string, never>): Promise<PlatformPlugs[]> {
    await delay(50);
    return SUPPORT;
  },
  async plug_rules({ channelId }: { channelId?: string }): Promise<PlugRule[]> {
    await delay();
    return rules.filter((r) => !channelId || r.channelId === channelId);
  },
  async save_plug_rule({ rule }: { rule: PlugRuleInput }): Promise<PlugRule> {
    await delay(300);
    const provider = providerOf(rule.channelId);
    const caps = SUPPORT.find((s) => s.provider === provider);
    if (!caps || !(rule.plug === "repost" ? caps.likeRepost : rule.plug === "reply" ? caps.likeReply : false))
      throw new PostaError("invalid", `Posta can't ${rule.plug} automatically on ${caps?.name ?? provider}.`);
    if (!Number.isInteger(rule.likes) || rule.likes < 1 || rule.likes > 10_000_000) throw new PostaError("invalid", "The number of likes must be between 1 and 10,000,000.");
    const text = rule.plug === "reply" ? (rule.text ?? "").trim() : null;
    if (rule.plug === "reply" && !text) throw new PostaError("invalid", "Write the text to post.");
    if (text && text.length > (LIMIT[provider] ?? 500)) throw new PostaError("invalid", `The text is ${text.length} characters; ${caps.name} allows ${LIMIT[provider]}.`);
    const now = new Date().toISOString();
    const enabled = rule.enabled ?? true;
    const old = rules.find((r) => r.channelId === rule.channelId && r.plug === rule.plug);
    const next: PlugRule = old
      ? { ...old, likes: rule.likes, text, enabled, since: enabled && !old.enabled ? now : old.since, updatedAt: now }
      : { id: uuid(), channelId: rule.channelId, plug: rule.plug, likes: rule.likes, text, enabled, since: now, createdAt: now, updatedAt: now };
    rules = old ? rules.map((r) => (r.id === old.id ? next : r)) : [...rules, next];
    return next;
  },
  async remove_plug_rule({ id }: { id: string }): Promise<void> {
    await delay();
    if (!rules.some((r) => r.id === id)) throw new PostaError("not_found", "Could not find this rule. It may have been removed.");
    rules = rules.filter((r) => r.id !== id);
  },
  async plug_activity({ query }: { query: PlugQuery }): Promise<PlugActivity[]> {
    await delay();
    const all = mockStore
      .posts()
      .filter((p) => !p.parentId && (!query.postId || p.id === query.postId))
      .flatMap((p) => ofPost(p.id))
      .filter((a) => a.id && (!query.channelId || a.channelId === query.channelId));
    const open = new Set(["watching", "waiting", "sending"]);
    return all.filter((a) => !query.openOnly || open.has(a.state)).slice(0, query.limit ?? 100);
  },
  async post_plugs({ postId }: { postId: string }): Promise<PlugActivity[]> {
    await delay();
    return ofPost(postId);
  },
  async cancel_plug({ id }: { id: string }): Promise<PlugActivity> {
    await delay();
    const found = mockStore
      .posts()
      .flatMap((p) => (p.parentId ? [] : ofPost(p.id)))
      .find((a) => a.id === id);
    if (!found) throw new PostaError("not_found", "Could not find this action.");
    if (found.state !== "watching" && found.state !== "waiting") throw new PostaError("invalid", `This action can't be cancelled: it is ${found.state}.`);
    cancelled.add(id);
    return { ...found, state: "cancelled", message: "Cancelled" };
  },
};
