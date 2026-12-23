//! Whether typing `posta` works in the person's terminal, read only. Adding
//! or removing it changes the computer, not Posta, and can bring up a
//! password window: the person does that in the app, or an assistant with a
//! terminal runs `posta command add` there, under its own rules.

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::tool;
use serde_json::json;

use super::{PostaServer, ToolResult, core_message, json_result, tool_error};

#[rmcp::tool_router(router = terminal_command_router, vis = "pub(super)")]
impl PostaServer {
    /// Whether typing `posta` (Posta's command-line program) works in a new
    /// terminal on the user's computer, which program it starts, and what to
    /// do if it doesn't. Only looks. You don't need the command to work with
    /// Posta: these tools do the same things.
    #[tool(annotations(
        title = "posta command status",
        read_only_hint = true,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn terminal_command_status(&self) -> ToolResult {
        let exe = match std::env::current_exe().and_then(std::fs::canonicalize) {
            Ok(p) => p,
            Err(e) => return tool_error(format!("cannot find this program's path: {e}")),
        };
        match self.posta.terminal_command_status(&exe).await {
            Ok(r) => json_result(&json!({
                "summary": r.in_words(),
                "command": r,
                "note": "This server can't add or remove the command. The user does it in the Posta app (Settings → Assistants, \"Add the posta command\"), or in a terminal with the command in the summary. Ask the user before running that yourself.",
            })),
            Err(e) => tool_error(core_message(&e)),
        }
    }
}

pub(super) fn router() -> ToolRouter<PostaServer> {
    PostaServer::terminal_command_router()
}
