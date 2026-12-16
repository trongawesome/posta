// The Month view: the usual month grid, each day with posts a 3:4 deck of
// covers and up to two time lines. Covers drag to another day and keep their time.

import { useState } from "react";
import { addDays, isSameMonth, startOfDay } from "date-fns";
import { Plus } from "lucide-react";
import { TimeLine } from "../../components/Cover";
import { IconButton } from "../../components/ui";
import { dayDeck, type CoverGroup } from "../../lib/coverGroups";
import { defaultPostTime, isTodayZoned, nowZoned } from "../../lib/zone";
import type { ComposerRequest } from "../Calendar";
import { Deck } from "./Deck";
import { onDay, useDropTarget } from "./shared";
import { t } from "../../i18n";
import { formatDate } from "../../i18n/format";

/** Time lines under a day's deck before "+N more". */
const LINES = 2;

export function MonthView({
  from,
  to,
  month,
  groups,
  loading,
  onCompose,
  onOpenDay,
}: {
  from: Date;
  to: Date;
  month: Date;
  groups: CoverGroup[];
  loading: boolean;
  onCompose: (r: ComposerRequest) => void;
  onOpenDay: (d: Date) => void;
}) {
  const days: Date[] = [];
  for (let d = from; d < to; d = addDays(d, 1)) days.push(d);
  return (
    <div className={`min-h-0 flex-1 overflow-y-auto px-6 pt-3 pb-8 transition-opacity ${loading ? "opacity-60" : ""}`}>
      <div className="sticky top-0 z-10 -mx-6 mb-2 grid grid-cols-7 gap-4 bg-surface px-6 py-2">
        {days.slice(0, 7).map((d) => (
          <div key={d.toISOString()} className="text-[12px] text-faint">
            {formatDate(d, "EEE")}
          </div>
        ))}
      </div>
      <div className="grid grid-cols-7 gap-x-4 gap-y-6">
        {days.map((d) => (
          <MonthDay key={d.toISOString()} day={d} inMonth={isSameMonth(d, month)} groups={onDay(groups, d)} onCompose={onCompose} onOpenDay={onOpenDay} />
        ))}
      </div>
    </div>
  );
}

function MonthDay({
  day,
  inMonth,
  groups,
  onCompose,
  onOpenDay,
}: {
  day: Date;
  inMonth: boolean;
  groups: CoverGroup[];
  onCompose: (r: ComposerRequest) => void;
  onOpenDay: (d: Date) => void;
}) {
  const target = useDropTarget(day, null);
  const [top, setTop] = useState(0);
  const { shown, more } = dayDeck(groups, LINES);
  const front = Math.min(top, groups.length - 1);
  const today = isTodayZoned(day);
  const past = startOfDay(day) < startOfDay(nowZoned());
  const at = today ? defaultPostTime() : new Date(day.getFullYear(), day.getMonth(), day.getDate(), 9);
  return (
    <div
      {...target.props}
      className={`group/day flex min-h-[120px] min-w-0 flex-col rounded-[12px] transition-[background-color,opacity] ${inMonth ? "" : "opacity-45 hover:opacity-100"} ${target.over ? "bg-drop outline-1 outline-offset-4 outline-st-scheduled outline-dashed" : ""}`}
    >
      <div className="mb-1.5 flex h-6 items-center justify-between">
        <button
          type="button"
          onClick={() => onOpenDay(day)}
          aria-label={t("calendar.showDay", { day: formatDate(day, "EEEE d MMMM") })}
          className={`flex h-6 min-w-6 items-center justify-center rounded-full px-1.5 text-[13px] font-medium tabular-nums ${today ? "bg-ink text-on-ink" : "-ms-1.5 hover:bg-hover"}`}
        >
          {formatDate(day, day.getDate() === 1 ? "d MMM" : "d")}
        </button>
        {!past && (
          <IconButton
            label={t("calendar.newPostOn", { when: formatDate(day, "EEEE d MMMM") })}
            onClick={() => onCompose({ at })}
            className="h-6 w-6 opacity-0 group-hover/day:opacity-100 focus-visible:opacity-100"
          >
            <Plus size={13} />
          </IconButton>
        )}
      </div>
      {groups.length > 0 && (
        <>
          <Deck groups={groups} front={front} ratio="3/4" onCompose={onCompose} />
          <div className="mt-2 flex flex-col gap-0.5">
            {shown.map((g, i) => (
              <TimeLine
                key={g.key}
                group={g}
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
      )}
    </div>
  );
}
