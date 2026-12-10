// Interface language checks. Run: pnpm test (node --test).
//
// 1. No screen has text written into it instead of taken from the catalogue
//    (see i18n-scan.mjs for what counts and the allow-list).
// 2. Every catalogue has exactly the English keys, the same {placeholders},
//    the plural forms its language needs, and says it is machine-translated.
// 3. public/lang-init.js knows the same languages as src/i18n/languages.ts.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { scanFiles } from "./i18n-scan.mjs";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const LOCALES = new URL("../src/i18n/locales/", import.meta.url);
const en = JSON.parse(read("../src/i18n/locales/en.json"));
const STATUS = "machine-translated, not reviewed by a native speaker";

const languageCodes = () => [...read("../src/i18n/languages.ts").matchAll(/\{ code: "([a-z]{2})"/g)].map((m) => m[1]);

const placeholders = (v) => {
  const texts = typeof v === "string" ? [v] : Object.values(v);
  return texts.map((s) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join(","));
};

test("no hard-coded text in the screens", () => {
  const found = scanFiles();
  assert.equal(found.length, 0, `Text a person reads should come from src/i18n/locales/en.json via t():\n${found.map((f) => `  src/${f.file}:${f.line}  ${f.text}`).join("\n")}`);
});

test("English catalogue is well formed", () => {
  assert.ok(!("_status" in en), "en.json is the source; it has no _status");
  for (const [k, v] of Object.entries(en)) {
    assert.match(k, /^[a-zA-Z0-9_]+(\.[a-zA-Z0-9_-]+)+$/, `key ${k}`);
    if (typeof v === "string") continue;
    assert.equal(typeof v, "object", `${k}: a string or plural forms`);
    assert.ok(typeof v.other === "string", `${k}: plural forms need "other"`);
    const other = placeholders(v.other)[0];
    const withoutCount = other.split(",").filter((p) => p !== "count").join(",");
    for (const [form, text] of Object.entries(v)) {
      const got = placeholders(text)[0];
      assert.ok(got === other || (form !== "other" && got === withoutCount), `${k}.${form}: the same placeholders as "other" ("one" may leave out {count})`);
    }
  }
});

// tests/core-messages.json is the core's list of coded messages (code →
// English template), written by crates/posta-core/src/messages.rs; its test
// fails when the file is not current. Every code needs a coreMsg.<code> entry
// with the same placeholders, and every coreMsg entry needs a code.
test("every coded message from the core has an English entry, and back", () => {
  const core = JSON.parse(read("./core-messages.json"));
  const codes = Object.keys(core);
  assert.ok(codes.length > 100, `core-messages.json lists ${codes.length} codes`);
  const keys = Object.keys(en).filter((k) => k.startsWith("coreMsg."));
  const missing = codes.filter((c) => !(`coreMsg.${c}` in en));
  const extra = keys.map((k) => k.slice("coreMsg.".length)).filter((c) => !(c in core));
  assert.deepEqual(missing, [], "codes without a coreMsg entry in en.json");
  assert.deepEqual(extra, [], "coreMsg entries in en.json without a code in the core");
  const problems = [];
  for (const c of codes) {
    const v = en[`coreMsg.${c}`];
    const want = placeholders(core[c])[0];
    const got = placeholders(typeof v === "string" ? v : v.other)[0];
    if (got !== want) problems.push(`coreMsg.${c}: {${got}} instead of the core's {${want}}`);
    // Plural forms are picked by `count`, so only a message with {count} has them.
    if (typeof v !== "string" && !want.split(",").includes("count")) problems.push(`coreMsg.${c}: plural forms without {count}`);
    // English shows the core's own sentence; the entry must say the same.
    if ((typeof v === "string" ? v : v.other) !== core[c]) problems.push(`coreMsg.${c}: differs from the core's English`);
  }
  assert.deepEqual(problems, []);
});

test("every language has a catalogue and lang-init.js knows it", () => {
  const codes = languageCodes();
  assert.ok(codes.length >= 15, `languages.ts lists ${codes.length} languages`);
  const files = readdirSync(LOCALES).filter((f) => f.endsWith(".json")).map((f) => f.slice(0, -5)).sort();
  assert.deepEqual(files, [...codes].sort(), "one catalogue per language in languages.ts");
  const init = read("../public/lang-init.js");
  const initCodes = JSON.parse(/var codes = (\[[^\]]*\])/.exec(init)[1]);
  assert.deepEqual([...initCodes].sort(), [...codes].sort(), "public/lang-init.js lists the same codes");
  const rtl = [...read("../src/i18n/languages.ts").matchAll(/code: "([a-z]{2})"[^}]*rtl: true/g)].map((m) => m[1]).sort();
  const initRtl = JSON.parse(/var rtl = (\[[^\]]*\])/.exec(init)[1]).sort();
  assert.deepEqual(initRtl, rtl, "public/lang-init.js has the same right-to-left languages");
});

for (const code of languageCodes().filter((c) => c !== "en")) {
  test(`${code} catalogue matches English`, () => {
    const cat = JSON.parse(read(`../src/i18n/locales/${code}.json`));
    // Machine-made until a native speaker has read all of it (docs/TRANSLATING.md).
    assert.ok(cat._status === STATUS || /^reviewed by a native speaker/.test(cat._status ?? ""), `${code}.json says "_status": "${STATUS}" (or "reviewed by a native speaker ...")`);
    const keys = Object.keys(cat).filter((k) => k !== "_status");
    const missing = Object.keys(en).filter((k) => !(k in cat));
    const extra = keys.filter((k) => !(k in en));
    assert.deepEqual(missing, [], `${code}.json is missing keys`);
    assert.deepEqual(extra, [], `${code}.json has keys English doesn't`);
    const needed = new Intl.PluralRules(code).resolvedOptions().pluralCategories;
    const problems = [];
    for (const [k, v] of Object.entries(en)) {
      const tv = cat[k];
      const want = placeholders(typeof v === "string" ? v : v.other)[0];
      if (typeof v === "string") {
        if (typeof tv !== "string") problems.push(`${k}: should be a string`);
        else if (placeholders(tv)[0] !== want) problems.push(`${k}: placeholders {${placeholders(tv)[0]}} instead of {${want}}`);
        else if (!tv.trim() && v.trim()) problems.push(`${k}: empty`);
        continue;
      }
      if (!tv || typeof tv !== "object") {
        problems.push(`${k}: should be plural forms`);
        continue;
      }
      for (const form of needed) if (form !== "zero" && typeof tv[form] !== "string") problems.push(`${k}: missing plural form "${form}"`);
      for (const form of Object.keys(tv)) if (!needed.includes(form)) problems.push(`${k}: "${form}" is not a plural form of ${code}`);
      for (const [form, text] of Object.entries(tv)) {
        // A form for exactly one may leave the number out ("one day", "eine Stunde").
        const got = [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join(",");
        const ok = got === want || ((form === "one" || form === "zero" || form === "two") && got === want.split(",").filter((p) => p !== "count").join(","));
        if (!ok) problems.push(`${k}.${form}: placeholders {${got}} instead of {${want}}`);
      }
    }
    assert.deepEqual(problems, [], `${code}.json`);
  });
}
