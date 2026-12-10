import { zoned } from "../lib/zone";
// The posts of a thread, each with its own status. Replies go out one after
// another once the post before them is live, so a thread is often partly
// published: the first post live, a reply sending, the rest waiting.

import { formatDate } from "../i18n/format";
import { coreMessage, t } from "../i18n";
import { ExternalLink } from "lucide-react";
import type { Post, PostStatus } from "../lib/types";
import { statusLabel, StatusDot } from "./ui";

/** A post's status in words. A scheduled reply waits for the post before it. */
export function threadStatusLabel(status: PostStatus, isReply: boolean): string {
  return isReply && status === "scheduled" ? t("thread.waiting") : statusLabel(status);
}

/** Orders a thread's replies by their parent links, starting from the first post. */
export function orderThread(root: Post, replies: Post[]): Post[] {
  const out: Post[] = [];
  const left = [...replies];
  let prev = root.id;
  while (left.length) {
    const i = left.findIndex((r) => r.parentId === prev);
    if (i < 0) break;
    const [next] = left.splice(i, 1);
    out.push(next);
    prev = next.id;
  }
  // Anything whose parent is not in the list (outside the loaded range) goes last.
  return [...out, ...left];
}

/** Replies grouped under their first post (same group and channel). */
export function repliesByRoot(posts: Post[]): Map<string, Post[]> {
  const roots = new Map<string, Post>();
  for (const p of posts) if (!p.parentId) roots.set(`${p.groupId}:${p.channelId}`, p);
  const groups = new Map<string, Post[]>();
  for (const p of posts) {
    if (!p.parentId) continue;
    const root = roots.get(`${p.groupId}:${p.channelId}`);
    if (root) groups.set(root.id, [...(groups.get(root.id) ?? []), p]);
  }
  const out = new Map<string, Post[]>();
  for (const [id, rs] of groups) out.set(id, orderThread(roots.get(`${rs[0].groupId}:${rs[0].channelId}`)!, rs));
  return out;
}

/** Small rows under a calendar card: one per reply, with its status. */
export function ReplyRows({ replies, max = 3 }: { replies: Post[]; max?: number }) {
  if (!replies.length) return null;
  return (
    <ul className="mt-1 flex flex-col gap-0.5 border-t border-line pt-1" aria-label={t("thread.repliesLabel")}>
      {replies.slice(0, max).map((r, i) => (
        <li key={r.id} className="flex items-center gap-1.5 text-[11px] text-muted">
          <StatusDot status={r.status} />
          <span className="shrink-0">{t("thread.replyN", { n: i + 1 })}</span>
          <span className="min-w-0 flex-1 truncate">{threadStatusLabel(r.status, true)}</span>
        </li>
      ))}
      {replies.length > max && <li className="text-[11px] text-muted">{t("thread.moreReplies", { count: replies.length - max })}</li>}
    </ul>
  );
}

/** Dots after a compact (month) card: one per reply, in order. */
export function ReplyDots({ replies }: { replies: Post[] }) {
  if (!replies.length) return null;
  const words = replies
    .map((r, i) => t("thread.replyDot", { n: i + 1, status: r.status === "scheduled" ? t("thread.statusLower.waiting") : t(`thread.statusLower.${r.status}`) }))
    .join(", ");
  return (
    <span className="flex shrink-0 items-center gap-0.5" title={words} aria-label={words}>
      {replies.slice(0, 4).map((r) => (
        <StatusDot key={r.id} status={r.status} className="h-[5px] w-[5px]" />
      ))}
      {replies.length > 4 && <span className="text-[10px] text-muted">+{replies.length - 4}</span>}
    </span>
  );
}

/** Every post of a thread with its status, for the post view. */
export function ThreadStatusList({ chain }: { chain: Post[] }) {
  if (chain.length < 2) return null;
  return (
    <section aria-labelledby="thread-status-h" className="rounded-[8px] border border-line">
      <h3 id="thread-status-h" className="border-b border-line px-3 py-2 text-[12px] font-medium text-muted">
        {t("thread.statusTitle")}
      </h3>
      <ol className="flex flex-col">
        {chain.map((p, i) => {
          const at = p.publishedAt ?? p.publishAt;
          return (
            <li key={p.id} className="flex items-center gap-2 border-b border-line px-3 py-2 text-[12px] last:border-b-0">
              <StatusDot status={p.status} />
              <span className="w-[72px] shrink-0 text-muted">{i === 0 ? t("thread.firstPost") : t("thread.replyN", { n: i })}</span>
              <span className="w-[86px] shrink-0 font-medium">{threadStatusLabel(p.status, i > 0)}</span>
              <span className="min-w-0 flex-1 truncate text-muted">
                {p.status === "failed" && p.error ? coreMessage(p.error, p.errorCoded) : at ? (p.status === "published" ? formatDate(zoned(at), "EEE d MMM, HH:mm") : t("thread.dueAt", { time: formatDate(zoned(at), "EEE d MMM, HH:mm") })) : ""}
              </span>
              {p.releaseUrl && (
                <a href={p.releaseUrl} target="_blank" rel="noreferrer" className="inline-flex shrink-0 items-center gap-1 text-ink underline underline-offset-2">
                  {t("thread.view")} <ExternalLink size={11} aria-hidden />
                </a>
              )}
            </li>
          );
        })}
      </ol>
    </section>
  );
}
