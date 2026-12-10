//! Spawns the real `posta-mcp` binary and speaks MCP to it over stdio.

use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

struct Client {
    child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    next_id: i64,
}

impl Client {
    fn spawn(data_dir: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_posta-mcp"))
            .env("POSTA_DATA_DIR", data_dir)
            .env("POSTA_ENABLE_MOCK", "1")
            .env("POSTA_SECRETS", "file")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn posta-mcp");
        let stdin = child.stdin.take().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Self {
            child,
            stdin,
            lines,
            next_id: 1,
        }
    }

    async fn send(&mut self, msg: Value) {
        let mut line = serde_json::to_string(&msg).unwrap();
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).await.unwrap();
        self.stdin.flush().await.unwrap();
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await;
        loop {
            let line = tokio::time::timeout(Duration::from_secs(30), self.lines.next_line())
                .await
                .expect("timed out waiting for a response")
                .unwrap()
                .expect("server closed stdout");
            let msg: Value = serde_json::from_str(&line)
                .unwrap_or_else(|e| panic!("stdout line is not JSON ({e}): {line}"));
            if msg["id"] == json!(id) {
                assert!(msg.get("error").is_none(), "{method} failed: {msg}");
                return msg["result"].clone();
            }
        }
    }

    /// Calls a tool and returns its JSON text payload.
    async fn call(&mut self, name: &str, arguments: Value) -> Value {
        let result = self
            .request(
                "tools/call",
                json!({ "name": name, "arguments": arguments }),
            )
            .await;
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        assert_ne!(
            result["isError"],
            json!(true),
            "{name} returned an error: {text}"
        );
        serde_json::from_str(text)
            .unwrap_or_else(|e| panic!("{name} text is not JSON ({e}): {text}"))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn draft_post_round_trip_over_stdio() {
    let dir = tempfile::tempdir().unwrap();

    // Connect a mock channel through the core, as the app or CLI would.
    // SAFETY: set before any other thread reads the environment in this test binary.
    unsafe {
        std::env::set_var("POSTA_ENABLE_MOCK", "1");
        std::env::set_var("POSTA_SECRETS", "file");
    }
    let channel_id = {
        let posta = posta_core::Posta::open(dir.path()).unwrap();
        let mut fields = serde_json::Map::new();
        fields.insert("name".into(), json!("tester"));
        posta.add_channel("mock", fields).await.unwrap().id
    };

    let mut client = Client::spawn(dir.path());

    let init = client
        .request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "posta-mcp-test", "version": "0" }
            }),
        )
        .await;
    assert_eq!(init["serverInfo"]["name"], "posta");
    assert!(init["capabilities"]["tools"].is_object());
    assert!(init["instructions"].as_str().unwrap().contains("draft"));
    client
        .send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .await;

    let tools = client.request("tools/list", json!({})).await;
    let mut names: Vec<&str> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "create_post",
            "delete_post",
            "get_post",
            "import_media",
            "list_channels",
            "list_late_posts",
            "list_media",
            "list_posts",
            "list_providers",
            "resolve_late_post",
            "scheduler_status",
            "update_post",
        ]
    );
    let delete = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "delete_post")
        .unwrap();
    assert_eq!(delete["annotations"]["destructiveHint"], true);
    let create = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "create_post")
        .unwrap();
    assert!(
        create["description"]
            .as_str()
            .unwrap()
            .contains("confirmation")
    );
    assert!(create["inputSchema"]["properties"]["channelIds"].is_object());

    let channels = client.call("list_channels", json!({})).await;
    assert_eq!(channels[0]["id"], json!(channel_id));

    let providers = client.call("list_providers", json!({})).await;
    let mock = providers
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "mock")
        .expect("mock provider listed");
    assert!(mock["maxLength"].as_u64().unwrap() > 0);

    let created = client
        .call(
            "create_post",
            json!({
                "channelIds": [channel_id],
                "content": "Hello from the MCP test",
                "publishAt": "2030-01-02T09:00:00Z"
            }),
        )
        .await;
    let post = &created["posts"][0];
    assert_eq!(post["status"], "draft");
    assert_eq!(post["channelId"], json!(channel_id));
    let post_id = post["id"].as_str().unwrap().to_string();

    let listed = client
        .call(
            "list_posts",
            json!({ "from": "2030-01-01T00:00:00Z", "to": "2030-01-03T00:00:00Z" }),
        )
        .await;
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["id"], json!(post_id));
    assert_eq!(listed[0]["content"], "Hello from the MCP test");

    // "now" makes the post due immediately and reports that no scheduler runs.
    let now = client
        .call(
            "create_post",
            json!({ "channelIds": [channel_id], "content": "Right away", "mode": "now" }),
        )
        .await;
    assert_eq!(now["posts"][0]["status"], "scheduled");
    assert_eq!(now["scheduler"]["status"]["running"], false);
    assert!(
        now["scheduler"]["note"]
            .as_str()
            .unwrap()
            .contains("posta daemon")
    );

    // A bad argument comes back as a tool error, not a crash.
    let bad = client
        .request(
            "tools/call",
            json!({ "name": "create_post", "arguments": {
                "channelIds": [channel_id], "content": "x", "mode": "schedule"
            }}),
        )
        .await;
    assert_eq!(bad["isError"], true);
    assert!(
        bad["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("publishAt")
    );

    drop(client.stdin);
    let _ = tokio::time::timeout(Duration::from_secs(10), client.child.wait()).await;
}

#[test]
fn print_config_uses_absolute_path() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_posta-mcp"))
        .args(["--print-config", "cursor"])
        .env_remove("POSTA_DATA_DIR")
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let json: String = text.lines().filter(|l| !l.starts_with('#')).collect();
    let v: Value = serde_json::from_str(&json).unwrap();
    let cmd = v["mcpServers"]["posta"]["command"].as_str().unwrap();
    assert!(std::path::Path::new(cmd).is_absolute(), "{cmd}");
}
