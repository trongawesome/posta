// The Day view: the day in time order on the left (posts, the free time
// slots of the shown channels, and a line for now), the chosen post large on
// the right with what can be done next.

import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Plus } from "lucide-react";
import { Cover, PlatformStack, groupTime } from "../../components/Cover";
import { PostPreview } from "../../components/PostPreview";
import { Button, StatusDot, statusLabel } from "../../components/ui";
import type { FreeSlot } from "../../components/ChannelOrg";
import { PlatformMark } from "../../lib/platforms";
import { previewText } from "../../lib/text";
import type { Post } from "../../lib/types";
import type { CoverGroup } from "../../lib/coverGroups";
import { isTodayZoned, nowZoned, zoned } from "../../lib/zone";
import type { ComposerRequest } from "../Calendar";
import { countsOf } from "./shared";
import { t } from "../../i18n";
import { formatDate } from "../../i18n/format";

type Item = { kind: "post"; group: CoverGroup; at: number } | { kind: "slot"; slot: FreeSlot; at: number };

/** The post to show first: the next one still to come, or the day's last. */
export function firstPick(groups: CoverGroup[], now: number): string | null {
  return (groups.find((g) => zoned(g.at).getTime() >= now) ?? groups[groups.length - 1])?.key ?? null;
}

/** Keeps a chosen cover by its key across reloads; falls back to `firstPick`. */
export function usePick(groups: CoverGroup[]) {
  const [key, setKey] = useState<string | null>(null);
  const picked = groups.find((g) => g.key === key) ?? groups.find((g) => g.key === firstPick(groups, nowZoned().getTime())) ?? null;
  return [picked, (g: CoverGroup) => setKey(g.key)] as const;
}

/** Up and down arrows move the choice through `groups`. */
export function arrowKeys(groups: CoverGroup[], picked: CoverGroup | null, pick: (g: CoverGroup) => void) {
  return (e: KeyboardEvent) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const i = picked ? groups.indexOf(picked) : -1;
    const next = groups[Math.max(0, Math.min(groups.length - 1, i + (e.key === "ArrowDown" ? 1 : -1)))];
    if (next) {
      pick(next);
      document.querySelector<HTMLElement>(`[data-cover="${CSS.escape(next.key)}"]`)?.focus();
    }
  };
}

