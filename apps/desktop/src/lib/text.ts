// Post text helpers. The composer stores restricted HTML the way Postiz does
// (<p>, <strong>, <u>, <h1>-<h3>, <ul>/<ol>/<li>, <a>, mention <span>s, <br>).
// Older posts and posts made by the CLI are plain text. Everything that
// counts or previews text goes through `toPlainText`, which reads both.
//
// The plain text follows posta-text's `normal` shape closely enough for
// counting: one line per paragraph or heading, list items as "- item" or
// "1. item", hard breaks as new lines, links as their text. Mentions are
// written the way the target platform gets them (see `mentionAs`); without a
// target they are their text (`@Name`).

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

/** The platform a text is going to, for writing its mentions. */
export interface MentionTarget {
  /** Provider id. A mention picked on another platform is sent as its text. */
  platform: string;
  /** ProviderInfo.mentionFormat. */
  format?: "handle" | "linkedin" | "discord" | null;
}

/**
 * A mention as `target` gets it: posta-text's MentionFormat after the core's
 * `foreign_mentions_as_text`. `text` is the span's text (`@Name`), `from` its
 * data-mention-platform.
 */
export function mentionAs(target: MentionTarget | undefined, id: string, text: string, from?: string | null): string {
  if (!target || !target.format || (from && from !== target.platform)) return text;
  switch (target.format) {
    case "handle":
      return `@${id}`;
    case "linkedin":
      return `@[${text.replace("@", "")}](urn:li:organization:${id})`;
    case "discord":
      return text === "@here" || text === "@everyone" ? text : `[[[@${id.replace("@", "")}]]]`;
  }
}

const BLOCK = new Set(["P", "H1", "H2", "H3", "H4", "H5", "H6", "DIV", "BLOCKQUOTE", "PRE"]);

function inlineText(node: Node, target?: MentionTarget): string {
  if (node.nodeType === Node.TEXT_NODE) return node.textContent ?? "";
  if (node.nodeType !== Node.ELEMENT_NODE) return "";
  const el = node as Element;
  if (el.tagName === "BR") return "\n";
  if (el.tagName === "UL" || el.tagName === "OL") return "";
  if (el.tagName === "SPAN" && el.hasAttribute("data-mention-id"))
    return mentionAs(target, el.getAttribute("data-mention-id") ?? "", el.textContent ?? "", el.getAttribute("data-mention-platform"));
  let out = "";
  el.childNodes.forEach((c) => (out += inlineText(c, target)));
  return out;
}

function collectBlocks(parent: Element, out: string[], firstPrefix = "", target?: MentionTarget) {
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
        out.push(prefix + inlineText(el, target));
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
          collectBlocks(li as Element, out, el.tagName === "OL" ? `${i}. ` : "- ", target);
          if (out.length === before) out.push(el.tagName === "OL" ? `${i}. ` : "- ");
        });
        return;
      }
    }
    const t = inlineText(child, target);
    if (pending === null && !t.trim() && child.nodeType === Node.TEXT_NODE) return;
    pending = (pending ?? "") + t;
  });
  flush();
}

/** Plain text of a stored post, as it is counted and sent to most platforms. With `target`, mentions are written as that platform gets them. */
export function toPlainText(stored: string, target?: MentionTarget): string {
  if (!stored || !isHtml(stored)) return stored ?? "";
  const doc = new DOMParser().parseFromString(`<body>${stored}</body>`, "text/html");
  const out: string[] = [];
  collectBlocks(doc.body, out, "", target);
  return out.join("\n");
}

/** One-line preview for calendar cards and lists. */
export function previewText(stored: string): string {
  return toPlainText(stored).replace(/\s+/g, " ").trim();
}

/** Character count as platforms count it (by code point, close enough for now). */
export const countChars = (plain: string) => [...plain].length;

/** Characters in a stored post; with `target`, mentions count as that platform gets them. */
export const countStored = (stored: string, target?: MentionTarget) => countChars(toPlainText(stored, target));

/** True when a stored value has no visible text. */
export const isBlank = (stored: string) => !toPlainText(stored).trim();
