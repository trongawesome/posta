# What Posta takes from Pond

Pond (github.com/raphaelsalaja/pond, MIT; Allo font OFL) is an Electron app whose
look and in-app agent ("Fish") we want to learn from. Studied at commit 8db5735
(2026-12-11). Anything we copy (tokens, icon rules) must keep its MIT notice in
`NOTICE`.

## 1. Design language

**Feel:** quiet, warm-neutral greys, almost no colour except one accent and the
content itself. Hairlines instead of boxes. Small type, generous rows.

### Window layout (see `apps/website/app/content/scenes/hero.png`, `page-fish.png`)

```
┌ title bar 48px: ● ● ●  [sidebar] ← →   [search] [+]   breadcrumb ......... [inspector] ┐
│ rail │ ┌ raised white sheet (radius ~12, hairline + contact shadow) ──────────────────┐ │
│ 48px │ │ list pane ~380px │ main pane (flex)                │ inspector ~440px       │ │
│ icons│ │ 48px pane header │ 48px pane header: title … [⋯]  │ 48px header: tabs [×]  │ │
│      │ │ rows 36–40px     │ content / chat                  │ sections: label + [+]  │ │
│ logo │ └──────────────────┴─────────────────────────────────┴────────────────────────┘ │
└──────┴──────────────────────────────────────────────────────────────────────────────────┘
```

