// What the calendar's views share: dragging a cover to another day, the day
// and week counts ("3 posted · 2 scheduled"), and day labels.

import { createContext, useContext, useState, type DragEvent } from "react";
import { isSameDay } from "date-fns";
import { useCantMove } from "../../components/MovePost";
import { groupMovable, statusCounts, type CoverGroup, type StatusCounts } from "../../lib/coverGroups";
import { unzoned, zoned } from "../../lib/zone";
import { t } from "../../i18n";

/**
 * Drag to reschedule (Postiz's calendar drop handler): a cover dropped on a
 * day keeps its time of day, and every channel's post moves with it. A
 * scheduled post can't be dropped on a time that has passed. The move goes
 * through the core's move_post.
 */
export interface Drag {
  dragging: CoverGroup | null;
  start: (g: CoverGroup) => void;
  end: () => void;
  /** The new time for the dragged cover on this day (and hour), or null where it can't go. */
  target: (day: Date, hour: number | null) => Date | null;
  drop: (at: Date) => void;
  /** Open the "Move to…" dialog for a cover. */
  moveTo: (g: CoverGroup) => void;
}
export const DragCtx = createContext<Drag | null>(null);
export const useDrag = () => useContext(DragCtx)!;

/** Where `g` lands on `day` (and `hour`, when given): the same minutes, and the same time of day without an hour. */
export function landing(g: CoverGroup, day: Date, hour: number | null): Date {
  const was = zoned(g.at);
  return unzoned(new Date(day.getFullYear(), day.getMonth(), day.getDate(), hour ?? was.getHours(), was.getMinutes()));
}

/** Props that make a day (or an hour of it) a drop target. */
export function useDropTarget(day: Date, hour: number | null) {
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

/** Props that let a cover be dragged, when every channel's post can move. */
export function useDraggable(g: CoverGroup) {
  const drag = useDrag();
  const cantMove = useCantMove();
  const movable = groupMovable(g, (p) => cantMove(p) === null);
  return {
    dragging: drag.dragging?.key === g.key,
    movable,
    props: movable
      ? {
          draggable: true,
          onDragStart: (e: DragEvent) => {
            e.dataTransfer.effectAllowed = "move";
            e.dataTransfer.setData("text/plain", g.lead.id);
            drag.start(g);
          },
          onDragEnd: () => drag.end(),
        }
      : {},
  };
}

/** "3 posted · 2 scheduled · 1 draft · 1 needs you", leaving out the zeros. */
export function countsText(c: StatusCounts): string {
  return [
    c.posted && t("calendar.countPosted", { count: c.posted }),
    c.scheduled && t("calendar.countScheduled", { count: c.scheduled }),
    c.drafts && t("calendar.countDrafts", { count: c.drafts }),
    c.needYou && t("calendar.countNeedYou", { count: c.needYou }),
  ]
    .filter(Boolean)
    .join(" · ");
}

/** The covers on `day` (on the chosen time zone's clock). */
export const onDay = (groups: CoverGroup[], day: Date) => groups.filter((g) => isSameDay(zoned(g.at), day));

export const countsOf = (groups: CoverGroup[]) => countsText(statusCounts(groups));
