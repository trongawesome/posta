// The interface languages Posta offers: English (the source) and the
// complete catalogues Postiz ships
// (reference/postiz-app/libraries/react-shared-libraries/src/translation/locales).
// Postiz also has a half-finished Georgian file (ka_ge, 506 of 1,152 keys)
// that its language picker does not offer; Posta leaves it out too.
//
// public/lang-init.js repeats the codes and the right-to-left ones so the
// window has the right `lang` and `dir` before anything paints; a test keeps
// the two lists the same.

export interface Language {
  code: LanguageCode;
  /** The language's name in itself, as the picker shows it. */
  name: string;
  /** Written right to left. */
  rtl?: boolean;
}

export type LanguageCode = "en" | "ar" | "bn" | "de" | "es" | "fr" | "he" | "it" | "ja" | "ko" | "pt" | "ru" | "tr" | "vi" | "zh";

export const LANGUAGES: Language[] = [
  { code: "en", name: "English" },
  { code: "ar", name: "العربية", rtl: true },
  { code: "bn", name: "বাংলা" },
  { code: "de", name: "Deutsch" },
  { code: "es", name: "Español" },
  { code: "fr", name: "Français" },
  { code: "he", name: "עברית", rtl: true },
  { code: "it", name: "Italiano" },
  { code: "ja", name: "日本語" },
  { code: "ko", name: "한국어" },
  { code: "pt", name: "Português (Brasil)" },
  { code: "ru", name: "Русский" },
  { code: "tr", name: "Türkçe" },
  { code: "vi", name: "Tiếng Việt" },
  { code: "zh", name: "简体中文" },
];

export const isLanguageCode = (v: unknown): v is LanguageCode => typeof v === "string" && LANGUAGES.some((l) => l.code === v);

/**
 * The supported language closest to the computer's list (`navigator.languages`),
 * English when none is. "pt-PT" picks Portuguese, "zh-TW" Chinese, "iw" Hebrew.
 */
export function matchLanguage(wanted: readonly string[]): LanguageCode {
  for (const w of wanted) {
    const base = w.toLowerCase().split(/[-_]/)[0];
    const code = base === "iw" ? "he" : base;
    if (isLanguageCode(code)) return code;
  }
  return "en";
}
