# One-Click MCP Setup Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add, repair and remove Posta's MCP server in Claude Code and Codex with one click in Settings → Assistants.

**Architecture:** A new core module, `assistant_setup`, builds the tools' `mcp` commands, reads their state and runs them through the existing `CliEnv` process runner. Three Tauri commands expose it, and `AssistantSettings.tsx` shows it. `posta-mcp --print-config` uses the same builders.

**Tech Stack:** Rust (posta-core, tokio, serde), Tauri 2, React 19, TypeScript, `node --test`.

**Spec:** `docs/superpowers/specs/2026-12-22-one-click-mcp-setup-design.md` (approved 2026-12-22).

## Global Constraints

- Never edit an assistant's config file; only run its own commands. Reading Claude Code's file is allowed in one place: saving a foreign entry before replacing it (Task 3).
- Arguments go straight to the program, never through a shell.
- Read the state right before every change. `codex mcp add` silently replaces an entry with the same name.
- "Added" is shown only from a fresh reading, never from a command's exit code.
- Never pre-approve Posta's tools in the assistant.
- Claude Code: user scope only. The entry is named `posta`.
- Screen text goes through `t()` and into all 15 files in `apps/desktop/src/i18n/locales/`.
- Commit author email: `26541725+trongawesome@users.noreply.github.com`. End messages with the Co-Authored-By line the session gives.
- Automated tests never touch the person's real config.

## Review Focus

1. **`get` prints something Posta can't read** (a new tool version): show "couldn't read", never "not added", because adding could overwrite an entry. Task 2.
2. **An entry named `posta` that isn't Posta's**: Add leaves it alone; only a confirmed Replace changes it. Task 3.
3. **The add fails or times out after the remove** (Claude Code): the old entry is put back. Task 3.
4. **The app runs from the disk image**: nothing is added, and the message says to move Posta to Applications. Task 1.
5. **Two quick clicks**: the changes run one after the other. Task 3.

## File structure

| File | Responsibility |
|---|---|
| `crates/posta-core/src/assistant_setup.rs` (new) | Server path, command arguments, reading state, add and remove |
| `crates/posta-core/tests/assistant_setup.rs` (new) | The flows against fake `claude` and `codex` scripts |
| `crates/posta-core/src/ai_cli.rs` | Config folders from the login shell; a public way to run one command |
| `crates/posta-mcp/src/config.rs` | `--print-config`, on the shared builders |
| `apps/desktop/src-tauri/src/assistant_setup_commands.rs` (new) | Three commands |
| `apps/desktop/src/screens/AssistantSettings.tsx` (new) | The screen, moved out of `Settings.tsx` |
| `docs/guides/mcp.md` | The guide |

---

### Task 1: The server's path and the commands

**Files:** Create `crates/posta-core/src/assistant_setup.rs`; modify `crates/posta-core/src/lib.rs` (`pub mod assistant_setup;`), `crates/posta-mcp/src/config.rs`. Tests inside the new module.

**Interfaces, produces:**

```rust
pub struct ServerSpec { pub name: String, pub command: PathBuf, pub args: Vec<String>, pub env: Vec<(String, String)> }
pub enum NoServer { NotIncluded, MoveToApplications, AppImage }
pub fn server_path(app_exe: &Path, appimage: bool) -> Result<PathBuf, NoServer>;
pub fn server_name(workspace: Option<&str>) -> String; // moved from config.rs
pub fn server_spec(command: PathBuf, data_dir: Option<&str>, workspace: Option<&str>) -> ServerSpec;
pub fn add_args(tool: CliTool, s: &ServerSpec) -> Option<Vec<String>>; // None for Gemini
```

