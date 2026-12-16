// The Weeks view: two weeks, one row each, a tall cover a day. A day with
// several posts is a deck: pointing at a time under it brings that post's
// cover to the top. Covers drag to another day and keep their time.

import { useState } from "react";
import { addDays, addWeeks, isSameDay, isSameMonth, startOfDay, startOfWeek } from "date-fns";
import { Plus } from "lucide-react";
import { TimeLine } from "../../components/Cover";
import { Deck } from "./Deck";
import { PlatformMark } from "../../lib/platforms";
import { dayDeck, startTimeFor, type CoverGroup } from "../../lib/coverGroups";
import type { FreeSlot } from "../../components/ChannelOrg";
import { defaultPostTime, isTodayZoned, nowZoned } from "../../lib/zone";
import type { ComposerRequest } from "../Calendar";
import { countsOf, onDay, useDropTarget } from "./shared";
import { t } from "../../i18n";
import { formatDate } from "../../i18n/format";

const WEEK = { weekStartsOn: 1 as const };
/** Time lines under a day's deck before "+N more". */
const LINES = 3;

export function WeeksView({
  from,
  groups,
  slots,
  loading,
  onCompose,
  onOpenDay,
}: {
  from: Date;
  groups: CoverGroup[];
  slots: FreeSlot[];
  loading: boolean;
  onCompose: (r: ComposerRequest) => void;
  onOpenDay: (d: Date) => void;
}) {
  const thisWeek = startOfWeek(nowZoned(), WEEK);
  return (
    <div className={`min-h-0 flex-1 overflow-y-auto px-6 pt-5 pb-8 transition-opacity ${loading ? "opacity-60" : ""}`}>
      {[0, 1].map((w) => {
        const start = addDays(from, 7 * w);
        const days = Array.from({ length: 7 }, (_, i) => addDays(start, i));
        const weekGroups = groups.filter((g) => days.some((d) => onDay([g], d).length));
        const rel = isSameDay(start, thisWeek)
          ? t("calendar.thisWeek")
          : isSameDay(start, addWeeks(thisWeek, 1))
            ? t("calendar.nextWeekRow")
            : isSameDay(start, addWeeks(thisWeek, -1))
              ? t("calendar.lastWeekRow")
              : null;
        const span = t("calendar.weekSpan", {
          from: formatDate(start, isSameMonth(start, days[6]) ? "d" : "d MMM"),
          to: formatDate(days[6], "d MMM"),
        });
        return (
          <section key={w} aria-label={rel ?? span} className={w ? "mt-10" : ""}>
            <div className="mb-3 flex items-baseline gap-2">
              <h2 className="text-[17px] font-medium tracking-[-0.01em]">{rel ?? span}</h2>
              {rel && <span className="text-[12px] text-faint tabular-nums">{span}</span>}
              <span className="ms-auto text-[12px] text-muted tabular-nums">{countsOf(weekGroups)}</span>
            </div>
            <div className="grid grid-cols-7 gap-4">
              {days.map((d) => (
                <DayColumn
                  key={d.toISOString()}
                  day={d}
                  groups={onDay(weekGroups, d)}
                  slot={slots.find((s) => isSameDay(s.at, d) && s.at.getHours() >= 7 && s.at.getHours() < 22)}
                  onCompose={onCompose}
                  onOpenDay={onOpenDay}
                />
              ))}
            </div>
          </section>
        );
      })}
    </div>
  );
}

