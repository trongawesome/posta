// Interface languages: a small lookup with English as the source and the
// fallback for anything a catalogue is missing.
//
// - `t("composer.schedule")` gives the text in the chosen language.
// - `t("calendar.postsDue", { count: 3 })`: `{name}` placeholders are filled
//   in; a number is written the language's way. A catalogue entry may be an
//   object of plural forms (`{ "one": "...", "other": "..." }`, the
//   categories of Intl.PluralRules), picked by `count`.
// - `tr("key", { link: <a ...>{t("other.key")}</a> })` does the same with
//   React nodes in the placeholders, for sentences with a link or bold word.
//
// The catalogue is loaded before the app first renders (main.tsx), so the
// window never shows English first. Changing the language reloads the page.
// Call `t` while rendering, not at module level, so text always follows the
// catalogue that is loaded.

import { createElement, Fragment, type ReactNode } from "react";
import en from "./locales/en.json";
import { LANGUAGES, isLanguageCode, matchLanguage, type LanguageCode } from "./languages";
import { PostaError, errorCode } from "../lib/errors";

type PluralForms = Partial<Record<Intl.LDMLPluralRule, string>> & { other: string };
type Entry = string | PluralForms;
type Catalogue = Record<string, Entry>;

/** Every key of the English catalogue. */
export type MessageKey = Exclude<keyof typeof en, "_status">;
export type Params = Record<string, string | number>;

export { LANGUAGES, type LanguageCode } from "./languages";

const english = en as Catalogue;

let lang: LanguageCode = "en";
let messages: Catalogue = english;
let plural = new Intl.PluralRules("en");
let numbers = new Intl.NumberFormat(undefined);

// ---------------------------------------------------------------- the choice

/** Where the choice is kept; public/lang-init.js reads the same key. */
export const LANGUAGE_KEY = "posta.language";

/** The saved choice: a language, or "system" to follow the computer. */
export function languagePref(): LanguageCode | "system" {
  try {
    const v = localStorage.getItem(LANGUAGE_KEY);
    return isLanguageCode(v) ? v : "system";
  } catch {
    return "system";
  }
}

/** The supported language the computer asks for, English when none is. */
export function systemLanguage(): LanguageCode {
  if (typeof navigator === "undefined") return "en";
  return matchLanguage(navigator.languages?.length ? navigator.languages : [navigator.language ?? "en"]);
}

const resolve = (pref: LanguageCode | "system"): LanguageCode => (pref === "system" ? systemLanguage() : pref);

/** The language the interface is in now. */
export const currentLanguage = (): LanguageCode => lang;

/** Whether the language in use is written right to left. */
export const isRtl = (code: LanguageCode = lang): boolean => !!LANGUAGES.find((l) => l.code === code)?.rtl;

const loaders = import.meta.glob<{ default: Catalogue }>(["./locales/*.json", "!./locales/en.json"]);

/** Loads the chosen language's catalogue; call once before the first render. */
export async function loadLanguage(pref: LanguageCode | "system" = languagePref()): Promise<void> {
  let code = resolve(pref);
  let catalogue = english;
  if (code !== "en") {
    try {
      const load = loaders[`./locales/${code}.json`];
      catalogue = load ? (await load()).default : english;
      if (!load) code = "en";
    } catch {
      code = "en";
      catalogue = english;
    }
  }
  lang = code;
  messages = catalogue;
  plural = new Intl.PluralRules(code);
  numbers = new Intl.NumberFormat(code === "en" ? undefined : code);
  if (typeof document !== "undefined") {
    document.documentElement.lang = code;
    document.documentElement.dir = isRtl(code) ? "rtl" : "ltr";
  }
}

/**
 * Saves a choice and reloads the window in it. `share` tells the app side
 * (tray menu, notifications); main.tsx passes `saveInterfaceLanguage`.
 */
export async function setLanguagePref(pref: LanguageCode | "system") {
  try {
    if (pref === "system") localStorage.removeItem(LANGUAGE_KEY);
    else localStorage.setItem(LANGUAGE_KEY, pref);
  } catch {
    // Not kept; the reload shows the language the computer asks for.
  }
  await share?.(pref);
  window.location.reload();
}

let share: ((pref: LanguageCode | "system") => Promise<unknown>) | null = null;

/** Sets how a choice reaches the app side, and sends the current one (it may predate the app's copy). */
export function shareLanguageWith(send: (pref: LanguageCode | "system") => Promise<unknown>) {
  share = send;
  void send(languagePref());
}

// ---------------------------------------------------------------- lookup

function entry(key: string): { value: Entry; rules: Intl.PluralRules } | null {
  const own = messages[key];
  if (own !== undefined) return { value: own, rules: plural };
  const fallback = english[key];
  if (fallback !== undefined) return { value: fallback, rules: messages === english ? plural : new Intl.PluralRules("en") };
  return null;
}

