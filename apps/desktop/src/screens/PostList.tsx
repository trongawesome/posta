// The calendar's list view (additions 0.9), after Postiz's ListView
// (apps/frontend/src/components/launches/calendar.tsx) and getPostsList:
// posts by day under status tabs, a page at a time. Posta adds a tab for
// posts that need a decision (failed, needs review, late) and searches
// every post, not only upcoming ones.

import { useEffect, useMemo, useState } from "react";
import { addDays, startOfDay } from "date-fns";
import { isTodayZoned, isTomorrowZoned, zoned } from "../lib/zone";
import { Repeat2, Search } from "lucide-react";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import type { Post, PostQuery, PostStatus } from "../lib/types";
import { PlatformMark } from "../lib/platforms";
import { previewText } from "../lib/text";
import { Button, EmptyState, ErrorNote, MediaThumb, statusLabel, Spinner, StatusDot } from "../components/ui";
import { MoveDialog, MoveError, PostMenu, isOverdue, useMovePost } from "../components/MovePost";
import type { ComposerRequest } from "./Calendar";
import { coreMessage, errorText, t } from "../i18n";
import { formatDate } from "../i18n/format";

export type ListTab = "all" | "scheduled" | "draft" | "published" | "attention";

export const listTabs = (): { value: ListTab; label: string }[] => [
  { value: "all", label: t("postList.tabAll") },
  { value: "scheduled", label: t("status.scheduled") },
  { value: "draft", label: t("postList.tabDrafts") },
  { value: "published", label: t("status.published") },
  { value: "attention", label: t("postList.tabAttention") },
];

/** Posts loaded per "Show more". */
const PAGE = 50;

/** Each tab's filter and order: what is coming soonest first for scheduled posts, the latest first elsewhere. */
function tabQuery(tab: ListTab): Pick<PostQuery, "status" | "needsAttention" | "newestFirst"> {
  switch (tab) {
    case "scheduled":
      return { status: "scheduled", newestFirst: false };
    case "draft":
      return { status: "draft", newestFirst: true };
    case "published":
      return { status: "published", newestFirst: true };
    case "attention":
      return { needsAttention: true, newestFirst: true };
    default:
      return { newestFirst: true };
  }
}

function emptyTitle(tab: ListTab): string {
  switch (tab) {
    case "all":
      return t("postList.emptyAll");
    case "scheduled":
      return t("postList.emptyScheduled");
    case "draft":
      return t("postList.emptyDrafts");
    case "published":
      return t("postList.emptyPublished");
    case "attention":
      return t("postList.emptyAttention");
  }
}

function dayLabel(d: Date) {
  if (isTodayZoned(d)) return t("common.today");
  if (isTomorrowZoned(d)) return t("postList.tomorrow");
  if (isTodayZoned(addDays(d, 1))) return t("postList.yesterday");
  return formatDate(d, "EEEE d MMMM yyyy");
}

