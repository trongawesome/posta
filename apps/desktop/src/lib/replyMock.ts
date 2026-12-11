// Browser-preview versions of the 0.22 commands (reply_commands.rs).
// Nothing is read or sent anywhere: the comments are made up.

import { PostaError } from "./errors";
import { mockStore } from "./mock";
import type { ReplyActivity, ReplyLimits, ReplyQuery, ReplyRelay, ReplyRule, ReplyRuleInput, ReplyRun, ReplyStatus, ReplySupport } from "./replyTypes";

/** The preview's relay switches, by channel. */
const atRelay = new Map<string, boolean>();
const relayOf = (channelId: string): ReplyRelay => ({
  channelId,
  wanted: atRelay.get(channelId) ?? false,
  answerer: atRelay.get(channelId) ? "relay" : "desktop",
  available: true,
});

const delay = (ms = 150) => new Promise((r) => setTimeout(r, ms));
const uuid = () => crypto.randomUUID();

const LIMITS: ReplyLimits = {
  checkEveryMinutes: 5,
  maxPosts: 10,
  postDays: 14,
  maxCommentAgeHours: 72,
  perRun: 10,
  perHour: 20,
  perDay: 100,
  maxRules: 20,
  maxKeywords: 20,
  maxKeywordChars: 100,
  maxReplyChars: 300,
};

const SUPPORT: ReplySupport = {
  platforms: [
    { provider: "instagram", name: "Instagram", permission: { option: "comments", label: "Comments: post and reply", permissions: ["instagram_business_manage_comments"] } },
    { provider: "instagram-facebook", name: "Instagram (through Facebook)", permission: { option: "comments", label: "Comments: post and reply", permissions: ["instagram_manage_comments"] } },
  ],
  limits: LIMITS,
};

let rules: ReplyRule[] = [];
let activity: ReplyActivity[] = [];
let seeded = false;

/**
 * `?replies=empty`: no rules and nothing answered yet. `?replies=long`: long
 * comments and user names. `?replies=needsPermission`: connected without
 * the comments choice. Default: one rule and three replies.
 */
const scene = typeof window !== "undefined" ? new URLSearchParams(window.location.search).get("replies") : null;

function seed() {
  if (seeded) return;
  seeded = true;
  const ig = mockStore.channels().find((c) => c.provider === "instagram" || c.provider === "instagram-facebook");
  if (!ig || scene === "empty") return;
  const t = new Date(Date.now() - 3 * 86_400_000).toISOString();
  const rule: ReplyRule = { id: uuid(), channelId: ig.id, keywords: ["price", "how much"], reply: "Thanks for asking! Prices are in the link in our bio.", enabled: true, position: 0, since: t, createdAt: t, updatedAt: t };
  rules = [rule];
  const at = (h: number) => new Date(Date.now() - h * 3_600_000).toISOString();
  const base = { channelId: ig.id, ruleId: rule.id, mediaId: "m1", mediaUrl: "https://www.instagram.com/", reply: rule.reply, attempts: 1 };
  activity = [
    { ...base, id: uuid(), commentId: "c3", author: "sunny.days", commentText: "How much is the blue one?", commentedAt: at(0.2), state: "waiting", attempts: 0, createdAt: at(0.1), updatedAt: at(0.1), message: "Waiting: Posta sends at most 20 replies an hour from one account" },
    { ...base, id: uuid(), commentId: "c2", author: "maria_k", commentText: "Price please 🙏", commentedAt: at(5), state: "done", replyId: "r2", createdAt: at(5), updatedAt: at(5) },
    { ...base, id: uuid(), commentId: "c1", author: "tom.bakes", commentText: "What's the price?", commentedAt: at(26), state: "unknown", createdAt: at(26), updatedAt: at(26), message: "Posta could not confirm it went out, so it won't try again: the platform did not answer" },
  ];
  if (scene === "long") {
    rules = [
      { ...rule, keywords: ["price", "how much", "cost", "costs", "pricing", "shipping to europe", "do you ship internationally"], reply: "Thanks so much for asking! All our prices, including shipping to Europe and the rest of the world, are on the page linked in our bio. If anything is unclear, send us a message and we will get back to you within a day." },
      ...rules.slice(1),
    ];
    activity = [
      { ...activity[0], author: "the.very.long.username.of.someone.who.loves.ceramics_and_pottery_2026", commentText: "Hi! I have been following your studio for a long time and I absolutely love the new glaze on the blue mugs. How much is the blue one, and do you ship to Europe? Asking for a friend who also wants two of the small bowls in the same colour, if they are still available after the holiday rush.", reply: rules[0].reply },
      { ...activity[1], author: "maria_k", commentText: "Pricepleaseeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee🙏🙏🙏🙏🙏" },
      { ...activity[2], state: "failed", message: "Instagram refused the reply: the comment was deleted or hidden before Posta could answer it, so there was nothing left to reply to." },
    ];
  }
}

