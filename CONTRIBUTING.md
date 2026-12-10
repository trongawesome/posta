# Contributing to Posta

Thanks for helping. This file covers how the repository is laid out, how to build and check your changes, and the few rules that keep the code base coherent. Setup for your operating system is in [README.md](README.md).

By contributing you agree that your contribution is licensed under the GNU Affero General Public License version 3 only, the same as the rest of the project.

## Workspace layout

This is one Cargo workspace (root `Cargo.toml`) plus one pnpm project for the desktop interface.

| Path | What it is |
|---|---|
| `crates/posta-core` | The library that does all the work: SQLite database and migrations, the scheduler, the provider trait and one module per platform (`src/providers/`), media import, secret storage. |
| `crates/posta-cli` | The `posta` command-line program. Parses arguments and prints results. |
| `crates/posta-mcp` | The `posta-mcp` MCP server (stdio), plus `--print-config` for Claude Code, Codex and Cursor. |
| `crates/posta-text` | Post text handling ported from Postiz: composer HTML to plain text, markdown or platform HTML, mentions, links, character counting. Checked against recorded Postiz output (see below). |
| `apps/desktop` | The desktop app's interface: React, TypeScript, Vite, Tailwind. |
| `apps/desktop/src-tauri` | The Tauri 2 shell (crate `posta-desktop`): Tauri commands that call `posta-core`, and the bundle configuration in `tauri.conf.json`. |
| `docs/` | `PLAN.md` (what we are building and why), `CONTRACT.md` (the core API every front uses), `PLATFORM-RULES.md`, `UI-RESEARCH.md`, `TESTING.md`, `RELEASING.md`. |
| `.github/workflows/` | `ci.yml` (checks on every push and pull request) and `release.yml` (builds on a version tag). |
| `scripts/` | `prepare-sidecars.mjs` and `tauri.sidecars.conf.json`: bundle `posta` and `posta-mcp` inside the desktop app (see `docs/RELEASING.md`). |
| `Makefile` | Shortcuts for the everyday commands below. |

## Logic lives in posta-core; fronts stay thin

The CLI, the MCP server and the Tauri app are three fronts over the same library. The rule, from `docs/CONTRACT.md`:

- Anything that decides something (validation, scheduling, retries, what is sent to a platform, how text is converted, where files go) belongs in `posta-core` (or `posta-text` for text handling).
- A front only turns user input into a core call and the result into output: argument parsing, JSON shapes, printing, window events.
- If two fronts would need the same few lines, those lines belong in the core.
- New core methods are added to `docs/CONTRACT.md` under "As implemented". Tauri command names match core method names in snake_case, and the frontend calls them only through `apps/desktop/src/lib/api.ts`.

A quick check during review: if a change to a front would have to be repeated in the other two fronts to keep them consistent, it is in the wrong place.

## Building, testing and linting

From the repository root:

```sh
cargo test --workspace                                  # all Rust tests
cargo fmt --all                                         # format
cargo fmt --all -- --check                              # check formatting (CI)
cargo clippy --workspace --all-targets -- -D warnings   # lints, warnings are errors (CI)

cd apps/desktop
pnpm install
pnpm exec tsc -b      # type-check the frontend (CI)
pnpm build            # type-check and build the frontend (CI)
pnpm tauri dev        # run the app
```

Or with `make`: `make test`, `make lint`, `make fmt`, `make dev`, `make build`, `make package` (`make help` lists them).

Notes:

- `cargo` commands that compile the desktop crate need `apps/desktop/dist` to exist, because Tauri embeds it at compile time. Running `pnpm build` once creates it; an empty folder (`mkdir -p apps/desktop/dist`) is enough for tests and clippy. The Makefile and CI create it for you.
- Tests never touch your real data or keychain when they use the helpers already in the repo: they open `Posta` on a temporary folder with `POSTA_SECRETS=file` (or an in-memory store) and the `mock` provider (`POSTA_ENABLE_MOCK=1`). Keep it that way in new tests.
- Provider tests run against [wiremock](https://docs.rs/wiremock) servers, not the live platforms. Do not add tests that need network access or real accounts to `cargo test`.
- CI runs the same commands on macOS, Windows and Linux. A pull request should pass `make lint` and `make test` locally first.

How the tests are organised, and what is still missing, is in [docs/TESTING.md](docs/TESTING.md).

## Postiz parity fixtures in posta-text

Posta aims to send each platform exactly what Postiz would for the same post. For text handling this is enforced by replaying recorded Postiz output against the Rust port.

Files in `crates/posta-text/tests/fixtures/`:

| File | Purpose |
|---|---|
| `gen-inputs.mjs` | Writes `inputs.json`: realistic composer HTML (what Postiz's Tiptap editor stores), plain text, and the edge cases each helper branches on. |
| `record.mjs` | Runs Postiz's original TypeScript helpers (`strip.html.validation.ts`, `strip.links.ts`, `count.length.ts`) on every input and writes one JSON line per call to `cases.jsonl`: `{"fn": ..., "args": [...], "ok": <result>}`. |
| `cases.jsonl` | The recorded cases (about 2,750). Committed; this is the reference. |
| `gen-twemoji.cjs` | Regenerates `src/twemoji_utf16.regex`, the emoji pattern twitter-text uses, rewritten to work on UTF-16 code units. |

`tests/parity.rs` reads every line of `cases.jsonl`, calls the Rust function that ports `fn` with the same arguments, and fails listing every case whose result differs. It runs as part of `cargo test --workspace`; to run only it:

```sh
cargo test -p posta-text --test parity -- --nocapture
```

Rules:

- Do not edit `cases.jsonl` by hand, and do not change an expected value to make the port pass. If the port is wrong, fix the port.
- Quirks of the original are kept on purpose (some are listed at the top of `crates/posta-text/src/lib.rs`). If we decide to differ from Postiz, write down why in the code and handle the case outside the parity test.
- To add cases: add inputs to `gen-inputs.mjs`, then re-record. Recording needs copies of the three Postiz source files (from `reference/postiz-app`, with the `@gitroom/helpers/utils/strip.links` import changed to `./strip.links`) in a folder with Postiz's pinned dependency versions installed (parse5 6.0.1, striptags 3.2.0, twitter-text 3.1.0), and `tsx`:

  ```sh
  cd crates/posta-text/tests/fixtures
  node gen-inputs.mjs > inputs.json
  ORIG_DIR=<folder with the copied .ts files> node --import tsx record.mjs inputs.json > cases.jsonl
  ```

  Commit the new `cases.jsonl` together with the Rust change it checks.
- Adding a new ported function means adding it to `record.mjs` and to the `run` match in `tests/parity.rs`.

`reference/` (a local checkout of Postiz and other reference code) is ignored by git and is not part of the build.

## Pull requests

- Keep each pull request to one change, with tests for new behaviour.
- Describe user-visible changes in plain language.
- Do not add a platform to the README's list of working platforms until it publishes successfully against the live service.
