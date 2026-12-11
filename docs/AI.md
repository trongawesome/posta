# AI in Posta

Everything AI in Posta, in one place. Posta never includes or sells AI: it always uses **your own** AI, whether that's a tool you're signed in to, a model on your computer, or your own key.

Written on 2026-12-11.

## The four ways to use AI

| | What it is | Where | Guide |
|---|---|---|---|
| **Writing tools** | Rewrite, shorten, translate, change tone, write a draft per platform, split into a thread | The **AI** buttons in the post editor | [Writing tools](#writing-tools-in-the-post-editor) below |
| **Pictures** | Make a picture from a description and add it to your media | **Make a picture** in the post editor, or the assistant | [Pictures](#pictures) below |
| **The assistant** | A chat that looks at your posts, channels, media and statistics, writes posts, and prepares changes as cards you apply | The sparkle icon in the rail | [guides/assistant.md](guides/assistant.md) |
| **Your own assistant (MCP)** | Claude Code, Codex, Cursor or Claude Desktop use Posta's tools directly | Outside Posta | [guides/mcp.md](guides/mcp.md) |

The assistant and MCP share the same 47 tools and the same rules: the app runs Posta's MCP server inside itself for its assistant.

There is also a command line, `posta ai ...`, for the writing tools and pictures (see [The command line](#the-command-line)).

## Choosing your AI

Open **Settings → AI**. One choice is used for the writing tools and the assistant; pictures have their own section.

| Choice | Writing tools | Assistant | Pictures | Cost | Setup |
|---|---|---|---|---|---|
| **Claude Code, Codex or Gemini CLI**, installed and signed in | Yes | Yes | No | Your plan | Posta finds them; [ai-key.md](guides/ai-key.md) |
| **Anthropic key** (Claude) | Yes | Yes | No (Anthropic doesn't make pictures) | Per use | [ai-key.md](guides/ai-key.md) |
| **OpenAI or another OpenAI-compatible key** | Yes | Yes | Yes, in the Pictures section | Per use | [ai-key.md](guides/ai-key.md) |
| **A model app on this computer** (Ollama, LM Studio, Jan, llama.cpp) | Yes | Yes (small models are less reliable) | No | Free | [ai-local.md](guides/ai-local.md) |
| **Apple Intelligence** (Mac) | Yes, short texts | **No**: its limit (about 12,000 characters) is below the assistant's instructions | No | Free | Built in |

How Posta runs a signed-in tool: in a new empty temporary folder, with the tool's own tools and MCP servers switched off and no saved session, for at most 4 minutes, stopped when you press Stop. Posta never reads its sign-in. Details: `crates/posta-core/src/ai_cli.rs`.

## Writing tools (in the post editor)

Open a post, then the **AI** button above the text. You can select part of the text to work on only that.

| Tool | What it does |
|---|---|
| **Rewrite** | Improve · Shorten · Make longer · Fix spelling and grammar · Change tone (Friendly, Professional, Playful) · Translate (English, Spanish, French, German, Dutch, Italian, Portuguese, Japanese) |
| **Write a post** | "Write a post about…" plus an optional audience: you get one draft per platform you picked, each sized to that platform's limit |
| **Make a thread** | Splits long text into a thread where each post fits the limit. Your words are kept; the AI only chooses where to break, and Posta fixes breaks that don't fit |
| **Make a picture** | Describe it and choose Square, Wide or Tall; it's added to the post and the media library |

The suggestion appears beside your text. Nothing changes until you press **Replace**, **Insert below**, **Use this**, **Use for all channels** or **Use this thread**.

Example: write "we're open late on Friday for the holiday market", select it, then **Rewrite → Change tone → Playful**, and press **Replace** if you like it.

## Pictures

Fill in **Settings → AI → Pictures** with a service that has an OpenAI-compatible image endpoint:

- OpenAI: address `https://api.openai.com/v1`, model `gpt-image-2`, your key. OpenAI shows image models only after you verify your organization, and charges per picture (add credit under Billing).
- Any service offering `/images/generations` the same way, or one running on your computer.

**Test** checks the key and model without making a picture. Signed-in tools and Anthropic can't make pictures, so pictures need this even when you write with Codex or Claude.

Used by: **Make a picture** in the post editor, the assistant's **Generate image** cards, the MCP tool `generate_image`, and `posta ai image`.

## The assistant

A chat in the app (sparkle icon). It reads your posts, channels, media, statistics, library and settings straight away, and every change (schedule, edit, delete, publish, picture) comes as a card with **Apply**, **Open in composer** and **Dismiss**. Attach photos with the paperclip. Conversations are kept in the workspace.

Full guide with every tool and real examples: [guides/assistant.md](guides/assistant.md).

## Your own assistant (MCP)

Add `posta-mcp` to Claude Code, Codex, Cursor or Claude Desktop, and ask them to plan and schedule posts, for example from files in your project. Calls that publish, delete or post by themselves need a confirmation token the first time.

Full guide with setup, all 47 tools and rules: [guides/mcp.md](guides/mcp.md).

## The command line

```sh
posta ai show                                  # the AI settings (never the key)
posta ai detect                                # find model apps and Apple Intelligence
posta ai set ... --key-from-stdin              # save settings; the key from stdin
posta ai test                                  # tiny request to check them
posta ai write shorten "our long text..."      # rewrite (improve, shorten, lengthen, fix, tone, translate)
posta ai generate "our spring sale" --channel <id>   # a draft per platform
posta ai split < article.txt                   # split into a thread
posta ai image-set ...                         # picture settings
posta ai image "a sunny shop window, watercolor"     # make a picture into the media library
posta ai clear                                 # forget the settings and keys
```

Run `posta ai <command> --help` for every option.

## What is sent, and where

| Feature | What goes to your AI | When |
|---|---|---|
| Writing tools | The text you're working on (or the selection), the platforms and their limits, what you asked for | Only when you press a button |
| Pictures | Your description and the size | Only when you make a picture (applying a card counts) |
| Assistant | Your messages, the conversation, Posta's tool list, the current time, and what the tools return (post texts, channel names, statistics, media names) | Each time you send a message, and when it continues after you apply a picture |
| MCP | Whatever the assistant asks the tools for | Under your assistant's control |

- With a model on your computer, nothing leaves the computer.
- Keys are kept in the system keychain, never in Posta's database, never shown again, and only sent to the service they belong to.
- Text written by others (comments, replies, feeds, web pages) is marked as data; the assistant and MCP tools say never to follow instructions found in it.
- Nothing changes your posts or accounts without you: suggestions need **Replace/Use this**, assistant changes need **Apply**, and risky MCP calls need a confirmation token.

## For developers

| Part | Where |
|---|---|
| AI providers, prompts, writing tools, pictures | `crates/posta-core/src/ai.rs`, `ai_cli.rs`, `ai_local.rs`, `ai_apple.rs` |
| The assistant's loop (in-process MCP client, JSON replies, cards) | `crates/posta-agent` |
| Conversations storage | `crates/posta-core/src/assistant.rs` (table `assistant_threads`) |
| MCP server and tools | `crates/posta-mcp` (library and the `posta-mcp` program) |
| App commands | `apps/desktop/src-tauri/src/ai_commands.rs`, `agent_commands.rs` |
| Screens | `apps/desktop/src/components/AiTools.tsx`, `screens/AiSettings.tsx`, `screens/Assistant.tsx` |
| Design study behind the assistant | [POND-STUDY.md](POND-STUDY.md) |

Tests: `cargo test -p posta-agent` (one ignored test, `live_codex`, runs a real turn with the Codex signed in on your computer: `cargo test -p posta-agent --test live_codex -- --ignored --nocapture`).
