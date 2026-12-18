// Finds text a person would read that is written into the screens instead of
// coming from the catalogue (src/i18n/locales/en.json). Used by
// i18n.test.mjs; run it by hand to list what is left:
//
//   node tests/i18n-scan.mjs [file ...]
//
// It looks at JSX text, string attributes, and string literals elsewhere in
// .tsx/.ts files that read like words ("Saved", "per post"). Brand and
// platform names, code samples and the like are on the allow-list below; a
// line can opt out with an `i18n-ignore` comment on it or on the line above
// (for text that is not shown, or comes from the core).

import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { parseAst } from "vite";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const SRC = join(ROOT, "src");

/** Files that are not the interface: sample data that stands in for the core, types, the catalogue itself. */
const SKIP_FILES = [/^lib\/.*[mM]ock[^/]*\.ts$/, /^lib\/.*Types\.ts$/, /^lib\/types\.ts$/, /^i18n\//, /\.d\.ts$/];

/** Words that are the same in every language: names of things. */
export const ALLOW = new Set([
  "Posta",
  "Postiz",
  "X",
  "LinkedIn",
  "Facebook",
  "Instagram",
  "Threads",
  "Bluesky",
  "Mastodon",
  "TikTok",
  "YouTube",
  "Pinterest",
  "Reddit",
  "Discord",
  "Slack",
  "Telegram",
  "Nostr",
  "Lemmy",
  "Dribbble",
  "Google",
  "Anthropic",
  "OpenAI",
  "Claude",
  "Claude Code",
  "Claude Desktop",
  "Codex",
  "Cursor",
  "ChatGPT",
  "Gmail",
  "Outlook",
  "Cloudflare R2",
  "Amazon S3",
  "Backblaze B2",
  "GitHub",
  "Meta",
  "MCP",
  "API",
  "URL",
  "RSS",
  "SMTP",
  "HTML",
  "JSON",
  "OK",
  "GIF",
  "UTM",
  "Dub",
  "Short.io",
  "Kutt",
  "Bitly",
  "AGPL-3.0",
  "GNU Affero General Public License v3.0 (AGPL-3.0)",
  "0.1.0",
  "H2",
  "B",
  "I",
  "U",
  "@",
  "#",
]);

/** Attributes whose value is never shown as text. */
const SKIP_ATTRS = new Set([
  "className",
  // CSS values ("bottom right"), never read as text.
  "style",
  "key",
  "aria-labelledby",
  "aria-describedby",
  "aria-controls",
  "aria-owns",
  "aria-activedescendant",
  "id",
  "htmlFor",
  "href",
  "src",
  "type",
  "role",
  "name",
  "value",
  "defaultValue",
  "variant",
  "size",
  "tone",
  "rel",
  "target",
  "d",
  "viewBox",
  "fill",
  "stroke",
  "strokeWidth",
  "strokeLinecap",
  "strokeLinejoin",
  "xmlns",
  "inputMode",
  "autoComplete",
  "accept",
  "method",
  "lang",
  "dir",
  "pattern",
  "step",
  "min",
  "max",
  "align",
  "side",
  "code",
  "provider",
  "icon",
  "kind",
  "mode",
  "status",
  "tab",
  "view",
  "spellCheck",
  "autoCapitalize",
  "autoCorrect",
  "enterKeyHint",
  "list",
  "form",
  "download",
  "loading",
  "decoding",
  "crossOrigin",
  "referrerPolicy",
  "sandbox",
  "allow",
  "transform",
  "points",
  "cx",
  "cy",
  "r",
  "x",
  "y",
  "width",
  "height",
  "preserveAspectRatio",
  "fillRule",
  "clipRule",
  "gradientUnits",
  "offset",
  "stopColor",
  "textAnchor",
  "dominantBaseline",
]);

/** Attributes that are always text a person reads, even a single lowercase word. */
const VISIBLE_ATTRS = new Set(["title", "aria-label", "aria-description", "aria-valuetext", "placeholder", "alt", "label"]);

/** Calls whose string arguments are not shown: keys, patterns, selectors, events, storage. */
const SKIP_CALLS = new Set([
  "t",
  "tr",
  "hasMessage",
  "formatDate",
  "format",
  "parse",
  "parseISO",
  "getItem",
  "setItem",
  "removeItem",
  "addEventListener",
  "removeEventListener",
  "dispatchEvent",
  "querySelector",
  "querySelectorAll",
  "closest",
  "matchMedia",
  "createElement",
  "getElementById",
  "call",
  "callApp",
  "invoke",
  "listen",
  "emit",
  "errorCode",
  "includes",
  "startsWith",
  "endsWith",
  "split",
  "replace",
  "replaceAll",
  "indexOf",
  "lastIndexOf",
  "match",
  "test",
  "setAttribute",
  "getAttribute",
  "hasAttribute",
  "removeAttribute",
  "toggle",
  "add",
  "remove",
  "contains",
  "log",
  "warn",
  "error",
  "debug",
  "info",
  "RegExp",
  "Error",
  "PostaError",
  "Intl",
  "DateTimeFormat",
  "NumberFormat",
  "Date",
  "URL",
  "URLSearchParams",
  "fetch",
  "require",
  "import",
  "convertFileSrc",
  "openUrl",
  "useState",
  "navigate",
  "execCommand",
  "setData",
  "getData",
]);

const LETTER = /\p{L}/u;

/** A literal outside JSX that reads like words: "Saved", "Pick a channel", "per post". */
function wordy(s) {
  const v = s.trim();
  if (!LETTER.test(v)) return false;
  if (/^[A-Z][a-z’']+(?:[\s,.:;!?…]|$)/.test(v)) return true;
  const words = v.split(/\s+/);
  if (words.length >= 2 && words.every((w) => /^[\p{Ll}’',.!?:;…()]+$/u.test(w)) && words.filter((w) => /\p{L}{2}/u.test(w)).length >= 2) return true;
  return false;
}

/** An attribute value that reads like words. */
function attrWordy(name, s) {
  const v = s.trim();
  if (!LETTER.test(v)) return false;
  if (VISIBLE_ATTRS.has(name)) return true;
  if (SKIP_ATTRS.has(name) || name.startsWith("data-") || name.startsWith("on")) return false;
  return /\s/.test(v) || /\p{Lu}/u.test(v);
}

const allowed = (s) => {
  const v = s.trim().replace(/\s+/g, " ");
  return ALLOW.has(v) || /^[\s\p{P}\p{S}\d]*$/u.test(v);
};

function calleeName(c) {
  if (!c) return null;
  if (c.type === "Identifier") return c.name;
  if (c.type === "MemberExpression" && c.property?.type === "Identifier") return c.property.name;
  return null;
}

export function scanSource(code, file) {
  let ast;
  try {
    ast = parseAst(code, { lang: file.endsWith(".tsx") ? "tsx" : "ts" });
  } catch (e) {
    return [{ file, line: 0, text: `could not parse: ${e.message}` }];
  }
  const lineStarts = [0];
  for (let i = 0; i < code.length; i++) if (code[i] === "\n") lineStarts.push(i + 1);
  const lineOf = (pos) => {
    let lo = 0;
    let hi = lineStarts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (lineStarts[mid] <= pos) lo = mid;
      else hi = mid - 1;
    }
    return lo + 1;
  };
  const lines = code.split("\n");
  const ignored = (line) => /i18n-ignore/.test(lines[line - 1] ?? "") || /i18n-ignore/.test(lines[line - 2] ?? "");

  const found = [];
  const report = (node, text) => {
    const line = lineOf(node.start);
    if (ignored(line) || allowed(text)) return;
    found.push({ file, line, text: text.trim().replace(/\s+/g, " ").slice(0, 100) });
  };

  // ctx: "attr" (inside a skipped attribute), "skip" (not shown), or null.
  const walk = (node, parent, ctx) => {
    if (!node || typeof node !== "object") return;
    if (Array.isArray(node)) {
      for (const n of node) walk(n, parent, ctx);
      return;
    }
    if (typeof node.type !== "string") return;
    const type = node.type;
    if (type.startsWith("TS") && type !== "TSAsExpression" && type !== "TSSatisfiesExpression" && type !== "TSNonNullExpression") return;
    if (type === "ImportDeclaration" || type === "ExportAllDeclaration" || type === "ImportExpression") return;
    if (type === "ExportNamedDeclaration" && node.source) return;

    if (type === "JSXText") {
      if (ctx !== "skip" && LETTER.test(node.value)) report(node, node.value);
      return;
    }
    if (type === "JSXAttribute") {
      const name = node.name?.type === "JSXNamespacedName" ? `${node.name.namespace.name}:${node.name.name.name}` : node.name?.name;
      const skip = SKIP_ATTRS.has(name) || name?.startsWith("data-") || (name?.startsWith("on") && name !== "only");
      const v = node.value;
      if (v?.type === "Literal" && typeof v.value === "string") {
        if (ctx !== "skip" && attrWordy(name, v.value)) report(v, v.value);
        return;
      }
      walk(v, node, skip ? "skip" : VISIBLE_ATTRS.has(name) ? "visible" : ctx);
      return;
    }
    if (type === "Literal" && typeof node.value === "string") {
      if (ctx === "skip") return;
      if (ctx === "visible" ? LETTER.test(node.value) : wordy(node.value)) report(node, node.value);
      return;
    }
    if (type === "TemplateLiteral") {
      for (const q of node.quasis) {
        const s = q.value.cooked ?? q.value.raw;
        if (ctx !== "skip" && (ctx === "visible" ? LETTER.test(s) : wordy(s) || (parent?.type === "JSXExpressionContainer" && LETTER.test(s)))) report(q, s);
      }
      for (const e of node.expressions) walk(e, node, ctx);
      return;
    }
    if (type === "JSXExpressionContainer" && node.expression?.type === "Literal" && typeof node.expression.value === "string") {
      if (ctx !== "skip" && LETTER.test(node.expression.value)) report(node.expression, node.expression.value);
      return;
    }
    if (type === "BinaryExpression" && ["===", "!==", "==", "!=", "in", "instanceof"].includes(node.operator)) return;
    if (type === "SwitchCase") {
      walk(node.consequent, node, ctx);
      return;
    }
    if (type === "CallExpression" || type === "NewExpression") {
      const name = calleeName(node.callee);
      walk(node.callee, node, ctx);
      walk(node.arguments, node, name && SKIP_CALLS.has(name) ? "skip" : ctx);
      return;
    }
    if (type === "Property") {
      if (node.computed) walk(node.key, node, ctx);
      walk(node.value, node, ctx);
      return;
    }
    if (type === "MemberExpression") {
      walk(node.object, node, ctx);
      if (node.computed) walk(node.property, node, "skip");
      return;
    }
    if (type === "TaggedTemplateExpression") return;
    for (const k of Object.keys(node)) {
      if (k === "type" || k === "start" || k === "end" || k === "loc" || k === "range") continue;
      const v = node[k];
      if (v && typeof v === "object") walk(v, node, ctx);
    }
  };
  walk(ast, null, null);
  return found;
}

/** Every .ts/.tsx file of the interface, relative to src. */
export function sourceFiles(dir = SRC) {
  const out = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...sourceFiles(p));
    else if (/\.tsx?$/.test(name)) {
      const rel = relative(SRC, p);
      if (!SKIP_FILES.some((r) => r.test(rel))) out.push(rel);
    }
  }
  return out.sort();
}

export function scanFiles(files = sourceFiles()) {
  const out = [];
  for (const f of files) out.push(...scanSource(readFileSync(join(SRC, f), "utf8"), f));
  return out;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const args = process.argv.slice(2).map((a) => relative(SRC, join(process.cwd(), a)));
  const found = scanFiles(args.length ? args : undefined);
  for (const f of found) console.log(`src/${f.file}:${f.line}  ${f.text}`);
  console.log(`${found.length} hard-coded strings`);
}
