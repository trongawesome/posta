# Translating Posta

Posta's desktop app speaks English and 14 other languages: Arabic, Bengali, Chinese (simplified), French, German, Hebrew, Italian, Japanese, Korean, Portuguese (Brazil), Russian, Spanish, Turkish and Vietnamese. These are the complete catalogues Postiz ships (Postiz also has a half-finished Georgian file that its own language picker leaves out).

**Every translation except English was made by a language model and has not been read by a native speaker yet.** Each file says so in its first line: `"_status": "machine-translated, not reviewed by a native speaker"`. Corrections are very welcome, small or large.

People pick the language in **Settings → Appearance → Language**. "Match system" (the default) uses the first language in the computer's list that Posta has, and English otherwise.

## Where the words are

```
apps/desktop/src/i18n/
  locales/en.json      the source: every key, in English
  locales/de.json      German, and one file per language
  languages.ts         the list of languages and their names
  index.ts             t(), tr(), plural forms, errors from the core
  format.ts            dates, times, numbers, "3 days ago"
apps/desktop/public/lang-init.js   sets lang and dir before the window paints
```

A catalogue is one JSON object. Each key maps to a text:

```json
{
  "_status": "machine-translated, not reviewed by a native speaker",
  "calendar.newPost": "Neuer Beitrag",
  "sidebar.showOnlyChannel": "Nur {name} anzeigen",
  "firstRun.quick": { "one": "{names} dauert etwa zwei Minuten.", "other": "{names} dauern etwa zwei Minuten." }
}
```

- **`{name}`** is filled in by the app (a channel name, a time, a number). Keep every placeholder from the English text, spelled the same; move it wherever your language needs it. Numbers are written your language's way automatically.
- **Plural forms** are an object instead of a string. Use the forms your language has in [Unicode's plural rules](https://www.unicode.org/cldr/charts/latest/supplemental/language_plural_rules.html): English and German have `one` and `other`; Russian has `one`, `few`, `many`, `other`; Arabic has `zero`, `one`, `two`, `few`, `many`, `other`; Japanese, Chinese, Korean and Vietnamese have only `other`. The `one` (and `zero`, `two`) form may leave out `{count}`.
- Keep names as they are: Posta, platform names (X, LinkedIn, Bluesky ...), service names, `Settings → AI`-style paths only change with the screens' own names.
- Where a platform has its own word in your language (the button for "Repost" on X, "Share" on Facebook), use the platform's word.
- Keep button texts short; they sit in small buttons.

## Correcting a translation

1. Edit the text in `apps/desktop/src/i18n/locales/<code>.json`. Don't change keys.
2. Check it: `cd apps/desktop && pnpm test`. The test fails if a key is missing or extra, a placeholder is lost or renamed, or a plural form your language needs is missing.
3. Look at it in the app: `pnpm dev`, open http://localhost:1420, pick the language in Settings → Appearance. The browser preview has sample data.
4. When a native speaker has read the whole file, change `_status` to `"reviewed by a native speaker"` (you may add a date or name after it).

## Adding a language

1. Add it to `LANGUAGES` and `LanguageCode` in `apps/desktop/src/i18n/languages.ts` (its name written in itself; `rtl: true` for a right-to-left script).
2. Add its code to `codes` in `apps/desktop/public/lang-init.js` (and to `rtl` if it is right to left).
3. Copy `en.json` to `<code>.json`, add the `_status` line and translate every value.
4. `pnpm test` until it passes, then look through the screens.

## For developers

- Text a person reads comes from the catalogue: `t("area.key")`, `t("area.key", { count: n })`, or `tr("area.key", { link: <a ...>{t("area.linkText")}</a> })` for a sentence with a link or bold word in it. Add the English to `en.json` and the same key to every other catalogue (English is shown until it is translated, but the test asks for the key).
- Call `t` while rendering, not at module level.
- Build a sentence as one key with placeholders, never from pieces, so a language can change the word order. Don't change the case of translated text in code.
- Dates for people: `formatDate(date, "EEE d MMM")` from `i18n/format.ts` (English keeps the date-fns pattern; other languages get Intl's own order). Numbers: `formatNumber`. "3 days ago": `relativeTime`.
- Errors: `errorText(e)` instead of `e.message`, and `coreText(code, message)` for a `{code, message}` from the core.
- Layout: use logical classes (`ms-`, `me-`, `ps-`, `pe-`, `start-`, `end-`, `border-s`, `text-start`) so right-to-left languages mirror; mirror arrows that point "forward" with `rtl:-scale-x-100`.
- `pnpm test` fails when a `.tsx`/`.ts` file has text written into it (`tests/i18n-scan.mjs` lists them). Names that are the same everywhere are on the allow-list there; a line that must keep literal text (a code sample) can carry an `// i18n-ignore` comment.

## What stays in English

- **Messages written by the core** (`crates/posta-core`): validation problems ("X: the post is over 280 characters"), scheduler and retry reasons, notices, a platform's own error text, sign-in and connection errors, AI test results. The core returns them as English sentences, mostly with the general code `invalid`, so the app can't translate them without guessing from the text. Where the code alone says what happened, the app shows a translation: `ai_no_key`, `ai_wrong_key`, `ai_no_credit`, `ai_rate_limited`, `ai_model_not_found`, `ai_busy`, `ai_offline`, `ai_bad_answer` and `media_host_required` (keys `coreError.*`); in English the core's own sentence is shown, since it names the service. Follow-up: give the core's messages codes with parameters so the app can translate them.
- **Field labels and help that come from the core's provider list** (what a platform asks for when connecting with your own keys), and the **setup guides** (`docs/guides`, shown on the own-keys screens).
- **The command line (`posta`) and the MCP server (`posta-mcp`)**.
- **The tray menu (Open Posta, Quit Posta) and desktop notifications**, which the native side writes.
- **The sample data** of the browser preview.