function channel(channelId: string) {
  const ch = mockStore.channels().find((c) => c.id === channelId);
  if (!ch) throw new PostaError("not_found", "Could not find this channel. It may have been removed.");
  return ch;
}

export const replyMock = {
  async reply_support(): Promise<ReplySupport> {
    await delay(50);
    return SUPPORT;
  },
  async reply_rules(a: { channelId?: string }): Promise<ReplyRule[]> {
    seed();
    await delay();
    return rules.filter((r) => !a.channelId || r.channelId === a.channelId).sort((x, y) => x.position - y.position);
  },
  async save_reply_rule(a: { rule: ReplyRuleInput }): Promise<ReplyRule> {
    seed();
    await delay();
    const ch = channel(a.rule.channelId);
    if (!SUPPORT.platforms.some((p) => p.provider === ch.provider)) throw new PostaError("invalid", `Posta can't reply to comments on ${ch.provider}`);
    const keywords = [...new Set(a.rule.keywords.map((k) => k.trim()).filter(Boolean))];
    if (!keywords.length) throw new PostaError("invalid", "add at least one keyword");
    const reply = a.rule.reply.trim();
    if (!reply) throw new PostaError("invalid", "write the reply");
    if ([...reply].length > LIMITS.maxReplyChars) throw new PostaError("invalid", `a reply can be at most ${LIMITS.maxReplyChars} characters (this one has ${[...reply].length})`);
    const now = new Date().toISOString();
    const enabled = a.rule.enabled ?? true;
    const old = a.rule.id ? rules.find((r) => r.id === a.rule.id) : undefined;
    if (a.rule.id && !old) throw new PostaError("not_found", "Could not find this rule. It may have been removed.");
    if (old) {
      const next = { ...old, keywords, reply, enabled, since: enabled && !old.enabled ? now : old.since, updatedAt: now };
      rules = rules.map((r) => (r.id === old.id ? next : r));
      return next;
    }
    const mine = rules.filter((r) => r.channelId === a.rule.channelId);
    if (mine.length >= LIMITS.maxRules) throw new PostaError("invalid", `a channel can have at most ${LIMITS.maxRules} reply rules`);
    const rule: ReplyRule = { id: uuid(), channelId: a.rule.channelId, keywords, reply, enabled, position: mine.length, since: now, createdAt: now, updatedAt: now };
    rules = [...rules, rule];
    return rule;
  },
  async remove_reply_rule(a: { id: string }): Promise<void> {
    await delay();
    rules = rules.filter((r) => r.id !== a.id);
    activity = activity.map((x) => (x.ruleId === a.id && x.state === "waiting" ? { ...x, state: "cancelled", message: "The rule was removed" } : x));
  },
  async reply_activity(a: { query?: ReplyQuery }): Promise<ReplyActivity[]> {
    seed();
    await delay();
    const q = a.query ?? {};
    return activity
      .filter((x) => !q.channelId || x.channelId === q.channelId)
      .filter((x) => !q.openOnly || x.state === "waiting" || x.state === "sending")
      .slice(0, q.limit ?? 50);
  },
  async reply_status(a: { channelId: string }): Promise<ReplyStatus> {
    seed();
    await delay();
    const ch = channel(a.channelId);
    const p = SUPPORT.platforms.find((x) => x.provider === ch.provider);
    const on = rules.filter((r) => r.channelId === ch.id && r.enabled).length;
    if (!p) return { channelId: ch.id, state: "unsupported", rulesOn: 0, needsPermission: false, needsReconnect: false, limits: LIMITS };
    const checked = new Date(Date.now() - 2 * 60_000);
    return {
      channelId: ch.id,
      state: scene === "needsPermission" ? "stopped" : on ? "watching" : "off",
      rulesOn: on,
      needsPermission: scene === "needsPermission",
      needsReconnect: false,
      permission: p.permission,
      checkedAt: on ? checked.toISOString() : undefined,
      nextCheckAt: on ? new Date(checked.getTime() + 5 * 60_000).toISOString() : undefined,
      limits: LIMITS,
      relay: relayOf(ch.id),
    };
  },
  async set_reply_relay(a: { channelId: string; on: boolean }): Promise<ReplyRelay> {
    await delay();
    if (a.on && !rules.some((r) => r.channelId === a.channelId && r.enabled)) {
      throw new PostaError("invalid", "Turn a rule on first: the relay answers with this channel's rules.");
    }
    atRelay.set(a.channelId, a.on);
    return relayOf(a.channelId);
  },
  async run_replies(): Promise<ReplyRun> {
    await delay();
    return { checked: 0, seen: 0, queued: 0, sent: 0 };
  },
};
