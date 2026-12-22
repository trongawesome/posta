# One-click setup for Claude Code and Codex

Written 2026-12-22. Status: approved by the owner (2026-12-22). Nothing here is built. Calls marked *(Claude's call)* are open to correction.

## Why

Posta's MCP server lets Claude Code and Codex plan, write and schedule posts. Today the person has to copy a command into a terminal, which Posta's non-technical users shouldn't have to do. The command Settings shows (`claude mcp add posta -- posta-mcp`) also fails for most people who installed the app: `posta-mcp` ships inside the app, but nothing puts it on the `PATH`.

## Goals

- In Settings → Assistants, one click adds Posta to Claude Code or Codex. No terminal.
- The screen shows the real state: not installed, not added, added, or pointing at a Posta that has moved.
- One click repairs or removes it.

## Non-goals

- Cursor and Claude Desktop buttons. They keep a copy box, with the correct full path.
- Installing Claude Code or Codex, or signing in to them.
- Putting `posta` or `posta-mcp` on the `PATH`.
- Installing writing guides or skills alongside it (a separate, parked design).
- One entry per workspace. `--workspace` stays a manual option.

## Anti-goals

- Changing or deleting an entry the person made without asking.
- Turning off the assistant's own permission questions. Posta never marks its tools as pre-approved.
- Showing "Added" when the assistant can't start the server.

## Approaches

| | How | Trade-off |
|---|---|---|
| **A. Run the tool's own command** (recommended) | Posta runs `claude mcp add …` or `codex mcp add …` | The tool writes its own config, so its format is its concern. Depends on the command's flags |
| B. Edit the config files | Posta writes `~/.claude.json` and `~/.codex/config.toml` | Works without the program, but Posta could damage a file that holds much more than MCP servers, and must follow every format change |
| C. Ship a Claude Code plugin | The person installs a plugin | Also carries prompts and skills, but covers Claude Code only and is another thing to publish. The owner has said not now |

## What the person sees

```
Use Posta from an AI assistant

Claude Code    ~/.local/bin                    Added ✓      [Remove]
Codex          ChatGPT.app                                  [Add Posta]

Posta opens the workspace that is current when the assistant starts.
Set up another assistant by hand ▸
```

| State | Shown | Button |
|---|---|---|
| Tool not found | "Not found on this computer" and a link to its install page | Check again |
| Found, no entry | Name and where it was found | **Add Posta** |
| Entry matches this Posta | "Added" | Remove |
| Entry points to a Posta that is gone or elsewhere | "Points to a different copy of Posta", with the path | **Repair** |
| An entry named `posta` that isn't Posta's server | "You already have a server named posta", with its command | Replace, after a second click |
| The command failed | The tool's own words, and the command to copy | Try again |

After adding: "Start a new Claude Code session, then ask: list my Posta channels."

The Activity box below it always says "No assistant activity yet", because nothing feeds it. Remove it until it is real *(Claude's call)*.

## How it works

1. **Find the tool** with the detection that Settings → AI already uses (`CliEnv` in `ai_cli.rs`). It covers the login shell's `PATH`, the usual install folders, and Codex inside ChatGPT.app.
2. **Find the server**: `posta-mcp` next to the running app. Run `posta-mcp --version` first and stop if it doesn't start.
3. **Read the state** with `mcp get posta`, run in an empty folder, and compare the command with step 2's path.
4. **Add**: `claude mcp add --scope user --transport stdio posta -- <path>`, or `codex mcp add posta -- <path>`. Arguments are passed directly, never through a shell. `POSTA_DATA_DIR` is passed on when set.
5. **Repair or replace**: Claude Code, remove then add, and put the old entry back if the add fails. Codex, add (it replaces).
6. **Read the state again**. "Added" is shown only from this reading.

Code: a new `assistant_setup` module in `posta-core`, three desktop commands (status, add, remove) and the `Assistants` section of `Settings.tsx`. The command building in `posta-mcp`'s `config.rs` moves to the core, so `--print-config` and the button can't disagree. All text goes into the 15 language files.

### Checked on 2026-12-22 (Claude Code 2.1.354 and Codex 0.176.0-alpha.10, throwaway configs)

- Claude Code: `add` with a name that exists exits 1 and changes nothing, so repair must remove first.
- **Codex: `add` with a name that exists silently replaces it.** Posta must read the state right before adding. Repair needs no remove.
- `get` exits 1 when there is no entry, in both. Codex's `get --json` gives the whole entry; Claude Code prints text with the scope and command.
- Codex's `remove` exits 0 even when there is nothing to remove, so only reading the state again proves anything.
- In an untrusted folder, `get` doesn't start the server, so reading the state is cheap.

### Not checked

- **Putting back a replaced Claude Code entry** with `add-json` from standard input: Claude Code refuses that inside one of its own sessions, so it has to be tried from Posta or a normal terminal.
- **The keychain**: `posta-mcp` is a different program from the app that saved the sign-ins, so macOS may ask for permission the first time a tool needs one (statistics, pictures, editing a live post). Test with a signed build. If it asks, the screen must say so beforehand.

## Cases to handle

- **App run from the disk image, or moved aside by macOS** (path under `/Volumes` or containing `/AppTranslocation/`): the path won't last. Say "Move Posta to Applications first" and don't add.
- **Linux AppImage**: its inner path changes at each start. Show the manual instructions only *(Claude's call)*. The `.deb` and `.rpm` installs work.
- **Development builds without `posta-mcp`**: "Not included in this build".
- **Custom config folders**: Posta removes `CLAUDE*` variables before running tools. For setup it must keep `CLAUDE_CONFIG_DIR` and `CODEX_HOME`, or the entry lands in the wrong config. The app doesn't see values set only in a shell profile, so read them from the login shell, as `PATH` is.
- **An entry with the same name in one project** (Claude Code's local or project scope) hides the user entry there. Posta changes user scope only.
- **Posta uninstalled**: the entry stays and the assistant reports a server that won't start. The guide says to click Remove first.

## Tests

- Core, with a fake program runner: each state above, exact arguments, paths with spaces, a failed add restoring the old entry, foreign entries untouched without confirmation, disk image paths refused.
- An opt-in test against the real Claude Code with a temporary `CLAUDE_CONFIG_DIR`.
- By hand in the packaged app: add, start a session, list channels, move the app, repair, remove.

## Release dependency

The button works only in builds that contain `posta-mcp` (`make package` and the release workflow already do this). The real test needs the signed app, so finish it together with Mac signing.

## Left to the builder

Wording, output parsing for each tool, timeouts, and layout within the existing Settings style.
