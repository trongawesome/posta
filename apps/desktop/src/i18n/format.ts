// Dates, times, numbers and "3 days ago" in the interface language.
//
// Dates here are wall times already moved into Posta's time zone
// (lib/zone.ts `zoned`), so they are formatted as they are, without a zone.
// In English the output is exactly what the screens showed before (date-fns
// patterns); other languages get Intl's own order and words for the same
// fields, so a German date reads "Do., 10. Dez." and a Japanese one
// "12月10日(木)".

import { format as dfFormat, formatDistanceToNow } from "date-fns";
import { currentLanguage } from "./index";

// 24-hour clock in every language, as the English screens have it: the calendar's narrow columns have no room for "AM", "오후" or "ص".
const time: Intl.DateTimeFormatOptions = { hour: "2-digit", minute: "2-digit", hourCycle: "h23" };

/** The date-fns patterns the screens use (English keeps them), and the Intl fields each one shows in other languages. */
const PATTERNS = {
  "HH:mm": [time],
  "d": [{ day: "numeric" }],
  "EEE": [{ weekday: "short" }],
  "EEEE": [{ weekday: "long" }],
  "d MMM": [{ day: "numeric", month: "short" }],
  "d MMM yyyy": [{ day: "numeric", month: "short", year: "numeric" }],
  "MMM yyyy": [{ month: "short", year: "numeric" }],
  "MMMM yyyy": [{ month: "long", year: "numeric" }],
  "EEE d MMM": [{ weekday: "short", day: "numeric", month: "short" }],
  "EEE d MMM yyyy": [{ weekday: "short", day: "numeric", month: "short", year: "numeric" }],
  "EEEE d MMMM": [{ weekday: "long", day: "numeric", month: "long" }],
  "EEEE d MMMM yyyy": [{ weekday: "long", day: "numeric", month: "long", year: "numeric" }],
  "EEE HH:mm": [{ weekday: "short", ...time }],
  "d MMM, HH:mm": [{ day: "numeric", month: "short", ...time }],
  "d MMM HH:mm": [{ day: "numeric", month: "short", ...time }],
  "MMM d, HH:mm": [{ day: "numeric", month: "short", ...time }],
  "EEE d MMM, HH:mm": [{ weekday: "short", day: "numeric", month: "short", ...time }],
  "EEE d MMM 'at' HH:mm": [{ weekday: "short", day: "numeric", month: "short", ...time }],
  "EEEE d MMMM 'at' HH:mm": [{ weekday: "long", day: "numeric", month: "long", ...time }],
  "d MMM yyyy 'at' HH:mm": [{ day: "numeric", month: "short", year: "numeric", ...time }],
  "EEE d MMM yyyy, HH:mm": [{ weekday: "short", day: "numeric", month: "short", year: "numeric", ...time }],
} satisfies Record<string, [Intl.DateTimeFormatOptions]>;

export type DatePattern = keyof typeof PATTERNS;

const cache = new Map<string, Intl.DateTimeFormat>();

/**
 * `d` written with the fields of `pattern` in the interface language. Use it
 * for anything a person reads; keep date-fns `format` for values a program
 * reads (an `<input type="date">`'s "yyyy-MM-dd").
 */
export function formatDate(d: Date | number, pattern: DatePattern): string {
  const [opts] = PATTERNS[pattern];
  const lang = currentLanguage();
  if (lang === "en") return dfFormat(d, pattern);
  const k = `${lang}|${pattern}`;
  let f = cache.get(k);
  if (!f) {
    f = new Intl.DateTimeFormat(lang, opts as Intl.DateTimeFormatOptions);
    cache.set(k, f);
  }
  return f.format(d);
}

/** A number written the interface language's way ("3,000", "3.000", "٣٬٠٠٠"). */
export function formatNumber(n: number, opts?: Intl.NumberFormatOptions): string {
  const lang = currentLanguage();
  return new Intl.NumberFormat(lang === "en" ? undefined : lang, opts).format(n);
}

/** "3 days ago", "in 2 hours". */
export function relativeTime(d: Date | number): string {
  const lang = currentLanguage();
  if (lang === "en") return formatDistanceToNow(d, { addSuffix: true });
  const diff = (new Date(d).getTime() - Date.now()) / 1000;
  const abs = Math.abs(diff);
  const rtf = new Intl.RelativeTimeFormat(lang, { numeric: "auto" });
  const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ["year", 31_536_000],
    ["month", 2_592_000],
    ["week", 604_800],
    ["day", 86_400],
    ["hour", 3_600],
    ["minute", 60],
  ];
  for (const [unit, secs] of units) if (abs >= secs) return rtf.format(Math.round(diff / secs), unit);
  return rtf.format(Math.round(diff), "second");
}

/** Joins words into a list the language's way: "A, B and C". */
export function formatList(items: string[], type: "conjunction" | "disjunction" = "conjunction"): string {
  const lang = currentLanguage();
  return new Intl.ListFormat(lang === "en" ? "en-GB" : lang, { style: "long", type }).format(items);
}

/** The name of a weekday, Monday = 0 ... Sunday = 6 (as the core counts): "Monday", "Mon". */
export function weekdayName(i: number, width: "long" | "short" = "long"): string {
  // 1 January 2024 was a Monday.
  return formatDate(new Date(2024, 0, 1 + i), width === "long" ? "EEEE" : "EEE");
}