export function PostList({
  tab,
  search,
  tag,
  channelFilter,
  onCompose,
  onSearchClear,
}: {
  tab: ListTab;
  search: string;
  tag: string | null;
  channelFilter: string | null;
  onCompose: (r: ComposerRequest) => void;
  onSearchClear: () => void;
}) {
  const { postsVersion, channel, inGroup } = useStore();
  const [pages, setPages] = useState(1);
  const [result, setResult] = useState<{ items: Post[]; total: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [moveError, setMoveError] = useState<string | null>(null);
  const [moving, setMoving] = useState<Post | null>(null);
  const [reload, setReload] = useState(0);
  const move = useMovePost(setMoveError);

  // A new tab or search starts at the first page.
  useEffect(() => setPages(1), [tab, search, tag, channelFilter]);

  useEffect(() => {
    let live = true;
    setError(null);
    api
      .queryPosts({ ...tabQuery(tab), rootsOnly: true, search: search || null, tag, channelId: channelFilter, limit: PAGE * pages, offset: 0 })
      .then((r) => live && setResult(r))
      .catch((e: Error) => live && setError(errorText(e)));
    return () => {
      live = false;
    };
  }, [tab, search, tag, channelFilter, pages, postsVersion, reload]);

  const groups = useMemo(() => {
    const out: { day: Date; posts: Post[] }[] = [];
    for (const p of result?.items ?? []) {
      const c = channel(p.channelId);
      if (c && !inGroup(c)) continue;
      const day = startOfDay(zoned(p.publishAt ?? p.createdAt));
      const last = out[out.length - 1];
      if (last && last.day.getTime() === day.getTime()) last.posts.push(p);
      else out.push({ day, posts: [p] });
    }
    return out;
  }, [result, channel, inGroup]);

  return (
    <div className="scroll-quiet min-h-0 flex-1 overflow-y-auto" aria-busy={!result}>
      <div className="mx-auto flex max-w-[820px] flex-col gap-6 px-6 py-5">
        {moveError && <MoveError message={moveError} onDismiss={() => setMoveError(null)} />}
        {error ? (
          <ErrorNote message={t("calendar.loadFailed", { error })} onRetry={() => setReload((r) => r + 1)} />
        ) : !result ? (
          <Spinner />
        ) : groups.length === 0 ? (
          <div className="rounded-[8px] border border-dashed border-line-strong">
            {search ? (
              <EmptyState
                icon={<Search size={24} />}
                title={t("postList.noMatchTitle", { search })}
                body={t("postList.noMatchBody")}
                action={<Button onClick={onSearchClear}>{t("calendar.clearSearch")}</Button>}
              />
            ) : (
              <EmptyState title={emptyTitle(tab)} />
            )}
          </div>
        ) : (
          groups.map((g) => (
            <section key={g.day.getTime()} aria-label={dayLabel(g.day)}>
              <h2 className="mb-1.5 text-[12px] font-medium text-muted">{dayLabel(g.day)}</h2>
              <ul className="divide-y divide-line rounded-[8px] border border-line">
                {g.posts.map((p) => (
                  <ListRow key={p.id} post={p} onOpen={() => onCompose({ postId: p.id })} onMove={() => setMoving(p)} />
                ))}
              </ul>
            </section>
          ))
        )}
        {result && result.items.length < result.total && (
          <div className="flex items-center justify-center gap-3 pb-4">
            <span className="text-[12px] text-muted">
              {t("postList.shownOfTotal", { shown: result.items.length, total: result.total })}
            </span>
            <Button onClick={() => setPages((n) => n + 1)}>{t("postList.showMore")}</Button>
          </div>
        )}
      </div>
      {moving && <MoveDialog post={moving} onClose={() => setMoving(null)} onMove={(at) => move(moving, at)} />}
    </div>
  );
}

function ListRow({ post, onOpen, onMove }: { post: Post; onOpen: () => void; onMove: () => void }) {
  const { channel } = useStore();
  const ch = channel(post.channelId);
  const when = zoned(post.publishAt ?? post.createdAt);
  const thumb = post.media[0];
  // A scheduled post whose time passed shows as late, as in the late notice.
  const late = isOverdue(post);
  const status: PostStatus = late ? "needs_review" : post.status;
  const label = late ? t("postList.late") : statusLabel(status);
  const text = previewText(post.content);
  const time = post.publishAt ? formatDate(when, "HH:mm") : "";
  const rowLabel = post.publishAt
    ? ch
      ? t("postList.rowLabelChannel", { status: label, channel: ch.name, time, text })
      : t("postList.rowLabel", { status: label, time, text })
    : ch
      ? t("postList.rowLabelChannelNoDate", { status: label, channel: ch.name, text })
      : t("postList.rowLabelNoDate", { status: label, text });
  return (
    <li className="group relative flex items-start gap-3 px-3 py-2.5 hover:bg-subtle">
      <button
        type="button"
        onClick={onOpen}
        aria-label={rowLabel}
        className="absolute inset-0 rounded-[8px] focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ink"
      />
      <span className="w-11 shrink-0 pt-px text-[12px] text-muted tabular-nums">{post.publishAt ? formatDate(when, "HH:mm") : t("postList.noDate")}</span>
      <div className="pointer-events-none min-w-0 flex-1">
        <div className="flex items-center gap-1.5 text-[12px]">
          {ch && <PlatformMark provider={ch.provider} size={13} />}
          <span className="truncate font-medium">{ch?.name ?? t("postList.removedChannel")}</span>
          {post.seriesId && <Repeat2 size={12} className="shrink-0 text-muted" aria-label={t("postList.repeating")} />}
          <span className="flex items-center gap-1 text-muted">
            <StatusDot status={status} />
            {label}
          </span>
          {(post.tags ?? []).map((t) => (
            <span key={t} className="truncate rounded-[4px] bg-hover px-1.5 py-px text-[11px] text-muted">
              {t}
            </span>
          ))}
        </div>
        <p dir="auto" className="mt-0.5 line-clamp-2 text-[13px] leading-[1.4]">{previewText(post.content) || <span className="text-faint">{t("postList.emptyPost")}</span>}</p>
        {post.error && (post.status === "failed" || post.status === "needs_review") && <p className="mt-0.5 line-clamp-1 text-[12px] text-st-failed">{coreMessage(post.error, post.errorCoded)}</p>}
      </div>
      {thumb && <MediaThumb media={thumb} className="pointer-events-none h-10 w-10 shrink-0 rounded-[6px] object-cover" />}
      <PostMenu post={post} onOpen={onOpen} onMove={onMove} className="relative shrink-0 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100" />
    </li>
  );
}