- Window chrome and rail sit on `background-secondary` (#f7f7f7); the work area is
  one white sheet inset 16px (`--ds-mac-inset`), panes split by 0.5px hairlines.
- Rail: icon-only sections, the selected one in a white raised tile; a small blue
  dot for "something new". App logo at the bottom.
- Every pane header is 48px: title left at 16/14px, actions right as ghost icon
  buttons (`+`, `⋯`, `×`).
- Inspector: section label (14px medium) with a `+` at the right, content in a
  hairline card or a dashed empty box ("No Tags Selected").
- Selected list row: grey fill `surface-secondary`, radius 8, never a coloured bar.

### Tokens (`packages/theme/src`)

| Group | Values |
|---|---|
| Background (light) | primary #fff, secondary #f7f7f7, tertiary #eee, inverse #1b1b1b |
| Surfaces | black at 3.2% / 6.7% / 10.6% (hover, selected, pressed) |
| Borders | subtle 10.6%, strong 15.3%; width **0.5px** |
| Text | #1b1b1b, #393939, #5f5f5f |
| Accent | #0078d6 (P3 version too); danger #e62431 |
| Dark | bg #0a0a0a / #0f0f0f / #151515, elevated #1c1c1c, text #eee / #c2c2c2 / #979797 |
| Type | 10/14 micro, 11/16 mini, 12/18 small, **13/20 body**, 14/24 heading, 16/22 title, 20/26 display |
| Weights | 400, 450, 500, 550, 600 (variable font, so in-between weights) |
| Radius | 4, 6, 8, 10, 12, 16, full |
| Space | 2, 4, 6, 8, 12, 16, 24 |
| Control heights | 24, 28, 32; title bar 48 |
| Motion | 80 / 150 / 200 / 250 / 350ms; snap `cubic-bezier(.22,1,.36,1)`; menus use spring curves (`linear(...)`) |
| Shadows | in-page surfaces: hairline + tiny contact shadow; only menus, popovers and dialogs cast a real drop |

Fonts: **Allo** (OFL, geometric grotesk, `"ROND" 25`, `ss01 ss03`), Inter as a
fallback for missing glyphs, JetBrains Mono for code.

### Icons (`packages/icons/style.md`, `icon-spec.md`)

18×18 grid, **1.25 stroke**, round caps and joins, line only (never filled
variants), 1.75 padding, circles as containers before squares, solid dots,
outward arrows point up-right, "no icon louder than its label". Lucide (what
Posta uses now) is close: set `strokeWidth={1.25}` at 18px, or 1.5 at 16px.

### Components worth matching

Button (primary pill accent, secondary white with hairline, tertiary grey fill,
ghost, danger), chip with ×, toggle group, segmented tabs, pane header,
sidebar row with count, settings card, empty state (dashed box), toast, menu,
dialog, prompt/question card, chat message bubble, composer with round `+` and
round send button. Pond has light and dark screenshots of each in
`packages/ui/src/__screenshots__/conformance.browser.test.tsx/`.

### Applying it to Posta

1. Port the tokens into `apps/desktop/src/index.css` as `--ds-*` CSS variables
   (Tailwind v4 `@theme` can map them), light and dark.
2. Bundle Allo + Inter (OFL) and set 13px body.
3. Rebuild the shell: title bar with traffic-light inset, 48px rail
   (Calendar, Posts, Media, Analytics, Agent, Channels, Settings), white sheet with
   list / main / inspector panes.
4. Restyle `components/ui.tsx` primitives first, then each screen.

## 2. How Fish works and what Posta should build

### Pond's design

- **Your own AI, three ways:** a signed-in CLI (`claude`, `codex`), an on-device
  or local model (Apple, Ollama, LM Studio), or an API key (OpenRouter, DeepSeek,
  Cerebras...). No Pond AI account. This matches Posta's "AI is always the user's
  own" rule.
- **The CLI is used as a brain only.** `cli-runtime.ts` runs `claude --print
  --output-format json --json-schema <schema> --tools "" --strict-mcp-config
  --permission-mode dontAsk --system-prompt <protocol>`, in an empty temp folder,
  with no user config. The model returns
  `{ text, messages[], toolCalls[{name, arguments}] }`. **Pond runs the agent loop
  itself**: it executes the tool calls, puts the results back in the prompt and
  calls the CLI again until there are no more tool calls. So all providers
  share one tool set and one loop (Vercel AI SDK `LanguageModel` adapter in
  `cli-language-model.ts`).
- **Review before change:** tools that read run straight away. Tools that change
  anything become *proposed changes* (`review.ts`, status pending → applied /
  dismissed / undone) shown as cards in the chat, which the user applies or undoes.
- **Several named agents ("fish")**, each with its own instructions, memory,
  allowed folders and tags, and **routines** (triggers: manual, schedule,
  new saves, inbox).
- **Chat UI:** list of fish and threads on the left, the thread in the middle
  (rich answers with inline save cards and citations, tool-step status lines,
  question cards, queued messages), and the fish's settings in the inspector.
- **Both directions of MCP:** Pond runs an MCP server (`mcp/server.ts`, with a
  skill and prompts) and has one-click install for Claude Code, Cursor, Codex,
  Gemini CLI, OpenCode, Claude Desktop and VS Code (`mcp-hosts.ts`). Fish can also
  *use* MCP servers the user adds (`fish-mcp/`).

### What Posta already has

- `posta-core/src/ai.rs`, `ai_cli.rs`, `ai_local.rs`, `ai_apple.rs`: the same
  provider set (Anthropic, OpenAI-compatible, local, Apple, Claude Code, Codex,
  Gemini CLI), already isolated the same way (temp folder, `--tools ""`,
  `--strict-mcp-config`). Today it only does one-shot rewrite, generate, split
  and thread.
- `posta-mcp`: about 40 tools (posts, channels, media, library, plugs, relay,
  replies, workspaces) for external agents.

### Status (2026-12-11)

Built: the shared tool registry (posta-mcp as a library, run in-process by `crates/posta-agent`), the agent loop with JSON replies for every provider, proposal cards with Apply / Open in composer / Dismiss, the Assistant page, attachments, picture generation (`generate_image`), and conversations kept in the workspace. Not yet: web research tools, routines, one-click MCP install. User docs: [AI.md](AI.md), [guides/assistant.md](guides/assistant.md), [guides/mcp.md](guides/mcp.md).

### What to build (in this order)

1. **Shared tool registry in `posta-core`.** Move the MCP tool definitions into
   one place both `posta-mcp` and the in-app agent use, each marked *read* or
   *change*.
2. **Structured-reply mode for every provider.** CLI: `--json-schema` (Claude),
   `--output-schema` (Codex). APIs: native tool calling. Local or Apple: a JSON
   schema prompt.
3. **Agent loop** in Rust (`agent.rs`): it runs read tools, turns change tools
   into proposals, has a step cap and Stop, and stores threads in SQLite.
4. **Proposal cards**: "Schedule 3 posts to Instagram and LinkedIn, Tue 9:00".
   Apply / Edit in composer / Dismiss, with undo. Publishing and scheduling are
   never automatic unless the user turns that on per agent.
5. **Research tools**: fetch a URL, read the user's RSS feeds and library, and
   (optional) a web search through the user's own key. Results are untrusted data.
6. **Agent pane** in the new shell: rail item "Agent", threads list, chat,
   inspector (instructions, channels it may use, routines).
7. **Routines** reusing the scheduler and automation: for example, "every Monday
   draft 5 posts from my RSS feed and leave them for review".
8. **One-click MCP install** in Settings for Claude Code, Codex, Cursor and
   Claude Desktop (write their config, like `mcp-hosts.ts`).
