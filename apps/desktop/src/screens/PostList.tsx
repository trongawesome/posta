// The calendar's list view (additions 0.9), after Postiz's ListView
// (apps/frontend/src/components/launches/calendar.tsx) and getPostsList:
// posts by day under status tabs, a page at a time. Posta adds a tab for
// posts that need a decision (failed, needs review, late) and searches
// every post, not only upcoming ones.

import { useEffect, useMemo, useState } from "react";
import { addDays, startOfDay } from "date-fns";
import { isTodayZoned, isTomorrowZoned, zoned } from "../lib/zone";
import { Search01Icon } from "../components/icons";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import type { Post, PostQuery } from "../lib/types";
import { Button, EmptyState, ErrorNote, Spinner } from "../components/ui";
import { MoveDialog, MoveError, useMoveGroup } from "../components/MovePost";
import { groupTime } from "../components/Cover";
import { PostPreview } from "../components/PostPreview";
import { groupPosts, type CoverGroup } from "../lib/coverGroups";
import { GroupRow, arrowKeys, usePick } from "./calendar/DayView";
import type { ComposerRequest } from "./Calendar";
import { errorText, t } from "../i18n";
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
  onTab,
  search,
  tag,
  channelFilter,
  onCompose,
  onSearchClear,
}: {
  tab: ListTab;
  onTab: (t: ListTab) => void;
  search: string;
  tag: string | null;
  channelFilter: string | null;
  onCompose: (r: ComposerRequest) => void;
  onSearchClear: () => void;
}) {
  const { postsVersion, channel, channels, inGroup } = useStore();
  const [pages, setPages] = useState(1);
  const [result, setResult] = useState<{ items: Post[]; total: number } | null>(null);
  const [counts, setCounts] = useState<Partial<Record<ListTab, number>>>({});
  const [error, setError] = useState<string | null>(null);
  const [moveError, setMoveError] = useState<string | null>(null);
  const [moving, setMoving] = useState<CoverGroup | null>(null);
  const [reload, setReload] = useState(0);
  const moveGroup = useMoveGroup(setMoveError);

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

  // How many posts each tab has (one per channel, as the channel list counts them).
  useEffect(() => {
    let live = true;
    Promise.all(
      listTabs().map(({ value }) =>
        api
          .queryPosts({ ...tabQuery(value), rootsOnly: true, search: search || null, tag, channelId: channelFilter, limit: 1, offset: 0 })
          .then((r) => [value, r.total] as const),
      ),
    )
      .then((all) => live && setCounts(Object.fromEntries(all)))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [search, tag, channelFilter, postsVersion]);

  // One cover per post with all its channels, by day, in the tab's order.
  const days = useMemo(() => {
    const newestFirst = tabQuery(tab).newestFirst;
    const shown = (result?.items ?? []).filter((p) => {
      const c = channel(p.channelId);
      return !c || inGroup(c);
    });
    const groups = groupPosts(shown, (channels ?? []).map((c) => c.id));
    if (newestFirst) groups.reverse();
    const out: { day: Date; groups: CoverGroup[] }[] = [];
    for (const g of groups) {
      const day = startOfDay(zoned(g.at));
      const last = out[out.length - 1];
      if (last && last.day.getTime() === day.getTime()) last.groups.push(g);
      else out.push({ day, groups: [g] });
    }
    return out;
  }, [result, tab, channel, channels, inGroup]);
  const flat = useMemo(() => days.flatMap((d) => d.groups), [days]);
  const [picked, pick] = usePick(flat);

  return (
    <div className="flex min-h-0 flex-1">
      <div className="flex w-[clamp(300px,36%,400px)] shrink-0 flex-col border-e border-line">
        <div role="tablist" aria-label={t("calendar.listShow")} className="flex shrink-0 flex-wrap gap-1 px-3 pt-4 pb-2">
          {listTabs().map((o) => (
            <button
              key={o.value}
              type="button"
              role="tab"
              aria-selected={tab === o.value}
              onClick={() => onTab(o.value)}
              className={`inline-flex h-7 items-center gap-1.5 rounded-full px-2.5 text-[12px] font-medium transition-colors ${tab === o.value ? "bg-selected text-ink" : "text-muted hover:bg-hover hover:text-ink"}`}
            >
              {o.label}
              {counts[o.value] !== undefined && <span className="font-normal text-faint tabular-nums">{counts[o.value]}</span>}
            </button>
          ))}
        </div>
        <div className="scroll-quiet min-h-0 flex-1 overflow-y-auto px-3 pb-6" aria-busy={!result}>
          {moveError && (
            <div className="px-1 pb-3">
              <MoveError message={moveError} onDismiss={() => setMoveError(null)} />
            </div>
          )}
          {error ? (
            <ErrorNote message={t("calendar.loadFailed", { error })} onRetry={() => setReload((r) => r + 1)} />
          ) : !result ? (
            <Spinner />
          ) : days.length === 0 ? (
            <div className="mt-2 rounded-[8px] border border-dashed border-line-strong">
              {search ? (
                <EmptyState
                  icon={<Search01Icon size={24} />}
                  title={t("postList.noMatchTitle", { search })}
                  body={t("postList.noMatchBody")}
                  action={<Button onClick={onSearchClear}>{t("calendar.clearSearch")}</Button>}
                />
              ) : (
                <EmptyState title={emptyTitle(tab)} />
              )}
            </div>
          ) : (
            <div role="listbox" aria-label={t("calendar.titleList")} onKeyDown={arrowKeys(flat, picked, pick)}>
              {days.map((d) => (
                <section key={d.day.getTime()} aria-label={dayLabel(d.day)}>
                  <h2 className="px-2 pt-4 pb-1.5 text-[12px] font-medium text-muted">{dayLabel(d.day)}</h2>
                  <div className="flex flex-col gap-1">
                    {d.groups.map((g) => (
                      <GroupRow
                        key={g.key}
                        group={g}
                        time={g.lead.publishAt ? groupTime(g) : t("postList.noDate")}
                        selected={picked?.key === g.key}
                        onSelect={() => pick(g)}
                      />
                    ))}
                  </div>
                </section>
              ))}
            </div>
          )}
          {result && result.items.length < result.total && (
            <div className="flex flex-col items-center gap-2 pt-5">
              <span className="text-[12px] text-muted">{t("postList.shownOfTotal", { shown: result.items.length, total: result.total })}</span>
              <Button onClick={() => setPages((n) => n + 1)}>{t("postList.showMore")}</Button>
            </div>
          )}
        </div>
      </div>
      <PostPreview group={picked} replies={0} onCompose={onCompose} onMove={setMoving} />
      {moving && <MoveDialog post={moving.lead} onClose={() => setMoving(null)} onMove={(at) => moveGroup(moving.posts, at)} />}
    </div>
  );
}
