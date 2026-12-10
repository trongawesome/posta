// Records what Postiz's original text helpers return, so the Rust port in
// posta-text can be replayed against it (tests/parity.rs).
//
// Run from a folder holding copies of the originals and their npm deps:
//   ORIG_DIR=<dir with strip.html.validation.ts, strip.links.ts, count.length.ts>
//   node --import tsx record.mjs inputs.json > cases.jsonl
// (the copies only change the `@gitroom/helpers/utils/strip.links` import to
// `./strip.links`). Pinned deps: parse5 6.0.1, striptags 3.2.0,
// twitter-text 3.1.0 (the versions in Postiz's pnpm-lock.yaml).
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import path from 'node:path';

const dir = process.env.ORIG_DIR;
const load = (f) => import(pathToFileURL(path.join(dir, f)).href);
const strip = await load('strip.html.validation.ts');
const links = await load('strip.links.ts');
const count = await load('count.length.ts');

// the mentionFormat methods of the providers that define one
const mentionFormats = {
  linkedin: (idOrHandle, name) =>
    `@[${name.replace('@', '')}](urn:li:organization:${idOrHandle})`,
  x: (idOrHandle) => `@${idOrHandle}`,
  discord: (idOrHandle, name) => {
    if (name === '@here' || name === '@everyone') {
      return name;
    }
    return `[[[@${idOrHandle.replace('@', '')}]]]`;
  },
};

const fns = {
  stripHtmlValidation: (type, val, replaceBold, none, plain, mention, inlineImages) =>
    strip.stripHtmlValidation(
      type,
      val,
      replaceBold,
      none,
      plain,
      mention ? mentionFormats[mention] : undefined,
      inlineImages
    ),
  convertMention: (val, mention) =>
    strip.convertMention(val, mention ? mentionFormats[mention] : undefined),
  convertToAscii: (val) => strip.convertToAscii(val),
  convertImages: (val) => strip.convertImages(val),
  stripLinks: (val) => links.stripLinks(val),
  hasLinks: (val) => links.hasLinks(val),
  countLength: (type, text) => count.countLength(type, text),
  weightedLength: (text) => count.weightedLength(text),
  textSlicer: (type, end, text) => count.textSlicer(type, end, text),
  // the plain-text test the post activity passes as `plain`
  // (apps/orchestrator/src/activities/post.activity.ts:252)
  isPlainText: (content) => !/<\/?[a-z][\s\S]*>/i.test(content),
};

const inputs = JSON.parse(readFileSync(process.argv[2], 'utf8'));
for (const { fn, args } of inputs) {
  let line;
  try {
    line = { fn, args, ok: fns[fn](...args) };
  } catch (e) {
    line = { fn, args, err: `${e?.name}: ${e?.message}` };
  }
  process.stdout.write(JSON.stringify(line) + '\n');
}
