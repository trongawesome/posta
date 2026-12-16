import { repliesByRoot } from "../components/ThreadStatus";
import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import {
  addDays,
  addMonths,
  addWeeks,
  endOfMonth,
  endOfWeek,
  format,
  isSameMonth,
  startOfDay,
  startOfMonth,
  startOfWeek,
  subDays,
  subMonths,
  subWeeks,
} from "date-fns";
import { Check, ChevronDown, ChevronLeft, ChevronRight, Plus, Search, Tag as TagIcon, X } from "lucide-react";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import type { Channel, Post, PostStatus, SetPost, Tag } from "../lib/types";
import type { FreeSlot } from "../components/ChannelOrg";
import { PlatformMark } from "../lib/platforms";
import { Button, ErrorNote, IconButton, statusLabel, Segmented, StatusDot, useToast } from "../components/ui";
import { previewText } from "../lib/text";
import { nowZoned, unzoned, useZoneVersion, zoned } from "../lib/zone";
import { MoveDialog, MoveError, useMoveGroup } from "../components/MovePost";
import { listTabs, PostList, type ListTab } from "./PostList";
import { DragCtx, landing, type Drag } from "./calendar/shared";
import { WeeksView } from "./calendar/WeeksView";
import { MonthView } from "./calendar/MonthView";
import { DayView } from "./calendar/DayView";
import { groupPosts, type CoverGroup } from "../lib/coverGroups";
import { currentLanguage, errorText, t } from "../i18n";
import { formatDate } from "../i18n/format";

type View = "day" | "week" | "month" | "list";
const VIEWS: View[] = ["day", "week", "month", "list"];
const VIEW_KEY = "posta.calendarView";
const WEEK = { weekStartsOn: 1 as const };

export interface ComposerRequest {
  postId?: string;
  at?: Date;
  /** Start a new post from this saved set. */
  setId?: string;
  /** Channels to start with (a time slot's channels). */
  channelIds?: string[];
  /** A new post filled in from this (the assistant's "Open in composer"). */
  draft?: SetPost;
}

/** A short month name ("Dec"); the interface language's own outside English. */
function monthShort(d: Date): string {
  const lang = currentLanguage();
  return lang === "en" ? format(d, "MMM") : new Intl.DateTimeFormat(lang, { month: "short" }).format(d);
}

function savedView(): View {
  try {
    const v = localStorage.getItem(VIEW_KEY) as View | null;
    return v && VIEWS.includes(v) ? v : "week";
  } catch {
    return "week";
  }
}

// ---------------------------------------------------------------- screen

