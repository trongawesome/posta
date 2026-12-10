import { ReplyDots, ReplyRows, repliesByRoot, threadStatusLabel } from "../components/ThreadStatus";
import { useEffect, useMemo, useRef, useState } from "react";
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
  subMonths,
  subWeeks,
} from "date-fns";
import { Check, ChevronDown, ChevronLeft, ChevronRight, Plus, Repeat2, Tag as TagIcon } from "lucide-react";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import type { Channel, Post, PostStatus, Tag } from "../lib/types";
import { SlotChip, type FreeSlot } from "../components/ChannelOrg";
import { PlatformMark } from "../lib/platforms";
import { Button, ErrorNote, IconButton, MediaThumb, STATUS_LABEL, Segmented, StatusDot, useToast } from "../components/ui";
import { previewText } from "../lib/text";
import { isTodayZoned, nowZoned, unzoned, useZoneVersion, zoned } from "../lib/zone";

type View = "week" | "month";
const WEEK = { weekStartsOn: 1 as const };
const HOURS = Array.from({ length: 24 }, (_, i) => i);

export interface ComposerRequest {
  postId?: string;
  at?: Date;
  /** Start a new post from this saved set. */
  setId?: string;
  /** Channels to start with (a time slot's channels). */
  channelIds?: string[];
}

