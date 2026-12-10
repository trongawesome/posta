# Posta

Posta is a desktop app for writing social media posts and scheduling them to be published later. It runs on your own computer for a single person: your posts, media and account sign-ins stay on your machine, and there is no Posta account or server.

Posta also has a command-line program (`posta`) and an MCP server (`posta-mcp`) so that AI assistants such as Claude Code, Codex and Cursor can draft and schedule posts for you.

## Status

Posta is in early development. There is no released version and no installer to download yet; to try it you have to build it from source (below). Expect missing features and breaking changes.

Seven platforms have code in Posta:

| Platform | How you connect it |
|---|---|
| X | Your own X developer app, then sign in |
| LinkedIn | Your own LinkedIn developer app, then sign in |
| Facebook Pages | Your own Meta developer app, then sign in and choose Pages |
| Instagram | Your own Meta developer app, then sign in and choose accounts. Photos need a storage bucket |
| TikTok | Your own TikTok developer app, then sign in. Photos need a storage bucket |
| Bluesky | Your handle and an app password |
| Mastodon | Your server's address and an access token |

All seven are tested only against stand-in servers that imitate each platform's documented API. None has been verified against the live service yet, so expect problems the first time you use one for real. Per-platform state, limits and what is still missing are in [`docs/PLATFORM-STATUS.md`](docs/PLATFORM-STATUS.md). Step-by-step setup for each platform is in [`docs/guides/`](docs/guides/).

Other things to know:

- Posts are only published while something on your computer is running Posta's scheduler: the desktop app, or `posta daemon`. If your computer is off or asleep at the scheduled time, the post goes out when Posta next runs; a post more than 10 minutes late waits for you to send or skip it. The exception is a post you let your own relay send ([docs/guides/relay.md](docs/guides/relay.md)):

  | Platform | The relay sends it while your computer is off |
  |---|---|
  | Instagram, Threads | Yes, with pictures, video and carousels (files from your R2 media bucket) |
  | X | Text and pictures up to 5 MB; not video or GIFs |
  | Bluesky | Text, mentions and pictures; not video or GIFs |
  | Mastodon | Threads, with pictures and video (single posts are held by Mastodon itself) |
  | Facebook | Held by Facebook itself |
  | LinkedIn, TikTok | No: these need your computer on (the guide says why) |
- On Linux, account sign-ins are kept by the Secret Service (GNOME Keyring, KWallet or another provider), which must be installed and running. Posta has not been built or tested on Linux yet.

## Build and run from source

You need:

