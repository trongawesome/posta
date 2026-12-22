// When Settings → Assistants offers a command to run by hand
// (src/lib/assistantSetup.ts). Codex's `mcp add` replaces an entry without a
// word, so it must never follow a refusal that protected one.

import { test } from "node:test";
import assert from "node:assert/strict";
import { handCommand } from "../src/lib/assistantSetup.ts";

test("a setup Posta can't read still leaves a way forward", () => {
  for (const tool of ["claude", "codex"]) {
    assert.equal(handCommand(tool, "unreadable", null), "unreadable");
    assert.equal(handCommand(tool, "unreadable", "mcp_unreadable"), "unreadable");
  }
});

test("an add the tool didn't make offers its command", () => {
  assert.equal(handCommand("claude", "notAdded", "mcp_failed"), "failed");
  assert.equal(handCommand("codex", "notAdded", "mcp_failed"), "failed");
  assert.equal(handCommand("codex", "moved", "mcp_failed"), "failed");
});

test("a refusal never offers a command that would replace the entry", () => {
  for (const code of ["mcp_not_ours", "mcp_cannot_keep", "mcp_server_broken", "mcp_move_app", null])
    for (const state of ["foreign", "moved", "notAdded"]) assert.equal(handCommand("codex", state, code), null, `${code} ${state}`);
});

test("Claude Code isn't given a command it refuses while an entry is there", () => {
  assert.equal(handCommand("claude", "moved", "mcp_failed"), null);
  assert.equal(handCommand("claude", "foreign", "mcp_failed"), null);
});
