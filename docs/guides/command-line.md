# Type `posta` in a terminal

Posta comes with a command-line program, `posta`. It works on the same posts and channels as the app, so you, a script or an AI agent can write and schedule posts from a terminal. It is inside the app, where a terminal doesn't look, so you add it once.

Written on 2026-12-23.

## Add it

1. On a Mac, move Posta to your Applications folder and open it from there.
2. Open **Settings → Assistants** and click **Add the posta command**.
3. Open a **new** terminal window and type `posta status`.

"Added" means Posta looked where a new terminal looks, found this copy of `posta` first, and started it once.

| System | What the button does |
|---|---|
| macOS | Makes a link to the program inside Posta.app, in `/usr/local/bin`. New Macs search that folder already. On most of them it needs an administrator, so macOS shows its own password window; Posta never sees the password. If your terminal already searches a folder of yours, such as `~/.local/bin`, the link goes there and no password is needed |
| Windows | Puts Posta's install folder on your own `PATH`. No administrator needed. Terminals that were already open don't see it |
| Linux, `.deb` or `.rpm` | Nothing to do: the package already installs `/usr/bin/posta` |
| Linux, AppImage | Can't add it. Use the `posta` program from the separate command-line download |

Updating Posta needs nothing: the command always starts the installed version.

## What you may see

| You see | What to do |
|---|---|
| Points to a different copy of Posta | You moved Posta, or have two copies. **Repair** uses the one that is open |
| You already have a command named posta | It isn't this app's. **Replace** asks once more, and keeps the old one beside it as `posta-old` |
| Another command named posta comes first | It is in a folder Posta doesn't use, so Posta leaves it alone. Rename or remove it yourself, then **Check again** |
| It is in a folder, but a new terminal doesn't look there | Add the line shown to the file shown. Posta doesn't edit your shell's settings itself |
| Posta couldn't check whether a new terminal finds it | Your shell didn't answer. Open a terminal and try `posta status` |
| No password was given | Nothing was changed. Click the button again, or run the command shown yourself |

## Remove it

Click **Remove** in Settings → Assistants. Only Posta's own link (or `PATH` entry) goes. **Do this before you uninstall Posta**; uninstalling doesn't do it for you.

## From a terminal

The same three things, for when you have no window. The first time, use the program's full path:

```sh
/Applications/Posta.app/Contents/MacOS/posta command add
posta command status     # what a new terminal does with `posta`
posta command remove
```

`posta command add` never replaces another program named `posta`; `--replace` does, and keeps the old one. `--json` gives the details.

An assistant connected through [MCP](mcp.md) can check this with `terminal_command_status` and tell you what to do. It can't add or remove the command: that changes your computer, not Posta.