- [ ] **Step 1: Write the failing tests**
  - `claude_add_args`: no data folder → `["mcp","add","--scope","user","--transport","stdio","posta","--","/x y/posta-mcp"]`; with `/data`, `"--env","POSTA_DATA_DIR=/data"` comes right after `"user"`.
  - `codex_add_args`: `["mcp","add","posta","--","/x y/posta-mcp"]`; with a data folder, `"--env","POSTA_DATA_DIR=/data"` comes right after `"posta"`.
  - `gemini_has_no_setup`: `None`.
  - `server_is_next_to_the_app`: a temp folder holding `posta-mcp` (`.exe` on Windows) → its path; without it → `NotIncluded`.
  - `a_path_that_wont_last_is_refused` (Review Focus 4): `/Volumes/Posta/Posta.app/Contents/MacOS/Posta` and a path containing `/AppTranslocation/` → `MoveToApplications`, checked before the file's existence; `appimage: true` → `AppImage`.
- [ ] **Step 2:** `cargo test -p posta-core assistant_setup` → FAIL (nothing defined).
- [ ] **Step 3:** Implement. Move `server_name` and its assertions here. `config.rs` builds its printed command from `add_args`, quoting each argument with its `shell_quote`; its output doesn't change.
- [ ] **Step 4:** `cargo test -p posta-core assistant_setup && cargo test -p posta-mcp` → PASS, with the existing `config.rs` output tests unedited.
- [ ] **Step 5:** Commit "Assistant setup: one place builds the MCP commands".

### Task 2: Read the state

**Files:** Modify `assistant_setup.rs`, `ai_cli.rs`; create `crates/posta-core/tests/assistant_setup.rs` (Unix only, using the `Tools` fake-script pattern of `tests/ai_cli.rs`).

**Interfaces:**
- Consumes: `ServerSpec`, `CliEnv::find`.
- Produces:

```rust
#[serde(rename_all = "camelCase", tag = "state")]
pub enum SetupState { NotFound, NotAdded, Added, Moved { command: String }, Foreign { command: String }, Unreadable { message: String } }
#[serde(rename_all = "camelCase")]
pub struct AssistantSetup { pub tool: CliTool, pub name: String, pub place: Option<String>, pub setup: SetupState }
pub async fn read_state(env: &CliEnv, tool: CliTool, spec: &ServerSpec) -> AssistantSetup;
// ai_cli.rs: an empty working folder, CHECK_TIMEOUT, and the config folders below
impl CliEnv { pub async fn run_setup(&self, program: &Path, args: Vec<String>, stdin: Option<String>) -> std::io::Result<Option<Output>>; }
```

Rules:
- Commands: `claude mcp get posta`; `codex mcp get posta --json`.
- Exit 1 with `No MCP server named` in the output → `NotAdded`. Any other failure, a timeout, or no command in the output → `Unreadable`.
- Claude Code: read the lines starting (trimmed) with `Scope:` and `Command:`. A scope that isn't `User config` → `Foreign`. Codex: `transport.command`.
- Same path as `spec.command` (both canonicalised when they exist) → `Added`. Another path whose file name is `posta-mcp` or `posta-mcp.exe` → `Moved`. Anything else → `Foreign`.
- `run_setup` passes `CLAUDE_CONFIG_DIR` and `CODEX_HOME`, which `child_env` otherwise drops or the app never had: from the app's environment, else the login shell's. Extend `read_shell_path` to print them in the same shell start, and cache them with `PATH`.

- [ ] **Step 1: Write the failing tests**, with the outputs recorded in the spec check as fixtures:
  - `no_entry_is_not_added`, `our_entry_is_added`, `an_old_path_is_moved`, `another_program_is_foreign`, each for both tools.
  - `output_we_cannot_read_is_never_not_added` (Review Focus 1): exit 0 with `hello`, and exit 2 → `Unreadable`.
  - `a_missing_tool_is_not_found`.
  - `config_folders_reach_the_tool`: the script logs both variables; `run_setup` passes them, and an ordinary AI request still gets no `CLAUDE_CONFIG_DIR`.
- [ ] **Step 2:** `cargo test -p posta-core --test assistant_setup` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Same command, then `cargo test -p posta-core --test ai_cli` → PASS.
- [ ] **Step 5:** Commit "Assistant setup: read what Claude Code and Codex have".

