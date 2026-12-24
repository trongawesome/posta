// A clean Windows has no Visual C++ runtime (VCRUNTIME140.dll, MSVCP140.dll),
// so a program that needs it does not start there. GitHub's Windows machines
// have it, which hides the problem: check the built program instead.
//
//   node scripts/windows-runtime.mjs <program.exe>...

import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

/** The DLL names in a 64-bit Windows program's import table. */
export function importedDlls(file) {
  const pe = file.readUInt32LE(0x3c);
  if (file.toString("latin1", pe, pe + 4) !== "PE\0\0") throw new Error("not a Windows program");
  const sectionCount = file.readUInt16LE(pe + 6);
  const optional = pe + 24;
  if (file.readUInt16LE(optional) !== 0x20b) throw new Error("not a 64-bit Windows program");
  const sections = optional + file.readUInt16LE(pe + 20);

  const offsetOf = (address) => {
    for (let i = 0; i < sectionCount; i++) {
      const at = sections + 40 * i;
      const start = file.readUInt32LE(at + 12);
      const size = file.readUInt32LE(at + 16);
      if (address >= start && address < start + size) {
        return address - start + file.readUInt32LE(at + 20);
      }
    }
    throw new Error(`address ${address} is in no section`);
  };

  const names = [];
  const table = file.readUInt32LE(optional + 120);
  if (!table) return names;
  for (let at = offsetOf(table); file.readUInt32LE(at + 12) !== 0; at += 20) {
    const name = offsetOf(file.readUInt32LE(at + 12));
    names.push(file.toString("latin1", name, file.indexOf(0, name)));
  }
  return names;
}

/** The DLLs the program needs that a clean Windows does not have. */
export function missingOnCleanWindows(file) {
  return importedDlls(file).filter((name) => /^(vcruntime|msvcp|concrt)\d/i.test(name));
}

/** Throws when the program would not start on a clean Windows. */
export function checkProgram(path) {
  const missing = missingOnCleanWindows(readFileSync(path));
  if (missing.length) {
    throw new Error(`${path} needs ${missing.join(", ")}, which a clean Windows does not have`);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  for (const path of process.argv.slice(2)) {
    checkProgram(path);
    console.log(`${path}: starts without the Visual C++ runtime`);
  }
}
