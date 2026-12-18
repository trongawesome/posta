// The window colour, after Dia's space themes: one of eight presets and an
// intensity from 0 to 10 (the dial). The colour tints the window around the
// page (title bar and rail) and becomes the accent; the page stays white.
//
// Colours are mixed in OKLab so every preset tints evenly, and each accent is
// darkened until white text on it reads at WCAG AA (4.5:1). The page keeps
// the choice in localStorage, and the computed colours too, so
// public/theme-init.js can paint them before anything else (no flash).

export type TintId = "none" | "green" | "blue" | "indigo" | "yellow" | "pink" | "red" | "orange";
export type Tint = { id: TintId; intensity: number };

/** Dia's theme swatches, in its order. */
export const TINTS: { id: TintId; color: string | null }[] = [
  { id: "none", color: null },
  { id: "green", color: "#38ac83" },
  { id: "blue", color: "#3686b7" },
  { id: "indigo", color: "#5a5e96" },
  { id: "yellow", color: "#d6a539" },
  { id: "pink", color: "#d17b8a" },
  { id: "red", color: "#c1555c" },
  { id: "orange", color: "#d97049" },
];

export const TINT_MAX = 10;
export const TINT_KEY = "posta.tint";
/** The computed colours for both themes, read by public/theme-init.js. */
export const TINT_PAINT_KEY = "posta.tint.paint";
const DEFAULT: Tint = { id: "none", intensity: 6 };
const CHANGED = "posta:tint";

export const tintColor = (id: TintId) => TINTS.find((t) => t.id === id)?.color ?? null;

// ---------------------------------------------------------------- colour maths

type Rgb = [number, number, number];
const hexToRgb = (hex: string): Rgb => {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
};
const rgbToHex = (c: Rgb) => "#" + c.map((v) => Math.round(Math.min(255, Math.max(0, v))).toString(16).padStart(2, "0")).join("");
const toLinear = (v: number) => {
  const c = v / 255;
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
};
const fromLinear = (v: number) => 255 * (v <= 0.0031308 ? 12.92 * v : 1.055 * Math.max(0, v) ** (1 / 2.4) - 0.055);

