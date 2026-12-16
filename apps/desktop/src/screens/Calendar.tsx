import { ReplyDots, ReplyRows, repliesByRoot } from "../components/ThreadStatus";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type DragEvent, type RefObject } from "react";
import {
  addDays,
  addMonths,
  addWeeks,
  endOfMonth,
  endOfWeek,
  format,
  isSameDay,
  isSameMonth,
  setHours,
  startOfDay,
  startOfHour,
  startOfMonth,
  startOfWeek,
  subDays,
  subMonths,
  subWeeks,
} from "date-fns";
import { Check, ChevronDown, ChevronLeft, ChevronRight, Plus, RadioTower, Repeat2, Search, Tag as TagIcon, X } from "lucide-react";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import type { Channel, Post, PostStatus, SetPost, Tag } from "../lib/types";
import { SlotChip, type FreeSlot } from "../components/ChannelOrg";
import { PlatformMark } from "../lib/platforms";
import { Button, ErrorNote, IconButton, MediaThumb, statusLabel, Segmented, StatusDot, useToast } from "../components/ui";
import { previewText } from "../lib/text";
import { defaultPostTime, isTodayZoned, nowZoned, unzoned, useZoneVersion, zoned } from "../lib/zone";
import { MoveDialog, MoveError, PostMenu, canMove, useMovePost } from "../components/MovePost";
import { listTabs, PostList, type ListTab } from "./PostList";
import { currentLanguage, errorText, t } from "../i18n";
import { formatDate } from "../i18n/format";

type View = "day" | "week" | "month" | "list";
const VIEWS: View[] = ["day", "week", "month", "list"];
const VIEW_KEY = "posta.calendarView";
const WEEK = { weekStartsOn: 1 as const };
const HOURS = Array.from({ length: 24 }, (_, i) => i);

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

// ---------------------------------------------------------------- dragging

/**
 * Drag to reschedule (Postiz's calendar drop handler): a draft or scheduled
 * post dropped on an hour keeps its minutes; dropped on a day (month view)
 * it keeps its time of day. Scheduled posts can't be dropped on a time that
 * has passed. The move goes through the core's move_post.
 */
interface Drag {
  dragging: Post | null;
  start: (p: Post) => void;
  end: () => void;
  /** The new time for the dragged post on this target, or null where it can't go. */
  target: (day: Date, hour: number | null) => Date | null;
  drop: (at: Date) => void;
  /** Open the "Move to…" dialog for a post. */
  moveTo: (p: Post) => void;
}
const DragCtx = createContext<Drag | null>(null);
const useDrag = () => useContext(DragCtx)!;

/** Where `p` lands on `day` (and `hour`, in the day and week views). */
function landing(p: Post, day: Date, hour: number | null): Date {
  const was = zoned(p.publishAt ?? p.createdAt);
  return unzoned(new Date(day.getFullYear(), day.getMonth(), day.getDate(), hour ?? was.getHours(), was.getMinutes()));
}

