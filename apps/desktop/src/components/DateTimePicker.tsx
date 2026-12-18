// When a post goes out: one button with the date and time, opening a month
// calendar beside a column of times. Dates are wall times in Posta's zone
// (lib/zone.ts), like everywhere else in the composer.

import { useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { addDays, addMonths, isSameDay, isSameMonth, startOfDay, startOfMonth, startOfWeek } from "date-fns";
import { ArrowLeft01Icon, ArrowRight01Icon, Clock01Icon, Globe02Icon } from "./icons";
import { t } from "../i18n";
import { formatDate } from "../i18n/format";
import { currentZone, nowZoned, zoneAbbreviation } from "../lib/zone";
import { useMenu } from "./Library";

const WEEK = { weekStartsOn: 1 as const };
const STEP = 15;

/** Every quarter hour of a day as minutes after midnight, plus `keep` when it falls between them. */
export function timeChoices(keep: number): number[] {
  const all = Array.from({ length: (24 * 60) / STEP }, (_, i) => i * STEP);
  return all.includes(keep) ? all : [...all, keep].sort((a, b) => a - b);
}

export function DateTimePicker({ value, onChange, invalid }: { value: Date; onChange: (d: Date) => void; invalid?: boolean }) {
  const menu = useMenu();
  return (
    <div ref={menu.ref} className="relative">
      <button
        type="button"
        aria-haspopup="dialog"
        aria-expanded={menu.open}
        aria-label={`${t("composer.whenToPost")}: ${formatDate(value, "EEEE d MMMM 'at' HH:mm")}`}
        onClick={() => menu.setOpen((o) => !o)}
        className={`flex h-8 items-center gap-2 rounded-[8px] border bg-surface px-2.5 text-[13px] tabular-nums transition-colors hover:border-ink ${invalid ? "border-st-failed" : menu.open ? "border-ink" : "border-line-strong"}`}
      >
        <Clock01Icon size={14} className="text-muted" aria-hidden />
        {formatDate(value, "EEE d MMM, HH:mm")}
      </button>
      {menu.open && <Panel value={value} onChange={onChange} />}
    </div>
  );
}

function Panel({ value, onChange }: { value: Date; onChange: (d: Date) => void }) {
  const [month, setMonth] = useState(() => startOfMonth(value));
  const today = startOfDay(nowZoned());
  const from = startOfWeek(month, WEEK);
  const days = Array.from({ length: 42 }, (_, i) => addDays(from, i));
  const minutes = value.getHours() * 60 + value.getMinutes();
  const zone = currentZone() ?? Intl.DateTimeFormat().resolvedOptions().timeZone;

  const pickDay = (d: Date) => {
    const n = new Date(d);
    n.setHours(value.getHours(), value.getMinutes(), 0, 0);
    onChange(n);
    if (!isSameMonth(d, month)) setMonth(startOfMonth(d));
  };
  const pickTime = (m: number) => {
    const n = new Date(value);
    n.setHours(Math.floor(m / 60), m % 60, 0, 0);
    onChange(n);
  };

  // Arrow keys move the chosen day; the grid keeps focus on it.
  const grid = useRef<HTMLDivElement>(null);
  const onGridKey = (e: KeyboardEvent) => {
    const rtl = getComputedStyle(e.currentTarget).direction === "rtl";
    const step = { ArrowLeft: rtl ? 1 : -1, ArrowRight: rtl ? -1 : 1, ArrowUp: -7, ArrowDown: 7 }[e.key];
    if (!step) return;
    e.preventDefault();
    const next = addDays(value, step);
    if (startOfDay(next) < today) return;
    pickDay(next);
    requestAnimationFrame(() => grid.current?.querySelector<HTMLElement>('[aria-selected="true"]')?.focus());
  };

  return (
    <div role="dialog" aria-label={t("composer.whenToPost")} className="anim-pop absolute end-0 bottom-full z-30 mb-2 flex flex-col overflow-hidden rounded-[12px] bg-elevated shadow-menu" style={{ transformOrigin: "bottom right" }}>
      <div className="flex">
        <div className="w-[268px] p-3">
          <div className="mb-2 flex items-center justify-between">
            <NavButton label={t("calendar.previousMonth")} onClick={() => setMonth((m) => addMonths(m, -1))} disabled={month <= startOfMonth(today)}>
              <ArrowLeft01Icon size={15} className="rtl:rotate-180" aria-hidden />
            </NavButton>
            <span className="text-[13px] font-medium">{formatDate(month, "MMMM yyyy")}</span>
            <NavButton label={t("calendar.nextMonth")} onClick={() => setMonth((m) => addMonths(m, 1))}>
              <ArrowRight01Icon size={15} className="rtl:rotate-180" aria-hidden />
            </NavButton>
          </div>
          <div ref={grid} role="grid" aria-label={formatDate(month, "MMMM yyyy")} onKeyDown={onGridKey} className="grid grid-cols-7 gap-y-0.5">
            {days.slice(0, 7).map((d) => (
              <span key={`h${d.getDay()}`} role="columnheader" className="grid h-7 place-items-center text-[11px] text-faint">
                {formatDate(d, "EEE").slice(0, 2)}
              </span>
            ))}
            {days.map((d) => {
              const on = isSameDay(d, value);
              const past = d < today;
              const isToday = isSameDay(d, today);
              return (
                <button
                  key={d.toISOString()}
                  type="button"
                  role="gridcell"
                  aria-selected={on}
                  tabIndex={on ? 0 : -1}
                  disabled={past && !on}
                  onClick={() => pickDay(d)}
                  aria-label={formatDate(d, "EEEE d MMMM yyyy")}
                  className={`relative mx-auto grid h-8 w-8 place-items-center rounded-[8px] text-[12px] tabular-nums transition-colors ${
                    on ? "bg-ink font-medium text-on-ink" : past ? "text-faint/60" : isSameMonth(d, month) ? "text-ink hover:bg-hover" : "text-faint hover:bg-hover"
                  }`}
                >
                  {formatDate(d, "d")}
                  {isToday && <span aria-hidden className={`absolute bottom-1 h-[3px] w-[3px] rounded-full ${on ? "bg-on-ink" : "bg-accent"}`} />}
                </button>
              );
            })}
          </div>
        </div>
        <Times minutes={minutes} onPick={pickTime} />
      </div>
      <p className="flex items-center justify-center gap-1.5 border-t border-line py-2 text-[11px] text-faint">
        <Globe02Icon size={12} aria-hidden />
        {zone.split("/").pop()?.replace(/_/g, " ")} <span className="tabular-nums">{zoneAbbreviation(zone)}</span>
      </p>
    </div>
  );
}

function Times({ minutes, onPick }: { minutes: number; onPick: (m: number) => void }) {
  const list = useRef<HTMLDivElement>(null);
  // The chosen time starts in the middle of the column.
  useLayoutEffect(() => {
    const el = list.current?.querySelector<HTMLElement>('[aria-selected="true"]');
    if (el && list.current) list.current.scrollTop = el.offsetTop - list.current.clientHeight / 2 + el.offsetHeight / 2;
    // Only when the panel opens: picking a time must not move the list under the pointer.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return (
    <div className="flex w-[104px] flex-col border-s border-line">
      <p className="px-3 pt-3 pb-2 text-[12px] font-medium text-muted">{t("composer.time")}</p>
      <div ref={list} role="listbox" aria-label={t("composer.time")} className="scroll-quiet h-[244px] overflow-y-auto px-1.5 pb-2 [mask-image:linear-gradient(to_bottom,transparent,black_12px,black_calc(100%-16px),transparent)]">
        {timeChoices(minutes).map((m) => {
          const on = m === minutes;
          const at = new Date(2000, 0, 1, Math.floor(m / 60), m % 60);
          return (
            <button
              key={m}
              type="button"
              role="option"
              aria-selected={on}
              onClick={() => onPick(m)}
              className={`flex h-8 w-full items-center rounded-[6px] px-2 text-[12px] tabular-nums transition-colors ${on ? "bg-ink font-medium text-on-ink" : "text-ink hover:bg-hover"}`}
            >
              {formatDate(at, "HH:mm")}
            </button>
          );
        })}
      </div>
    </div>
  );
}

function NavButton({ label, onClick, disabled, children }: { label: string; onClick: () => void; disabled?: boolean; children: ReactNode }) {
  return (
    <button type="button" aria-label={label} title={label} onClick={onClick} disabled={disabled} className="grid h-7 w-7 place-items-center rounded-[6px] text-muted hover:bg-hover hover:text-ink disabled:opacity-30">
      {children}
    </button>
  );
}