export function Calendar({ channelFilter, onCompose }: { channelFilter: string | null; onCompose: (r: ComposerRequest) => void }) {
  const { postsVersion, channel, channels, inGroup, status: schedStatus } = useStore();
  const [view, setViewState] = useState<View>(savedView);
  const [cursor, setCursor] = useState(() => nowZoned());
  const zoneVersion = useZoneVersion();
  const [statusFilter, setStatusFilter] = useState<PostStatus | null>(null);
  const [tagFilter, setTagFilter] = useState<string | null>(null);
  const [listTab, setListTab] = useState<ListTab>("all");
  const [searchInput, setSearchInput] = useState("");
  const [search, setSearch] = useState("");
  const [posts, setPosts] = useState<Post[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [moveError, setMoveError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  const [dragging, setDragging] = useState<CoverGroup | null>(null);
  const [moving, setMoving] = useState<CoverGroup | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  // Show the week (or day, or month) a post was just scheduled in.
  const { landed } = useStore();
  useEffect(() => {
    if (landed && Date.now() - landed.seq < 4000) setCursor(landed.at);
  }, [landed]);
  const moveGroup = useMoveGroup(setMoveError);

  const setView = (v: View) => {
    setViewState(v);
    try {
      localStorage.setItem(VIEW_KEY, v);
    } catch {
      // Not remembered; fine.
    }
  };

  // Search as the person types, after a short pause.
  useEffect(() => {
    const t = setTimeout(() => setSearch(searchInput.trim()), 250);
    return () => clearTimeout(t);
  }, [searchInput]);

  // Cmd/Ctrl+F: the search box.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key.toLowerCase() === "f" && (e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey) {
        e.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const range = useMemo(() => {
    if (view === "day") {
      const from = startOfDay(cursor);
      return { from, to: addDays(from, 1) };
    }
    if (view === "week" || view === "list") {
      const from = startOfWeek(cursor, WEEK);
      return { from, to: addDays(from, view === "week" ? 14 : 7) };
    }
    const from = startOfWeek(startOfMonth(cursor), WEEK);
    return { from, to: startOfDay(addDays(endOfWeek(endOfMonth(cursor), WEEK), 1)) };
  }, [view, cursor]);

  useEffect(() => {
    if (view === "list") return;
    let live = true;
    setError(null);
    api
      .listPosts(unzoned(range.from), unzoned(range.to), statusFilter, tagFilter, search)
      .then((p) => live && setPosts(p))
      .catch((e: Error) => live && setError(errorText(e)));
    return () => {
      live = false;
    };
  }, [view, range, statusFilter, tagFilter, search, postsVersion, reload, zoneVersion]);

  const visible = useMemo(
    () =>
      (posts ?? [])
        .filter((p) => !p.parentId && (!channelFilter || p.channelId === channelFilter))
        .filter((p) => {
          const c = channel(p.channelId);
          return !c || inGroup(c);
        })
        .sort((a, b) => (a.publishAt ?? a.createdAt).localeCompare(b.publishAt ?? b.createdAt)),
    [posts, channelFilter, channel, inGroup],
  );
  // The shown channels' time slots that no post is at yet (Postiz's day view
  // lists them with the channels' pictures; posting times on the local clock).
  const freeSlots = useMemo(() => {
    if ((view !== "week" && view !== "day") || statusFilter || search || !posts) return [];
    const shown = (channels ?? []).filter((c) => !c.disabled && inGroup(c) && (!channelFilter || c.id === channelFilter));
    return timeSlotsBetween(shown, posts, range.from, range.to, nowZoned());
  }, [view, statusFilter, search, posts, channels, inGroup, channelFilter, range]);
  // Each thread's replies, so a card can show them with their own status.
  const replies = useMemo(() => repliesByRoot(posts ?? []), [posts]);

  // The dragged post, known at once (state follows a moment later, for the dimmed card).
  // One cover per post, with every channel it goes to (lib/coverGroups).
  const groups = useMemo(() => groupPosts(visible, (channels ?? []).map((c) => c.id)), [visible, channels]);

  // The dragged cover, known at once (state follows a moment later, for the dimmed cover).
  const draggingRef = useRef<CoverGroup | null>(null);
  const drop = useCallback(
    (at: Date) => {
      const g = draggingRef.current;
      draggingRef.current = null;
      setDragging(null);
      if (!g) return;
      if (g.lead.publishAt && new Date(g.at).getTime() === at.getTime()) return;
      // Show it there at once; a refused move puts it back when the list reloads.
      const ids = new Set(g.posts.map((p) => p.id));
      setPosts((all) => all?.map((x) => (ids.has(x.id) ? { ...x, publishAt: at.toISOString() } : x)) ?? null);
      setMoveError(null);
      void moveGroup(g.posts, at);
    },
    [moveGroup],
  );
  const drag: Drag = useMemo(
    () => ({
      dragging,
      start: (g) => {
        draggingRef.current = g;
        setMoveError(null);
        // Let the browser take its drag picture before the cover dims.
        setTimeout(() => draggingRef.current === g && setDragging(g), 0);
      },
      end: () => {
        draggingRef.current = null;
        setDragging(null);
      },
      target: (day, hour) => {
        const g = draggingRef.current;
        if (!g) return null;
        const at = landing(g, day, hour);
        if (g.posts.some((p) => p.status === "scheduled") && at.getTime() < Date.now()) return null;
        return at;
      },
      drop,
      moveTo: setMoving,
    }),
    [dragging, drop],
  );

  const title =
    view === "list"
      ? t("calendar.titleList")
      : view === "day"
        ? formatDate(cursor, "EEE d MMM yyyy")
        : view === "week"
          ? isSameMonth(range.from, addDays(range.from, 13))
            ? formatDate(range.from, "MMMM yyyy")
            : t("calendar.weekSpan", { from: monthShort(range.from), to: formatDate(addDays(range.from, 13), "MMM yyyy") })
          : formatDate(cursor, "MMMM yyyy");

  const step = (dir: 1 | -1) =>
    setCursor((c) => {
      if (view === "day") return dir > 0 ? addDays(c, 1) : subDays(c, 1);
      if (view === "week") return dir > 0 ? addWeeks(c, 1) : subWeeks(c, 1);
      return dir > 0 ? addMonths(c, 1) : subMonths(c, 1);
    });
  const unit = view === "day" ? "day" : view === "week" ? "week" : "month";

  const filtered = channelFilter ? channel(channelFilter) : undefined;
  const openDay = (d: Date) => {
    setCursor(d);
    setView("day");
  };

  return (
    <DragCtx.Provider value={drag}>
      <div className="flex min-h-0 flex-1 flex-col">
        {/* One row, always. Nothing here moves when the view, date or channel changes:
            the date controls lead (fixed width), the title takes the slack and truncates,
            and controls a view doesn't use keep their space (invisible) instead of collapsing. */}
        <header className="@container flex h-12 shrink-0 flex-nowrap items-center gap-3 whitespace-nowrap border-b border-line px-5">
          <div className={`flex shrink-0 items-center gap-1 ${view === "list" ? "invisible" : ""}`}>
            <Button size="sm" onClick={() => setCursor(nowZoned())}>
              {t("common.today")}
            </Button>
            <IconButton label={unit === "day" ? t("calendar.previousDay") : unit === "week" ? t("calendar.previousWeek") : t("calendar.previousMonth")} onClick={() => step(-1)}>
              <ChevronLeft size={16} className="rtl:-scale-x-100" />
            </IconButton>
            <IconButton label={unit === "day" ? t("calendar.nextDay") : unit === "week" ? t("calendar.nextWeek") : t("calendar.nextMonth")} onClick={() => step(1)}>
              <ChevronRight size={16} className="rtl:-scale-x-100" />
            </IconButton>
          </div>
          <h1 className="min-w-0 flex-1 truncate text-[15px] font-medium">
            {title}
            {filtered && <span className="ms-2 hidden text-[13px] font-normal text-muted @3xl:inline">{t("calendar.showingOnly", { channel: filtered.name })}</span>}
          </h1>
          <SearchBox inputRef={searchRef} value={searchInput} onChange={setSearchInput} />
          <TagFilter value={tagFilter} onChange={setTagFilter} />
          <div className={`shrink-0 ${view === "list" ? "invisible" : ""}`}>
            <StatusFilter value={statusFilter} onChange={setStatusFilter} />
          </div>
          <Segmented
            label={t("calendar.viewLabel")}
            value={view}
            onChange={setView}
            options={[
              { value: "day", label: t("calendar.viewDay") },
              { value: "week", label: t("calendar.viewWeek") },
              { value: "month", label: t("calendar.viewMonth") },
              { value: "list", label: t("calendar.viewList") },
            ]}
          />
          <Button variant="primary" onClick={() => onCompose({})} className="shrink-0" aria-label={t("calendar.newPost")}>
            <Plus size={14} aria-hidden />
            <span className="hidden @2xl:inline">{t("calendar.newPost")}</span>
          </Button>
        </header>

        {view === "list" && (
          <div className="flex shrink-0 items-center gap-3 border-b border-line px-6 py-2">
            <Segmented label={t("calendar.listShow")} value={listTab} onChange={setListTab} options={listTabs()} />
          </div>
        )}

        {(schedStatus?.lateCount ?? 0) > 0 && <LateNotice />}
        {view !== "list" && search && (
          <div className="flex items-center gap-2 border-b border-line bg-side px-6 py-2 text-[12px] text-muted" role="status">
            <Search size={13} aria-hidden />
            <span className="min-w-0 truncate">
              {visible.length === 0
                ? unit === "day"
                  ? t("calendar.searchNoneDay", { search })
                  : unit === "week"
                    ? t("calendar.searchNoneWeek", { search })
                    : t("calendar.searchNoneMonth", { search })
                : unit === "day"
                  ? t("calendar.searchMatchesDay", { count: visible.length, search })
                  : unit === "week"
                    ? t("calendar.searchMatchesWeek", { count: visible.length, search })
                    : t("calendar.searchMatchesMonth", { count: visible.length, search })}
            </span>
            <button type="button" onClick={() => setView("list")} className="font-medium text-ink underline-offset-2 hover:underline">
              {t("calendar.seeEveryMatch")}
            </button>
          </div>
        )}
        {(error || moveError) && (
          <div className="flex flex-col gap-2 px-6 pt-4">
            {error && <ErrorNote message={t("calendar.loadFailed", { error })} onRetry={() => setReload((r) => r + 1)} />}
            {moveError && <MoveError message={moveError} onDismiss={() => setMoveError(null)} />}
          </div>
        )}

        {view === "list" ? (
          <PostList
            tab={listTab}
            search={search}
            tag={tagFilter}
            channelFilter={channelFilter}
            onCompose={onCompose}
            onSearchClear={() => {
              setSearchInput("");
              setSearch("");
            }}
          />
        ) : view === "month" ? (
          <MonthView from={range.from} to={range.to} month={cursor} groups={groups} loading={posts === null} onCompose={onCompose} onOpenDay={openDay} />
        ) : view === "week" ? (
          <WeeksView from={range.from} groups={groups} slots={freeSlots} loading={posts === null} onCompose={onCompose} onOpenDay={openDay} />
        ) : (
          <DayView
            day={range.from}
            groups={groups}
            slots={freeSlots}
            replies={replies}
            loading={posts === null}
            onCompose={onCompose}
            onMove={setMoving}
          />
        )}
      </div>
      {moving && <MoveDialog post={moving.lead} onClose={() => setMoving(null)} onMove={(at) => moveGroup(moving.posts, at)} />}
    </DragCtx.Provider>
  );
}

// ---------------------------------------------------------------- search

/** Finds posts by words in their text, a reply's text, the channel's name or a tag (case ignored). Esc clears it. */
function SearchBox({ value, onChange, inputRef }: { value: string; onChange: (v: string) => void; inputRef: RefObject<HTMLInputElement | null> }) {
  return (
    <div className="relative flex h-8 w-[190px] min-w-[120px] shrink items-center rounded-[8px] border border-line-strong bg-surface focus-within:border-ink">
      <Search size={14} className="pointer-events-none absolute start-2.5 text-faint" aria-hidden />
      <input
        ref={inputRef}
        type="search"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape" && value) {
            e.preventDefault();
            e.stopPropagation();
            onChange("");
          }
        }}
        placeholder={t("calendar.searchPosts")}
        aria-label={t("calendar.searchPosts")}
        spellCheck={false}
        className="h-full min-w-0 flex-1 bg-transparent pe-7 ps-8 text-[13px] outline-none placeholder:text-faint [&::-webkit-search-cancel-button]:hidden"
      />
      {value && (
        <button
          type="button"
          aria-label={t("calendar.clearSearch")}
          onClick={() => {
            onChange("");
            inputRef.current?.focus();
          }}
          className="absolute end-1 flex h-6 w-6 items-center justify-center rounded-[4px] text-muted hover:bg-hover hover:text-ink"
        >
          <X size={13} />
        </button>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- status filter

function StatusFilter({ value, onChange }: { value: PostStatus | null; onChange: (v: PostStatus | null) => void }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const options: (PostStatus | null)[] = [null, "draft", "scheduled", "published", "failed", "needs_review"];
  return (
    <div ref={ref} className="relative min-w-0 shrink-[0.01]">
      <Button size="sm" onClick={() => setOpen((o) => !o)} aria-haspopup="menu" aria-expanded={open} className="h-8 max-w-full">
        {value && <StatusDot status={value} />}
        <span className="truncate">{value ? statusLabel(value) : t("calendar.allStatuses")}</span>
        <ChevronDown size={14} className="text-muted" aria-hidden />
      </Button>
      {open && (
        <div role="menu" aria-label={t("calendar.filterByStatus")} className="anim-pop absolute end-0 z-30 mt-1 w-48 rounded-[10px] bg-elevated p-1 shadow-menu">
          {options.map((o) => (
            <button
              key={o ?? "all"}
              type="button"
              role="menuitemradio"
              aria-checked={value === o}
              autoFocus={value === o}
              onClick={() => {
                onChange(o);
                setOpen(false);
              }}
              className="flex h-8 w-full items-center gap-2 rounded-[6px] px-2 text-start hover:bg-hover focus:bg-hover focus:outline-none"
            >
              {o ? <StatusDot status={o} /> : <span className="w-[7px]" />}
              <span className="flex-1">{o ? statusLabel(o) : t("calendar.allStatuses")}</span>
              {value === o && <Check size={14} aria-hidden />}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- tag filter

/** Shows only posts with one tag (additions 0.5). Hidden until a tag exists. */
function TagFilter({ value, onChange }: { value: string | null; onChange: (v: string | null) => void }) {
  const { postsVersion } = useStore();
  const [tags, setTags] = useState<Tag[]>([]);
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let live = true;
    api
      .listTags()
      .then((t) => live && setTags(t))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [postsVersion, open]);
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);
  // A deleted or renamed tag: back to all posts.
  useEffect(() => {
    if (value && tags.length && !tags.some((t) => t.name === value)) onChange(null);
  }, [tags, value, onChange]);

  if (!tags.length && !value) return null;
  const current = tags.find((t) => t.name === value);
  return (
    <div ref={ref} className="relative min-w-0 shrink-[0.01]">
      <Button size="sm" onClick={() => setOpen((o) => !o)} aria-haspopup="menu" aria-expanded={open} className="h-8 max-w-full">
        {current ? <span className="h-2 w-2 shrink-0 rounded-full" style={{ background: current.color }} aria-hidden /> : <TagIcon size={13} className="shrink-0 text-muted" aria-hidden />}
        <span className="truncate">{value ?? t("calendar.allTags")}</span>
        <ChevronDown size={14} className="text-muted" aria-hidden />
      </Button>
      {open && (
        <div role="menu" aria-label={t("calendar.filterByTag")} className="anim-pop absolute end-0 z-30 mt-1 max-h-80 w-52 overflow-y-auto rounded-[10px] bg-elevated p-1 shadow-menu">
          {[null, ...tags].map((tg) => (
            <button
              key={tg?.id ?? "all"}
              type="button"
              role="menuitemradio"
              aria-checked={value === (tg?.name ?? null)}
              autoFocus={value === (tg?.name ?? null)}
              onClick={() => {
                onChange(tg?.name ?? null);
                setOpen(false);
              }}
              className="flex h-8 w-full items-center gap-2 rounded-[6px] px-2 text-start hover:bg-hover focus:bg-hover focus:outline-none"
            >
              {tg ? <span className="h-2 w-2 shrink-0 rounded-full" style={{ background: tg.color }} aria-hidden /> : <span className="w-2" />}
              <span className="min-w-0 flex-1 truncate">{tg ? tg.name : t("calendar.allTags")}</span>
              {tg && <span className="text-[11px] text-faint tabular-nums">{tg.posts}</span>}
              {value === (tg?.name ?? null) && <Check size={14} aria-hidden />}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- late posts

function LateNotice() {
  const { channel, postsChanged } = useStore();
  const toast = useToast();
  const [late, setLate] = useState<Post[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { postsVersion } = useStore();

  useEffect(() => {
    api.latePosts().then(setLate).catch((e: Error) => setError(errorText(e)));
  }, [postsVersion]);

  if (!late.length && !error) return null;

  const resolve = async (p: Post, action: "send" | "skip") => {
    setBusy(p.id + action);
    try {
      await api.resolveLate(p.id, action);
      toast(action === "send" ? t("calendar.lateSent") : t("calendar.lateMovedToDrafts"));
      postsChanged();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <section aria-label={t("calendar.lateLabel")} className="mx-6 mt-4 rounded-[8px] border border-line">
      <div className="flex items-center gap-2 border-b border-line px-4 py-2.5">
        <StatusDot status="needs_review" />
        <p className="font-medium">
          {t("calendar.lateTitle", { count: late.length })}
        </p>
        <p className="text-muted">{t("calendar.lateHelp")}</p>
      </div>
      {error && <p className="px-4 py-2 text-st-failed">{error}</p>}
      <ul>
        {late.map((p) => {
          const ch = channel(p.channelId);
          return (
            <li key={p.id} className="flex items-center gap-3 px-4 py-2">
              {ch && <PlatformMark provider={ch.provider} size={16} />}
              <span className="shrink-0 text-muted">{t("calendar.lateDue", { when: p.publishAt ? formatDate(zoned(p.publishAt), "EEE HH:mm") : "" })}</span>
              <span dir="auto" className="min-w-0 flex-1 truncate">{previewText(p.content)}</span>
              <Button size="sm" variant="primary" busy={busy === p.id + "send"} onClick={() => resolve(p, "send")}>
                {t("calendar.lateSendNow")}
              </Button>
              <Button size="sm" variant="ghost" busy={busy === p.id + "skip"} onClick={() => resolve(p, "skip")}>
                {t("calendar.lateSkip")}
              </Button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

// ---------------------------------------------------------------- free time slots

/** Every channel's time slots from `from` to `to`, after `now`, that none of that channel's posts is at, grouped by time. */
function timeSlotsBetween(channels: Channel[], posts: Post[], from: Date, to: Date, now: Date): FreeSlot[] {
  const taken = new Set(posts.filter((p) => !p.parentId && p.publishAt).map((p) => `${p.channelId}@${Math.floor(zoned(p.publishAt!).getTime() / 60000)}`));
  const at = new Map<number, FreeSlot>();
  for (let day = startOfDay(from); day < to; day = addDays(day, 1)) {
    for (const c of channels) {
      for (const m of c.timeSlots) {
        // new Date(y, m, d, h, min) keeps the wall time across daylight saving changes.
        const t = new Date(day.getFullYear(), day.getMonth(), day.getDate(), Math.floor(m / 60), m % 60);
        if (t <= now || taken.has(`${c.id}@${Math.floor(t.getTime() / 60000)}`)) continue;
        const slot = at.get(t.getTime()) ?? { at: t, channels: [] };
        slot.channels.push(c);
        at.set(t.getTime(), slot);
      }
    }
  }
  return [...at.values()].sort((a, b) => a.at.getTime() - b.at.getTime());
}
