// The calendar's covers: a post sent to several channels is one row per
// channel sharing a groupId. The calendar shows them as one cover, split only
// when a channel was moved to another time. The cover's time line shows the
// status that needs the person most. Pure: no runtime imports, so
// tests/cover-groups.test.mjs runs it with node directly.

import type { Post, PostStatus } from "./types";

export interface CoverGroup {
  /** `${groupId}@${minute}` */
  key: string;
  /** The first post of the group: its media and text make the cover. */
  lead: Post;
  /** One per channel, in the channel list's order. */
  posts: Post[];
  /** The time the group's posts share (publishAt, or createdAt for an undated draft). */
  at: string;
  /** The worst status of the posts. */
  status: PostStatus;
  /** The channels' statuses differ. */
  mixed: boolean;
}

export type CoverKind = "image" | "video" | "text";

/** Lower needs the person more. */
export const STATUS_RANK: Record<PostStatus, number> = {
  failed: 0,
  needs_review: 1,
  publishing: 2,
  draft: 3,
  scheduled: 4,
  published: 5,
};

const timeOf = (p: Post) => p.publishAt ?? p.createdAt;

export function worstStatus(posts: Post[]): PostStatus {
  return posts.reduce<PostStatus>((w, p) => (STATUS_RANK[p.status] < STATUS_RANK[w] ? p.status : w), posts[0]?.status ?? "published");
}

/** First posts only (replies stay with their thread), grouped by groupId and minute, earliest first. */
export function groupPosts(posts: Post[], channelOrder: string[]): CoverGroup[] {
  const rank = (id: string) => {
    const i = channelOrder.indexOf(id);
    return i < 0 ? channelOrder.length : i;
  };
  const byKey = new Map<string, Post[]>();
  for (const p of posts) {
    if (p.parentId) continue;
    const key = `${p.groupId}@${Math.floor(Date.parse(timeOf(p)) / 60000)}`;
    const list = byKey.get(key);
    if (list) list.push(p);
    else byKey.set(key, [p]);
  }
  const out: CoverGroup[] = [];
  for (const [key, list] of byKey) {
    list.sort((a, b) => rank(a.channelId) - rank(b.channelId));
    out.push({
      key,
      lead: list[0],
      posts: list,
      at: timeOf(list[0]),
      status: worstStatus(list),
      mixed: list.some((p) => p.status !== list[0].status),
    });
  }
  return out.sort((a, b) => Date.parse(a.at) - Date.parse(b.at) || a.key.localeCompare(b.key));
}

export function coverKind(p: Post): CoverKind {
  const m = p.media[0];
  if (!m) return "text";
  return m.mime.startsWith("video/") ? "video" : "image";
}

/** A cover can be dragged only when every channel's post can move. */
export function groupMovable(g: CoverGroup, canMove: (p: Post) => boolean): boolean {
  return g.posts.every(canMove);
}

export function failedCount(g: CoverGroup): number {
  return g.posts.filter((p) => p.status === "failed").length;
}

export interface StatusCounts {
  posted: number;
  scheduled: number;
  drafts: number;
  /** Failed or needing review. */
  needYou: number;
}

/** Counted by cover, under the cover's worst status. */
export function statusCounts(groups: CoverGroup[]): StatusCounts {
  const c: StatusCounts = { posted: 0, scheduled: 0, drafts: 0, needYou: 0 };
  for (const g of groups) {
    if (g.status === "published") c.posted++;
    else if (g.status === "scheduled" || g.status === "publishing") c.scheduled++;
    else if (g.status === "draft") c.drafts++;
    else c.needYou++;
  }
  return c;
}

/** The first `max` covers of a day, and how many more there are. */
export function dayDeck(groups: CoverGroup[], max: number): { shown: CoverGroup[]; more: number } {
  return { shown: groups.slice(0, max), more: Math.max(0, groups.length - max) };
}

/** The cover to show first: the next one still to come, else the latest one; any order in. */
export function firstPick(groups: CoverGroup[], now: number): string | null {
  let next: CoverGroup | null = null;
  let last: CoverGroup | null = null;
  for (const g of groups) {
    const at = Date.parse(g.at);
    if (at >= now && (!next || at < Date.parse(next.at))) next = g;
    if (!last || at > Date.parse(last.at)) last = g;
  }
  return (next ?? last)?.key ?? null;
}

/** Why a cover can't move: the first of its channels' reasons, or null when every one can. */
export function groupMoveReason(g: CoverGroup, reasonOf: (p: Post) => string | null): string | null {
  for (const p of g.posts) {
    const r = reasonOf(p);
    if (r) return r;
  }
  return null;
}

/**
 * Moves every post to its `to`, or none: when one is refused, the posts
 * already moved go back to their `back`, so a cover is never left split.
 */
export async function moveAllOrNone<T>(
  items: { id: string; to: T; back: T }[],
  move: (id: string, at: T) => Promise<unknown>,
): Promise<{ ok: true } | { ok: false; error: unknown }> {
  const moved: { id: string; to: T; back: T }[] = [];
  for (const it of items) {
    try {
      await move(it.id, it.to);
      moved.push(it);
    } catch (error) {
      for (const m of moved.reverse()) {
        try {
          await move(m.id, m.back);
        } catch {
          // Reported with the first error; the reload shows where it is.
        }
      }
      return { ok: false, error };
    }
  }
  return { ok: true };
}

/** Where a new post on `day` starts: `next` (the next free hour) today, 9:00 on other days. */
export function startTimeFor(day: Date, now: Date, next: Date): Date {
  const today = day.getFullYear() === now.getFullYear() && day.getMonth() === now.getMonth() && day.getDate() === now.getDate();
  return today ? next : new Date(day.getFullYear(), day.getMonth(), day.getDate(), 9);
}

/** A cover's posts plus its channels a filter or a page left out: `siblings` at the same minute. */
export function wholeGroup(g: CoverGroup, siblings: Post[]): Post[] {
  const minute = Math.floor(Date.parse(g.at) / 60000);
  const have = new Set(g.posts.map((p) => p.id));
  const extra = siblings.filter((p) => !p.parentId && !have.has(p.id) && p.groupId === g.lead.groupId && Math.floor(Date.parse(timeOf(p)) / 60000) === minute);
  return [...g.posts, ...extra];
}