### Task 3: Add, repair, replace, remove

**Files:** Modify `assistant_setup.rs`, `tests/assistant_setup.rs`.

**Interfaces, produces:**

```rust
impl Posta {
    pub async fn assistant_setup_status(&self, app_exe: &Path) -> Result<SetupReport>;
    pub async fn assistant_setup_add(&self, app_exe: &Path, tool: CliTool, replace: bool) -> Result<AssistantSetup>;
    pub async fn assistant_setup_remove(&self, app_exe: &Path, tool: CliTool) -> Result<AssistantSetup>;
}
#[serde(rename_all = "camelCase")]
pub struct SetupReport { pub server: Option<String>, pub no_server: Option<NoServer>, pub tools: Vec<AssistantSetup>, pub manual: Vec<ManualSetup> }
#[serde(rename_all = "camelCase")]
pub struct ManualSetup { pub client: String, pub text: String } // claude, codex, cursor, claudeDesktop
```

Order inside `add`, under one async mutex shared with `remove`:
1. `server_path`, then `<server> --version` must exit 0.
2. `read_state`: `Added` → return it. `Unreadable` → error. `Foreign` without `replace` → error, nothing run.
3. Claude Code with `Moved` or `Foreign`: `mcp remove --scope user posta` first. For `Foreign`, save the entry beforehand from `mcpServers.posta` in `.claude.json` (under `CLAUDE_CONFIG_DIR`, else the home folder). If it can't be read, or its scope isn't user, refuse to replace and say to change it by hand.
4. Run `add_args`.
5. If the add fails and something was removed: put a `Moved` entry back with `add_args`, and a `Foreign` one with `mcp add-json --scope user posta -`, the JSON on standard input so its secrets never show in a process list.
6. `read_state` again and return it. Anything but `Added` is an error carrying the tool's own words.

`remove` acts only on `Added` and `Moved`. Codex: `mcp remove posta`.

- [ ] **Step 1: Write the failing tests** (the fake tools keep their entry in a file, and the fake Codex replaces on add as the real one does):
  - `adds_to_each_tool_and_reads_it_back`; `repairs_a_moved_entry`; `removes_our_entry`.
  - `a_foreign_entry_is_left_alone_without_replace` (Review Focus 2): both tools; the log holds only `get` calls.
  - `a_failed_add_puts_the_old_entry_back` (Review Focus 3): Claude Code, `Moved` and `Foreign`, the add exiting 1 and the add hanging. The entry afterwards equals the one before, `env` included.
  - `two_adds_at_once_run_one_after_the_other` (Review Focus 5): `tokio::join!` of two adds → one `mcp add` in the log, both return `Added`.
  - `a_server_that_does_not_start_is_never_added`.
  - `an_add_that_changes_nothing_is_an_error`: exit 0 but `get` still finds nothing.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** Run → PASS; `cargo clippy --workspace -- -D warnings`.
- [ ] **Step 5:** Add the opt-in test `real_claude_code_round_trip`, `#[ignore]`, with a temporary `CLAUDE_CONFIG_DIR`: add, read, remove. Run it from a normal terminal, **not inside a Claude Code session**, which refuses `add-json` from standard input. In the same terminal, check once that `add-json --scope user posta -` restores an entry. If it doesn't, stop and tell the owner; don't pass secrets as arguments instead.
- [ ] **Step 6:** Commit "Assistant setup: add, repair and remove".

### Task 4: Desktop commands

**Files:** Create `apps/desktop/src-tauri/src/assistant_setup_commands.rs`, `apps/desktop/src-tauri/tests/assistant_setup_commands.rs`; modify `src-tauri/src/lib.rs`, `apps/desktop/src/lib/api.ts`, `aiTypes.ts`, `aiMock.ts`.

