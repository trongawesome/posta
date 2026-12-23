// The AI commands for the browser mock (`pnpm dev`): canned answers in the
// core's shapes, no network. Spread into `mock` in ./mock.ts.
//
// To see the error messages, use a key containing "wrong" (wrong key),
// "credit" (no credit) or "busy" (rate limit), or the model "claude-nope".

import { stopMockTurn } from "./agentMock";
import { PostaError } from "./errors";
import type { Channel, Media, ProviderInfo } from "./types";
import type {
  AiDraft,
  AiGenerate,
  AiImageRequest,
  AiProvider,
  AiRewrite,
  AiSettings,
  AiSettingsInput,
  AiSplit,
  AiTestResult,
  AiThread,
  AppleStatus,
  AssistantSetup,
  CommandReport,
  CommandState,
  CliTool,
  ImageAiInput,
  LocalDetection,
  SetupReport,
  SetupState,
  ToolDetection,
} from "./aiTypes";
import { toolOf } from "./aiTypes";

const delay = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** The core's ANTHROPIC_MODELS. */
export const AI_MODELS = [
  { id: "claude-sonnet-5-5", label: "Claude Sonnet 5.5: good writing, moderate cost" },
  { id: "claude-opus-5-5", label: "Claude Opus 5.5: more careful writing, costs more" },
  { id: "claude-haiku-5-5", label: "Claude Haiku 5.5: fastest and cheapest" },
  { id: "claude-fable-5-2", label: "Claude Fable 5.2: most capable, costs the most" },
];
const DEFAULT_MODEL = "claude-sonnet-5-5";

interface Stored {
  provider: AiProvider;
  model: string | null;
  openaiModel: string | null;
  baseUrl: string | null;
  openaiBaseUrl: string | null;
  imageBaseUrl: string | null;
  imageModel: string | null;
  localBaseUrl: string | null;
  localModel: string | null;
  toolModels?: Record<string, string>;
}

const STORE_KEY = "posta.mock.ai";
const EMPTY: Stored = { provider: "anthropic", model: null, openaiModel: null, baseUrl: null, openaiBaseUrl: null, imageBaseUrl: null, imageModel: null, localBaseUrl: null, localModel: null };

// Only flags are kept between reloads; the mock never stores a key.
let stored: Stored = EMPTY;
let keys: Record<string, string> = {};
try {
  const raw = JSON.parse(localStorage.getItem(STORE_KEY) ?? "null");
  if (raw) {
    stored = { ...EMPTY, ...raw.stored };
    keys = Object.fromEntries((raw.keyNames ?? []).map((k: string) => [k, "saved"]));
  }
} catch {
  /* no storage */
}
function persist() {
  try {
    localStorage.setItem(STORE_KEY, JSON.stringify({ stored, keyNames: Object.keys(keys) }));
  } catch {
    /* no storage */
  }
}

function view(): AiSettings {
  const p = stored.provider;
  const tool = toolOf(p);
  const model = tool
    ? (stored.toolModels?.[p] ?? "")
    : p === "apple"
      ? "Apple Intelligence"
      : ((p === "anthropic" ? stored.model : p === "local" ? stored.localModel : stored.openaiModel) ?? (p === "anthropic" ? DEFAULT_MODEL : ""));
  const baseUrl = tool || p === "apple" ? null : p === "anthropic" ? stored.baseUrl : p === "local" ? stored.localBaseUrl : stored.openaiBaseUrl;
  const hasKey = !!keys[p];
  return {
    provider: p,
    model,
    baseUrl,
    hasKey,
    ready: p === "anthropic" ? hasKey : p === "apple" || tool ? true : !!baseUrl && !!model,
    models: AI_MODELS,
    image: {
      baseUrl: stored.imageBaseUrl,
      model: stored.imageModel,
      hasKey: !!keys.image || (!!stored.imageBaseUrl && stored.imageBaseUrl === stored.openaiBaseUrl && !!keys.openai),
      ready: !!stored.imageBaseUrl && !!stored.imageModel,
    },
  };
}

