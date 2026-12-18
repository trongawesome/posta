// The Month view: the usual month grid, each day with posts a DayCard (the
// same 3:4 deck and time lines as Weeks). Covers drag to another day and keep their time.

import { addDays, isSameMonth, startOfDay } from "date-fns";
import { Add01Icon } from "../../components/icons";
import { IconButton } from "../../components/ui";
import { startTimeFor, type CoverGroup } from "../../lib/coverGroups";
import { defaultPostTime, isTodayZoned, nowZoned } from "../../lib/zone";
import type { ComposerRequest } from "../Calendar";
import { DayCard, OpenSlot, openSlotOn } from "./DayCard";
import type { FreeSlot } from "../../components/ChannelOrg";
import { onDay, useDropTarget } from "./shared";
import { t } from "../../i18n";
import { formatDate } from "../../i18n/format";

export function MonthView({
  from,
  to,
  month,
  groups,
  slots,
  loading,
  onCompose,
  onOpenDay,
}: {
  from: Date;
  to: Date;
  month: Date;
  groups: CoverGroup[];
  slots: FreeSlot[];
  loading: boolean;
  onCompose: (r: ComposerRequest) => void;
  onOpenDay: (d: Date) => void;
}) {
  const days: Date[] = [];
  for (let d = from; d < to; d = addDays(d, 1)) days.push(d);
  return (
    <div className={`min-h-0 flex-1 overflow-y-auto px-6 pb-8 transition-opacity ${loading ? "opacity-60" : ""}`}>
      <div className="sticky top-0 z-10 -mx-6 mb-2 grid grid-cols-7 gap-4 bg-surface px-6 pt-5 pb-2">
        {days.slice(0, 7).map((d) => (
          <div key={d.toISOString()} className="text-[12px] text-faint">
            {formatDate(d, "EEE")}
          </div>
        ))}
      </div>
      {/* One flex row per week, not one grid: WebKit kept a grid's row heights
          when the window widened, so taller covers ran into the next week. */}
      <div className="flex flex-col gap-6">
        {Array.from({ length: days.length / 7 }, (_, w) => days.slice(w * 7, w * 7 + 7)).map((week) => (
          <div key={week[0].toISOString()} className="flex gap-4">
            {week.map((d) => (
              <MonthDay key={d.toISOString()} day={d} inMonth={isSameMonth(d, month)} groups={onDay(groups, d)} slot={openSlotOn(slots, d)} onCompose={onCompose} onOpenDay={onOpenDay} />
            ))}
          </div>
        ))}
      </div>
    </div>
  );
}

function MonthDay({
  day,
  inMonth,
  groups,
  slot,
  onCompose,
  onOpenDay,
}: {
  day: Date;
  inMonth: boolean;
  groups: CoverGroup[];
  slot?: FreeSlot;
  onCompose: (r: ComposerRequest) => void;
  onOpenDay: (d: Date) => void;
}) {
  const target = useDropTarget(day, null);
  const today = isTodayZoned(day);
  const past = startOfDay(day) < startOfDay(nowZoned());
  const at = startTimeFor(day, nowZoned(), defaultPostTime());
  return (
    <div
      {...target.props}
      className={`group/day flex min-h-[120px] min-w-0 flex-1 basis-0 flex-col rounded-[12px] transition-[background-color,opacity] ${inMonth ? "" : "opacity-45 hover:opacity-100"} ${target.over ? "bg-drop outline-1 outline-offset-4 outline-st-scheduled outline-dashed" : ""}`}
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
        {!past && groups.length > 0 && (
          <IconButton
            label={t("calendar.newPostOn", { when: formatDate(day, "EEEE d MMMM") })}
            onClick={() => onCompose({ at })}
            className="h-6 w-6 opacity-0 group-hover/day:opacity-100 focus-visible:opacity-100"
          >
            <Add01Icon size={13} />
          </IconButton>
        )}
      </div>
      {groups.length > 0 ? (
        <DayCard day={day} groups={groups} onCompose={onCompose} onOpenDay={onOpenDay} />
      ) : (
        !past && <OpenSlot day={day} slot={slot} onCompose={onCompose} />
      )}
    </div>
  );
}
