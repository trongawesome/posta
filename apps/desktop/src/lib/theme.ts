// Light, dark or the computer's choice. The page keeps the choice in
// localStorage so index.html can set the colours before anything paints
// (no flash of the wrong theme); the core keeps a copy so the native window
// starts in the right colours too.
//
// Dark mode is the `dark` class on <html>: index.css redefines the colour
// tokens under it, so every screen follows without per-component styles.

import type { Theme } from "./types";
import { applyTint } from "./tint";

export const THEME_KEY = "posta.theme";

const query = () => (typeof window !== "undefined" && window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null);

export function themePref(): Theme {
  try {
    const v = localStorage.getItem(THEME_KEY);
    return v === "light" || v === "dark" ? v : "system";
  } catch {
    return "system";
  }
}

/** Whether the page is dark now. */
export function isDark(pref: Theme = themePref()): boolean {
  return pref === "dark" || (pref === "system" && !!query()?.matches);
}

/** Puts the page in the colours of the saved choice. */
export function applyTheme(pref: Theme = themePref()) {
  const dark = isDark(pref);
  const root = document.documentElement;
  root.classList.toggle("dark", dark);
  root.style.colorScheme = dark ? "dark" : "light";
  // index.html paints the background before the styles load; the styles take over now.
  root.style.backgroundColor = "";
  // The window colour has a light and a dark version.
  applyTint();
}

/** Saves and applies a choice. */
export function setThemePref(pref: Theme) {
  try {
    if (pref === "system") localStorage.removeItem(THEME_KEY);
    else localStorage.setItem(THEME_KEY, pref);
  } catch {
    // Not kept; it still applies now.
  }
  applyTheme(pref);
}

/** Follows the computer switching between light and dark while "system" is chosen. */
export function followSystemTheme(): () => void {
  const q = query();
  if (!q) return () => {};
  const on = () => applyTheme();
  q.addEventListener("change", on);
  return () => q.removeEventListener("change", on);
}
