// Repeat rules for recurring posts, as the core has them
// (crates/posta-core/src/series.rs): words for a rule, and the next times in
// the computer's time zone. The mock uses `nextSlot` to play the series; the
// real app gets `Series.upcoming` from the core.

import { addDays, addMonths, differenceInCalendarDays, getDate, lastDayOfMonth, setDate } from "date-fns";
import type { Repeat } from "./types";

export const WEEKDAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
export const WEEKDAYS_SHORT = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/** The choices the composer offers, as in Postiz (repeat.component.tsx), plus weekdays and months. */
export const REPEAT_PRESETS: { label: string; repeat: Repeat }[] = [
  { label: "Every day", repeat: { kind: "days", every: 1 } },
  { label: "Every two days", repeat: { kind: "days", every: 2 } },
  { label: "Every three days", repeat: { kind: "days", every: 3 } },
  { label: "Every week", repeat: { kind: "days", every: 7 } },
  { label: "Every two weeks", repeat: { kind: "days", every: 14 } },
  { label: "Every month", repeat: { kind: "monthly" } },
];

/** Monday = 0 ... Sunday = 6, like the core. */
export const weekdayOf = (d: Date) => (d.getDay() + 6) % 7;

export function describeRepeat(r: Repeat): string {
  switch (r.kind) {
    case "days":
      if (r.every === 1) return "Every day";
      if (r.every === 7) return "Every week";
      if (r.every === 14) return "Every two weeks";
      return `Every ${r.every} days`;
    case "weekly":
      return `Every ${r.weekdays.map((d) => WEEKDAYS[d]).join(", ")}`;
    case "monthly":
      return "Every month";
  }
}

/** The rule inside a sentence: "every Monday, Thursday". */
export const repeatPhrase = (r: Repeat) => {
  const s = describeRepeat(r);
  return s[0].toLowerCase() + s.slice(1);
};

/** A problem with a rule, in words, or null. */
export function repeatProblem(r: Repeat): string | null {
  if (r.kind === "days" && (r.every < 1 || r.every > 365 || !Number.isInteger(r.every))) return "Repeat every 1 to 365 days.";
  if (r.kind === "weekly" && !r.weekdays.length) return "Pick at least one day of the week.";
  return null;
}

const atTimeOf = (day: Date, anchor: Date) => {
  const d = new Date(day);
  d.setHours(anchor.getHours(), anchor.getMinutes(), anchor.getSeconds(), 0);
  return d;
};

/** The first time of the series strictly after `after` (local time zone). */
export function nextSlot(r: Repeat, anchor: Date, after: Date): Date | null {
  if (after < anchor) return anchor;
  const ok = (d: Date) => (d > after ? d : null);
  if (r.kind === "days") {
    const n = Math.max(1, r.every);
    const k = Math.floor(Math.max(0, differenceInCalendarDays(after, anchor)) / n);
    for (let i = k; i < k + 3; i++) {
      const d = ok(atTimeOf(addDays(anchor, i * n), anchor));
      if (d) return d;
    }
    return null;
  }
  if (r.kind === "weekly") {
    for (let i = 0; i < 15; i++) {
      const day = addDays(after, i - 1);
      if (differenceInCalendarDays(day, anchor) <= 0 || !r.weekdays.includes(weekdayOf(day))) continue;
      const d = ok(atTimeOf(day, anchor));
      if (d) return d;
    }
    return null;
  }
  const months = (after.getFullYear() - anchor.getFullYear()) * 12 + after.getMonth() - anchor.getMonth();
  for (let m = Math.max(0, months - 1); m < months + 3; m++) {
    // Clamp to the month's last day (Jan 31 -> Feb 28).
    const first = addMonths(setDate(anchor, 1), m);
    const day = Math.min(getDate(anchor), getDate(lastDayOfMonth(first)));
    const d = ok(atTimeOf(setDate(first, day), anchor));
    if (d) return d;
  }
  return null;
}

/** The next `n` times after `after`. */
export function upcomingSlots(r: Repeat, anchor: Date, after: Date, n = 5): Date[] {
  const out: Date[] = [];
  let t = after;
  while (out.length < n) {
    const s = nextSlot(r, anchor, t);
    if (!s) break;
    out.push(s);
    t = s;
  }
  return out;
}