function checkUrl(s: string): string {
  const t = s.trim().replace(/\/+$/, "");
  try {
    const u = new URL(t);
    if (u.protocol === "https:" || u.protocol === "http:") return t;
  } catch {
    /* below */
  }
  throw new PostaError("invalid", `“${t}” isn’t a web address. It should start with https:// (or http:// for a service on this computer)`);
}

function checkInput(i: AiSettingsInput): { model: string; base: string | null } {
  const model = i.model?.trim() || null;
  const base = i.baseUrl?.trim() || null;
  if (i.provider === "anthropic") {
    const b = base ? checkUrl(base) : null;
    return { model: model ?? DEFAULT_MODEL, base: b === "https://api.anthropic.com" ? null : b };
  }
  if (i.provider === "apple") return { model: "Apple Intelligence", base: null };
  if (toolOf(i.provider)) return { model: model ?? "", base: null };
  if (i.provider === "local") {
    const b = checkUrl(base ?? "http://127.0.0.1:11434/v1").replace("//localhost", "//127.0.0.1");
    if (!/^https?:\/\/(127\.\d+\.\d+\.\d+|\[::1\])(:\d+)?(\/|$)/.test(b))
      throw new PostaError(
        "invalid",
        "A model on this computer needs an address on this computer, such as http://127.0.0.1:11434/v1. For a service elsewhere, choose “Another service” in Settings → AI",
      );
    if (!model) throw new PostaError("invalid", "Pick a model in Settings → AI to use the model on this computer.");
    return { model, base: b };
  }
  if (!base) throw new PostaError("invalid", "Fill in the address of the AI service");
  if (!model) throw new PostaError("invalid", "Fill in the model name");
  return { model, base: checkUrl(base) };
}

const who = (p: AiProvider, base: string | null) =>
  p === "anthropic" ? "Anthropic" : p === "apple" ? "this Mac" : p === "local" ? "Ollama" : base ? new URL(base).host : "the AI service";

/** Fails like the core for the trigger words above. */
function simulateErrors(p: AiProvider, base: string | null, key: string | undefined, model: string) {
  const name = who(p, base);
  if (p === "anthropic" && !key) throw new PostaError("ai_no_key", "Add your Anthropic API key in Settings → AI to use the AI tools.");
  const k = (key ?? "").toLowerCase();
  if (k.includes("wrong"))
    throw new PostaError("ai_wrong_key", `${name} didn’t accept the API key. Check that you pasted the whole key, or make a new one, then save it in Settings → AI.`);
  if (k.includes("credit"))
    throw new PostaError("ai_no_credit", `${name} says this account has no credit left. Add credit or a payment method in your ${name} account, then try again.`);
  if (k.includes("busy")) throw new PostaError("ai_rate_limited", `${name} is limiting requests from this key right now. Wait a minute and try again.`);
  if (model.includes("nope"))
    throw new PostaError("ai_model_not_found", `${name} doesn’t know the model “${model}”, or this key can’t use it. Pick another model in Settings → AI.`);
}

/** Like the saved settings would be used for a request. */
function ready(): { p: AiProvider; model: string; base: string | null; key?: string } {
  const v = view();
  if (!v.ready) {
    throw new PostaError(
      "ai_no_key",
      v.provider === "anthropic" ? "Add your Anthropic API key in Settings → AI to use the AI tools." : "Set up the AI service’s address in Settings → AI to use the AI tools.",
    );
  }
  const key = keys[v.provider] ? (lastTyped[v.provider] ?? "saved") : undefined;
  simulateErrors(v.provider, v.baseUrl, key, v.model);
  return { p: v.provider, model: v.model, base: v.baseUrl, key };
}
/** The last key typed this session, so trigger words keep working after saving. */
const lastTyped: Record<string, string | undefined> = {};

const words = (s: string) => s.split(/\s+/).filter(Boolean);
const chars = (s: string) => [...s].length;

function fit(text: string, max?: number | null): string {
  if (!max || chars(text) <= max) return text;
  const out: string[] = [];
  for (const w of words(text)) {
    const next = [...out, w].join(" ");
    if (chars(next) > max - 1) break;
    out.push(w);
  }
  return out.join(" ").replace(/[,;:]$/, "") + "…";
}