function pick(value: Entry, rules: Intl.PluralRules, params?: Record<string, unknown>): string {
  if (typeof value === "string") return value;
  const n = params?.count;
  if (typeof n !== "number") return value.other;
  // "zero" exists in some catalogues (Arabic) and only where the rules have it.
  return value[rules.select(n)] ?? value.other;
}

const show = (v: unknown): string => (typeof v === "number" ? numbers.format(v) : String(v));

/** The text of `key` in the current language, with `{name}` placeholders filled in. */
export function t(key: MessageKey, params?: Params): string {
  const e = entry(key);
  if (!e) return key;
  const text = pick(e.value, e.rules, params);
  if (!params) return text;
  return text.replace(/\{(\w+)\}/g, (m, name: string) => (name in params ? show(params[name]) : m));
}

/** Like `t`, with React nodes allowed in the placeholders. */
export function tr(key: MessageKey, params: Record<string, ReactNode>): ReactNode {
  const e = entry(key);
  if (!e) return key;
  const text = pick(e.value, e.rules, params);
  const parts = text.split(/(\{\w+\})/);
  return createElement(
    Fragment,
    null,
    ...parts.map((p, i) => {
      const m = /^\{(\w+)\}$/.exec(p);
      const node = m && m[1] in params ? params[m[1]] : p;
      return createElement(Fragment, { key: i }, typeof node === "number" ? numbers.format(node) : node);
    }),
  );
}

/** Whether the current catalogue (or English) has `key`. */
export const hasMessage = (key: string): boolean => key in messages || key in english;

// ---------------------------------------------------------------- messages from the core

/**
 * Codes whose core message says nothing beyond the code, so a translation can
 * stand in for it. Every other message from the core (validation problems,
 * scheduler reasons, a platform's own words) stays as the core wrote it, in
 * English; docs/TRANSLATING.md lists them.
 */
const CORE_CODES = new Set([
  "ai_no_key",
  "ai_wrong_key",
  "ai_no_credit",
  "ai_rate_limited",
  "ai_model_not_found",
  "ai_busy",
  "ai_offline",
  "ai_bad_answer",
  "media_host_required",
]);

/**
 * The text to show for an error from the core: a translation of its code where
 * there is one, otherwise the core's own (English) message. In English the
 * core's message is shown as it is, since it names the service and the detail.
 */
export function errorText(e: unknown): string {
  const message = e instanceof Error ? e.message : typeof e === "string" ? e : String(e);
  return coreText(errorCode(e), message, e instanceof PostaError ? e.coded : null);
}

/**
 * The same for a `{ code, message }` the core returned as data (a post
 * problem), with the message's own code (`coded`) when the core gave one.
 */
export function coreText(code: string | null | undefined, message: string, coded?: Coded | null): string {
  if (lang === "en") return message;
  if (code && CORE_CODES.has(code)) {
    const key = `coreError.${code}`;
    if (key in messages) return t(key as MessageKey);
  }
  return coreMessage(message, coded);
}

/**
 * A message the core wrote, with its code and parameters (`{ code, params }`,
 * crates/posta-core/src/messages.rs). The catalogue has it as
 * `coreMsg.<code>`; tests/core-messages.json is the core's list.
 */
export interface Coded {
  code: string;
  params: Record<string, unknown>;
}

const isCoded = (v: unknown): v is Coded =>
  !!v && typeof v === "object" && typeof (v as Coded).code === "string" && typeof (v as Coded).params === "object";

/** A coded message in the current language, or null when the catalogue has no entry for it. */
function codedText(c: Coded): string | null {
  const key = `coreMsg.${c.code}`;
  if (!hasMessage(key)) return null;
  const params: Params = {};
  for (const [name, v] of Object.entries(c.params ?? {})) {
    // A detail may itself be a coded message; anything else (a platform's
    // own words, a name) is shown as it came.
    if (isCoded(v)) params[name] = codedText(v) ?? "";
    else params[name] = typeof v === "number" ? v : String(v ?? "");
  }
  return t(key as MessageKey, params);
}

/**
 * The text to show for a sentence from the core: its translation when it came
 * with a code, otherwise the core's English. In English the core's own
 * sentence is shown as it is.
 */
export function coreMessage(english: string, coded?: Coded | null): string;
export function coreMessage(english: string | null | undefined, coded?: Coded | null): string | null;
export function coreMessage(english: string | null | undefined, coded?: Coded | null): string | null {
  if (english == null) return null;
  if (lang === "en" || !coded) return english;
  const text = codedText(coded);
  if (!text) return english;
  // The core writes errors as sentences, with a capital first letter.
  const first = english.charAt(0);
  return first !== first.toLowerCase() ? text.charAt(0).toLocaleUpperCase(lang) + text.slice(1) : text;
}
