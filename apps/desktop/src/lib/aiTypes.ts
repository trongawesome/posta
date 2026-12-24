// Shapes of the AI commands (posta-core 0.10, crates/posta-core/src/ai.rs).
// Kept apart from types.ts so the AI work stays in its own files.

export type AiProvider = "anthropic" | "openai" | "local" | "apple" | "claudeCode" | "codex" | "geminiCli";

/** The choices that run on this computer: no key, nothing sent anywhere. */
export const onThisComputer = (p: AiProvider): boolean => p === "local" || p === "apple";

export type CliTool = "claude" | "codex" | "gemini";

/** The signed-in tool a choice runs (no key; the text goes to the tool's company). */
export const toolOf = (p: AiProvider): CliTool | null => (p === "claudeCode" ? "claude" : p === "codex" ? "codex" : p === "geminiCli" ? "gemini" : null);
export const providerOf = (t: CliTool): AiProvider => (t === "claude" ? "claudeCode" : t === "codex" ? "codex" : "geminiCli");
/** Who the text goes to through each tool. */
export const TOOL_VENDOR: Record<CliTool, string> = { claude: "Anthropic", codex: "OpenAI", gemini: "Google" };
// i18n-ignore: product names
export const TOOL_NAME: Record<CliTool, string> = { claude: "Claude Code", codex: "Codex", gemini: "Gemini CLI" };

export interface ToolUsage {
  usedPercent: number;
  windowMinutes: number | null;
  resetsAt: string | null;
}

/** A signed-in AI tool found on this computer (`detect_ai_tools`). */
export interface FoundTool {
  tool: CliTool;
  name: string;
  vendor: string;
  path: string;
  /** Short: `~/.local/bin`, `ChatGPT.app`. */
  place: string;
  version: string | null;
  /** null: unknown (press Test). */
  signedIn: boolean | null;
  account: string | null;
  plan: string | null;
  usage: ToolUsage | null;
}

export interface ToolDetection {
  tools: FoundTool[];
  missing: string[];
}

/** What an assistant has under the name `posta` (`assistant_setup_status`). */
export type SetupState =
  | { state: "notFound" | "notAdded" | "added" }
  | { state: "moved" | "foreign"; command: string }
  | { state: "unreadable"; message: string };

export interface AssistantSetup {
  tool: CliTool;
  name: string;
  /** Short: `~/.local/bin`, `ChatGPT.app`. */
  place: string | null;
  setup: SetupState;
}

export type NoServer = "notIncluded" | "moveToApplications" | "appImage";

export interface ManualSetup {
  client: "claude" | "codex" | "cursor" | "claudeDesktop";
  text: string;
}

export interface SetupReport {
  server: string | null;
  /** Why this copy of Posta can't be added to an assistant. */
  noServer: NoServer | null;
  tools: AssistantSetup[];
  manual: ManualSetup[];
}

/** What typing `posta` in a new terminal does (`terminal_command_status`). */
export type CommandState =
  | { state: "notAdded" }
  | { state: "added" | "unchecked"; path: string }
  /** `line` goes in `file`, the shell's settings file. */
  | { state: "notOnPath"; path: string; line: string; file: string }
  | { state: "moved"; path: string; target: string }
  /** `kept`: the name the other program would be kept under; null when Posta leaves it alone. */
  | { state: "foreign"; path: string; target: string | null; kept: string | null }
  | { state: "broken"; path: string; message: string };

export interface CommandReport {
  /** The program inside this copy of Posta. */
  program: string | null;
  noCommand: NoServer | null;
  state: CommandState;
  /** Where it is or would go, short: `/usr/local/bin`. */
  place: string;
  /** macOS asks for a password at the next change. */
  needsPassword: boolean;
  removable: boolean;
  /** What to run in a terminal instead. */
  byHand: string | null;
}

export interface AiModelChoice {
  id: string;
  label: string;
}

export interface ImageAiSettings {
  baseUrl: string | null;
  model: string | null;
  /** Its own key is saved, or it uses the text key (same address). */
  hasKey: boolean;
  ready: boolean;
}

/** The AI settings. Keys never come back. */
export interface AiSettings {
  provider: AiProvider;
  model: string;
  baseUrl: string | null;
  hasKey: boolean;
  /** The writing tools can be used. */
  ready: boolean;
  models: AiModelChoice[];
  image: ImageAiSettings;
}

/** What to save. An empty `apiKey` keeps the saved key. */
export interface AiSettingsInput {
  provider: AiProvider;
  model?: string | null;
  baseUrl?: string | null;
  apiKey?: string | null;
}

export interface ImageAiInput {
  baseUrl: string;
  model: string;
  apiKey?: string | null;
}

export interface AiTestResult {
  message: string;
  model: string;
}

export type RewriteAction = "improve" | "shorten" | "lengthen" | "fix" | "tone" | "translate";
export type AiTone = "friendly" | "professional" | "playful";

export interface AiRewrite {
  text: string;
  action: RewriteAction;
  tone?: AiTone | null;
  language?: string | null;
  maxLength?: number | null;
  platforms?: string[];
  /** The text is a selection, not the whole post. */
  partial?: boolean;
}

export interface AiGenerate {
  topic: string;
  tone?: AiTone | null;
  audience?: string | null;
  channelIds: string[];
}

export interface AiDraft {
  provider: string | null;
  platform: string;
  channelIds: string[];
  maxLength: number | null;
  text: string;
  count: number;
}

export interface AiSplit {
  text: string;
  channelIds: string[];
  maxLength?: number | null;
}

export interface AiThread {
  posts: string[];
  maxLength: number;
  /** Posta split some of it itself so that every post fits and no words changed. */
  adjusted: boolean;
}

// ---------------------------------------------------------------- AI on this computer

export type LocalApp = "ollama" | "lmstudio" | "jan" | "llamacpp" | "other";

export interface LocalModelInfo {
  id: string;
  /** In memory now, when the app says (LM Studio). */
  loaded: boolean | null;
}

/** A model app found on this computer (`detect_local_ai`). */
export interface LocalServer {
  app: LocalApp;
  name: string;
  baseUrl: string;
  models: LocalModelInfo[];
  /** It asks for an API key. */
  needsKey: boolean;
}

export interface LocalDetection {
  servers: LocalServer[];
}

export type AppleUnavailable = "notMac" | "notInBuild" | "osTooOld" | "deviceNotEligible" | "appleIntelligenceNotEnabled" | "modelNotReady" | "unknown";

/** Whether Apple Intelligence can be used here (`apple_ai_status`). */
export interface AppleStatus {
  available: boolean;
  reason: AppleUnavailable | null;
  message: string | null;
  contextSize: number | null;
}

export interface AiImageRequest {
  prompt: string;
  size?: "1024x1024" | "1024x1536" | "1536x1024" | null;
}