const sentenceCase = (s: string) => (s ? s[0].toUpperCase() + s.slice(1) : s);
const endWith = (s: string, p: string) => (/[.!?…]$/.test(s) ? s : s + p);

function rewriteText(r: AiRewrite): string {
  const t = r.text.trim();
  switch (r.action) {
    case "improve":
      return endWith(sentenceCase(t.replace(/\s+/g, " ").replace(/\bvery good\b/gi, "excellent").replace(/\breally\b/gi, "truly")), "!");
    case "shorten": {
      const first = t.split(/(?<=[.!?])\s+/)[0];
      if (first !== t) return first;
      const w = words(t);
      return endWith(w.slice(0, Math.max(3, Math.ceil(w.length * 0.6))).join(" ").replace(/[,;:]$/, ""), ".");
    }
    case "lengthen":
      return `${endWith(t, ".")} We put a lot of care into this, and we’d love to hear what you think. Drop us a message or stop by any time.`;
    case "fix":
      return endWith(
        sentenceCase(
          t
            .replace(/\bteh\b/g, "the")
            .replace(/\brecieve\b/g, "receive")
            .replace(/\bi\b/g, "I")
            .replace(/\s+([,.!?])/g, "$1")
            .replace(/ {2,}/g, " "),
        ),
        ".",
      );
    case "tone":
      if (r.tone === "professional") return `We’re pleased to share an update. ${endWith(sentenceCase(t), ".")}`;
      if (r.tone === "playful") return `Guess what?! ${endWith(sentenceCase(t), "!")} 🎉`;
      return `Hi everyone! ${endWith(sentenceCase(t), "!")} 😊`;
    case "translate": {
      const lang = r.language?.trim() ?? "";
      const greet: Record<string, string> = { french: "Bonjour !", german: "Hallo!", spanish: "¡Hola!", dutch: "Hallo!", italian: "Ciao!" };
      return `${greet[lang.toLowerCase()] ?? `[${lang}]`} ${t}`;
    }
  }
}

function packThread(text: string, max: number): string[] {
  const out: string[] = [];
  let cur = "";
  const push = () => {
    if (cur.trim()) out.push(cur.trim());
    cur = "";
  };
  for (const para of text.split(/\n{2,}/)) {
    const sentences = para.split(/(?<=[.!?])\s+/);
    for (const s of sentences) {
      const sep = cur ? (cur.endsWith("\n\n") ? "" : " ") : "";
      if (chars(cur + sep + s) <= max) {
        cur += sep + s;
        continue;
      }
      push();
      if (chars(s) <= max) cur = s;
      else
        for (const w of words(s)) {
          const sep2 = cur ? " " : "";
          if (chars(cur + sep2 + w) <= max) cur += sep2 + w;
          else {
            push();
            cur = w;
          }
        }
    }
    if (cur) cur += "\n\n";
  }
  push();
  return out;
}

export interface AiMockDeps {
  channel: (id: string) => Channel | undefined;
  info: (provider: string) => ProviderInfo | undefined;
  importMedia: (path: string, mime: string, size: number) => Promise<Media>;
}

/**
 * What the preview "finds" on this computer: `?ai=none` finds nothing,
 * `?ai=appleNotReady` finds the tools but Apple's model is still getting
 * ready, `?ai=signedOut` finds Claude Code signed out. Default: everything.
 */
const aiScene = typeof window !== "undefined" ? new URLSearchParams(window.location.search).get("ai") : null;

/** `?setup=` shows a state of Settings → Assistants: `none`, `moved`, `foreign`, `unreadable`, `fails`, `notIncluded`, `moveToApplications` or `appImage`. */
const setupScene = typeof window !== "undefined" ? new URLSearchParams(window.location.search).get("setup") : null;
const SERVER = "/Applications/Posta.app/Contents/MacOS/posta-mcp";
const codexSetup: SetupState =
  setupScene === "none"
    ? { state: "notFound" }
    : setupScene === "moved"
      ? { state: "moved", command: "/Users/you/Downloads/Posta.app/Contents/MacOS/posta-mcp" }
      : setupScene === "foreign"
        ? { state: "foreign", command: "/usr/local/bin/node" }
        : setupScene === "unreadable"
          ? { state: "unreadable", message: "config.toml: expected a value at line 4" }
          : { state: "notAdded" };
