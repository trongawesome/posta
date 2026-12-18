// A day's posts in Weeks and Month: a 3:4 deck of covers, a time line per
// post under it, and "+N more" past three. Pointing at a time brings that
// post's cover to the top of the deck.

import { useState } from "react";
import { isSameDay } from "date-fns";
import { Add01Icon } from "../../components/icons";
import { PlatformMark } from "../../lib/platforms";
import type { FreeSlot } from "../../components/ChannelOrg";
import { defaultPostTime, nowZoned } from "../../lib/zone";
import { formatDate } from "../../i18n/format";
import { TimeLine } from "../../components/Cover";
import { dayDeck, startTimeFor, type CoverGroup } from "../../lib/coverGroups";
import type { ComposerRequest } from "../Calendar";
import { Deck } from "./Deck";
import { t } from "../../i18n";

/** Time lines under a day's deck before "+N more". */
const LINES = 3;

export function DayCard({
  day,
  groups,
  onCompose,
  onOpenDay,
}: {
  day: Date;
  groups: CoverGroup[];
  onCompose: (r: ComposerRequest) => void;
  onOpenDay: (d: Date) => void;
}) {
  const [top, setTop] = useState(0);
  const { shown, more } = dayDeck(groups, LINES);
  const front = Math.min(top, groups.length - 1);
  return (
    <>
      <Deck groups={groups} front={front} ratio="3/4" onCompose={onCompose} />
      <div className="@container/times mt-2.5 flex flex-col gap-0.5">
        {shown.map((g, i) => (
          <TimeLine
            key={g.key}
            group={g}
            showPosted
            active={groups.length > 1 && i === front}
            onFocus={() => setTop(i)}
            onOpen={() => onCompose({ postId: g.lead.id })}
            onOpenPost={(postId) => onCompose({ postId })}
          />
        ))}
        {more > 0 && (
          <button type="button" onClick={() => onOpenDay(day)} className="-mx-1.5 h-[26px] self-start rounded-[6px] px-1.5 text-[12px] text-muted hover:bg-hover hover:text-ink">
            {t("cover.moreInDay", { count: more })}
          </button>
        )}
      </div>
    </>
  );
}

/** A day's first free time slot worth suggesting: between 07:00 and 22:00. */
export function openSlotOn(slots: FreeSlot[], day: Date): FreeSlot | undefined {
  return slots.find((s) => isSameDay(s.at, day) && s.at.getHours() >= 7 && s.at.getHours() < 22);
}

/** An empty day still to come: the first free time slot of the shown channels, or a new post at 9:00. */
export function OpenSlot({ day, slot, onCompose }: { day: Date; slot?: FreeSlot; onCompose: (r: ComposerRequest) => void }) {
  const at = slot?.at ?? startTimeFor(day, nowZoned(), defaultPostTime());
  return (
    // Height from padding, not aspect-ratio (see Deck).
    <div className="relative w-full" style={{ paddingTop: "133.33%" }}>
      <button
        type="button"
        onClick={() => onCompose(slot ? { at, channelIds: slot.channels.map((c) => c.id) } : { at })}
        aria-label={t("calendar.newPostOn", { when: formatDate(at, "EEEE d MMMM 'at' HH:mm") })}
        className="absolute inset-0 flex w-full flex-col items-center justify-center gap-1.5 rounded-[10px] border border-dashed border-line-strong text-[12px] text-faint transition-colors hover:border-ink hover:text-ink"
      >
        <span className="mb-1 grid h-7 w-7 place-items-center rounded-full shadow-control">
          <Add01Icon size={14} aria-hidden />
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
    </div>
  );
}