**Interfaces, produces:** commands `assistant_setup_status {}`, `assistant_setup_add { tool, replace }`, `assistant_setup_remove { tool }`, with the work in `ops` as in `ai_commands.rs`; in `api.ts`, `assistantSetupStatus()`, `assistantSetupAdd(tool, replace)`, `assistantSetupRemove(tool)`. The browser mock starts with Claude Code `added` and Codex `notAdded`, and changes on click.

- [ ] **Step 1: Failing test** `setup_commands_speak_the_frontends_json`: status with a fake Codex gives `tools[1].tool == "codex"` and `tools[1].setup.state == "notAdded"`; add with `{"tool":"codex","replace":false}` gives `setup.state == "added"`.
- [ ] **Step 2:** `cargo test -p posta-desktop --test assistant_setup_commands` → FAIL (check the package name in `src-tauri/Cargo.toml`). **Step 3:** Implement and register. **Step 4:** PASS, and `pnpm build` in `apps/desktop` succeeds.
- [ ] **Step 5:** Commit "Desktop: assistant setup commands".

### Task 5: The screen

**Files:** Create `apps/desktop/src/screens/AssistantSettings.tsx`; modify `Settings.tsx` (remove `Assistants`, export `CopyBlock`) and the 15 locale files.

Use the spec's sketch and state table. English copy:

| Key | Text |
|---|---|
| `settings.assistants.add` / `.repair` / `.remove` / `.replace` | Add Posta / Repair / Remove / Replace |
| `.added` | Added |
| `.notFound` | Not found on this computer |
| `.moved` | Points to a different copy of Posta: {path} |
| `.foreign` | You already have a server named posta: {command} |
| `.replaceConfirm` | Replace it with Posta? |
| `.unreadable` | Couldn't read {name}'s setup: {message} |
| `.next` | Start a new {name} session, then ask: list my Posta channels. |
| `.workspace` | Posta opens the workspace that is current when the assistant starts. |
| `.moveApp` | Move Posta to your Applications folder first, then open it from there. |
| `.notIncluded` | This build doesn't include the MCP server. |
| `.byHand` | Set up another assistant by hand |

- Remove the Activity box and the keys `comingSoon`, `activityTitle`, `activityDescription`, `noActivity`.
- `NotFound` links to the tool's official install page; open each link to check it. "Check again" reads the state again.
- After a failure, show the tool's words and that tool's `manual` text in a `CopyBlock`. With `noServer` set, show its message and no Add buttons; for `AppImage`, only the manual section.
- "By hand" lists Cursor and Claude Desktop from `manual`.

- [ ] **Step 1:** Add the English keys, build the screen, delete the old section.
- [ ] **Step 2:** `pnpm test` in `apps/desktop` → FAIL, naming the missing keys in 14 languages.
- [ ] **Step 3:** Translate them, following `docs/TRANSLATING.md`.
- [ ] **Step 4:** `pnpm test && pnpm build` → PASS.
- [ ] **Step 5:** Look at every state in the browser preview, in light, dark and Arabic.
- [ ] **Step 6:** Commit "Settings: add Posta to Claude Code and Codex with one click".

### Task 6: The real app, and the docs

**Files:** Modify `docs/guides/mcp.md`, `docs/RELEASING.md` (the last paragraph of "Bundling the CLI"), `docs/STATUS.md`.

- [ ] **Step 1:** `make package`, install to Applications, open it.
- [ ] **Step 2:** This changes the owner's real Claude Code and Codex setup, so ask first. Then for each tool: Add, start a session, "list my Posta channels", move the app, Repair, Remove. Also open the app from the disk image and see the message.
- [ ] **Step 3:** From the assistant, ask for a channel's statistics (needs a saved sign-in) and note whether macOS asks about the keychain. If it does, add one line to the screen saying so. Repeat with the signed build; until then list it in `STATUS.md` as unchecked.
- [ ] **Step 4:** Update the guide: buttons first, commands under "By hand", and "click Remove before uninstalling Posta".
- [ ] **Step 5:** `cargo test --workspace` and `pnpm test` → PASS. Commit "Docs: one-click assistant setup".
