//! `posta-mcp --print-config <client>`: prints what a user needs to register
//! this server with Claude Code, Codex or Cursor.

use std::path::Path;

/// Assistants we know how to configure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
    Claude,
    Codex,
    Cursor,
}

impl Client {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "claude" | "claude-code" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "cursor" => Some(Self::Cursor),
            _ => None,
        }
    }
}

/// Quote a string for a POSIX shell (single quotes, only when needed).
fn shell_quote(s: &str) -> String {
    let safe = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+:=@%,".contains(c));
    if safe {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// A JSON string literal; also a valid TOML basic string.
fn quoted(s: &str) -> String {
    serde_json::to_string(s).expect("strings always serialize")
}

/// The text printed for `client`. `data_dir` is included only when the user
/// has set `POSTA_DATA_DIR`, so the assistant opens the same data.
#[cfg(test)]
pub fn render(client: Client, exe: &Path, data_dir: Option<&str>) -> String {
    render_for(client, exe, data_dir, None)
}

/// The server's name: `posta`, or `posta-<workspace>` for one workspace
/// (lower case letters, digits and `-`), so several can be registered.
pub fn server_name(workspace: Option<&str>) -> String {
    let Some(w) = workspace else {
        return "posta".into();
    };
    let mut slug = String::new();
    for c in w.trim().chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "posta-workspace".into()
    } else {
        format!("posta-{slug}")
    }
}

/// [`render`] for one workspace: the server is named after it and started
/// with `--workspace <name>`.
pub fn render_for(
    client: Client,
    exe: &Path,
    data_dir: Option<&str>,
    workspace: Option<&str>,
) -> String {
    let exe = exe.to_string_lossy();
    let name = server_name(workspace);
    let args: Vec<String> = workspace
        .map(|w| vec!["--workspace".to_string(), w.to_string()])
        .unwrap_or_default();
    let shell_args: String = args
        .iter()
        .map(|a| format!(" {}", shell_quote(a)))
        .collect();
    match client {
        Client::Claude => {
            let env_flag = data_dir
                .map(|d| format!(" --env POSTA_DATA_DIR={}", shell_quote(d)))
                .unwrap_or_default();
            let json = server_json(&exe, data_dir, "mcpServers", &name, &args);
            // `--env` takes several values, so a name right after it would be
            // read as one more; `--transport stdio` separates them.
            format!(
                "# Register Posta with Claude Code (available in every project):\n\
                 claude mcp add --scope user{env_flag} --transport stdio {name} -- {cmd}{shell_args}\n\
                 \n\
                 # Or, for one project only, put this in .mcp.json at the project root:\n\
                 {json}\n",
                cmd = shell_quote(&exe),
            )
        }
        Client::Codex => {
            let env_flag = data_dir
                .map(|d| format!(" --env POSTA_DATA_DIR={}", shell_quote(d)))
                .unwrap_or_default();
            let env_toml = data_dir
                .map(|d| format!("env = {{ POSTA_DATA_DIR = {} }}\n", quoted(d)))
                .unwrap_or_default();
            let args_toml: Vec<String> = args.iter().map(|a| quoted(a)).collect();
            format!(
                "# Register Posta with Codex:\n\
                 codex mcp add {name}{env_flag} -- {cmd}{shell_args}\n\
                 \n\
                 # Or add this to ~/.codex/config.toml:\n\
                 [mcp_servers.{name}]\n\
                 command = {exe_q}\n\
                 args = [{args_toml}]\n\
                 {env_toml}",
                cmd = shell_quote(&exe),
                exe_q = quoted(&exe),
                args_toml = args_toml.join(", "),
            )
        }
        Client::Cursor => {
            let json = server_json(&exe, data_dir, "mcpServers", &name, &args);
            format!(
                "# Add this to ~/.cursor/mcp.json (all projects) or .cursor/mcp.json (one project).\n\
                 # If the file already has an \"mcpServers\" object, add the \"{name}\" entry to it.\n\
                 {json}\n"
            )
        }
    }
}

fn server_json(
    exe: &str,
    data_dir: Option<&str>,
    key: &str,
    name: &str,
    args: &[String],
) -> String {
    let mut server = serde_json::json!({ "type": "stdio", "command": exe, "args": args });
    if let Some(d) = data_dir {
        server["env"] = serde_json::json!({ "POSTA_DATA_DIR": d });
    }
    let root = serde_json::json!({ key: { name: server } });
    serde_json::to_string_pretty(&root).expect("json always serializes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_paths_with_spaces() {
        assert_eq!(shell_quote("/usr/bin/posta-mcp"), "/usr/bin/posta-mcp");
        assert_eq!(shell_quote("/a b/it's"), r"'/a b/it'\''s'");
    }

    #[test]
    fn claude_snippet_uses_absolute_path() {
        let out = render(Client::Claude, Path::new("/opt/posta/posta-mcp"), None);
        assert!(out.contains(
            "claude mcp add --scope user --transport stdio posta -- /opt/posta/posta-mcp"
        ));
        assert!(out.contains("\"command\": \"/opt/posta/posta-mcp\""));
    }

    #[test]
    fn claude_env_flag_does_not_swallow_the_name() {
        let out = render(Client::Claude, Path::new("/x/posta-mcp"), Some("/data"));
        assert!(out.contains(
            "claude mcp add --scope user --env POSTA_DATA_DIR=/data --transport stdio posta -- /x/posta-mcp"
        ));
    }

    #[test]
    fn codex_snippet_is_toml() {
        let out = render(Client::Codex, Path::new("/x/posta-mcp"), Some("/data"));
        assert!(out.contains("[mcp_servers.posta]"));
        assert!(out.contains("command = \"/x/posta-mcp\""));
        assert!(out.contains("env = { POSTA_DATA_DIR = \"/data\" }"));
        assert!(out.contains("codex mcp add posta --env POSTA_DATA_DIR=/data -- /x/posta-mcp"));
    }

    #[test]
    fn one_server_per_workspace() {
        assert_eq!(server_name(None), "posta");
        assert_eq!(server_name(Some("Client A")), "posta-client-a");
        assert_eq!(server_name(Some("  Café & Co. ")), "posta-caf-co");
        assert_eq!(server_name(Some("🌿")), "posta-workspace");
        let out = render_for(
            Client::Claude,
            Path::new("/x/posta-mcp"),
            None,
            Some("Client A"),
        );
        assert!(out.contains(
            "claude mcp add --scope user --transport stdio posta-client-a -- /x/posta-mcp --workspace 'Client A'"
        ));
        let out = render_for(
            Client::Codex,
            Path::new("/x/posta-mcp"),
            None,
            Some("Client A"),
        );
        assert!(out.contains("[mcp_servers.posta-client-a]"));
        assert!(out.contains("args = [\"--workspace\", \"Client A\"]"));
        let out = render_for(
            Client::Cursor,
            Path::new("/x/posta-mcp"),
            None,
            Some("Client A"),
        );
        let json: String = out.lines().filter(|l| !l.starts_with('#')).collect();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            v["mcpServers"]["posta-client-a"]["args"],
            serde_json::json!(["--workspace", "Client A"])
        );
    }

    #[test]
    fn cursor_snippet_is_valid_json() {
        let out = render(Client::Cursor, Path::new("/x/posta-mcp"), None);
        let json: String = out.lines().filter(|l| !l.starts_with('#')).collect();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["mcpServers"]["posta"]["command"], "/x/posta-mcp");
        assert_eq!(v["mcpServers"]["posta"]["type"], "stdio");
    }
}
