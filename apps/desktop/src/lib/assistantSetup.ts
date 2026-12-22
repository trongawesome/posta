// Settings → Assistants: when to offer the command to run by hand.

import type { CliTool, SetupState } from "./aiTypes";

export type HandCommand = "unreadable" | "failed" | null;

/**
 * `state` is what the tool has now, `failure` the message code of an add
 * that failed. "unreadable": Posta can't tell whether there is an entry, so
 * the text beside the command must say so. "failed": the tool didn't make
 * the change. After a refusal there is nothing to offer: Codex's own `add`
 * would replace the entry Posta left alone.
 */
export function handCommand(tool: CliTool, state: SetupState["state"], failure: string | null): HandCommand {
  if (state === "unreadable") return "unreadable";
  // Claude Code refuses to add a name it already has.
  if (failure === "mcp_failed" && (state === "notAdded" || tool === "codex")) return "failed";
  return null;
}
