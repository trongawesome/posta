// Builds worker.js from worker.ts by removing the type annotations (Node's
// own `module.stripTypeScriptTypes`, Node 22.13 or later; no dependencies).
// Posta embeds worker.js; a test checks it matches worker.ts.
//
//   node crates/posta-core/relay/build.mjs          writes worker.js
//   node crates/posta-core/relay/build.mjs --check  fails when it is stale
import { readFileSync, writeFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));

export function build() {
  const ts = readFileSync(join(here, "worker.ts"), "utf8");
  const js = stripTypeScriptTypes(ts, { mode: "strip" });
  return "// Generated from worker.ts by build.mjs. Do not edit.\n" + js;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const out = build();
  const path = join(here, "worker.js");
  if (process.argv.includes("--check")) {
    if (readFileSync(path, "utf8") !== out) {
      console.error("worker.js is stale: run node crates/posta-core/relay/build.mjs");
      process.exit(1);
    }
  } else {
    writeFileSync(path, out);
  }
}