- **Rust** (1.85 or newer), installed with [rustup](https://rustup.rs). The repository's `rust-toolchain.toml` picks the right toolchain and installs `rustfmt` and `clippy`.
- **Node.js 22** and **pnpm** (`npm install -g pnpm`, or see [pnpm.io](https://pnpm.io/installation)).
- The system packages Tauri needs on your operating system:

**macOS**

```sh
xcode-select --install
```

**Windows**

- Microsoft C++ Build Tools, with the "Desktop development with C++" workload ([download](https://visualstudio.microsoft.com/visual-cpp-build-tools/)).
- Microsoft Edge WebView2. It is already part of Windows 10 (version 1803 and later) and Windows 11.
- When rustup asks, use the default MSVC toolchain (`x86_64-pc-windows-msvc`).

**Linux (Debian, Ubuntu)**

```sh
sudo apt update
sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev \
  libssl-dev libayatana-appindicator3-dev librsvg2-dev
```

**Linux (Fedora)**

```sh
sudo dnf check-update
sudo dnf install webkit2gtk4.1-devel openssl-devel curl wget file libappindicator-gtk3-devel \
  librsvg2-devel libxdo-devel
sudo dnf group install "c-development"
```

**Linux (Arch)**

```sh
sudo pacman -Syu
sudo pacman -S --needed webkit2gtk-4.1 base-devel curl wget file openssl appmenu-gtk-module \
  libappindicator-gtk3 librsvg xdotool
```

For other distributions see Tauri's [prerequisites page](https://v2.tauri.app/start/prerequisites/).

### Run the desktop app

```sh
git clone <repository-url> posta
cd posta/apps/desktop
pnpm install
pnpm tauri dev
```

The first build takes several minutes. To make installers for your own system instead (a `.app` and `.dmg` on macOS, `.msi` and `.exe` on Windows, `.deb`, `.rpm` and `.AppImage` on Linux):

```sh
cd apps/desktop
pnpm tauri build
```

The installers are written to `target/release/bundle/`. They are not code-signed, so macOS and Windows will warn when you open them on another computer.

If you have `make`, the same commands are available from the repository root: `make dev`, `make package`, `make build`, `make test`, `make lint` (run `make help` for the list). `make package` also puts the `posta` and `posta-mcp` programs inside the app.

### Build the command-line programs

```sh
cargo build --release -p posta-cli -p posta-mcp
```

This produces `target/release/posta` and `target/release/posta-mcp` (with `.exe` on Windows). Copy them somewhere on your `PATH` if you want to run them by name.

## Using the command line

`posta` works on the same data as the desktop app.

```sh
# Which platforms are available, and what each needs to connect
posta providers

# Connect a Bluesky account (create an app password in Bluesky under
# Settings > Privacy and security > App passwords)
posta channels add bluesky \
  --field service=https://bsky.social \
  --field identifier=you.bsky.social \
  --field password=xxxx-xxxx-xxxx-xxxx

# Connect a Mastodon account
posta channels add mastodon \
  --field instanceUrl=https://mastodon.social \
  --field accessToken=...

# List channels and their ids
posta channels list

# Schedule a post (time in RFC 3339 format), publish one now, or save a draft
posta post create --channel <channel-id> --text "Hello" --at 2026-12-24T09:00:00+01:00
posta post create --channel <channel-id> --text "Hello" --media photo.jpg --now
posta post create --channel <channel-id> --text "Hello" --draft

# See what is scheduled, and the scheduler's state
posta post list --status scheduled
posta status

# Posts that were missed by more than the catch-up window
posta post late
posta post resolve <post-id> send     # or: skip (turns it back into a draft)

# Publish while this computer is off: a relay in your own Cloudflare account
# (see docs/guides/relay.md; the token is read from stdin, never a flag)
posta relay guide
pbpaste | posta relay setup --token-from-stdin
posta relay status

# Publish scheduled posts without the desktop app, until Ctrl-C
posta daemon
```

Every command accepts `--json` for machine-readable output and `--data-dir <folder>` to use a different data folder. Run `posta <command> --help` for details.

## Connecting an AI assistant (MCP)

`posta-mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server that talks to the assistant over standard input and output. It works on the same data as the desktop app. The assistant can draft, check, schedule, edit, reschedule and delete posts; it never publishes by itself. Posts are only sent while the desktop app or `posta daemon` is running, and tool results say when neither is.

Tools:

| Tool | What it does |
|---|---|
| `list_channels` | Connected channels, each platform's rules (character limit and how it counts, text format, threads, media, storage bucket, per-post settings) and the current time in your timezone |
| `list_platforms` | Every supported platform and whether you have a channel on it |
| `get_setting_options` | Valid choices for a per-post setting that depends on the account (for example TikTok privacy) |
| `validate_post` | Checks a post without saving it: every problem per channel, character counts, and whether it is sent from this computer or by the platform |
| `create_post` | Creates a draft or scheduled post on several channels, with per-channel text and settings, media and a thread of replies with delays |
| `list_posts` | Posts in a time window, filtered by status or channel, with short previews and pages |
| `get_post` | One post in full, with its thread, the publish attempt log and what to do next |
| `update_post` | Edits or reschedules a post that has not been published, or retries a failed one |
| `delete_post` | Deletes a post and its thread |
| `import_media`, `list_media` | Adds a file from your computer to the media library; lists the library |
| `scheduler_status` | Whether the app or daemon is running, the next post and late posts |
| `list_posts_needing_attention` | Late, failed and needs-review posts |
| `resolve_late_post` | Sends a late post now or turns it back into a draft |
| `relay_status`, `relay_setup_guide`, `relay_check` | Publishing while your computer is off: the relay's state, the setup steps to coach you through, and a health check |
| `relay_update`, `relay_remove` | Updates or removes the relay in your Cloudflare account (always confirmed first) |

Rules the server enforces:

- Times must carry a timezone offset (`2026-12-24T09:00:00+01:00` or `2026-12-24T08:00:00Z`). A time without one is rejected, and the error suggests the same time in your computer's timezone.
- A call that publishes now or within 15 minutes, changes a post that is about to go out, sends a failed, needs-review or late post again, deletes anything, or creates or changes something that posts by itself (a recurring post, a plug rule) is refused the first time, with a one-time `confirmationToken` and a sentence saying exactly what would happen. The assistant should show you that and call again with the token only after you agree. The token works once, for 5 minutes, and only for that exact call. This cannot prove you agreed (the assistant holds the token); it makes each such step a second, deliberate call that you can see.
- `import_media` reads only files in your home folder, not in hidden folders (names starting with a dot) and not in Posta's own data folder; images up to 50 MB and videos up to 1 GB, regular files only. To let it read another folder, add `--allow-import-from <folder>` (repeatable) to the server's command.
- Connecting accounts, signing in to platforms and setting up a storage bucket are only possible in the desktop app. The server never returns credentials.
- Setting up the relay (publishing while your computer is off, [docs/guides/relay.md](docs/guides/relay.md)): the assistant can walk you through it with `relay_setup_guide` and check it with `relay_check`, but it never sees the Cloudflare token. You paste the token into the app (Settings, Computer off), or run `posta relay setup --token-from-stdin` in your own terminal.

Build it (see above), then ask it for the exact setup for your assistant. It prints commands that contain the full path to the program you ran:

```sh
posta-mcp --print-config claude    # Claude Code
posta-mcp --print-config codex     # Codex
posta-mcp --print-config cursor    # Cursor
```

Example output, for a copy at `/usr/local/bin/posta-mcp`:

**Claude Code**

```text
# Register Posta with Claude Code (available in every project):
claude mcp add --scope user --transport stdio posta -- /usr/local/bin/posta-mcp

# Or, for one project only, put this in .mcp.json at the project root:
{
  "mcpServers": {
    "posta": {
      "args": [],
      "command": "/usr/local/bin/posta-mcp",
      "type": "stdio"
    }
  }
}
```

**Codex**

```text
# Register Posta with Codex:
codex mcp add posta -- /usr/local/bin/posta-mcp

# Or add this to ~/.codex/config.toml:
[mcp_servers.posta]
command = "/usr/local/bin/posta-mcp"
args = []
```

**Cursor**

```text
# Add this to ~/.cursor/mcp.json (all projects) or .cursor/mcp.json (one project).
# If the file already has an "mcpServers" object, add the "posta" entry to it.
{
  "mcpServers": {
    "posta": {
      "args": [],
      "command": "/usr/local/bin/posta-mcp",
      "type": "stdio"
    }
  }
}
```

If you set `POSTA_DATA_DIR` before running `--print-config`, the printed setup passes the same folder to the server.

Each MCP server works in one workspace: the current one, or the one named with `--workspace`. To let an assistant reach several workspaces, register one server per workspace: `posta-mcp --print-config claude --workspace "Client A"` prints the setup for a server named `posta-client-a`.

## Where your data is stored

Everything is kept in one folder on your computer:

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/posta` |
| Windows | `%APPDATA%\posta` |
| Linux | `$XDG_DATA_HOME/posta`, usually `~/.local/share/posta` |

It holds `posta.db` (an SQLite database with your channels, posts and schedule) and `media/` (copies of the images you attach). To use another folder, set the environment variable `POSTA_DATA_DIR` or pass `--data-dir` to `posta`.

That folder is the **Default workspace**. Other workspaces (Settings → Workspaces, or `posta workspaces create`) each get their own folder under `workspaces/` in it, with their own database and media, and `workspaces.json` lists them. `posta --workspace "Client A" …` works in one of them for a single command; `posta workspaces use "Client A"` makes it the current one.

Passwords and tokens for your accounts are not in that folder. They are stored in the operating system's credential store under the service name `posta` (`posta.workspace.<id>` for workspaces other than Default): the Keychain on macOS, Credential Manager on Windows, and the Secret Service on Linux (GNOME Keyring, KWallet or similar; untested, see above). For testing or headless machines, `POSTA_SECRETS=file` stores them in `secrets.json` in the data folder instead (readable only by your user on macOS and Linux), and `POSTA_SECRETS=memory` keeps them only until the program exits.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). How the project is tested is described in [docs/TESTING.md](docs/TESTING.md), and how releases are made in [docs/RELEASING.md](docs/RELEASING.md).

## Licence

Posta is free software, licensed under the GNU Affero General Public License version 3 only (AGPL-3.0-only). See [LICENSE](LICENSE).

Parts of Posta's behaviour are derived from [Postiz](https://github.com/gitroomhq/postiz-app), which is also AGPL-3.0. Posta is an independent project and is not affiliated with or endorsed by Postiz. See [NOTICE](NOTICE).
