// Repeat rules for recurring posts, as the core has them
// (crates/posta-core/src/series.rs): words for a rule, and the next times in
// the computer's time zone. The mock uses `nextSlot` to play the series; the
// real app gets `Series.upcoming` from the core.

import { addDays, addMonths, differenceInCalendarDays, getDate, lastDayOfMonth, setDate } from "date-fns";
import type { Repeat } from "./types";
import { t } from "../i18n";
import { weekdayName } from "../i18n/format";

/** Weekday names, Monday first: `weekdays()[0]` is "Monday". */
export const weekdays = (width: "long" | "short" = "long"): string[] => [0, 1, 2, 3, 4, 5, 6].map((i) => weekdayName(i, width));

/** The choices the composer offers, as in Postiz (repeat.component.tsx), plus weekdays and months. */
export const REPEAT_PRESETS: { key: string; repeat: Repeat }[] = [
  { key: "day", repeat: { kind: "days", every: 1 } },
  { key: "two-days", repeat: { kind: "days", every: 2 } },
  { key: "three-days", repeat: { kind: "days", every: 3 } },
  { key: "week", repeat: { kind: "days", every: 7 } },
  { key: "two-weeks", repeat: { kind: "days", every: 14 } },
  { key: "month", repeat: { kind: "monthly" } },
];

/** A preset's name in the repeat menu: "Every two days" (where `describeRepeat` says "Every 2 days"). */
export function presetLabel(r: Repeat): string {
  if (r.kind === "days" && r.every === 2) return t("repeat.preset.everyTwoDays");
  if (r.kind === "days" && r.every === 3) return t("repeat.preset.everyThreeDays");
  return describeRepeat(r);
}

/** Monday = 0 ... Sunday = 6, like the core. */
export const weekdayOf = (d: Date) => (d.getDay() + 6) % 7;

/** A rule in words: "Every two weeks", "Every Monday, Thursday". */
export const describeRepeat = (r: Repeat): string => words(r, "rule");

/** The rule inside a sentence: "every Monday, Thursday". */
export const repeatPhrase = (r: Repeat): string => words(r, "phrase");

function words(r: Repeat, form: "rule" | "phrase"): string {
  switch (r.kind) {
    case "days":
      if (r.every === 1) return t(`repeat.${form}.everyDay`);
      if (r.every === 7) return t(`repeat.${form}.everyWeek`);
      if (r.every === 14) return t(`repeat.${form}.everyTwoWeeks`);
      return t(`repeat.${form}.everyNDays`, { count: r.every });
    case "weekly":
      return t(`repeat.${form}.everyWeekdays`, { days: r.weekdays.map((d) => weekdayName(d)).join(t("repeat.weekdaySeparator")) });
    case "monthly":
      return t(`repeat.${form}.everyMonth`);
  }
}

/** A problem with a rule, in words, or null. */
export function repeatProblem(r: Repeat): string | null {
  if (r.kind === "days" && (r.every < 1 || r.every > 365 || !Number.isInteger(r.every))) return t("repeat.problem.everyDays");
  if (r.kind === "weekly" && !r.weekdays.length) return t("repeat.problem.noWeekday");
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
