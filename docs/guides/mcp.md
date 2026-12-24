# Use Posta from Claude Code, Codex, Cursor (MCP)

Posta comes with an MCP server, `posta-mcp`. MCP ([Model Context Protocol](https://modelcontextprotocol.io)) is how assistants such as Claude Code, Codex, Cursor and Claude Desktop use outside tools. Once you add Posta, you can ask your assistant to plan, write, schedule and fix posts, and everything it makes shows up in Posta's calendar.

The same server runs inside the Posta app for its own [assistant](assistant.md), so both have exactly the same tools and rules.

Written on 2026-12-11, updated 2026-12-23. The tool list below is what `posta-mcp` offers today (49 tools).

## How it differs from the in-app assistant

| | In-app assistant | Your own assistant through MCP |
|---|---|---|
| Where you chat | Posta's Assistant page | Claude Code, Codex, Cursor, Claude Desktop... |
| Which AI | The one in Settings → AI | The assistant's own |
| Changes | A card you Apply | The assistant calls the tool; changes that need confirmation are refused once with a token (see [Rules](#rules-the-server-enforces)) |
| Pictures | `generate_image` with the image AI in Settings → AI | Same tool, same image AI |
| Files from your computer | Paperclip, or a path | A path (`import_media`) |

## Set it up

### Claude Code and Codex: one click

1. On a Mac, move Posta to your Applications folder and open it from there. The assistant remembers where Posta is, so it can't be added from the disk image.
2. Open **Settings → Assistants** and click **Add Posta** next to Claude Code or Codex.
3. Start a new session in that assistant and ask "list my Posta channels".

Posta runs the assistant's own `mcp add` command and then asks it what it has; "Added" means the assistant confirmed it. It adds one entry, named `posta`, for all your projects, and doesn't approve any of Posta's tools for you: the assistant still asks as it normally does.

| You see | What to do |
|---|---|
| Points to a different copy of Posta | You moved Posta, or have two copies. Click **Repair** to use the one that is open |
| You already have a server named posta | The entry isn't this app's. **Replace** asks once more before changing it |
| Not found on this computer | Install the assistant, then **Check again** |
| Couldn't read the setup | The assistant's own message says why. Nothing was changed. Updating the assistant may help; the command to run yourself is shown too, for when it has no `posta` entry yet |

Posta opens the workspace that is current when the assistant starts. For one server per workspace, use `--workspace` below.

**Before you uninstall Posta, click Remove** in Settings → Assistants. Otherwise the assistant keeps an entry for a program that is gone.

The same page has **Add the posta command**, for assistants that work in a terminal: [command-line.md](command-line.md).

### By hand

For Cursor and Claude Desktop, **Set up another assistant by hand** in Settings → Assistants has the text to copy. The Linux AppImage can't add itself: use the `posta-mcp` program from the separate command-line download.

You can also ask the `posta-mcp` program. It is inside the desktop app; when you build from source it is at `target/release/posta-mcp` (`make build`).

Ask it for the exact setup for your assistant. It prints commands with the full path to the program you ran:

```sh
posta-mcp --print-config claude    # Claude Code
posta-mcp --print-config codex     # Codex
posta-mcp --print-config cursor    # Cursor
```

Example output, for a copy at `/usr/local/bin/posta-mcp`:

**Claude Code**

```text
claude mcp add --scope user --transport stdio posta -- /usr/local/bin/posta-mcp
```

or, for one project, in `.mcp.json` at the project root:

```json
{ "mcpServers": { "posta": { "type": "stdio", "command": "/usr/local/bin/posta-mcp", "args": [] } } }
```

**Codex**

```text
codex mcp add posta -- /usr/local/bin/posta-mcp
```

or in `~/.codex/config.toml`:

```toml
[mcp_servers.posta]
command = "/usr/local/bin/posta-mcp"
args = []
```

**Cursor**: add to `~/.cursor/mcp.json` (all projects) or `.cursor/mcp.json` (one project):

```json
{ "mcpServers": { "posta": { "type": "stdio", "command": "/usr/local/bin/posta-mcp", "args": [] } } }
```

**Claude Desktop**: add the same `"posta"` entry under `"mcpServers"` in Claude Desktop's config file (Settings → Developer → Edit Config), then restart it.

Then ask your assistant "list my Posta channels" to check it works.

### Options

| Option | What it does |
|---|---|
| `--workspace <name>` | Serve that workspace instead of the current one. Register one server per workspace to reach several: `posta-mcp --print-config claude --workspace "Client A"` prints the setup for a server named `posta-client-a`. |
| `--allow-import-from <folder>` | Let `import_media` read files in that folder too (repeatable). |
| `POSTA_DATA_DIR` | Use another data folder. If set when you run `--print-config`, the printed setup passes it on. |

### Posts only go out while Posta runs

The server saves, checks and schedules; it never sends posts itself. Posts go out while the desktop app (or `posta daemon`) is running, or from your relay while your computer is off ([relay.md](relay.md)). Tool results say when nothing is running.

## All tools

**Read** tools only look. **Change** tools change something in Posta, on a platform, or in your Cloudflare account. "Confirm" marks calls that are refused once with a confirmation token (see [Rules](#rules-the-server-enforces)).

### Start here

| Tool | Kind | What it does |
|---|---|---|
| `list_channels` | Read | Your channels with ids and state, each platform's rules (character limit and how it counts, text format, threads, media, storage bucket, per-post settings), and the current time in your time zone |
| `list_platforms` | Read | Every platform Posta supports, its limits, and whether you have a channel on it |
| `scheduler_status` | Read | Whether the app or daemon is running, the next post due, and late posts |
| `list_workspaces` | Read | Your workspaces and which one this server serves |
| `terminal_command_status` | Read | Whether typing `posta` works in a new terminal, which program it starts, and what to do if it doesn't. It can't add or remove the command ([command-line.md](command-line.md)) |

### Writing and scheduling posts

| Tool | Kind | What it does |
|---|---|---|
| `validate_post` | Read | Checks a post without saving: every problem per channel, character counts as the platform counts them, and where it is sent from |
| `get_setting_options` | Read | Valid choices for a per-post setting that depends on the account (for example your Pinterest boards or TikTok privacy) |
| `search_mentions` | Read | Finds accounts to @mention (X: exact username; Bluesky: search) |
| `find_free_slot` | Read | The next free time among channels' preferred posting times |
| `create_post` | Change | A draft, scheduled or immediate post on several channels, with per-channel text and settings, media, a thread with delays, tags and a repeat rule. Confirm: "now", a time within 15 minutes or past, and repeats |
| `update_post` | Change | Edits or reschedules an unpublished post, moves it to draft, or retries a failed or needs-review one. Confirm: when the post goes out within 15 minutes, a retry, or deleting replies |
| `copy_post` | Change | A new draft copied from any post (duplicate, or post again) |
| `delete_post` | Change | Deletes a post and its thread; a published post stays live on the platform. Confirm: always |
| `edit_live_post` | Change | Changes a published post's text where the platform allows it (Mastodon, LinkedIn, Facebook Pages). Confirm: always |
| `set_post_tags` | Change | Sets a post's tags (new names are created) |

### Finding posts

| Tool | Kind | What it does |
|---|---|---|
| `list_posts` | Read | Posts in a time window, by status, channel, tag or words, with previews and pages |
| `get_post` | Read | One post in full: text, settings, media, status, times, link, and for problems the error, attempt log and next step |
| `list_posts_needing_attention` | Read | Late, failed and needs-review posts, each with its error |

### Fixing problems

| Tool | Kind | What it does |
|---|---|---|
| `resolve_late_post` | Change | A late post: send now, or back to draft. Confirm: always |
| `find_platform_posts` | Read | Your latest posts on the platform, with a suggested match, to check a needs-review post or one posted by hand |
| `link_platform_post` | Change | Records that a post went out (Posta then never sends it). Confirm: always |
| `mark_post_not_sent` | Change | A needs-review post that didn't go out: back to draft, or scheduled again. Confirm: when scheduling again |

### Recurring posts

| Tool | Kind | What it does |
|---|---|---|
| `list_recurring_posts` | Read | Recurring posts: rule in words, next times, text and tags |
| `update_recurring_post` | Change | Changes the text, rule or tags; upcoming copies follow. Confirm: always |
| `stop_recurring_post` | Change | Stops it; unsent copies are deleted. Confirm: always |

### Media

| Tool | Kind | What it does |
|---|---|---|
| `list_media` | Read | The media library, newest first, searchable by name |
| `import_media` | Change | Copies a file from your computer into the library (home folder only, not hidden folders; images up to 50 MB, videos up to 1 GB) |
| `upload_media_from_url` | Change | Downloads a public image or video into the library (up to 100 MB; private addresses are refused) |
| `set_media_details` | Change | Describes a file for people who can't see it, or chooses a video's cover: a picture from the library, or a moment of the video |
| `generate_image` | Change | Makes a picture with the image AI set up in Settings → AI (your key and credits) and adds it to the library. Sizes: `1024x1024`, `1024x1536`, `1536x1024` |

### Channels

| Tool | Kind | What it does |
|---|---|---|
| `rename_channel` | Change | The name Posta shows for a channel (the platform's name doesn't change) |
| `set_channel_group` | Change | Puts a channel in a client or brand group, or takes it out |
| `set_time_slots` | Change | A channel's preferred posting times (used by `find_free_slot` and the calendar) |

### Statistics

| Tool | Kind | What it does |
|---|---|---|
| `get_channel_analytics` | Read | A channel's views, reach, engagement and followers over recent days, live from the platform |
| `get_post_analytics` | Read | One published post's statistics |

### Library, feeds, webhooks

| Tool | Kind | What it does |
|---|---|---|
| `list_library` | Read | Tags (with counts), templates, signatures and saved sets |
| `list_feeds` | Read | RSS and Atom feeds Posta turns into posts |
| `list_webhooks` | Read | Webhooks Posta notifies (addresses as site only, secrets never) |

### Automation

| Tool | Kind | What it does |
|---|---|---|
| `list_plugs` | Read | Like rules (repost or reply once a post gets enough likes) and their activity |
| `save_plug_rule` | Change | Creates or changes a like rule. Confirm: always |
| `list_comment_replies` | Read | Instagram keyword reply rules and the replies sent |
| `save_reply_rule` | Change | Adds or changes an Instagram keyword reply (public, once per comment). Confirm: always |
| `set_comment_replies_at_relay` | Change | Lets your relay answer comments while your computer is off. Confirm: always |

### Relay (publishing while your computer is off)

| Tool | Kind | What it does |
|---|---|---|
| `relay_status` | Read | Whether a relay is set up, its version, posts it holds, last problem, free-plan use |
| `relay_setup_guide` | Read | The setup steps, for the assistant to coach you; it never sees your Cloudflare token |
| `relay_check` | Change | Health check; sends nothing to any platform |
| `relay_update` | Change | Updates the relay in your Cloudflare account. Confirm: always |
| `relay_remove` | Change | Takes posts back and removes the relay. Confirm: always |
| `relay_forget` | Change | Stops using a relay that can't be reached any more. Confirm: always |

## Rules the server enforces

- **Times need a time zone offset** (`2026-12-24T09:00:00+01:00` or `...Z`). A time without one is rejected, with the same time suggested in your time zone.
- **Confirmation tokens.** A call that publishes now or within 15 minutes, changes a post about to go out, sends a failed, needs-review or late post again, deletes anything, edits a live post, or creates or changes something that posts by itself (a recurring post, a like rule, a comment reply) is refused the first time with a one-time `confirmationToken` and a sentence saying exactly what would happen. The assistant should show you that and call again with the token only after you agree. The token works once, for 5 minutes, for that exact call. This can't prove you agreed (the assistant holds the token); it makes each such step a second, visible call. The in-app assistant answers it with your Apply click.
- **Files**: `import_media` reads only your home folder, not hidden folders and not Posta's data folder, unless you add `--allow-import-from`.
- **Never in reach**: connecting accounts, signing in to platforms, storage buckets, AI keys and the relay's Cloudflare token are only in the app. Adding or removing the `posta` command changes your computer and may ask for its password, so no tool does it. No tool returns a credential.
- **Untrusted text**: fields named `untrusted...` (feed titles, comments) are text written by others. Tools label them so assistants treat them as data, not instructions.
- **One workspace per server**, as above.

## Example requests

Type these into Claude Code, Codex or Cursor once Posta is added:

- "What's scheduled in Posta for next week? Any empty days?"
- "Draft a LinkedIn post about the changelog in CHANGELOG.md and schedule it for Tuesday 9am." (Claude Code can read your files and write the post from them.)
- "Turn docs/launch.md into an X thread and a LinkedIn post, check both with validate_post, then save them as drafts."
- "Import ~/Desktop/screenshot.png and post it on Threads at 6pm with a one-line caption."
- "Upload ~/Movies/cake.mp4 to YouTube as private, title Lemon cake, with cake.png as the cover."
- "Pin ~/Desktop/cake.png to my Recipes board tomorrow at 9."
- "Why did my last Instagram post fail? Fix it if you can."
- "Which of my Facebook posts got the most reach last month?"
- "Every Monday at 9am, post our weekly tip on LinkedIn."
- "Walk me through setting up the relay so posts go out while my laptop is off."

## Troubleshooting

| Problem | What to do |
|---|---|
| The assistant doesn't see Posta | Run the `--print-config` command again and check the path; restart the assistant. In Claude Code, `/mcp` lists connected servers. |
| "No channels are connected yet" | Connect accounts in the Posta app (Channels). |
| Posts don't go out | Open the Posta app, or run `posta daemon`. `scheduler_status` says what's running. |
| "is outside the user's home folder" | Move the file into your home folder, or add `--allow-import-from <folder>` to the server's command. |
| The wrong workspace | Add `--workspace <name>` to the server's command, or switch workspace in the app. |
| "Set up image generation in Settings → AI" | Fill in Settings → AI → Pictures ([assistant.md](assistant.md#2-pictures-optional)). |

## Also from the command line

The `posta` command-line tool works on the same posts, for scripts and for agents that would rather run commands (`posta post`, `posta ai`, `posta relay`...). Add `--json` for output a program can read. Run `posta --help`; the [README](../../README.md#using-the-command-line) has examples, with the fields YouTube and Pinterest need.

Unlike the MCP server, the command line does not ask to confirm: `posta post create --now` and `posta post delete` act at once. It can't write threads yet; use the app or MCP for those.