/** A day's label: "Mon 14", today as a dark pill, "1 Jan" on the first of a month. */
export function DayLabel({ day, onOpen }: { day: Date; onOpen: () => void }) {
  const today = isTodayZoned(day);
  const num = formatDate(day, day.getDate() === 1 ? "d MMM" : "d");
  return (
    <button
      type="button"
      onClick={onOpen}
      aria-label={t("calendar.showDay", { day: formatDate(day, "EEEE d MMMM") })}
      className={`mb-2 inline-flex h-6 items-center gap-1 self-start rounded-full px-2 -ms-2 text-[13px] whitespace-nowrap transition-colors ${today ? "bg-ink font-medium text-on-ink ms-0" : "hover:bg-hover"}`}
    >
      <span className={today ? "" : "font-medium"}>{formatDate(day, "EEE")}</span>
      <span className={`tabular-nums ${today ? "" : "text-muted"}`}>{num}</span>
    </button>
  );
}

function DayColumn({
  day,
  groups,
  slot,
  onCompose,
  onOpenDay,
}: {
  day: Date;
  groups: CoverGroup[];
  slot?: FreeSlot;
  onCompose: (r: ComposerRequest) => void;
  onOpenDay: (d: Date) => void;
}) {
  const target = useDropTarget(day, null);
  const [top, setTop] = useState(0);
  const { shown, more } = dayDeck(groups, LINES);
  const front = Math.min(top, groups.length - 1);
  const past = startOfDay(day) < startOfDay(nowZoned());
  return (
    <div
      {...target.props}
      className={`flex min-w-0 flex-col rounded-[12px] transition-colors ${target.over ? "bg-drop outline-1 outline-offset-4 outline-st-scheduled outline-dashed" : ""}`}
    >
      <DayLabel day={day} onOpen={() => onOpenDay(day)} />
      {groups.length ? (
        <>
          <Deck groups={groups} front={front} onCompose={onCompose} />
          <div className="@container/times mt-2.5 flex flex-col gap-0.5">
            {shown.map((g, i) => (
              <TimeLine
                key={g.key}
                group={g}
                showPosted
                active={groups.length > 1 && i === front}
                onFocus={() => setTop(i)}
                onOpen={() => onCompose({ postId: g.lead.id })}
              />
            ))}
            {more > 0 && (
              <button type="button" onClick={() => onOpenDay(day)} className="-mx-1.5 h-[26px] self-start rounded-[6px] px-1.5 text-[12px] text-muted hover:bg-hover hover:text-ink">
                {t("cover.moreInDay", { count: more })}
              </button>
            )}
          </div>
        </>
      ) : past ? (
        <div className="aspect-[9/16] w-full" aria-hidden />
      ) : (
        <OpenSlot day={day} slot={slot} onCompose={onCompose} />
      )}
    </div>
  );
}

/** An empty day still to come: the first free time slot of the shown channels, or a new post at 9:00. */
function OpenSlot({ day, slot, onCompose }: { day: Date; slot?: FreeSlot; onCompose: (r: ComposerRequest) => void }) {
  const at = slot?.at ?? startTimeFor(day, nowZoned(), defaultPostTime());
  return (
    <button
      type="button"
      onClick={() => onCompose(slot ? { at, channelIds: slot.channels.map((c) => c.id) } : { at })}
      aria-label={t("calendar.newPostOn", { when: formatDate(at, "EEEE d MMMM 'at' HH:mm") })}
      className="flex aspect-[9/16] w-full flex-col items-center justify-center gap-1.5 rounded-[10px] border border-dashed border-line-strong text-[12px] text-faint transition-colors hover:border-ink hover:text-ink"
    >
      <span className="mb-1 grid h-7 w-7 place-items-center rounded-full shadow-control">
        <Plus size={14} aria-hidden />
      </span>
      {slot ? (
        <>
          <span>{t("calendar.openSlot")}</span>
          <span className="tabular-nums">{formatDate(at, "HH:mm")}</span>
          <span className="flex max-w-full items-center gap-1 px-2">
            {slot.channels[0] && <PlatformMark provider={slot.channels[0].provider} size={12} />}
            <span className="truncate">{slot.channels[0]?.name}</span>
          </span>
        </>
      ) : (
        <span>{t("calendar.newPost")}</span>
      )}
    </button>
  );
}
