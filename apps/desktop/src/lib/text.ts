// Post text helpers. The composer stores restricted HTML the way Postiz does
// (<p>, <strong>, <u>, <h1>-<h3>, <ul>/<ol>/<li>, <a>, mention <span>s, <br>).
// Older posts and posts made by the CLI are plain text. Everything that
// counts or previews text goes through `toPlainText`, which reads both.
//
// The plain text follows posta-text's `normal` shape closely enough for
// counting: one line per paragraph or heading, list items as "- item" or
// "1. item", hard breaks as new lines, links and mentions as their text.

/** Postiz's test for "this content has tags" (post activity). */
export function isHtml(s: string): boolean {
  return /<\/?[a-z][\s\S]*>/i.test(s);
}

const escapeMap: Record<string, string> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" };
export const escapeHtml = (s: string) => s.replace(/[&<>"]/g, (c) => escapeMap[c]);

/** Plain text as editor HTML: one paragraph per line. */
export function plainToHtml(s: string): string {
  if (!s) return "";
  return s
    .split("\n")
    .map((line) => (line ? `<p>${escapeHtml(line)}</p>` : "<p></p>"))
    .join("");
}

/** What the editor should load for a stored value. */
export function toEditorHtml(stored: string): string {
  return isHtml(stored) ? stored : plainToHtml(stored);
}

const BLOCK = new Set(["P", "H1", "H2", "H3", "H4", "H5", "H6", "DIV", "BLOCKQUOTE", "PRE"]);

function inlineText(node: Node): string {
  if (node.nodeType === Node.TEXT_NODE) return node.textContent ?? "";
  if (node.nodeType !== Node.ELEMENT_NODE) return "";
  const el = node as Element;
  if (el.tagName === "BR") return "\n";
  if (el.tagName === "UL" || el.tagName === "OL") return "";
  let out = "";
  el.childNodes.forEach((c) => (out += inlineText(c)));
  return out;
}

function collectBlocks(parent: Element, out: string[], firstPrefix = "") {
  let prefix = firstPrefix;
  let pending: string | null = null;
  const flush = () => {
    if (pending !== null) {
      out.push(prefix + pending);
      prefix = "";
      pending = null;
    }
  };
  parent.childNodes.forEach((child) => {
    if (child.nodeType === Node.ELEMENT_NODE) {
      const el = child as Element;
      if (BLOCK.has(el.tagName)) {
        flush();
        out.push(prefix + inlineText(el));
        prefix = "";
        return;
      }
      if (el.tagName === "UL" || el.tagName === "OL") {
        flush();
        if (prefix) {
          out.push(prefix);
          prefix = "";
        }
        let i = 0;
        el.childNodes.forEach((li) => {
          if (li.nodeType !== Node.ELEMENT_NODE || (li as Element).tagName !== "LI") return;
          i += 1;
          const before = out.length;
          collectBlocks(li as Element, out, el.tagName === "OL" ? `${i}. ` : "- ");
          if (out.length === before) out.push(el.tagName === "OL" ? `${i}. ` : "- ");
        });
        return;
      }
    }
    const t = inlineText(child);
    if (pending === null && !t.trim() && child.nodeType === Node.TEXT_NODE) return;
    pending = (pending ?? "") + t;
  });
  flush();
}

/** Plain text of a stored post, as it is counted and sent to most platforms. */
export function toPlainText(stored: string): string {
  if (!stored || !isHtml(stored)) return stored ?? "";
  const doc = new DOMParser().parseFromString(`<body>${stored}</body>`, "text/html");
  const out: string[] = [];
  collectBlocks(doc.body, out);
  return out.join("\n");
}

/** One-line preview for calendar cards and lists. */
export function previewText(stored: string): string {
  return toPlainText(stored).replace(/\s+/g, " ").trim();
}

/** Character count as platforms count it (by code point, close enough for now). */
export const countChars = (plain: string) => [...plain].length;

/** Characters in a stored post. */
export const countStored = (stored: string) => countChars(toPlainText(stored));

/** True when a stored value has no visible text. */
export const isBlank = (stored: string) => !toPlainText(stored).trim();
