// The window colour picker, after Dia's theme picker: a row of preset
// swatches and a dial for how strongly the colour tints the window (0-10).
// Settings → Appearance shows it, and so does a popover in the title bar.

import { useEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from "react";
import { onTintChange, mix, setTintPref, tintColor, tintPref, TINT_MAX, TINTS, type Tint, type TintId } from "../lib/tint";
import { t } from "../i18n";

/** The saved tint, kept in step with every other picker on screen. */
export function useTint(): [Tint, (t: Tint) => void] {
  const [tint, setTint] = useState<Tint>(tintPref);
  useEffect(() => onTintChange(() => setTint(tintPref())), []);
  return [tint, setTintPref];
}

/** The swatches and the dial. */
export function WindowColourPicker() {
  const [tint, setTint] = useTint();
  return (
    <div className="flex w-[296px] flex-col items-stretch gap-3">
      <Swatches value={tint.id} onChange={(id) => setTint({ ...tint, id })} />
      <IntensityDial tint={tint} onChange={(intensity) => setTint({ ...tint, intensity })} />
    </div>
  );
}

// ---------------------------------------------------------------- swatches

export function Swatches({ value, onChange }: { value: TintId; onChange: (id: TintId) => void }) {
  const group = useRef<HTMLDivElement>(null);
  // Arrow keys move the choice, as in any radio group; only the chosen swatch takes Tab.
  const onKey = (e: KeyboardEvent) => {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    const rtl = getComputedStyle(e.currentTarget).direction === "rtl" && (e.key === "ArrowRight" || e.key === "ArrowLeft");
    const i = TINTS.findIndex((s) => s.id === value);
    const next = TINTS[(i + (rtl ? -step : step) + TINTS.length) % TINTS.length].id;
    onChange(next);
    group.current?.querySelector<HTMLElement>(`[data-tint="${next}"]`)?.focus();
  };
  return (
    <div ref={group} role="radiogroup" aria-label={t("appearance.windowColour")} onKeyDown={onKey} className="flex items-center justify-between">
      {TINTS.map((s) => {
        const on = s.id === value;
        const label = t(`appearance.tint.${s.id}`);
        return (
          <button
            key={s.id}
            type="button"
            role="radio"
            aria-checked={on}
            aria-label={label}
            title={label}
            data-tint={s.id}
            tabIndex={on ? 0 : -1}
            onClick={() => onChange(s.id)}
            className="grid h-7 w-7 place-items-center rounded-full outline-offset-1 transition-transform duration-150 ease-snap active:scale-90 motion-reduce:transition-none"
          >
            <span
              aria-hidden
              className="block h-[22px] w-[22px] rounded-full transition-shadow duration-150"
              style={{
                background: s.color ?? "var(--color-surface)",
                // The chosen one is ringed in its own colour, with a gap, as Dia does.
                boxShadow: on
                  ? `0 0 0 2px var(--color-elevated), 0 0 0 4px ${s.color ?? "var(--color-line-strong)"}`
                  : s.color
                    ? "inset 0 0 0 0.5px rgb(0 0 0 / 0.12), inset 0 1px 0 rgb(255 255 255 / 0.25)"
                    : "inset 0 0 0 1.5px var(--color-line-strong)",
              }}
            />
          </button>
        );
      })}
    </div>
  );
}

// ---------------------------------------------------------------- dial

/** The knob turns through 270°, from 7:30 to 4:30, with a detent for each step. */
const SWEEP = 270;
const START = -SWEEP / 2;
const STEP = SWEEP / TINT_MAX;
const angleOf = (v: number) => START + v * STEP;

/** A radial dial for the intensity: drag it round, scroll on it, or use the arrow keys. */
export function IntensityDial({ tint, onChange }: { tint: Tint; onChange: (v: number) => void }) {
  const color = tintColor(tint.id);
  const off = !color;
  const value = tint.intensity;
  const knob = useRef<HTMLDivElement>(null);
  const wheel = useRef(0);
  const [turning, setTurning] = useState(false);

  const set = (v: number) => {
    const next = Math.min(TINT_MAX, Math.max(0, Math.round(v)));
    if (next !== value) onChange(next);
  };

  // Where the pointer is around the centre: its angle (0 at the top, clockwise) and distance.
  const polar = (e: { clientX: number; clientY: number }) => {
    const r = knob.current!.getBoundingClientRect();
    const dx = e.clientX - (r.left + r.width / 2);
    const dy = r.top + r.height / 2 - e.clientY;
    return { deg: (Math.atan2(dx, dy) * 180) / Math.PI, dist: Math.hypot(dx, dy) };
  };
  // A press on the ticks jumps there; a press on the knob grabs it, and it turns as far as the pointer goes round.
  const drag = useRef<{ deg: number; turned: number; from: number } | null>(null);
  const down = (e: PointerEvent) => {
    if (off || e.button !== 0) return;
    e.preventDefault();
    knob.current?.focus();
    e.currentTarget.setPointerCapture(e.pointerId);
    setTurning(true);
    const p = polar(e);
    let from = value;
    if (p.dist > 52) {
      // In the gap at the bottom, the nearer end.
      const deg = Math.abs(p.deg) > SWEEP / 2 ? Math.sign(p.deg) * (SWEEP / 2) : p.deg;
      from = Math.round((deg - START) / STEP);
      set(from);
    }
    drag.current = { deg: p.deg, turned: 0, from };
  };
  const move = (e: PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const p = polar(e);
    // Too near the centre the angle swings wildly.
    if (p.dist < 10) return;
    let delta = p.deg - d.deg;
    if (delta > 180) delta -= 360;
    if (delta < -180) delta += 360;
    d.deg = p.deg;
    // Held at the ends, so turning back starts moving straight away.
    d.turned = Math.min((TINT_MAX - d.from) * STEP, Math.max(-d.from * STEP, d.turned + delta));
    set(d.from + d.turned / STEP);
  };
  const up = () => {
    drag.current = null;
    setTurning(false);
  };

  // Scrolling turns it a step per notch. A native listener, so the page doesn't scroll as well.
  useEffect(() => {
    const el = knob.current;
    if (!el || off) return;
    const on = (e: WheelEvent) => {
      e.preventDefault();
      wheel.current += e.deltaY;
      if (Math.abs(wheel.current) < 24) return;
      const steps = Math.trunc(wheel.current / 24);
      wheel.current -= steps * 24;
      set(value - steps);
    };
    el.addEventListener("wheel", on, { passive: false });
    return () => el.removeEventListener("wheel", on);
  });

  const onKey = (e: KeyboardEvent) => {
    const to = { ArrowUp: value + 1, ArrowRight: value + 1, ArrowDown: value - 1, ArrowLeft: value - 1, PageUp: value + 3, PageDown: value - 3, Home: 0, End: TINT_MAX }[e.key];
    if (to === undefined || off) return;
    e.preventDefault();
    set(to);
  };

  const base = color ?? "#9a9a9a";
  const panel = { light: mix("#ffffff", base, 0.42), lightTop: mix("#ffffff", base, 0.22) };

  return (
    <div
      className={`dial-panel relative flex w-full flex-col items-center rounded-card px-4 pt-5 pb-4 transition-[opacity,filter] duration-200 ${off ? "opacity-60 saturate-0" : ""}`}
      style={{ "--dial": base, "--dial-panel": panel.light, "--dial-panel-top": panel.lightTop } as CSSProperties}
    >
      <div
        ref={knob}
        role="slider"
        tabIndex={off ? -1 : 0}
        aria-label={t("appearance.intensity")}
        aria-valuemin={0}
        aria-valuemax={TINT_MAX}
        aria-valuenow={value}
        aria-valuetext={t("appearance.intensityValue", { value })}
        aria-disabled={off || undefined}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={up}
        onKeyDown={onKey}
        className={`relative h-[156px] w-[156px] touch-none rounded-full select-none focus-visible:outline-offset-4 ${off ? "cursor-not-allowed" : turning ? "cursor-grabbing" : "cursor-grab"}`}
      >
        {/* Ticks round the knob, lit up to the value. */}
        {Array.from({ length: TINT_MAX + 1 }, (_, i) => {
          const lit = !off && i <= value;
          return (
            <span
              key={i}
              aria-hidden
              className="absolute top-1/2 left-1/2 h-[9px] w-[3px] rounded-full transition-[background-color,box-shadow] duration-200"
              style={{
                transform: `translate(-50%, -50%) rotate(${angleOf(i)}deg) translateY(-72px)`,
                background: lit ? "#ffffff" : "var(--dial-tick-off)",
                // A rim in the colour keeps a lit tick visible on the pale panel; the glow makes it light up.
                boxShadow: lit ? `0 0 0 0.5px ${mix(base, "#000000", 0.15)}, 0 0 7px 1px ${base}` : "none",
              }}
            />
          );
        })}
        {/* The ring the knob sits in. */}
        <span aria-hidden className="dial-well absolute inset-[22px] rounded-full" />
        {/* The knob, turned to the value; its dot glows in the colour. */}
        <span
          aria-hidden
          className={`dial-knob absolute inset-[30px] rounded-full transition-transform ease-snap motion-reduce:transition-none ${turning ? "duration-150" : "duration-300"}`}
          style={{ transform: `rotate(${angleOf(value)}deg)` }}
        >
          <span
            className="absolute top-[11px] left-1/2 h-[9px] w-[9px] -translate-x-1/2 rounded-full"
            style={{ background: off ? "var(--color-faint)" : mix(base, "#000000", 0.08), boxShadow: off ? "none" : `0 0 6px ${base}, inset 0 1px 1px rgb(0 0 0 / 0.25)` }}
          />
        </span>
      </div>
      {/* The readout, as a small LCD. */}
      <output aria-hidden className="dial-readout mt-2 grid h-[26px] min-w-[34px] place-items-center rounded-inner px-2 font-mono text-[15px] leading-none font-semibold tabular-nums">
        {off ? "–" : value}
      </output>
      {off && <p className="mt-2 text-center text-[12px] leading-[16px] text-muted">{t("appearance.intensityNone")}</p>}
    </div>
  );
}

// ---------------------------------------------------------------- title bar

/** A swatch in the title bar that opens the picker in a popover, as Dia's does from its title. */
export function WindowColourButton() {
  const [tint] = useTint();
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
        box.current?.querySelector<HTMLElement>("[aria-haspopup]")?.focus();
      }
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [open]);

  const color = tintColor(tint.id);
  return (
    <div ref={box} className="relative">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={t("titleBar.windowColour")}
        title={t("titleBar.windowColour")}
        className={`grid h-7 w-7 place-items-center rounded-btn transition-colors ${open ? "bg-surface shadow-raised" : "hover:bg-hover"}`}
      >
        <span
          aria-hidden
          className="block h-3.5 w-3.5 rounded-full"
          style={{ background: color ?? "var(--color-surface)", boxShadow: color ? "inset 0 0 0 0.5px rgb(0 0 0 / 0.15)" : "inset 0 0 0 1.5px var(--color-muted)" }}
        />
      </button>
      {open && (
        <div role="dialog" aria-label={t("titleBar.windowColour")} className="anim-pop absolute end-0 top-full z-40 mt-1.5 rounded-popover bg-elevated p-3 shadow-menu">
          <WindowColourPicker />
        </div>
      )}
    </div>
  );
}