export function DayView({
  day,
  groups,
  slots,
  replies,
  loading,
  onCompose,
  onMove,
}: {
  day: Date;
  groups: CoverGroup[];
  slots: FreeSlot[];
  replies: Map<string, Post[]>;
  loading: boolean;
  onCompose: (r: ComposerRequest) => void;
  onMove: (g: CoverGroup) => void;
}) {
  const [picked, pick] = usePick(groups);
  const now = nowZoned().getTime();
  const today = isTodayZoned(day);
  const items = useMemo<Item[]>(
    () =>
      [
        ...groups.map((g) => ({ kind: "post" as const, group: g, at: zoned(g.at).getTime() })),
        // A suggestion at 2 in the morning helps no one (Postiz's default slots include one).
        ...slots.filter((s) => s.at.getHours() >= 7 && s.at.getHours() < 22).map((s) => ({ kind: "slot" as const, slot: s, at: s.at.getTime() })),
      ].sort((a, b) => a.at - b.at),
    [groups, slots],
  );
  const nowAt = today ? items.findIndex((x) => x.at >= now) : -2;
  const listRef = useRef<HTMLDivElement>(null);

  // Bring the chosen row into view when the day opens.
  useEffect(() => {
    if (picked) listRef.current?.querySelector(`[data-cover="${CSS.escape(picked.key)}"]`)?.scrollIntoView({ block: "nearest" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [day.getTime(), loading]);

  const nowLine = (
    <div key="now" className="flex items-center gap-3 px-3 py-2 text-[12px] text-danger-ink">
      <span className="shrink-0 tabular-nums">{t("calendar.nowAt", { time: formatDate(nowZoned(), "HH:mm") })}</span>
      <span className="h-px flex-1 bg-st-failed" />
    </div>
  );

  return (
    <div className="flex min-h-0 flex-1">
      <div ref={listRef} className={`flex w-[400px] shrink-0 flex-col overflow-y-auto border-e border-line px-3 pt-5 pb-8 transition-opacity ${loading ? "opacity-60" : ""}`}>
        <div className="mb-3 px-3">
          <h2 className="text-[17px] font-medium tracking-[-0.01em]">{formatDate(day, "EEEE d MMMM")}</h2>
          <p className="text-[12px] text-muted tabular-nums">{countsOf(groups)}</p>
        </div>
        {items.length === 0 && (
          <div className="flex flex-col items-start gap-3 px-3 py-6 text-muted">
            {t("calendar.dayEmpty")}
            <Button size="sm" onClick={() => onCompose({ at: new Date(day.getFullYear(), day.getMonth(), day.getDate(), 9) })}>
              <Plus size={13} aria-hidden />
              {t("calendar.newPost")}
            </Button>
          </div>
        )}
        <div role="listbox" aria-label={formatDate(day, "EEEE d MMMM")} onKeyDown={arrowKeys(groups, picked, pick)} className="flex flex-col gap-1">
          {items.map((x, i) => [
            i === nowAt && nowLine,
            x.kind === "post" ? (
              <GroupRow key={x.group.key} group={x.group} time={groupTime(x.group)} selected={picked?.key === x.group.key} onSelect={() => pick(x.group)} />
            ) : (
              <SlotRow key={`slot-${x.at}`} slot={x.slot} onCompose={onCompose} />
            ),
          ])}
          {today && nowAt === -1 && items.length > 0 && nowLine}
        </div>
      </div>
      <PostPreview group={picked} replies={picked ? (replies.get(picked.lead.id)?.length ?? 0) : 0} onCompose={onCompose} onMove={onMove} />
    </div>
  );
}

/** A post in the Day and List views: time, a small cover, its first words, status and platforms. */
export function GroupRow({ group, time, selected, onSelect }: { group: CoverGroup; time: string; selected: boolean; onSelect: () => void }) {
  return (
    <button
      type="button"
      role="option"
      aria-selected={selected}
      data-cover={group.key}
      tabIndex={selected ? 0 : -1}
      onClick={onSelect}
      onFocus={onSelect}
      className={`flex w-full items-start gap-3 rounded-[10px] p-2 text-start transition-colors ${selected ? "bg-selected" : "hover:bg-hover"}`}
    >
      <span className="w-11 shrink-0 pt-0.5 tabular-nums">{time}</span>
      <span className="h-[71px] w-10 shrink-0">
        <Cover group={group} ratio="fill" badges={false} className="rounded-[6px]" />
      </span>
      <span className="flex min-w-0 flex-1 flex-col gap-1.5 pt-0.5">
        <span dir="auto" className="line-clamp-2">
          {previewText(group.lead.content) || t("postList.emptyPost")}
        </span>
        <span className="flex items-center gap-1.5 text-[12px] text-muted">
          <StatusDot status={group.status} />
          {statusLabel(group.status)}
          <span className="ms-1.5">
            <PlatformStack posts={group.posts} size={12} />
          </span>
        </span>
      </span>
    </button>
  );
}

function SlotRow({ slot, onCompose }: { slot: FreeSlot; onCompose: (r: ComposerRequest) => void }) {
  const ch = slot.channels[0];
  return (
    <button
      type="button"
      onClick={() => onCompose({ at: slot.at, channelIds: slot.channels.map((c) => c.id) })}
      aria-label={t("calendar.newPostOn", { when: formatDate(slot.at, "EEEE d MMMM 'at' HH:mm") })}
      className="group/slot flex w-full items-center gap-3 rounded-[10px] p-2 text-start text-muted transition-colors hover:bg-hover hover:text-ink"
    >
      <span className="w-11 shrink-0 tabular-nums">{formatDate(slot.at, "HH:mm")}</span>
      <span className="grid h-[71px] w-10 shrink-0 place-items-center rounded-[6px] border border-dashed border-line-strong group-hover/slot:border-ink">
        <Plus size={14} aria-hidden />
      </span>
      <span className="flex min-w-0 flex-col gap-1">
        <span>{t("calendar.openSlot")}</span>
        {ch && (
          <span className="flex items-center gap-1.5 text-[12px] text-faint">
            <PlatformMark provider={ch.provider} size={12} />
            <span className="truncate">{t("calendar.usuallyPosts", { channel: ch.name })}</span>
          </span>
        )}
      </span>
    </button>
  );
}
