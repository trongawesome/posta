// The time zone the app shows and plans in (Additions 0.12). By default
// the computer's; Settings can pick another, which the core also uses for
// time slots, the next free slot and repeats.
//
// The screens work with JavaScript Dates and date-fns, which only know the
// computer's zone. So times are moved into "zone wall time" at the edges:
//
// - `zoned(instant)`: a Date whose local fields (hours, day...) are the wall
//   time in Posta's zone. Use it to show or place a time from the core.
// - `unzoned(wallDate)`: the real instant of a wall time in Posta's zone.
//   Use it before sending a time picked on screen to the core.
// - `nowZoned()`: the current wall time in Posta's zone.
//
// With no zone picked (or the computer's picked) all three are the identity,
// so nothing changes for most people.

import { useSyncExternalStore } from "react";

let zone: string | null = null;
let version = 0;
const listeners = new Set<() => void>();

const computerZone = (): string => {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone;
  } catch {
    return "";
  }
};

/** Sets the zone in use (`null` or the computer's own: no conversion). */
export function setZone(name: string | null) {
  const next = name && name !== computerZone() ? name : null;
  if (next === zone) return;
  zone = next;
  formatter = null;
  version++;
  for (const l of listeners) l();
}

/** The zone picked when it differs from the computer's, else null. */
export const currentZone = (): string | null => zone;

/** Re-renders a component when the zone changes. */
export function useZoneVersion(): number {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => version,
  );
}

let formatter: Intl.DateTimeFormat | null = null;

/** The wall-clock fields of `ms` in the zone, as a UTC timestamp of those fields. */
function wallMs(ms: number): number {
  formatter ??= new Intl.DateTimeFormat("en-US", {
    timeZone: zone!,
    hourCycle: "h23",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
  const p: Record<string, number> = {};
  for (const part of formatter.formatToParts(new Date(ms))) if (part.type !== "literal") p[part.type] = Number(part.value);
  return Date.UTC(p.year, p.month - 1, p.day, p.hour % 24, p.minute, p.second) + (ms % 1000 + 1000) % 1000;
}

/** The zone's offset from UTC at `ms`, in ms. */
const offsetAt = (ms: number) => wallMs(ms) - ms;

/** A Date showing `t`'s wall time in Posta's zone. */
export function zoned(t: Date | string | number): Date {
  const d = new Date(t);
  if (!zone || Number.isNaN(d.getTime())) return d;
  const w = wallMs(d.getTime());
  const u = new Date(w);
  return new Date(u.getUTCFullYear(), u.getUTCMonth(), u.getUTCDate(), u.getUTCHours(), u.getUTCMinutes(), u.getUTCSeconds(), u.getUTCMilliseconds());
}

/**
 * The instant of `wall` (a Date whose local fields are a wall time in
 * Posta's zone). A wall time the clocks skip moves an hour later; a
 * repeated one takes the first, as the core does.
 */
export function unzoned(wall: Date): Date {
  if (!zone || Number.isNaN(wall.getTime())) return new Date(wall);
  const u = Date.UTC(wall.getFullYear(), wall.getMonth(), wall.getDate(), wall.getHours(), wall.getMinutes(), wall.getSeconds(), wall.getMilliseconds());
  const day = 86_400_000;
  const before = u - offsetAt(u - day);
  const after = u - offsetAt(u + day);
  const fits = (t: number) => wallMs(t) === u;
  const ok = [before, after].filter(fits);
  if (ok.length) return new Date(Math.min(...ok));
  // In the gap: the same distance past the change.
  return new Date(before);
}

/** Now, as a wall time in Posta's zone. */
export const nowZoned = (): Date => zoned(new Date());

/** Where a new post starts: the next full hour, or the one after when it is
 * under 15 minutes away, so platforms that hold scheduled posts (Facebook
 * needs 10 minutes) can take it. Wall time in Posta's zone. */
export const defaultPostTime = (): Date => {
  const now = nowZoned();
  const next = new Date(now);
  next.setMinutes(0, 0, 0);
  next.setHours(next.getHours() + 1);
  if (next.getTime() - now.getTime() < 15 * 60_000) next.setHours(next.getHours() + 1);
  return next;
};

/** Whether the wall-time Date `d` is today in Posta's zone. */
export function isTodayZoned(d: Date): boolean {
  const n = nowZoned();
  return d.getFullYear() === n.getFullYear() && d.getMonth() === n.getMonth() && d.getDate() === n.getDate();
}

/** Whether the wall-time Date `d` is tomorrow in Posta's zone. */
export function isTomorrowZoned(d: Date): boolean {
  const n = nowZoned();
  n.setDate(n.getDate() + 1);
  return d.getFullYear() === n.getFullYear() && d.getMonth() === n.getMonth() && d.getDate() === n.getDate();
}

/** The zone's short name at `t` ("GMT+1", "PST"), for labels. */
export function zoneAbbreviation(name: string, t: Date = new Date()): string {
  try {
    const parts = new Intl.DateTimeFormat("en-US", { timeZone: name, timeZoneName: "short" }).formatToParts(t);
    return parts.find((p) => p.type === "timeZoneName")?.value ?? name;
  } catch {
    return name;
  }
}