/** Props that make a calendar cell a drop target. */
function useDropTarget(day: Date, hour: number | null) {
  const drag = useDrag();
  const [over, setOver] = useState(false);
  // Worked out at event time: the drag starts before React re-renders.
  const at = drag.dragging ? drag.target(day, hour) : null;
  const props = {
    onDragOver: (e: DragEvent) => {
      if (!drag.target(day, hour)) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "move";
      if (!over) setOver(true);
    },
    onDragLeave: (e: DragEvent) => {
      if (!(e.currentTarget as Node).contains(e.relatedTarget as Node | null)) setOver(false);
    },
    onDrop: (e: DragEvent) => {
      e.preventDefault();
      setOver(false);
      const to = drag.target(day, hour);
      if (to) drag.drop(to);
    },
  };
  return { props, over: over && !!at, active: !!drag.dragging, allowed: !!at };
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
  const [dragging, setDragging] = useState<Post | null>(null);
  const [moving, setMoving] = useState<Post | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  // Show the week (or day, or month) a post was just scheduled in.
  const { landed } = useStore();
  useEffect(() => {
    if (landed && Date.now() - landed.seq < 4000) setCursor(landed.at);
  }, [landed]);
  const move = useMovePost(setMoveError);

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
      return { from, to: addDays(from, 7) };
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
  const draggingRef = useRef<Post | null>(null);
  const drop = useCallback(
    (at: Date) => {
      const p = draggingRef.current;
      draggingRef.current = null;
      setDragging(null);
      if (!p) return;
      const was = new Date(p.publishAt ?? p.createdAt);
      if (p.publishAt && was.getTime() === at.getTime()) return;
      // Show it there at once; a refused move puts it back when the list reloads.
      setPosts((all) => all?.map((x) => (x.id === p.id ? { ...x, publishAt: at.toISOString() } : x)) ?? null);
      setMoveError(null);
      void move(p, at);
    },
    [move],
  );
  const drag: Drag = useMemo(
    () => ({
      dragging,
      start: (p) => {
        draggingRef.current = p;
        setMoveError(null);
        // Let the browser take its drag picture before the card dims.
        setTimeout(() => draggingRef.current === p && setDragging(p), 0);
      },
      end: () => {
        draggingRef.current = null;
        setDragging(null);
      },
      target: (day, hour) => {
        const p = draggingRef.current;
        if (!p) return null;
        const at = landing(p, day, hour);
        if (p.status === "scheduled" && at.getTime() < Date.now()) return null;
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
          ? isSameMonth(range.from, addDays(range.from, 6))
            ? formatDate(range.from, "MMMM yyyy")
            : t("calendar.weekSpan", { from: monthShort(range.from), to: formatDate(addDays(range.from, 6), "MMM yyyy") })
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
          <MonthGrid from={range.from} to={range.to} month={cursor} posts={visible} replies={replies} onCompose={onCompose} onOpenDay={openDay} />
        ) : (
          <TimeGrid
            days={view === "day" ? [range.from] : Array.from({ length: 7 }, (_, i) => addDays(range.from, i))}
            posts={visible}
            replies={replies}
            slots={freeSlots}
            loading={posts === null}
            onCompose={onCompose}
            onOpenDay={openDay}
          />
        )}
      </div>
      {moving && <MoveDialog post={moving} onClose={() => setMoving(null)} onMove={(at) => move(moving, at)} />}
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

// ---------------------------------------------------------------- day and week

/** Hours down, one column per day: the week view, or the day view with one column. */
function TimeGrid({
  days,
  posts,
  replies,
  slots,
  loading,
  onCompose,
  onOpenDay,
}: {
  days: Date[];
  posts: Post[];
  replies: Map<string, Post[]>;
  slots: FreeSlot[];
  loading: boolean;
  onCompose: (r: ComposerRequest) => void;
  onOpenDay: (d: Date) => void;
}) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const nowHour = startOfHour(nowZoned());
  const single = days.length === 1;

  useEffect(() => {
    // Start the view at 7:00, where the working day begins.
    const el = scrollRef.current?.querySelector<HTMLElement>('[data-hour="7"]');
    if (el && scrollRef.current) scrollRef.current.scrollTop = el.offsetTop - 8;
  }, [single]);

  // A post just scheduled: bring its hour into view, so it is seen landing.
  const { landed } = useStore();
  const dayKey = days.map((d) => format(d, "yyyy-MM-dd")).join();
  useEffect(() => {
    if (!landed || Date.now() - landed.seq > 4000 || !days.some((d) => isSameDay(d, landed.at))) return;
    const box = scrollRef.current;
    const el = box?.querySelector<HTMLElement>(`[data-hour="${landed.at.getHours()}"]`);
    if (!box || !el) return;
    const top = Math.max(0, el.offsetTop - box.clientHeight / 3);
    const calm = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    box.scrollTo({ top, behavior: calm ? "auto" : "smooth" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [landed?.seq, dayKey]);

  const byCell = useMemo(() => {
    const m = new Map<string, Post[]>();
    for (const p of posts) {
      const d = zoned(p.publishAt ?? p.createdAt);
      const key = `${format(d, "yyyy-MM-dd")}:${d.getHours()}`;
      m.set(key, [...(m.get(key) ?? []), p]);
    }
    return m;
  }, [posts]);
  const slotsByCell = useMemo(() => {
    const m = new Map<string, FreeSlot[]>();
    for (const s of slots) {
      const key = `${format(s.at, "yyyy-MM-dd")}:${s.at.getHours()}`;
      m.set(key, [...(m.get(key) ?? []), s]);
    }
    return m;
  }, [slots]);

  const cols = single ? "grid-cols-[56px_minmax(0,1fr)]" : "grid-cols-[56px_repeat(7,minmax(0,1fr))]";

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className={`grid ${cols} shrink-0 overflow-hidden border-b border-line [scrollbar-gutter:stable]`}>
        <div />
        {days.map((d) => {
          const label = (
            <>
              <span className="text-[12px] text-muted">{formatDate(d, single ? "EEEE" : "EEE")}</span>
              <span
                className={`flex h-6 min-w-6 items-center justify-center rounded-full px-1 text-[13px] font-medium ${isTodayZoned(d) ? "bg-accent text-on-accent" : "text-ink"}`}
                aria-current={isTodayZoned(d) ? "date" : undefined}
              >
                {formatDate(d, "d")}
              </span>
            </>
          );
          return single ? (
            <div key={d.toISOString()} className="flex items-center gap-1.5 border-s border-line px-2.5 py-2">
              {label}
            </div>
          ) : (
            <button
              key={d.toISOString()}
              type="button"
              onClick={() => onOpenDay(d)}
              aria-label={t("calendar.showDay", { day: formatDate(d, "EEEE d MMMM") })}
              className="flex items-center gap-1.5 border-s border-line px-2.5 py-2 text-start hover:bg-hover"
            >
              {label}
            </button>
          );
        })}
      </div>

      <div ref={scrollRef} className="scroll-quiet relative min-h-0 flex-1 overflow-y-auto [scrollbar-gutter:stable]" aria-busy={loading}>
        {HOURS.map((h) => (
          <div key={h} data-hour={h} className={`grid ${cols} border-b border-line`}>
            <div className="pt-1.5 pe-2 text-end text-[11px] text-faint">{formatDate(setHours(startOfDay(days[0]), h), "HH:mm")}</div>
            {days.map((d) => (
              <HourCell
                key={d.toISOString()}
                day={d}
                hour={h}
                past={setHours(startOfDay(d), h) < nowHour}
                posts={byCell.get(`${format(d, "yyyy-MM-dd")}:${h}`) ?? []}
                free={slotsByCell.get(`${format(d, "yyyy-MM-dd")}:${h}`) ?? []}
                replies={replies}
                roomy={single}
                onCompose={onCompose}
              />
            ))}
          </div>
        ))}
      </div>
    </div>
  );
}

function HourCell({
  day,
  hour,
  past,
  posts,
  free,
  replies,
  roomy,
  onCompose,
}: {
  day: Date;
  hour: number;
  past: boolean;
  posts: Post[];
  free: FreeSlot[];
  replies: Map<string, Post[]>;
  roomy: boolean;
  onCompose: (r: ComposerRequest) => void;
}) {
  const slot = setHours(startOfDay(day), hour);
  const target = useDropTarget(day, hour);
  const filled = posts.length || free.length;
  return (
    <div
      {...target.props}
      className={`group relative flex min-h-[52px] flex-col gap-1 border-s border-line p-1 transition-colors ${past ? "bg-subtle" : ""} ${target.over ? "bg-drop outline-1 -outline-offset-1 outline-st-scheduled outline-dashed" : ""}`}
    >
      <div className={roomy ? "grid grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-1" : "flex flex-col gap-1"}>
        {posts.map((p) => (
          <PostCard key={p.id} post={p} replies={replies.get(p.id)} roomy={roomy} onOpen={() => onCompose({ postId: p.id })} />
        ))}
      </div>
      {free.map((s) => (
        <SlotChip key={s.at.toISOString()} slot={s} onCompose={(x) => onCompose({ at: x.at, channelIds: x.channels.map((c) => c.id) })} />
      ))}
      {!past && (
        <button
          type="button"
          onClick={() => onCompose({ at: slot })}
          // 168 empty slots would swamp Tab order; keyboard users use "New post" or N.
          tabIndex={-1}
          aria-label={t("calendar.newPostOn", { when: formatDate(slot, "EEEE d MMMM 'at' HH:mm") })}
          className={`flex min-h-[20px] flex-1 items-center justify-center gap-1 rounded-[6px] text-[12px] text-faint opacity-0 transition-opacity group-hover:opacity-100 hover:bg-hover hover:text-muted focus-visible:opacity-100 ${filled ? "" : "min-h-[42px]"} ${target.active ? "invisible" : ""}`}
        >
          <Plus size={12} aria-hidden />
          {filled ? "" : formatDate(slot, "HH:mm")}
        </button>
      )}
    </div>
  );
}

/** Props that let a card be dragged to another time, when its post can move. */
function useDraggable(post: Post) {
  const drag = useDrag();
  const movable = canMove(post);
  return {
    dragging: drag.dragging?.id === post.id,
    props: movable
      ? {
          draggable: true,
          onDragStart: (e: DragEvent) => {
            e.dataTransfer.effectAllowed = "move";
            e.dataTransfer.setData("text/plain", post.id);
            drag.start(post);
          },
          onDragEnd: () => drag.end(),
        }
      : {},
  };
}

function PostCard({ post, replies = [], onOpen, compact, roomy }: { post: Post; replies?: Post[]; onOpen: () => void; compact?: boolean; roomy?: boolean }) {
  const { channel } = useStore();
  const drag = useDrag();
  const draggable = useDraggable(post);
  const ch = channel(post.channelId);
  const when = zoned(post.publishAt ?? post.createdAt);
  const thumb = post.media[0];
  const thread = replies.length
    ? t("calendar.cardThread", {
        count: replies.length,
        replies: replies.map((r, i) => t("calendar.cardReply", { number: i + 1, state: r.status === "scheduled" ? t("calendar.replyState.waiting") : t(`calendar.replyState.${r.status}`) })).join(", "),
      })
    : "";
  const repeating = (post.seriesId ? t("calendar.cardRepeating") : "") + (post.relayState ? t("calendar.cardRelay") : "");
  const tags = post.tags?.length ? t("calendar.cardTagged", { tags: post.tags.join(", ") }) : "";
  const time = formatDate(when, "HH:mm");
  const head = ch ? t("calendar.cardLabelChannel", { status: statusLabel(post.status), channel: ch.name, time }) : t("calendar.cardLabel", { status: statusLabel(post.status), time });
  const label = t("calendar.cardText", { label: `${head}${repeating}${tags}${thread}`, text: previewText(post.content) });
  const menu = (
    <PostMenu
      post={post}
      onOpen={onOpen}
      onMove={() => drag.moveTo(post)}
      className={`absolute z-10 opacity-0 transition-opacity group-focus-within/card:opacity-100 group-hover/card:opacity-100 ${compact ? "top-0 end-0" : "top-1 end-1"}`}
    />
  );
  const { landed } = useStore();
  const justLanded = !!landed && landed.ids.includes(post.id) && Date.now() - landed.seq < 4000;
  const wrap = `group/card relative ${justLanded ? "anim-land" : ""} ${draggable.dragging ? "opacity-40" : ""} ${draggable.props.draggable ? "cursor-grab active:cursor-grabbing" : ""}`;

  if (compact) {
    return (
      <div {...draggable.props} className={wrap}>
        <button
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            onOpen();
          }}
          aria-label={label}
          className="flex h-6 w-full items-center gap-1.5 rounded-[6px] px-1.5 text-start text-[12px] hover:bg-hover"
        >
          <StatusDot status={post.status} />
          {ch && <PlatformMark provider={ch.provider} size={12} />}
          <span className="shrink-0 text-muted tabular-nums">{formatDate(when, "HH:mm")}</span>
          {post.seriesId && <Repeat2 size={11} className="shrink-0 text-muted" aria-hidden />}
          {post.relayState && <RadioTower size={11} className="shrink-0 text-muted" aria-hidden />}
          <span dir="auto" className="min-w-0 flex-1 truncate">{previewText(post.content)}</span>
          <ReplyDots replies={replies} />
        </button>
        {menu}
      </div>
    );
  }

  return (
    <div {...draggable.props} className={wrap}>
      <button
        type="button"
        onClick={onOpen}
        aria-label={label}
        className={`flex w-full items-start gap-1.5 rounded-[8px] border bg-surface p-1.5 text-start transition-colors hover:border-line-strong hover:bg-subtle ${post.status === "failed" ? "border-danger-line" : "border-line"} ${post.status === "draft" ? "border-dashed" : ""}`}
      >
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            {ch && <PlatformMark provider={ch.provider} size={13} />}
            <span className="text-[11px] text-muted tabular-nums">{formatDate(when, "HH:mm")}</span>
            {roomy && ch && <span className="min-w-0 truncate text-[11px] text-muted">{ch.name}</span>}
            {post.seriesId && <Repeat2 size={11} className="text-muted" aria-hidden />}
            {post.relayState && <RadioTower size={11} className="text-muted" aria-hidden />}
            <span className="flex-1" />
            <TagDots names={post.tags ?? []} />
            <StatusDot status={post.status} />
          </div>
          <p dir="auto" className={`mt-1 text-[12px] leading-[1.35] ${roomy ? "line-clamp-3" : "truncate"}`}>{previewText(post.content)}</p>
          <ReplyRows replies={replies} />
        </div>
        {thumb && <MediaThumb media={thumb} className={`${roomy ? "h-[52px] w-[52px]" : "h-[34px] w-[34px]"} shrink-0 rounded-[4px] object-cover`} />}
      </button>
      {menu}
    </div>
  );
}


/** One small dot per tag, in the tag's colour. */
function TagDots({ names }: { names: string[] }) {
  const { postsVersion } = useStore();
  const colors = useTagColors(postsVersion);
  if (!names.length) return null;
  return (
    <span className="me-0.5 flex items-center gap-0.5" title={t("calendar.tagsTitle", { tags: names.join(", ") })}>
      {names.slice(0, 3).map((n) => (
        <span key={n} className="h-[5px] w-2.5 rounded-[2px]" style={{ background: colors[n] ?? "#a1a1aa" }} aria-hidden />
      ))}
    </span>
  );
}

let tagColorCache: { version: number; colors: Record<string, string> } | null = null;
let tagColorLoad: Promise<void> | null = null;

/** Tag name to colour, read once per change of the posts. */
function useTagColors(version: number): Record<string, string> {
  const [colors, setColors] = useState<Record<string, string>>(tagColorCache?.colors ?? {});
  useEffect(() => {
    if (tagColorCache?.version === version) {
      setColors(tagColorCache.colors);
      return;
    }
    let live = true;
    tagColorLoad ??= api
      .listTags()
      .then((t) => {
        tagColorCache = { version, colors: Object.fromEntries(t.map((x) => [x.name, x.color])) };
      })
      .catch(() => {})
      .finally(() => {
        tagColorLoad = null;
      });
    void tagColorLoad.then(() => live && tagColorCache && setColors(tagColorCache.colors));
    return () => {
      live = false;
    };
  }, [version]);
  return colors;
}


// ---------------------------------------------------------------- month

function MonthGrid({
  from,
  to,
  month,
  posts,
  replies,
  onCompose,
  onOpenDay,
}: {
  from: Date;
  to: Date;
  month: Date;
  posts: Post[];
  replies: Map<string, Post[]>;
  onCompose: (r: ComposerRequest) => void;
  onOpenDay: (d: Date) => void;
}) {
  const days: Date[] = [];
  for (let d = from; d < to; d = addDays(d, 1)) days.push(d);
  const rows = days.length / 7;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="grid shrink-0 grid-cols-7 border-b border-line">
        {days.slice(0, 7).map((d) => (
          <div key={d.toISOString()} className="border-s border-line px-2.5 py-2 text-[12px] text-muted first:border-s-0">
            {formatDate(d, "EEE")}
          </div>
        ))}
      </div>
      <div className="grid min-h-0 flex-1 grid-cols-7" style={{ gridTemplateRows: `repeat(${rows}, minmax(0, 1fr))` }}>
        {days.map((d) => (
          <DayCell
            key={d.toISOString()}
            day={d}
            month={month}
            posts={posts.filter((p) => isSameDay(zoned(p.publishAt ?? p.createdAt), d))}
            replies={replies}
            onCompose={onCompose}
            onOpenDay={onOpenDay}
          />
        ))}
      </div>
    </div>
  );
}

function DayCell({
  day: d,
  month,
  posts: list,
  replies,
  onCompose,
  onOpenDay,
}: {
  day: Date;
  month: Date;
  posts: Post[];
  replies: Map<string, Post[]>;
  onCompose: (r: ComposerRequest) => void;
  onOpenDay: (d: Date) => void;
}) {
  const MAX = 3;
  const target = useDropTarget(d, null);
  const past = startOfDay(d) < startOfDay(nowZoned());
  const slot = isTodayZoned(d) ? defaultPostTime() : setHours(startOfDay(d), 9);
  return (
    <div
      {...target.props}
      className={`group flex min-h-0 flex-col gap-0.5 overflow-hidden border-b border-s border-line p-1 transition-colors [&:nth-child(7n+1)]:border-s-0 ${isSameMonth(d, month) ? "" : "bg-subtle"} ${target.over ? "bg-drop outline-1 -outline-offset-1 outline-st-scheduled outline-dashed" : ""}`}
    >
      <div className="flex items-center justify-between px-1">
        <button
          type="button"
          onClick={() => onOpenDay(d)}
          aria-label={t("calendar.showDay", { day: formatDate(d, "EEEE d MMMM") })}
          className={`flex h-6 min-w-6 items-center justify-center rounded-full px-1 text-[12px] font-medium ${isTodayZoned(d) ? "bg-accent text-on-accent" : isSameMonth(d, month) ? "text-ink hover:bg-hover" : "text-faint hover:bg-hover"}`}
        >
          {formatDate(d, "d")}
        </button>
        {!past && (
          <IconButton label={t("calendar.newPostOn", { when: formatDate(d, "EEEE d MMMM") })} onClick={() => onCompose({ at: slot })} className="h-6 w-6 opacity-0 group-hover:opacity-100 focus-visible:opacity-100">
            <Plus size={13} />
          </IconButton>
        )}
      </div>
      {list.slice(0, MAX).map((p) => (
        <PostCard key={p.id} post={p} replies={replies.get(p.id)} compact onOpen={() => onCompose({ postId: p.id })} />
      ))}
      {list.length > MAX && (
        <button type="button" onClick={() => onOpenDay(d)} className="self-start rounded-[4px] px-1.5 text-[12px] text-muted hover:bg-hover hover:text-ink">
          {t("calendar.moreInDay", { count: list.length - MAX })}
        </button>
      )}
    </div>
  );
}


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
