import assert from "node:assert/strict";
import { test } from "node:test";

import { importedDlls, missingOnCleanWindows } from "../../../scripts/windows-runtime.mjs";

/** The smallest 64-bit Windows program file with these DLLs in its import table. */
function program(dlls) {
  const file = Buffer.alloc(0x400);
  file.writeUInt32LE(0x40, 0x3c);
  file.write("PE\0\0", 0x40, "latin1");
  file.writeUInt16LE(1, 0x46); // one section
  file.writeUInt16LE(240, 0x54); // size of the optional header
  file.writeUInt16LE(0x20b, 0x58); // 64-bit
  file.writeUInt32LE(0x1000, 0x58 + 120); // import table address
  const section = 0x58 + 240;
  file.writeUInt32LE(0x1000, section + 12);
  file.writeUInt32LE(0x200, section + 16);
  file.writeUInt32LE(0x200, section + 20);
  dlls.forEach((name, i) => {
    file.writeUInt32LE(0x1100 + 32 * i, 0x200 + 20 * i + 12);
    file.write(`${name}\0`, 0x300 + 32 * i, "latin1");
  });
  return file;
}

test("reads the DLLs a Windows program needs", () => {
  assert.deepEqual(importedDlls(program(["KERNEL32.dll", "VCRUNTIME140.dll"])), [
    "KERNEL32.dll",
    "VCRUNTIME140.dll",
  ]);
});

test("names the DLLs a clean Windows does not have", () => {
  const dlls = ["KERNEL32.dll", "api-ms-win-crt-heap-l1-1-0.dll", "VCRUNTIME140.dll", "MSVCP140.dll"];
  assert.deepEqual(missingOnCleanWindows(program(dlls)), ["VCRUNTIME140.dll", "MSVCP140.dll"]);
  assert.deepEqual(missingOnCleanWindows(program(["KERNEL32.dll"])), []);
});

test("refuses a file that is not a Windows program", () => {
  assert.throws(() => importedDlls(Buffer.alloc(0x400)), /not a Windows program/);
});
