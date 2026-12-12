# Writing guides for the assistant (Instagram and TikTok)

Written 2026-12-12. Status: design, parked by the user on 2026-12-13 ("keep the plan there first"); not yet approved.

Idea for the later one-click setup project, not decided: next to the Claude Code connect button, an optional "also install the Instagram writing pack" checkbox that installs a reviewed, pinned version of the original pack for Claude Code users outside the app. Installing the pack into Posta's own assistant was considered and rejected (Claude-only, needs the assistant's tools and skills switched on, unreviewed third-party code, needs Python, no Posta or TikTok awareness).

## Intent

Posta's assistant should write Instagram and TikTok content as well as a creator who has installed a good writing skill, without the user installing anything. The know-how comes from Jake Schincariol's MIT-licensed [instagram-agent-skill](https://github.com/Jakeschincariol/instagram-agent-skill) (commit `d03c56b`, 2026-09-13): 13 Claude skills, 5 small Python checkers and their data files.

The why, in the user's words: "include this skill in our AI assistant, so people who never install this skill can get it directly when they install Posta. It would help people create better content for IG. Then they can ask AI to use Posta to post across platforms for them." And: "I think this skill can work for TikTok too."

So the flow is: ask the assistant for a Reel, caption, carousel, week plan…; it writes the way the pack teaches, checks its own drafts with exact tools, and schedules the result to every platform with Posta's existing tools.

## Who gets it

- **Posta's in-app assistant** (sparkle icon), with whatever AI the user picked in Settings → AI.
- **Anyone using `posta-mcp`** from Claude Code, Claude Desktop, Codex or Cursor. The guides and checks live in `posta-mcp`, which the in-app assistant also runs, so both get the same thing.

## Goals

1. The assistant knows, without being told, that Posta has writing guides, and loads the right one when a request needs it.
2. Drafts are checked with exact rules (not the AI's own guess) before the user sees them: caption cut-off, hashtag count, hook problems, spoken length, AI-sounding words and invisible characters.
3. Works with every AI Posta supports (signed-in CLIs, Anthropic, OpenAI-compatible keys, local models). Small local models may follow guides less well; that is accepted.
4. Instagram and TikTok both covered; where they differ, each has its own version.
5. The user's voice is learned once and reused, by the app's assistant and by MCP clients alike.
6. MCP clients get ready-made prompts (slash commands in Claude Code, menu items in Claude Desktop).

## Non-goals

- No checks or new UI in the post editor. **Decided by the user: "this should just be for assistant".**
- No Claude Code plugin for now. **Decided by the user: "skip claude code plugin first".**
- No browser research (`/ig-viral`'s collection step). Posta doesn't drive browsers.
- No comment inbox, no posting comments or DMs (already decided: no comment inbox).
- No editing the Instagram/TikTok profile itself; the profile guide only scores and suggests text.
- No new platforms; X, LinkedIn, Facebook get no dedicated guides in this work (the humanizer and general rules still apply to them).
- No bundled AI (standing decision: AI is always the user's own).

## Anti-goals (failure even if it works)

- **Invented facts.** A draft must never contain a number, client or result the user didn't give. Missing facts stay as `{{your number}}` and are pointed out.
- **Scores presented as predictions.** The pack's own test shows the hook score catches bad hooks (AUC 0.83) but can't pick winners (AUC 0.56). Output is warnings ("opens with a greeting"), with the score as secondary. Never "this will go viral".
- **Stale platform facts stated confidently.** Every platform number (feed cut-off, hashtag cap, caption length) lives in one place with the date it was checked.
- **Weaker safety.** Nothing about how Posta runs signed-in CLIs (`ai_cli.rs`: empty folder, tools and skills off) changes. Nothing publishes without the existing cards / confirmation tokens.
- **Burning the prompt budget.** Requests unrelated to writing ("move my Tuesday post") must not carry guide text.

## Constraints

- The in-app assistant puts instructions, tool list and conversation in one message capped at `MAX_PROMPT_CHARS = 56_000` (`crates/posta-agent/src/lib.rs`). The original guides are 3.4–7 KB each; loaded one or two at a time they fit, all of them don't.
- Tools marked read-only (`readOnlyHint`) run at once in the assistant; others become cards the user applies (`posta-agent`, `is_read`).
- `posta-mcp` uses `rmcp` 3.13; today it enables tools only (`ServerCapabilities::builder().enable_tools()` in `server.rs`). Prompts need enabling.
- Each workspace is a separate folder with its own `posta.db` (`posta-core/src/workspace.rs`), which has a `settings` table (`db.rs`: `get_setting` / `set_setting`).
- Licence: the pack is MIT; Posta is AGPL-3.0. Including it is fine; its copyright and licence text go into `NOTICE`.
- No Python at runtime: the checkers are rewritten in Rust.

## Approaches considered

| | What | Trade-off |
|---|---|---|
| **A. Guides on request + Rust check tools (chosen)** | Guides ship inside Posta; the instructions carry a short list; `read_guide` loads one when needed; the checkers become tools | Most work. Keeps almost all the depth on every AI, checks are exact, MCP clients get it free |
| B. One compact rule sheet always in the prompt | ~6,000 characters of condensed rules | Simple, best for small models, but loses hook formulas, rubric, method; costs space on every message |
| C. Guides on request, no tools | A without the checkers; the AI checks itself | Half the work, but AIs miscount characters; the most useful checks become guesses |
| Ruled out: ship the skill files for signed-in Claude Code to load | | Claude-only, and needs switching off Posta's CLI safety setup |

The user asked for the flow under A and went on to design within it; A is the approach.

## The design

### 1. Guides

Markdown files rewritten for Posta, compiled into the binary (`include_str!`), with a one-line description each.

| Guide id | From | Platforms | Notes |
|---|---|---|---|
| `video-script` | ig-reel | Instagram Reels, TikTok | Hook options from the formulas, script, on-screen text, timing. TikTok section where it differs |
| `caption` | ig-caption | Instagram, TikTok | Per-platform rules (cut-off, hashtags, search words) come from the platform facts, not the prose |
| `carousel` | ig-carousel | Instagram carousel, TikTok photo post | |
| `story` | ig-story | Instagram | |
| `plan-week` | ig-plan | both | Ends with Posta schedule cards per idea |
| `profile` | ig-profile | Instagram, TikTok | Separate rubric per platform |
| `repurpose` | ig-repurpose | both | |
| `review-results` | ig-audit | both | Uses Posta's own statistics tools instead of screenshots |
| `humanize` | ig-human | all | How and when to run the cleanup tool |
| `comment`, `reply`, `dm` | ig-comment, ig-reply, ig-dm | Instagram, TikTok | Text drafting only; the user pastes the post or comment and copies the answer out |
| — | ig-viral | — | Dropped (browser collection). Its "rank by multiple over the account's median" idea goes into `review-results` |

Rewriting means: Posta's voice and tools replace file paths, slash commands and Python calls; "copy and post it yourself" becomes "make a Posta card"; each guide stays roughly the original size or smaller (target under 7,000 characters).

### 2. Tools (in `posta-mcp`, all read-only, so they run at once)

| Tool | What it does | From |
|---|---|---|
| `read_guide(id)` | Returns the guide text. Unknown id → the list | new |
| `score_hooks(lines[])` | Five checks per hook, dealbreaker warnings, formula match | hookscore.py + hooks.json |
| `time_script(text, wpm?, target_seconds?)` | Beat sheet with timecodes and the four warnings | beats.py |
| `check_caption(text, platform, keywords?)` | What the feed shows before "more", and the pass/warn list | caption.py, per platform |
| `clean_text(text)` | Removes invisible characters, fixes typography, replaces stock phrases, flags structural tells; returns cleaned text, every change, and the five-check score before/after | humanize.py + detect.py + slop.json |
| `get_voice()` | The workspace's voice profile, or "none yet" | new |

Plus one change tool:

| `save_voice(text)` | Saves the voice profile. In the app it's a card the user applies, like every other change | new |

### 3. Data

- `hooks.json`, `slop.json` and the profile rubric ship as data (rubric split into Instagram and TikTok).
- **Platform facts** (feed cut-off length, hashtag cap, caption maximum, …) in one file per platform, each fact with a `checked` date. The tools and guides read from it; nothing hardcodes a number elsewhere.
- Voice profile: setting `writing.voice` in the workspace's `settings` table. One voice per workspace (decided by the user).

### 4. How the assistant finds them

- `posta-mcp`'s `INSTRUCTIONS` gain a short block: the guide list (id + one line), "for any request to write social content, read the matching guide first and the voice profile; run the check tools on drafts before showing them; never invent facts". Kept under ~1,500 characters so non-writing requests barely pay for it.
- If the user's own client already has a writing skill installed, the instructions say to follow the user's own and still use Posta's checks.

### 5. MCP prompts

Enable prompts in `posta-mcp` and offer: `reel`, `caption`, `carousel`, `plan_week`, `profile`, `repurpose`, `humanize`. In Claude Code they appear as `/mcp__posta__reel` (Claude Code builds that name; typing `/reel` finds it); in Claude Desktop by title. Each prompt takes an optional argument (the idea, the text) and expands to "read guide X, use the voice profile, …".

### 6. Credits

`NOTICE` gets the pack's MIT copyright and licence; each guide file has a one-line credit; `docs/AI.md` and `docs/guides/assistant.md` / `mcp.md` describe the guides and tools.

### 7. Calls made after the builder check (mine, for the user to check)

- **Platform facts scope.** The new facts file holds only the writing numbers (feed cut-off, hashtag cap, search-word advice). Limits Posta already enforces (e.g. `MAX_CAPTION = 2200` in `providers/instagram.rs`) are read from the existing provider code by the check tools, not copied, so there is one source each. Publishing and validation code is not moved.
- **Guides in the conversation.** A guide is sent to the AI in full only on the turn it was read; in later turns `render_conversation` shows it as one line ("read guide video-script"), and the AI reads it again if a follow-up needs it. Guides are kept under `MAX_RESULT_CHARS` (6,000), target about 5,500 characters.
- **Done means:** a fixed set of about 10 test requests (Reel, caption, carousel, week plan, profile, repurpose, humanize; Instagram and TikTok) gives drafts that pass the check tools and use the guides, on a signed-in Claude Code, a signed-in Codex and an OpenAI key. Local models: works, best effort, no bar. Checked by hand, results written in the docs.
- **Remembering the hook.** When the assistant schedules a post written from a hook formula, it adds a tag `hook: <formula name>` with the existing tag tools, so `review-results` can say which formulas work for this account. No new database field.

## Decided by the user

- Approach A; assistant only (in-app and MCP), not the editor.
- MCP prompts yes; Claude Code plugin not now.
- Cover TikTok as well as Instagram.
- **Languages: "English only for now."** Guides and checks are written for English. When the text isn't English, the language-neutral checks (caption cut-off, hashtag count, invisible characters) still run; the English-only ones (stock phrases, hook formulas, speaking-speed timing) are skipped and the tool says so; `clean_text` never rewrites non-English text. Other languages later.
- **One voice per workspace** (confirmed): setting `writing.voice`, no channel argument.
- One-click setup of the command line and MCP is a separate project, after this one, starting with **Claude Code and Codex**.

## Left to the builder

- File layout (guides under `posta-mcp` or `posta-core`), exact tool argument names and JSON shapes.
- How closely the Rust checks match the Python: recommended to record the Python outputs on a set of inputs and replay them as tests, as `posta-text` does with Postiz.
- How the assistant shows guide/check calls in the chat (existing read-tool display is fine).
- The TikTok specifics, researched and dated in the platform facts.
- Wording of guides, prompts and instructions (plain, Posta's voice).
