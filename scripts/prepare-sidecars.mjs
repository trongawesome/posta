#!/usr/bin/env node
// Builds `posta` and `posta-mcp` in release mode and copies them to
// target/sidecars/<name>-<target-triple>[.exe], the file names Tauri's
// `bundle.externalBin` expects. scripts/tauri.sidecars.conf.json points
// externalBin there, so the desktop installers ship both programs:
//
//   node scripts/prepare-sidecars.mjs [target-triple]
//   cd apps/desktop && pnpm tauri build --config ../../scripts/tauri.sidecars.conf.json
//
// The target triple defaults to TAURI_ENV_TARGET_TRIPLE (set by the Tauri CLI
// for beforeBuildCommand), then to the host triple reported by rustc.

import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, chmodSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { checkProgram } from "./windows-runtime.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

function hostTriple() {
  const out = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  const line = out.split("\n").find((l) => l.startsWith("host: "));
  if (!line) throw new Error("could not read the host triple from `rustc -vV`");
  return line.slice("host: ".length).trim();
}

const triple = process.argv[2] || process.env.TAURI_ENV_TARGET_TRIPLE || hostTriple();
const exe = triple.includes("windows") ? ".exe" : "";
const targetDir = process.env.CARGO_TARGET_DIR
  ? path.resolve(process.env.CARGO_TARGET_DIR)
  : path.join(root, "target");

// On Windows, put the Visual C++ runtime inside the programs: a clean Windows
// does not have it (Tauri does the same for the app itself).
const env = { ...process.env };
if (triple.endsWith("-windows-msvc")) {
  const name = `CARGO_TARGET_${triple.toUpperCase().replaceAll("-", "_")}_RUSTFLAGS`;
  env[name] = `${env[name] ?? ""} -C target-feature=+crt-static`.trim();
}

console.log(`Building posta and posta-mcp for ${triple}`);
execFileSync(
  "cargo",
  ["build", "--release", "--locked", "-p", "posta-cli", "-p", "posta-mcp", "--target", triple],
  { cwd: root, stdio: "inherit", env },
);

const outDir = path.join(root, "target", "sidecars");
mkdirSync(outDir, { recursive: true });
for (const name of ["posta", "posta-mcp"]) {
  const from = path.join(targetDir, triple, "release", name + exe);
  const to = path.join(outDir, `${name}-${triple}${exe}`);
  if (exe) checkProgram(from);
  copyFileSync(from, to);
  if (!exe) chmodSync(to, 0o755);
  console.log(`  ${path.relative(root, to)}`);
}
