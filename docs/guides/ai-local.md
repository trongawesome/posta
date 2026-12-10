# AI writing without a key

Posta's AI tools (improve, shorten, fix spelling, change the tone, translate, write a draft per platform, split into a thread) can run on your own computer, with no API key and no account. Settings → AI lists what it finds under **Found on this computer**. Nothing is set up until you pick one and press **Save**; Posta only suggests the first one it finds.

Written on 2026-12-10. Ports and addresses come from each app's own documentation (sources below).

## A model app (Ollama, LM Studio, Jan, llama.cpp)

Runs on this computer. Nothing is sent anywhere.

1. Install one of them. The easiest are [Ollama](https://ollama.com/download) and [LM Studio](https://lmstudio.ai).
2. Download a model in it. For social posts a small chat model is enough (for example `llama3.2` or `qwen3:8b` in Ollama: `ollama pull llama3.2`). Larger models write better but need more memory and take longer.
3. Start its local server. Ollama runs it by itself; in LM Studio open the **Developer** tab and turn the server on; in Jan turn on **Local API Server** in Settings (leave its API key empty).
4. In Posta, open Settings → AI and press **Rescan**. Pick the app, pick a model, press **Test**, then **Save**.

Where Posta looks (only these, only on this computer, only while Settings → AI is open or when you press Rescan):

| App | Address | Source |
|---|---|---|
| Ollama | `http://127.0.0.1:11434/v1` | docs.ollama.com, "OpenAI compatibility" |
| LM Studio | `http://127.0.0.1:1234/v1` (models and whether each is loaded from `/api/v0/models`) | lmstudio.ai docs, "OpenAI Compatibility API" and "LM Studio REST API" |
| Jan | `http://127.0.0.1:1337/v1` | docs.jan.ai, "Local API Server" |
| llama.cpp (`llama-server`) | `http://127.0.0.1:9931/v1` (its current default), then `:8080` (older builds and the Docker examples) | github.com/ggml-org/llama.cpp, `tools/server/README.md` |

Looking means `GET /v1/models` (and for LM Studio `GET /api/v0/models`) on `127.0.0.1` and `[::1]`, 1.5 seconds at most each. No post text is sent while looking. An app on another port: `posta ai set --provider local --base-url http://127.0.0.1:<port>/v1 --model <name>`. Posta refuses any address that is not on this computer for this choice; a model server elsewhere on your network is set up as **Another service**.

Good to know:

- **Slow is normal.** A model on this computer can take a minute, more the first time it loads. The composer shows how long it has been waiting, and **Stop** really stops the request (the model app stops working on it). Posta waits up to 10 minutes.
- **Messages you may see:** the app isn't running; the model isn't downloaded; the model isn't loaded (LM Studio: load it, or turn on just-in-time loading); not enough memory for this model (pick a smaller one); the app asks for an API key (turn its key off, or set it up as **Another service** with the key).
- **Pictures** need an image service with a key (Settings → AI → Pictures). A text model can't make pictures, and Posta sends no images to the model.
- Some models "think aloud" first (`<think>…</think>`); Posta removes that part.

## Apple Intelligence (on this Mac)

Runs on this computer. Nothing is sent anywhere.

Posta uses Apple's on-device model through the Foundation Models framework. It appears in the list only when the Mac can use it. When it can't, Settings → AI says why:

- **This Mac doesn't support Apple Intelligence** (it needs Apple silicon and a supported region and language).
- **Apple Intelligence is turned off**: turn it on in System Settings → Apple Intelligence & Siri.
- **Still getting ready**: the model is downloading; try again later.
- **Needs macOS 26 or later.**

Apple's model is small: it reads about 4,096 tokens at a time (a few pages, prompt and answer together). Posta checks the length first and, for a text that is too long, says so instead of cutting it. It may decline some requests, and it supports fewer languages than the large services.

How it works: the app bundle contains a small helper, `posta-apple-ai`, built from `apps/desktop/src-tauri/apple-ai/main.swift`. Posta starts it for each request and gives it the instructions and text on its standard input; it answers on its standard output and exits. It makes no network connections. The command line and a copy of Posta built without it show "not in this build" (set `POSTA_APPLE_AI_HELPER` to the helper's path to use it from the CLI).

## Your own Claude Code, Codex or Gemini CLI

Written by the tool on this computer with your own sign-in. Your text goes to Anthropic, OpenAI or Google through that tool, and counts against your plan. Posta never sees or stores that sign-in.

If you already use one of these command-line tools and are signed in, Posta finds it (under **Found on this computer**) and shows where it is, its version, the account and plan, and how much of the plan is left when the tool says. Pick it and press **Test**; leave the model empty for the tool's default.

- **Claude Code** (Anthropic): sign in with `claude` in a terminal. Your Claude plan's limits apply.
- **Codex** (OpenAI): sign in with `codex login`. Posta also finds the copy inside the ChatGPT app.
- **Gemini CLI** (Google): Posta can run it, but this was not tried with a real copy, and Gemini CLI may need an API key or a work licence rather than a free Google sign-in.

What Posta does: it runs the program you installed, unchanged, in a new empty folder (deleted afterwards), with its tools turned off where the program has a switch for that, no MCP servers and no saved session, for at most 4 minutes. It gives your text on the program's input, never through a shell. It reads only the answer, whether you are signed in, and the plan usage the tool reports; it never opens the tool's sign-in files or the Keychain. Pictures still need a service with a key, and no images are sent to the tool.

Messages you may see: the tool isn't found (install it, then Rescan); not signed in (run it in a terminal and sign in); the plan's limit is reached (wait until it resets); it took too long; Posta couldn't read the answer (updating the tool may fix this).

Posta is not made by or affiliated with Anthropic, OpenAI or Google. Whether each company's terms allow a subscription to be used through another app this way is something to check in their terms.

## Assistants

Assistants such as Claude can also write and schedule posts through Posta's MCP server: see Settings → Assistants. That is separate from the choices above; the assistant writes its own text.

## From the command line

```sh
posta ai detect                     # what is running on this computer, and Apple Intelligence
posta ai set --provider local --model llama3.2            # Ollama at its usual address
posta ai set --provider local --base-url http://127.0.0.1:1234/v1 --model qwen2.5-7b-instruct
posta ai set --provider apple
posta ai set --provider claude-code                      # or codex, gemini-cli; --model optional
posta ai test
```