function toOklab(hex: string): Rgb {
  const [r, g, b] = hexToRgb(hex).map(toLinear);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s, 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s, 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s];
}
function fromOklab([L, a, b]: Rgb): string {
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return rgbToHex([
    fromLinear(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
    fromLinear(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
    fromLinear(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
  ]);
}

/** `amount` of `b` in `a`, mixed in OKLab. */
export function mix(a: string, b: string, amount: number): string {
  const x = toOklab(a);
  const y = toOklab(b);
  return fromOklab([0, 1, 2].map((i) => x[i] + (y[i] - x[i]) * amount) as Rgb);
}

const luminance = (hex: string) => {
  const [r, g, b] = hexToRgb(hex).map(toLinear);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
export function contrast(a: string, b: string) {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}
/** `color` moved towards `toward` just far enough to reach `ratio` against `against`. */
function untilContrast(color: string, toward: string, against: string, ratio: number) {
  for (let k = 0; k <= 1; k += 0.02) {
    const c = mix(color, toward, k);
    if (contrast(c, against) >= ratio) return c;
  }
  return toward;
}
const alpha = (hex: string, a: number) => `rgb(${hexToRgb(hex).join(" ")} / ${a})`;

// ---------------------------------------------------------------- the colours

/** Every variable a tint may set, so a change can clear the last one's. */
const VARS = [
  "--color-window",
  "--window-bg",
  "--color-accent",
  "--color-accent-hover",
  "--color-accent-ink",
  "--color-accent-tint",
  "--color-accent-shadow",
  "--color-switch-on",
  "--color-link",
  "--color-selection",
  "--color-mention-bg",
  "--color-surface",
  "--color-side",
  "--color-subtle",
  "--color-muted",
  "--color-faint",
] as const;

/**
 * How much of the window shows through the page, as Dia's content layer:
 * white at 80% over the window in light, #121212 at 60% in dark. Mixed to
 * a solid colour rather than made transparent, so fields, cards and sticky
 * headers painted in the page's colour still match it.
 */
const SHOW_THROUGH = { light: 0.2, dark: 0.4 };

/** The CSS variables for a tint in one theme. "None" sets nothing: index.css has those colours. */
export function tintVars(tint: Tint, dark: boolean): Record<string, string> {
  const c = tintColor(tint.id);
  if (!c) return {};
  const k = Math.min(TINT_MAX, Math.max(0, tint.intensity)) / TINT_MAX;
  // White text on the accent (buttons) at AA in both themes.
  const accent = untilContrast(c, "#000000", "#ffffff", 4.5);
  if (!dark) {
    const window = mix("#f2f2f2", c, 0.04 + 0.22 * k);
    const surface = mix("#ffffff", window, SHOW_THROUGH.light);
    return {
      "--color-window": window,
      "--color-surface": surface,
      "--color-side": mix("#f2f2f2", window, SHOW_THROUGH.light),
      "--color-subtle": mix("#f8f8f8", window, SHOW_THROUGH.light),
      // Secondary text keeps AA on the tinted page.
      "--color-muted": untilContrast("#6f6f6f", "#000000", surface, 4.5),
      "--color-faint": untilContrast("#757575", "#000000", surface, 4.5),
      // Lighter at the top, as Dia's window wash.
      "--window-bg": `linear-gradient(180deg, ${mix(window, "#ffffff", 0.4)} 0%, ${window} 60%)`,
      "--color-accent": accent,
      "--color-accent-hover": mix(accent, "#000000", 0.12),
      "--color-accent-ink": accent,
      "--color-accent-tint": alpha(c, 0.12),
      "--color-accent-shadow": alpha(mix(accent, "#000000", 0.35), 0.55),
      "--color-switch-on": accent,
      "--color-link": accent,
      "--color-selection": mix("#ffffff", c, 0.28),
      "--color-mention-bg": mix("#ffffff", c, 0.12),
    };
  }
  const window = mix("#0c0c0c", c, 0.03 + 0.17 * k);
  const surface = mix("#141414", window, SHOW_THROUGH.dark);
  const ink = untilContrast(c, "#ffffff", surface, 4.5);
  return {
    "--color-window": window,
    "--color-surface": surface,
    "--color-side": mix("#0c0c0c", window, SHOW_THROUGH.dark),
    "--color-subtle": mix("#171717", window, SHOW_THROUGH.dark),
    "--color-muted": untilContrast("#979797", "#ffffff", surface, 4.5),
    "--color-faint": untilContrast("#808080", "#ffffff", surface, 4.5),
    "--window-bg": `linear-gradient(180deg, ${mix(window, c, 0.08)} 0%, ${window} 60%)`,
    "--color-accent": accent,
    "--color-accent-hover": mix(accent, "#ffffff", 0.1),
    "--color-accent-ink": ink,
    "--color-accent-tint": alpha(c, 0.22),
    "--color-accent-shadow": "rgb(0 0 0 / 0.5)",
    "--color-switch-on": accent,
    "--color-link": ink,
    "--color-selection": mix("#141414", c, 0.38),
    "--color-mention-bg": mix("#141414", c, 0.2),
  };
}

// ---------------------------------------------------------------- the choice

export function tintPref(): Tint {
  try {
    const v = JSON.parse(localStorage.getItem(TINT_KEY) ?? "null");
    if (v && TINTS.some((t) => t.id === v.id) && Number.isInteger(v.intensity)) return { id: v.id, intensity: Math.min(TINT_MAX, Math.max(0, v.intensity)) };
  } catch {
    // Unreadable: the default.
  }
  return DEFAULT;
}

/** Puts the window in the colours of the saved tint, for the theme the page is in now. */
export function applyTint(tint: Tint = tintPref()) {
  const root = document.documentElement;
  for (const v of VARS) root.style.removeProperty(v);
  for (const [k, v] of Object.entries(tintVars(tint, root.classList.contains("dark")))) root.style.setProperty(k, v);
}

/** Saves and applies a tint, and tells every picker on screen. */
export function setTintPref(tint: Tint) {
  try {
    localStorage.setItem(TINT_KEY, JSON.stringify(tint));
    localStorage.setItem(TINT_PAINT_KEY, JSON.stringify({ light: tintVars(tint, false), dark: tintVars(tint, true) }));
  } catch {
    // Not kept; it still applies now.
  }
  applyTint(tint);
  window.dispatchEvent(new CustomEvent(CHANGED));
}

/** Calls `on` when the tint changes from any picker. */
export function onTintChange(on: () => void): () => void {
  window.addEventListener(CHANGED, on);
  return () => window.removeEventListener(CHANGED, on);
}
