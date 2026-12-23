// When Settings → Assistants offers the command to run by hand after "Add the
// posta command" failed (src/lib/terminalCommand.ts).

import { test } from "node:test";
import assert from "node:assert/strict";
import { offersByHand } from "../src/lib/terminalCommand.ts";

test("a change that wasn't made leaves a way to do it yourself", () => {
  for (const code of ["command_no_password", "command_needs_admin", "command_failed"]) assert.equal(offersByHand(code), true, code);
});

test("a refusal, or a program that doesn't start, offers nothing to run", () => {
  for (const code of ["command_not_ours", "command_hidden", "command_broken", "command_not_included", "mcp_move_app", null]) assert.equal(offersByHand(code), false, `${code}`);
});
