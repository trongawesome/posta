// Text size: scales the whole interface (text, icons and spacing together),
// as Cmd/Ctrl + and - do in a browser. The sizes in index.css are fixed
// pixels, so zooming the page is what keeps every layout in proportion.
//
// In the app it zooms the webview; the browser preview uses CSS zoom.

import { isTauri } from "@tauri-apps/api/core";

export const TEXT_SIZES = [0.9, 1, 1.1, 1.25, 1.5] as const;
export type TextSize = (typeof TEXT_SIZES)[number];

const KEY = "posta.textSize";
const CHANGED = "posta:textSize";

export function textSizePref(): TextSize {
  try {
    const v = Number(localStorage.getItem(KEY));
    if ((TEXT_SIZES as readonly number[]).includes(v)) return v as TextSize;
  } catch {
    // Unreadable: 100%.
  }
  return 1;
}

/** Puts the interface at the saved size. */
export function applyTextSize(size: TextSize = textSizePref()) {
  if (typeof window !== "undefined" && isTauri()) {
    import("@tauri-apps/api/webview")
      .then(({ getCurrentWebview }) => getCurrentWebview().setZoom(size))
      .catch(() => {});
  } else {
    document.documentElement.style.zoom = size === 1 ? "" : String(size);
  }
}

/** Saves and applies a size, and tells the settings page. */
export function setTextSize(size: TextSize) {
  try {
    if (size === 1) localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, String(size));
  } catch {
    // Not kept; it still applies now.
  }
  applyTextSize(size);
  window.dispatchEvent(new CustomEvent(CHANGED));
}

/** One size bigger (1) or smaller (-1), stopping at the ends. */
export function stepTextSize(dir: 1 | -1) {
  const i = TEXT_SIZES.indexOf(textSizePref());
  const next = TEXT_SIZES[Math.min(TEXT_SIZES.length - 1, Math.max(0, i + dir))];
  if (next !== TEXT_SIZES[i]) setTextSize(next);
}

/** Calls `on` when the size changes, from the keys or the settings page. */
export function onTextSizeChange(on: () => void): () => void {
  window.addEventListener(CHANGED, on);
  return () => window.removeEventListener(CHANGED, on);
}

/** Cmd (Ctrl elsewhere) with + bigger, - smaller, 0 back to 100%, from anywhere in the app. */
export function textSizeKeys(): () => void {
  const mac = /Mac/.test(navigator.userAgent);
  const onKey = (e: KeyboardEvent) => {
    if (!(mac ? e.metaKey : e.ctrlKey) || e.altKey) return;
    // "=" is the + key without Shift on most layouts.
    if (e.key === "=" || e.key === "+") stepTextSize(1);
    else if (e.key === "-" || e.key === "_") stepTextSize(-1);
    else if (e.key === "0") setTextSize(1);
    else return;
    e.preventDefault();
  };
  window.addEventListener("keydown", onKey, true);
  return () => window.removeEventListener("keydown", onKey, true);
}