export function Calendar({ channelFilter, onCompose }: { channelFilter: string | null; onCompose: (r: ComposerRequest) => void }) {
  const { postsVersion, channel, channels, inGroup, status: schedStatus } = useStore();
  const [view, setView] = useState<View>("week");
  const [cursor, setCursor] = useState(() => nowZoned());
  const zoneVersion = useZoneVersion();
  const [statusFilter, setStatusFilter] = useState<PostStatus | null>(null);
  const [tagFilter, setTagFilter] = useState<string | null>(null);
  const [posts, setPosts] = useState<Post[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [reload, setReload] = useState(0);

  const range = useMemo(() => {
    if (view === "week") {
      const from = startOfWeek(cursor, WEEK);
      return { from, to: addDays(from, 7) };
    }
    const from = startOfWeek(startOfMonth(cursor), WEEK);
    return { from, to: startOfDay(addDays(endOfWeek(endOfMonth(cursor), WEEK), 1)) };
  }, [view, cursor]);

  useEffect(() => {
    let live = true;
    setError(null);
    api
      .listPosts(unzoned(range.from), unzoned(range.to), statusFilter, tagFilter)
      .then((p) => live && setPosts(p))
      .catch((e: Error) => live && setError(e.message));
    return () => {
      live = false;
    };
  }, [range, statusFilter, tagFilter, postsVersion, reload, zoneVersion]);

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
    if (view !== "week" || statusFilter || !posts) return [];
    const shown = (channels ?? []).filter((c) => !c.disabled && inGroup(c) && (!channelFilter || c.id === channelFilter));
    return timeSlotsBetween(shown, posts, range.from, range.to, nowZoned());
  }, [view, statusFilter, posts, channels, inGroup, channelFilter, range]);
  // Each thread's replies, so a card can show them with their own status.
  const replies = useMemo(() => repliesByRoot(posts ?? []), [posts]);

  const title =
    view === "week"
      ? isSameMonth(range.from, addDays(range.from, 6))
        ? format(range.from, "MMMM yyyy")
        : `${format(range.from, "MMM")} – ${format(addDays(range.from, 6), "MMM yyyy")}`
      : format(cursor, "MMMM yyyy");

  const step = (dir: 1 | -1) =>
    setCursor((c) => (view === "week" ? (dir > 0 ? addWeeks(c, 1) : subWeeks(c, 1)) : dir > 0 ? addMonths(c, 1) : subMonths(c, 1)));

  const filtered = channelFilter ? channel(channelFilter) : undefined;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <header className="flex h-14 shrink-0 items-center gap-3 border-b border-line px-6">
        <h1 className="min-w-[150px] text-[15px] font-medium">{title}</h1>
        <div className="flex items-center gap-1">
          <Button size="sm" onClick={() => setCursor(nowZoned())}>
            Today
          </Button>
          <IconButton label={view === "week" ? "Previous week" : "Previous month"} onClick={() => step(-1)}>
            <ChevronLeft size={16} />
          </IconButton>
          <IconButton label={view === "week" ? "Next week" : "Next month"} onClick={() => step(1)}>
            <ChevronRight size={16} />
          </IconButton>
        </div>
        {filtered && <span className="truncate text-muted">Showing {filtered.name} only</span>}
        <div className="flex-1" />
        <TagFilter value={tagFilter} onChange={setTagFilter} />
        <StatusFilter value={statusFilter} onChange={setStatusFilter} />
        <Segmented
          label="Calendar view"
          value={view}
          onChange={setView}
          options={[
            { value: "week", label: "Week" },
            { value: "month", label: "Month" },
          ]}
        />
        <Button variant="primary" onClick={() => onCompose({})}>
          <Plus size={14} aria-hidden />
          New post
        </Button>
      </header>

      {(schedStatus?.lateCount ?? 0) > 0 && <LateNotice />}
      {error && (
        <div className="px-6 pt-4">
          <ErrorNote message={`Couldn’t load posts. ${error}`} onRetry={() => setReload((r) => r + 1)} />
        </div>
      )}

      {view === "week" ? (
        <WeekGrid from={range.from} posts={visible} replies={replies} slots={freeSlots} loading={posts === null} onCompose={onCompose} />
      ) : (
        <MonthGrid from={range.from} to={range.to} month={cursor} posts={visible} replies={replies} onCompose={onCompose} />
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
    <div ref={ref} className="relative">
      <Button size="sm" onClick={() => setOpen((o) => !o)} aria-haspopup="menu" aria-expanded={open} className="h-8">
        {value && <StatusDot status={value} />}
        {value ? STATUS_LABEL[value] : "All statuses"}
        <ChevronDown size={14} className="text-muted" aria-hidden />
      </Button>
      {open && (
        <div role="menu" aria-label="Filter by status" className="anim-pop absolute right-0 z-30 mt-1 w-48 rounded-[8px] border border-line bg-surface p-1 shadow-[0_12px_32px_-8px_rgba(0,0,0,0.18)]">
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
              className="flex h-8 w-full items-center gap-2 rounded-[5px] px-2 text-left hover:bg-hover focus:bg-hover focus:outline-none"
            >
              {o ? <StatusDot status={o} /> : <span className="w-[7px]" />}
              <span className="flex-1">{o ? STATUS_LABEL[o] : "All statuses"}</span>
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
    <div ref={ref} className="relative">
      <Button size="sm" onClick={() => setOpen((o) => !o)} aria-haspopup="menu" aria-expanded={open} className="h-8">
        {current ? <span className="h-2 w-2 rounded-full" style={{ background: current.color }} aria-hidden /> : <TagIcon size={13} className="text-muted" aria-hidden />}
        {value ?? "All tags"}
        <ChevronDown size={14} className="text-muted" aria-hidden />
      </Button>
      {open && (
        <div role="menu" aria-label="Filter by tag" className="anim-pop absolute right-0 z-30 mt-1 max-h-80 w-52 overflow-y-auto rounded-[8px] border border-line bg-surface p-1 shadow-[0_12px_32px_-8px_rgba(0,0,0,0.18)]">
          {[null, ...tags].map((t) => (
            <button
              key={t?.id ?? "all"}
              type="button"
              role="menuitemradio"
              aria-checked={value === (t?.name ?? null)}
              autoFocus={value === (t?.name ?? null)}
              onClick={() => {
                onChange(t?.name ?? null);
                setOpen(false);
              }}
              className="flex h-8 w-full items-center gap-2 rounded-[5px] px-2 text-left hover:bg-hover focus:bg-hover focus:outline-none"
            >
              {t ? <span className="h-2 w-2 shrink-0 rounded-full" style={{ background: t.color }} aria-hidden /> : <span className="w-2" />}
              <span className="min-w-0 flex-1 truncate">{t ? t.name : "All tags"}</span>
              {t && <span className="text-[11px] text-faint tabular-nums">{t.posts}</span>}
              {value === (t?.name ?? null) && <Check size={14} aria-hidden />}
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
    api.latePosts().then(setLate).catch((e: Error) => setError(e.message));
  }, [postsVersion]);

  if (!late.length && !error) return null;

  const resolve = async (p: Post, action: "send" | "skip") => {
    setBusy(p.id + action);
    try {
      await api.resolveLate(p.id, action);
      toast(action === "send" ? "Sent" : "Moved to drafts");
      postsChanged();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(null);
    }
  };

  return (
    <section aria-label="Late posts" className="mx-6 mt-4 rounded-[8px] border border-line">
      <div className="flex items-center gap-2 border-b border-line px-4 py-2.5">
        <StatusDot status="needs_review" />
        <p className="font-medium">
          {late.length === 1 ? "1 post was due while Posta wasn’t running" : `${late.length} posts were due while Posta wasn’t running`}
        </p>
        <p className="text-muted">Send it now, or skip it and keep it as a draft.</p>
      </div>
      {error && <p className="px-4 py-2 text-st-failed">{error}</p>}
      <ul>
        {late.map((p) => {
          const ch = channel(p.channelId);
          return (
            <li key={p.id} className="flex items-center gap-3 px-4 py-2">
              {ch && <PlatformMark provider={ch.provider} size={16} />}
              <span className="shrink-0 text-muted">Due {p.publishAt && format(zoned(p.publishAt), "EEE HH:mm")}</span>
              <span className="min-w-0 flex-1 truncate">{previewText(p.content)}</span>
              <Button size="sm" variant="primary" busy={busy === p.id + "send"} onClick={() => resolve(p, "send")}>
                Send now
              </Button>
              <Button size="sm" variant="ghost" busy={busy === p.id + "skip"} onClick={() => resolve(p, "skip")}>
                Skip
              </Button>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

// ---------------------------------------------------------------- week

function WeekGrid({
  from,
  posts,
  replies,
  slots,
  loading,
  onCompose,
}: {
  from: Date;
  posts: Post[];
  replies: Map<string, Post[]>;
  slots: FreeSlot[];
  loading: boolean;
  onCompose: (r: ComposerRequest) => void;
}) {
  const days = Array.from({ length: 7 }, (_, i) => addDays(from, i));
  const scrollRef = useRef<HTMLDivElement>(null);
  const nowHour = startOfHour(nowZoned());

  useEffect(() => {
    // Start the view at 7:00, where the working day begins.
    const el = scrollRef.current?.querySelector<HTMLElement>('[data-hour="7"]');
    if (el && scrollRef.current) scrollRef.current.scrollTop = el.offsetTop - 8;
  }, []);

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

  const cols = "grid-cols-[56px_repeat(7,minmax(0,1fr))]";

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className={`grid ${cols} shrink-0 overflow-hidden border-b border-line [scrollbar-gutter:stable]`}>
        <div />
        {days.map((d) => (
          <div key={d.toISOString()} className="flex items-center gap-1.5 border-l border-line px-2.5 py-2">
            <span className="text-[12px] text-muted">{format(d, "EEE")}</span>
            <span
              className={`flex h-6 min-w-6 items-center justify-center rounded-full px-1 text-[13px] font-medium ${isTodayZoned(d) ? "bg-ink text-on-ink" : "text-ink"}`}
              aria-current={isTodayZoned(d) ? "date" : undefined}
            >
              {format(d, "d")}
            </span>
          </div>
        ))}
      </div>

      <div ref={scrollRef} className="scroll-quiet relative min-h-0 flex-1 overflow-y-auto [scrollbar-gutter:stable]" aria-busy={loading}>
        {HOURS.map((h) => (
          <div key={h} data-hour={h} className={`grid ${cols} border-b border-line`}>
            <div className="pt-1.5 pr-2 text-right text-[11px] text-faint">{format(setHours(startOfDay(from), h), "HH:mm")}</div>
            {days.map((d) => {
              const slot = setHours(startOfDay(d), h);
              const cell = byCell.get(`${format(d, "yyyy-MM-dd")}:${h}`) ?? [];
              const free = slotsByCell.get(`${format(d, "yyyy-MM-dd")}:${h}`) ?? [];
              const past = slot < nowHour;
              return (
                <div
                  key={d.toISOString()}
                  className={`group relative flex min-h-[52px] flex-col gap-1 border-l border-line p-1 ${past ? "bg-subtle" : ""}`}
                >
                  {cell.map((p) => (
                    <PostCard key={p.id} post={p} replies={replies.get(p.id)} onOpen={() => onCompose({ postId: p.id })} />
                  ))}
                  {free.map((s) => (
                    <SlotChip key={s.at.toISOString()} slot={s} onCompose={(x) => onCompose({ at: x.at, channelIds: x.channels.map((c) => c.id) })} />
                  ))}
                  {!past && (
                    <button
                      type="button"
                      onClick={() => onCompose({ at: slot })}
                      // 168 empty slots would swamp Tab order; keyboard users use "New post" or N.
                      tabIndex={-1}
                      aria-label={`New post on ${format(slot, "EEEE d MMMM 'at' HH:mm")}`}
                      className={`flex min-h-[20px] flex-1 items-center justify-center gap-1 rounded-[5px] text-[12px] text-faint opacity-0 transition-opacity group-hover:opacity-100 hover:bg-hover hover:text-muted focus-visible:opacity-100 ${cell.length || free.length ? "" : "min-h-[42px]"}`}
                    >
                      <Plus size={12} aria-hidden />
                      {cell.length || free.length ? "" : format(slot, "HH:mm")}
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        ))}
      </div>
    </div>
  );
}

function PostCard({ post, replies = [], onOpen, compact }: { post: Post; replies?: Post[]; onOpen: () => void; compact?: boolean }) {
  const { channel } = useStore();
  const ch = channel(post.channelId);
  const when = zoned(post.publishAt ?? post.createdAt);
  const thumb = post.media[0];
  const thread = replies.length ? `, with ${replies.length} ${replies.length === 1 ? "reply" : "replies"}: ${replies.map((r, i) => `reply ${i + 1} ${threadStatusLabel(r.status, true).toLowerCase()}`).join(", ")}` : "";
  const repeating = post.seriesId ? ", repeating" : "";
  const tags = post.tags?.length ? `, tagged ${post.tags.join(", ")}` : "";
  const label = `${STATUS_LABEL[post.status]} post${ch ? ` for ${ch.name}` : ""} at ${format(when, "HH:mm")}${repeating}${tags}${thread}: ${previewText(post.content)}`;

  if (compact) {
    return (
      <button
        type="button"
        onClick={(e) => {
          e.stopPropagation();
          onOpen();
        }}
        aria-label={label}
        className="flex h-6 w-full items-center gap-1.5 rounded-[5px] px-1.5 text-left text-[12px] hover:bg-hover"
      >
        <StatusDot status={post.status} />
        {ch && <PlatformMark provider={ch.provider} size={12} />}
        <span className="shrink-0 text-muted tabular-nums">{format(when, "HH:mm")}</span>
        {post.seriesId && <Repeat2 size={11} className="shrink-0 text-muted" aria-hidden />}
        <span className="min-w-0 flex-1 truncate">{previewText(post.content)}</span>
        <ReplyDots replies={replies} />
      </button>
    );
  }

  return (
    <button
      type="button"
      onClick={onOpen}
      aria-label={label}
      className={`flex w-full items-start gap-1.5 rounded-[6px] border bg-surface p-1.5 text-left transition-colors hover:border-line-strong hover:bg-subtle ${post.status === "failed" ? "border-danger-line" : "border-line"} ${post.status === "draft" ? "border-dashed" : ""}`}
    >
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-1.5">
          {ch && <PlatformMark provider={ch.provider} size={13} />}
          <span className="text-[11px] text-muted tabular-nums">{format(when, "HH:mm")}</span>
          {post.seriesId && <Repeat2 size={11} className="text-muted" aria-hidden />}
          <span className="flex-1" />
          <TagDots names={post.tags ?? []} />
          <StatusDot status={post.status} />
        </div>
        <p className="mt-1 truncate text-[12px] leading-[1.35]">{previewText(post.content)}</p>
        <ReplyRows replies={replies} />
      </div>
      {thumb && <MediaThumb media={thumb} className="h-[34px] w-[34px] shrink-0 rounded-[4px] object-cover" />}
    </button>
  );
}

/** One small dot per tag, in the tag's colour. */
function TagDots({ names }: { names: string[] }) {
  const { postsVersion } = useStore();
  const colors = useTagColors(postsVersion);
  if (!names.length) return null;
  return (
    <span className="mr-0.5 flex items-center gap-0.5" title={`Tags: ${names.join(", ")}`}>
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
}: {
  from: Date;
  to: Date;
  month: Date;
  posts: Post[];
  replies: Map<string, Post[]>;
  onCompose: (r: ComposerRequest) => void;
}) {
  const days: Date[] = [];
  for (let d = from; d < to; d = addDays(d, 1)) days.push(d);
  const rows = days.length / 7;
  const MAX = 3;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="grid shrink-0 grid-cols-7 border-b border-line">
        {days.slice(0, 7).map((d) => (
          <div key={d.toISOString()} className="border-l border-line px-2.5 py-2 text-[12px] text-muted first:border-l-0">
            {format(d, "EEE")}
          </div>
        ))}
      </div>
      <div className="grid min-h-0 flex-1 grid-cols-7" style={{ gridTemplateRows: `repeat(${rows}, minmax(0, 1fr))` }}>
        {days.map((d) => {
          const list = posts.filter((p) => isSameDay(zoned(p.publishAt ?? p.createdAt), d));
          const past = startOfDay(d) < startOfDay(nowZoned());
          const slot = isTodayZoned(d) ? addDays(startOfHour(nowZoned()), 0) : setHours(startOfDay(d), 9);
          if (isTodayZoned(d)) slot.setHours(slot.getHours() + 1);
          return (
            <div
              key={d.toISOString()}
              className={`group flex min-h-0 flex-col gap-0.5 overflow-hidden border-b border-l border-line p-1 [&:nth-child(7n+1)]:border-l-0 ${isSameMonth(d, month) ? "" : "bg-subtle"}`}
            >
              <div className="flex items-center justify-between px-1">
                <span
                  className={`flex h-6 min-w-6 items-center justify-center rounded-full px-1 text-[12px] font-medium ${isTodayZoned(d) ? "bg-ink text-on-ink" : isSameMonth(d, month) ? "text-ink" : "text-faint"}`}
                >
                  {format(d, "d")}
                </span>
                {!past && (
                  <IconButton label={`New post on ${format(d, "EEEE d MMMM")}`} onClick={() => onCompose({ at: slot })} className="h-6 w-6 opacity-0 group-hover:opacity-100 focus-visible:opacity-100">
                    <Plus size={13} />
                  </IconButton>
                )}
              </div>
              {list.slice(0, MAX).map((p) => (
                <PostCard key={p.id} post={p} replies={replies.get(p.id)} compact onOpen={() => onCompose({ postId: p.id })} />
              ))}
              {list.length > MAX && <span className="px-1.5 text-[12px] text-muted">{list.length - MAX} more</span>}
            </div>
          );
        })}
      </div>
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