const setups: AssistantSetup[] = [
  setupScene === "none"
    ? { tool: "claude", name: "Claude Code", place: null, setup: { state: "notFound" } }
    : { tool: "claude", name: "Claude Code", place: "~/.local/bin", setup: { state: "added" } },
  { tool: "codex", name: "Codex", place: setupScene === "none" ? null : "ChatGPT.app", setup: codexSetup },
];

/** `?command=` shows a state of the `posta` command in Settings → Assistants: `added`, `password`, `moved`, `foreign`, `hidden`, `notOnPath`, `unchecked`, `broken`, `fails`, `notIncluded`, `moveToApplications`, `movedFromImage` or `appImage`. */
const commandScene = typeof window !== "undefined" ? new URLSearchParams(window.location.search).get("command") : null;
const COMMAND = "/usr/local/bin/posta";
const commandScenes: Record<string, CommandState> = {
  added: { state: "added", path: COMMAND },
  moved: { state: "moved", path: COMMAND, target: "/Users/you/Downloads/Posta.app/Contents/MacOS/posta" },
  movedFromImage: { state: "moved", path: COMMAND, target: "/Users/you/Downloads/Posta.app/Contents/MacOS/posta" },
  foreign: { state: "foreign", path: COMMAND, target: null, kept: "posta-old" },
  hidden: { state: "foreign", path: "/opt/homebrew/bin/posta", target: null, kept: null },
  notOnPath: { state: "notOnPath", path: COMMAND, line: 'export PATH="/usr/local/bin:$PATH"', file: "~/.zshrc" },
  unchecked: { state: "unchecked", path: COMMAND },
  broken: { state: "broken", path: COMMAND, message: "Bad CPU type in executable" },
};
let command: CommandState = commandScenes[commandScene ?? ""] ?? { state: "notAdded" };
const commandReport = (): CommandReport => {
  const noCommand = commandScene === "movedFromImage" ? "moveToApplications" : commandScene === "notIncluded" || commandScene === "moveToApplications" || commandScene === "appImage" ? commandScene : null;
  const program = SERVER.replace("posta-mcp", "posta");
  return {
    program: noCommand ? null : program,
    noCommand,
    state: structuredClone(command),
    place: "/usr/local/bin",
    needsPassword: commandScene === "password" || commandScene === "fails",
    removable: command.state !== "notAdded" && command.state !== "foreign",
    byHand: command.state === "notAdded" && !noCommand ? `sudo ln -s ${program} ${COMMAND}` : null,
  };
};

