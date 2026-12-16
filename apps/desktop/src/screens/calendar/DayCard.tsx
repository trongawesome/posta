// A day's posts in Weeks and Month: a 3:4 deck of covers, a time line per
// post under it, and "+N more" past three. Pointing at a time brings that
// post's cover to the top of the deck.

import { useState } from "react";
import { TimeLine } from "../../components/Cover";
import { dayDeck, type CoverGroup } from "../../lib/coverGroups";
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