export function makeAiMock(deps: AiMockDeps) {
  return {
    /** The browser preview "finds" Ollama with two models, and Apple Intelligence. */
    async detect_local_ai(): Promise<LocalDetection> {
      await delay(400);
      if (aiScene === "none" || aiScene === "appleNotReady" || aiScene === "signedOut") return { servers: [] };
      return {
        servers: [
          {
            app: "ollama",
            name: "Ollama",
            baseUrl: "http://127.0.0.1:11434/v1",
            models: [
              { id: "llama3.2:latest", loaded: null },
              { id: "qwen3:8b", loaded: null },
            ],
            needsKey: false,
          },
        ],
      };
    },

    async terminal_command_status(): Promise<CommandReport> {
      await delay(300);
      return commandReport();
    },
    async terminal_command_add({ replace }: { replace: boolean }): Promise<CommandReport> {
      await delay(600);
      if (commandScene === "fails") throw new PostaError("invalid", "No password was given, so nothing was changed.", { code: "command_no_password", params: {} });
      if (command.state === "foreign" && !replace) throw new PostaError("invalid", `There is already a command named posta that isn’t this app’s, so nothing was changed: ${command.path}`, { code: "command_not_ours", params: { path: command.path } });
      command = { state: "added", path: COMMAND };
      return commandReport();
    },
    async terminal_command_remove(): Promise<CommandReport> {
      await delay(400);
      command = { state: "notAdded" };
      return commandReport();
    },

    async assistant_setup_status(): Promise<SetupReport> {
      await delay(300);
      const noServer = setupScene === "notIncluded" || setupScene === "moveToApplications" || setupScene === "appImage" ? setupScene : null;
      const json = JSON.stringify({ mcpServers: { posta: { type: "stdio", command: SERVER, args: [] } } }, null, 2);
      return {
        server: noServer ? null : SERVER,
        noServer,
        tools: structuredClone(setups),
        manual:
          noServer && noServer !== "appImage"
            ? []
            : [
                { client: "claude", text: `claude mcp add --scope user --transport stdio posta -- ${SERVER}` },
                { client: "codex", text: `codex mcp add posta -- ${SERVER}` },
                { client: "cursor", text: json },
                { client: "claudeDesktop", text: json },
              ],
      };
    },
    async assistant_setup_add({ tool }: { tool: CliTool; replace: boolean }): Promise<AssistantSetup> {
      await delay(600);
      const s = setups.find((x) => x.tool === tool)!;
      if (setupScene === "fails") throw new PostaError("invalid", `${s.name} didn’t make the change: disk is full`, { code: "mcp_failed", params: { tool: s.name, error: "disk is full" } });
      s.setup = { state: "added" };
      return structuredClone(s);
    },
    async assistant_setup_remove({ tool }: { tool: CliTool }): Promise<AssistantSetup> {
      await delay(400);
      const s = setups.find((x) => x.tool === tool)!;
      s.setup = { state: "notAdded" };
      return structuredClone(s);
    },

    /** The browser preview "finds" Claude Code (signed in) and Codex (sign-in unknown). */
    async detect_ai_tools(): Promise<ToolDetection> {
      await delay(500);
      if (aiScene === "none") return { tools: [], missing: ["Claude Code", "Codex", "Gemini CLI"] };
      if (aiScene === "signedOut")
        return {
          tools: [
            {
              tool: "claude",
              name: "Claude Code",
              vendor: "Anthropic",
              path: "/opt/homebrew/bin/claude",
              place: "/opt/homebrew/bin",
              version: "2.1.341",
              signedIn: false,
              account: null,
              plan: null,
              usage: null,
            },
          ],
          missing: ["Codex", "Gemini CLI"],
        };
      return {
        tools: [
          {
            tool: "claude",
            name: "Claude Code",
            vendor: "Anthropic",
            path: "/Users/maya/.local/bin/claude",
            place: "~/.local/bin",
            version: "2.1.341",
            signedIn: true,
            account: "maya@example.com",
            plan: "pro",
            usage: { usedPercent: 38, windowMinutes: 300, resetsAt: new Date(Date.now() + 2 * 3600_000).toISOString() },
          },
          {
            tool: "codex",
            name: "Codex",
            vendor: "OpenAI",
            path: "/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex",
            place: "ChatGPT.app",
            version: "0.174.0",
            signedIn: null,
            account: null,
            plan: null,
            usage: null,
          },
        ],
        missing: ["Gemini CLI"],
      };
    },

    async apple_ai_status(): Promise<AppleStatus> {
      await delay(150);
      if (aiScene === "none" || aiScene === "signedOut") return { available: false, reason: "notInBuild", message: null, contextSize: null };
      if (aiScene === "appleNotReady") return { available: false, reason: "modelNotReady", message: null, contextSize: null };
      return { available: true, reason: null, message: null, contextSize: 4096 };
    },

    async ai_cancel(args: { jobId: string }): Promise<boolean> {
      stopMockTurn(args.jobId);
      return true;
    },

    async ai_settings(): Promise<AiSettings> {
      await delay(80);
      return view();
    },

    async set_ai_settings(args: { settings: AiSettingsInput }): Promise<AiSettings> {
      await delay(200);
      const i = args.settings;
      const { model, base } = checkInput(i);
      stored = { ...stored, provider: i.provider };
      if (i.provider === "anthropic") stored = { ...stored, model, baseUrl: base };
      else if (i.provider === "local") stored = { ...stored, localModel: model, localBaseUrl: base };
      else if (i.provider === "openai") stored = { ...stored, openaiModel: model, openaiBaseUrl: base };
      else if (toolOf(i.provider)) stored = { ...stored, toolModels: { ...stored.toolModels, [i.provider]: model } };
      const k = i.provider === "anthropic" || i.provider === "openai" ? i.apiKey?.trim() : undefined;
      if (k) {
        keys = { ...keys, [i.provider]: "saved" };
        lastTyped[i.provider] = k;
      }
      persist();
      return view();
    },

    async clear_ai_settings(): Promise<void> {
      await delay(120);
      stored = EMPTY;
      keys = {};
      persist();
    },

    async test_ai(args: { settings?: AiSettingsInput | null }): Promise<AiTestResult> {
      await delay(900);
      if (args.settings) {
        const i = args.settings;
        const { model, base } = checkInput(i);
        const key = i.apiKey?.trim() || (keys[i.provider] ? lastTyped[i.provider] ?? "saved" : undefined);
        if (i.provider === "local") return { message: `It works: ${model} answered in Ollama, on this computer.`, model };
        if (i.provider === "apple") return { message: "It works: Apple Intelligence answered on this Mac.", model };
        if (i.provider === "claudeCode") return { message: "It works: Claude Code answered with your own sign-in.", model };
        if (i.provider === "codex") return { message: "It works: Codex answered with your own sign-in.", model };
        simulateErrors(i.provider, base, key, model);
        const name = AI_MODELS.find((m) => m.id === model)?.label.split(":")[0] ?? model;
        return { message: `It works: ${name} answered through ${who(i.provider, base)}.`, model };
      }
      const r = ready();
      const name = AI_MODELS.find((m) => m.id === r.model)?.label.split(":")[0] ?? r.model;
      return { message: `It works: ${name} answered through ${who(r.p, r.base)}.`, model: r.model };
    },

    async set_image_ai_settings(args: { settings: ImageAiInput }): Promise<AiSettings> {
      await delay(200);
      const base = checkUrl(args.settings.baseUrl);
      if (!args.settings.model.trim()) throw new PostaError("invalid", "Fill in the image model name");
      stored = { ...stored, imageBaseUrl: base, imageModel: args.settings.model.trim() };
      if (args.settings.apiKey?.trim()) {
        keys = { ...keys, image: "saved" };
        lastTyped.image = args.settings.apiKey.trim();
      }
      persist();
      return view();
    },

    async clear_image_ai_settings(): Promise<AiSettings> {
      await delay(120);
      stored = { ...stored, imageBaseUrl: null, imageModel: null };
      const { image: _drop, ...rest } = keys;
      void _drop;
      keys = rest;
      persist();
      return view();
    },

    async test_image_ai(args: { settings?: ImageAiInput | null }): Promise<AiTestResult> {
      await delay(700);
      const s = args.settings ?? (stored.imageBaseUrl && stored.imageModel ? { baseUrl: stored.imageBaseUrl, model: stored.imageModel, apiKey: lastTyped.image } : null);
      if (!s) throw new PostaError("ai_no_key", "Set up image generation in Settings → AI to make pictures.");
      const base = checkUrl(s.baseUrl);
      simulateErrors("openai", base, s.apiKey ?? lastTyped.image ?? "saved", s.model);
      return { message: `It works: ${new URL(base).host} accepted the key and offers “${s.model}”.`, model: s.model };
    },

    async ai_rewrite(args: { request: AiRewrite; jobId?: string | null }): Promise<string> {
      const r = args.request;
      if (!r.text.trim()) throw new PostaError("invalid", "There is no text to send to the AI");
      if (r.action === "tone" && !r.tone) throw new PostaError("invalid", "Choose a tone");
      if (r.action === "translate" && !r.language?.trim()) throw new PostaError("invalid", "Choose a language to translate into");
      ready();
      await delay(1_100);
      const out = rewriteText(r);
      return r.partial || r.action === "fix" ? out : fit(out, r.maxLength);
    },

    async ai_generate(args: { request: AiGenerate; jobId?: string | null }): Promise<AiDraft[]> {
      const g = args.request;
      if (!g.topic.trim()) throw new PostaError("invalid", "There is no topic to send to the AI");
      ready();
      await delay(1_500);
      const groups: { provider: string; ids: string[] }[] = [];
      for (const id of g.channelIds) {
        const c = deps.channel(id);
        if (!c) throw new PostaError("not_found", `Could not find channel ${id}. It may have been deleted.`);
        const grp = groups.find((x) => x.provider === c.provider);
        if (grp) grp.ids.push(id);
        else groups.push({ provider: c.provider, ids: [id] });
      }
      const topic = g.topic.trim().replace(/[.!?]+$/, "");
      const opener = g.tone === "professional" ? "We’re pleased to announce" : g.tone === "playful" ? "Big news, friends 🎉" : "Some happy news";
      const aud = g.audience?.trim() ? ` If you’re one of our ${g.audience.trim()}, this one’s for you.` : "";
      const write = (provider: string | null, max: number | null): string => {
        const short = `${opener}: ${topic}!${aud}`;
        const long = `${opener}: ${topic}.\n\nWe’ve been working on this for a while and we can’t wait to share more.${aud}\n\nTell us what you think in the comments.`;
        const text = provider === "x" || provider === "bluesky" || (max !== null && max < 600) ? short : long;
        return fit(text, max);
      };
      if (!groups.length) {
        const text = write(null, null);
        return [{ provider: null, platform: "Any platform", channelIds: [], maxLength: null, text, count: chars(text) }];
      }
      return groups.map(({ provider, ids }) => {
        const info = deps.info(provider);
        const max = info?.maxLength || null;
        const text = write(provider, max);
        return { provider, platform: info?.name ?? provider, channelIds: ids, maxLength: max, text, count: chars(text) };
      });
    },

    async ai_split(args: { request: AiSplit; jobId?: string | null }): Promise<AiThread> {
      const s = args.request;
      if (!s.text.trim()) throw new PostaError("invalid", "There is no text to send to the AI");
      const limits = s.channelIds.map((id) => deps.info(deps.channel(id)?.provider ?? "")?.maxLength ?? 0).filter((n) => n > 0);
      if (s.maxLength) limits.push(s.maxLength);
      if (!limits.length) throw new PostaError("invalid", "These channels have no length limit, so there is nothing to split");
      const max = Math.min(...limits);
      if (chars(s.text.trim()) <= max) throw new PostaError("invalid", `The text already fits in one post (at most ${max} characters)`);
      ready();
      await delay(1_300);
      return { posts: packThread(s.text.trim(), max), maxLength: max, adjusted: false };
    },

    async ai_image(args: { request: AiImageRequest }): Promise<Media> {
      const r = args.request;
      if (!r.prompt.trim()) throw new PostaError("invalid", "There is no description to send to the AI");
      if (!stored.imageBaseUrl || !stored.imageModel) throw new PostaError("ai_no_key", "Set up image generation in Settings → AI to make pictures.");
      simulateErrors("openai", stored.imageBaseUrl, lastTyped.image ?? "saved", stored.imageModel);
      await delay(2_000);
      const [w, h] = (r.size ?? "1024x1024").split("x").map(Number);
      const label = r.prompt.trim().slice(0, 40).replace(/[<&"]/g, "");
      const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#FDE2C4"/><stop offset="1" stop-color="#C9A3E6"/></linearGradient></defs><rect width="${w}" height="${h}" fill="url(#g)"/><circle cx="${w * 0.3}" cy="${h * 0.4}" r="${h * 0.18}" fill="#fff" fill-opacity=".45"/><text x="${w * 0.06}" y="${h * 0.9}" font-family="system-ui,sans-serif" font-size="${h * 0.045}" fill="#2b2b2b" fill-opacity=".75">${label}</text></svg>`;
      const path = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
      const m = await deps.importMedia(path, "image/png", svg.length);
      return { ...m, width: w, height: h };
    },
  };
}
