// Settings → AI: which AI writes for you. First what was found on this
// computer (a model app such as Ollama or LM Studio, Apple Intelligence),
// then services used with your own key (Anthropic, or any OpenAI-compatible
// service), each with a Test button. Keys go into the system keychain
// through the core and never come back. Looking on this computer happens
// only while this screen is open or when Rescan is pressed.

import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { ComputerTerminal01Icon, CpuIcon, Key01Icon, LinkSquare02Icon, RefreshIcon, Shield01Icon, Tick02Icon } from "../components/icons";
import * as api from "../lib/api";
import { routeHref, useStore } from "../lib/store";
import {
  onThisComputer,
  providerOf,
  toolOf,
  TOOL_NAME,
  TOOL_VENDOR,
  type AiProvider,
  type AiSettings,
  type AiSettingsInput,
  type AppleStatus,
  type AppleUnavailable,
  type FoundTool,
  type LocalDetection,
  type LocalServer,
  type ToolDetection,
} from "../lib/aiTypes";
import { Button, ErrorNote, Spinner, TextField, useToast } from "../components/ui";
import { errorText, t, tr, type MessageKey } from "../i18n";

const ANTHROPIC_KEYS = "https://console.anthropic.com/settings/keys";
const ANTHROPIC_PRICING = "https://www.anthropic.com/pricing";
const OLLAMA_DOWNLOAD = "https://ollama.com/download";
const LMSTUDIO_DOWNLOAD = "https://lmstudio.ai";

/** The model apps Posta looks for, by name. */
// i18n-ignore: product names
const LOCAL_APP_NAMES = ["Ollama", "LM Studio", "Jan", "llama.cpp"];

/** Apple's reasons, as the core's coded messages. */
const APPLE_REASON: Record<AppleUnavailable, MessageKey> = {
  notMac: "coreMsg.ai_apple_not_mac",
  notInBuild: "coreMsg.ai_apple_not_in_build",
  osTooOld: "coreMsg.ai_apple_os_too_old",
  deviceNotEligible: "coreMsg.ai_apple_not_eligible",
  appleIntelligenceNotEnabled: "coreMsg.ai_apple_turned_off",
  modelNotReady: "coreMsg.ai_apple_not_ready",
  unknown: "coreMsg.ai_apple_unknown",
};

function Section({ title, description, children }: { title: string; description?: ReactNode; children: ReactNode }) {
  return (
    <section className="border-b border-line pb-8 not-first:pt-8 last:border-b-0">
      <h2 className="font-medium">{title}</h2>
      {description && <p className="mt-1 text-muted">{description}</p>}
      <div className="mt-4">{children}</div>
    </section>
  );
}

function Outcome({ result }: { result: { ok: boolean; message: string } | null }) {
  if (!result) return null;
  return result.ok ? (
    <div role="status" className="flex items-start gap-3 rounded-[8px] border border-ok-line bg-ok-bg px-3 py-2.5">
      <Tick02Icon size={14} className="mt-0.5 shrink-0 text-st-published" aria-hidden />
      <p className="min-w-0 flex-1 break-words text-ok-ink">{result.message}</p>
    </div>
  ) : (
    <ErrorNote message={result.message} />
  );
}

/** One sentence on where the text goes, for the chosen AI. */
export function AiPrivacyNote({ text }: { text: string }) {
  return (
    <div className="flex items-start gap-2.5 rounded-[8px] border border-line bg-side px-3 py-2.5" role="note">
      <Shield01Icon size={14} className="mt-0.5 shrink-0" aria-hidden />
      <p className="flex-1 text-ink-soft">{text}</p>
    </div>
  );
}

/** Where the text goes for these settings, in one sentence. */
export function aiPrivacyText(s: Pick<AiSettings, "provider" | "baseUrl">): string {
  const tool = toolOf(s.provider);
  if (tool) return t("ai.privacyTool", { tool: TOOL_NAME[tool], vendor: TOOL_VENDOR[tool] });
  if (s.provider === "apple") return t("ai.privacyApple");
  if (s.provider === "local") return t("ai.privacyLocal");
  return t("ai.privacyRemote", { host: aiProviderName(s) });
}

export function aiProviderName(s: Pick<AiSettings, "provider" | "baseUrl"> | null | undefined): string {
  if (!s || s.provider === "anthropic") return "Anthropic";
  if (s.provider === "apple") return t("ai.appleName");
  const tool = toolOf(s.provider);
  if (tool) return TOOL_NAME[tool];
  try {
    return s.baseUrl ? new URL(s.baseUrl).host : t("ai.theAiService");
  } catch {
    return t("ai.theAiService");
  }
}

interface Form {
  provider: AiProvider;
  model: string;
  /** Typed per provider, so switching back and forth keeps both. */
  openaiModel: string;
  baseUrl: string;
  apiKey: string;
  /** The model app on this computer: its address and model. */
  localBase: string;
  localModel: string;
  /** The model for a signed-in tool; blank: the tool's default. */
  toolModel: string;
}

export function AiSettingsTab() {
  const { postsVersion } = useStore();
  const [saved, setSaved] = useState<AiSettings | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  useEffect(() => {
    api
      .aiSettings()
      .then((s) => {
        setSaved(s);
        setLoadError(null);
      })
      .catch((e: Error) => setLoadError(errorText(e)));
  }, [postsVersion]);

  return (
    <>
      <Section title={t("ai.writingTitle")} description={t("ai.writingDescriptionChoices")}>
        {loadError ? <ErrorNote message={loadError} /> : !saved ? <Spinner /> : <TextForm saved={saved} onSaved={setSaved} />}
      </Section>
      {saved && (
        <Section
          title={t("ai.picturesTitle")}
          description={
            <>
              {t("ai.picturesDescription")} {onThisComputer(saved.provider) ? t("ai.picturesTextOnly") : toolOf(saved.provider) ? t("ai.picturesToolKeyOnly") : ""}
            </>
          }
        >
          <ImageForm saved={saved} onSaved={setSaved} />
        </Section>
      )}
    </>
  );
}

/** What was found on this computer, looked up when the screen opens and on Rescan. */
export interface Scan {
  busy: boolean;
  local: LocalDetection | null;
  apple: AppleStatus | null;
  tools: ToolDetection | null;
}

/** Looks on this computer when the component using it appears, and again on `rescan`. */
export function useScan() {
  const [scan, setScan] = useState<Scan>({ busy: true, local: null, apple: null, tools: null });
  const rescan = useCallback(async () => {
    setScan((s) => ({ ...s, busy: true }));
    const [local, apple, tools] = await Promise.allSettled([api.detectLocalAi(), api.appleAiStatus(), api.detectAiTools()]);
    setScan({
      busy: false,
      local: local.status === "fulfilled" ? local.value : { servers: [] },
      apple: apple.status === "fulfilled" ? apple.value : null,
      tools: tools.status === "fulfilled" ? tools.value : { tools: [], missing: [] },
    });
  }, []);
  useEffect(() => {
    void rescan();
  }, [rescan]);
  return { scan, rescan };
}

/** A suggestion from what was found: what stays on this computer first, then a signed-in tool. */
export type Suggestion = { provider: "local"; server: LocalServer } | { provider: "apple" } | { provider: AiProvider; tool: FoundTool } | null;

export function suggestionOf(scan: Scan): Suggestion {
  const readyServer = scan.local?.servers.find((s) => !s.needsKey && s.models.length);
  const signedInTool = scan.tools?.tools.find((f) => f.signedIn === true);
  if (readyServer) return { provider: "local", server: readyServer };
  if (scan.apple?.available) return { provider: "apple" };
  if (signedInTool) return { provider: providerOf(signedInTool.tool), tool: signedInTool };
  return null;
}

/**
 * "Found on this computer": the signed-in tools, model apps and Apple's
 * model that the scan found, each a choice, with what was not found under
 * them. Used in Settings → AI and in the first-run AI step.
 */
export function FoundOnComputer({
  scan,
  rescan,
  selected,
  suggestion,
  onPickTool,
  onPickLocal,
  onPickApple,
  firstRun,
  children,
}: {
  scan: Scan;
  rescan: () => void | Promise<void>;
  selected: { provider: AiProvider | null; localBase?: string };
  suggestion: Suggestion;
  onPickTool: (f: FoundTool) => void;
  onPickLocal: (s: LocalServer) => void;
  onPickApple: () => void;
  /** In the first-run step: say which tools are not installed even when nothing was found, and there is no Test button. */
  firstRun?: boolean;
  /** More rows after what was found (Settings: the saved model app that isn't running). */
  children?: ReactNode;
}) {
  const servers = scan.local?.servers ?? [];
  const tools = scan.tools?.tools ?? [];
  const appleOk = !!scan.apple?.available;
  const p = selected.provider;
  const notFound = LOCAL_APP_NAMES.filter((n) => !servers.some((s) => s.name === n));
  const toolsMissing = scan.tools?.missing ?? [];
  const nothing = !servers.length && !appleOk && !tools.length;
  // The first-run step leaves out what the person can do nothing about (a build without Apple's model).
  const appleHidden = (r: AppleUnavailable) => r === "notMac" || (!!firstRun && r === "notInBuild");
  const appleReason = scan.apple && !scan.apple.available && scan.apple.reason && !appleHidden(scan.apple.reason) ? t(APPLE_REASON[scan.apple.reason]) : null;
  const link = (href: string, label: string) => (
    <a href={href} target="_blank" rel="noreferrer" className="inline-flex items-center gap-0.5 text-ink underline underline-offset-2">
      {label} <LinkSquare02Icon size={11} aria-hidden />
    </a>
  );
  return (
    <div className="flex flex-col gap-2" role="radiogroup" aria-label={t("ai.foundTitle")}>
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-[13px] font-medium">{t("ai.foundTitle")}</h3>
        <Button size="sm" variant="ghost" onClick={() => void rescan()} busy={scan.busy}>
          <RefreshIcon size={12} aria-hidden />
          {t("ai.rescan")}
        </Button>
      </div>
      {scan.busy && !scan.local ? (
        <p className="text-[12px] text-muted" role="status">
          {t("ai.scanning")}
        </p>
      ) : (
        <>
          {tools.map((f) => (
            <ChoiceRow
              key={f.tool}
              selected={p === providerOf(f.tool)}
              onSelect={() => onPickTool(f)}
              icon={<ComputerTerminal01Icon size={14} />}
              title={f.name}
              detail={toolDetail(f)}
              note={toolNote(f, !firstRun)}
              badge={suggestion && "tool" in suggestion && suggestion.tool.tool === f.tool ? t("ai.suggested") : undefined}
            />
          ))}
          {servers.map((s) => (
            <ChoiceRow
              key={s.baseUrl}
              selected={p === "local" && selected.localBase === s.baseUrl}
              onSelect={() => onPickLocal(s)}
              icon={<CpuIcon size={14} />}
              title={s.name}
              detail={localDetail(s)}
              badge={suggestion && "server" in suggestion && suggestion.server.baseUrl === s.baseUrl ? t("ai.suggested") : undefined}
            />
          ))}
          {children}
          {appleOk && (
            <ChoiceRow
              selected={p === "apple"}
              onSelect={onPickApple}
              icon={<CpuIcon size={14} />}
              title={t("ai.appleName")}
              detail={t("ai.appleDetail")}
              badge={suggestion?.provider === "apple" ? t("ai.suggested") : undefined}
            />
          )}
          {nothing && (
            <p className="text-[13px] text-ink-soft">
              {tr("ai.nothingFound", { ollama: link(OLLAMA_DOWNLOAD, "Ollama"), lmstudio: link(LMSTUDIO_DOWNLOAD, "LM Studio") /* i18n-ignore: product names */ })}
            </p>
          )}
          {(!nothing || firstRun) && toolsMissing.length > 0 && <p className="text-[12px] text-muted">{t("ai.notInstalled", { names: toolsMissing.join(", ") })}</p>}
          {servers.length > 0 && notFound.length > 0 && <p className="text-[12px] text-muted">{t("ai.notFound", { names: notFound.join(", ") })}</p>}
          {tools.length > 0 && <p className="text-[12px] text-muted">{t("ai.toolsNotAffiliated")}</p>}
          {/* Each reason already names Apple Intelligence. */}
          {appleReason && <p className="text-[12px] text-muted">{appleReason}</p>}
        </>
      )}
    </div>
  );
}

/** A row in the list of choices: a radio with a title, a detail line and an optional note. */
function ChoiceRow({
  selected,
  onSelect,
  icon,
  title,
  detail,
  note,
  badge,
}: {
  selected: boolean;
  onSelect: () => void;
  icon: ReactNode;
  title: string;
  detail?: ReactNode;
  note?: ReactNode;
  badge?: string;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      onClick={onSelect}
      className={`flex w-full items-start gap-3 rounded-[8px] border px-3 py-2.5 text-start transition-colors ${selected ? "border-ink/40 bg-selected" : "border-line bg-surface hover:bg-hover"}`}
    >
      <span className="mt-0.5 grid h-7 w-7 shrink-0 place-items-center rounded-[8px] border border-line bg-side text-ink-soft" aria-hidden>
        {icon}
      </span>
      <span className="min-w-0 flex-1">
        <span className="flex items-center gap-2">
          <span className="font-medium">{title}</span>
          {badge && <span className="rounded-full border border-line px-1.5 text-[11px] text-muted">{badge}</span>}
        </span>
        {detail && <span className="block text-[12px] text-muted">{detail}</span>}
        {note && <span className="block text-[12px] text-ink-soft">{note}</span>}
      </span>
      <span className="mt-1 grid h-4 w-4 shrink-0 place-items-center" aria-hidden>
        {selected && <Tick02Icon size={14} />}
      </span>
    </button>
  );
}

const hostPort = (url: string) => {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
};

/** "~/.local/bin · 2.1.341". */
const toolDetail = (f: FoundTool) => [f.place, f.version].filter(Boolean).join(" · ");

/** The account line: who is signed in, the plan, and how much is left. */
function toolNote(f: FoundTool, canTest = true): string {
  if (f.signedIn === false) return t("ai.toolSignedOut");
  const parts: string[] = [];
  if (f.account) parts.push(f.account);
  if (f.plan) parts.push(t("ai.toolPlan", { plan: f.plan.charAt(0).toUpperCase() + f.plan.slice(1) }));
  if (f.usage) {
    const left = Math.max(0, Math.round(100 - f.usage.usedPercent));
    const win = f.usage.windowMinutes === 300 ? t("ai.toolWindow5h") : f.usage.windowMinutes === 10080 ? t("ai.toolWindowWeek") : f.usage.windowMinutes === 43200 ? t("ai.toolWindowMonth") : null;
    parts.push(win ? t("ai.toolLeftIn", { percent: left, window: win }) : t("ai.toolLeft", { percent: left }));
  }
  if (f.signedIn === null) parts.push(canTest ? t("ai.toolSignInUnknown") : t("firstRun.ai.signInUnknown"));
  return parts.join(" · ");
}

function localDetail(s: LocalServer): string {
  const where = hostPort(s.baseUrl);
  if (s.needsKey) return t("ai.localDetailNeedsKey", { where });
  return s.models.length ? t("ai.localDetail", { where, count: s.models.length }) : t("ai.localDetailNoModels", { where });
}

function TextForm({ saved, onSaved }: { saved: AiSettings; onSaved: (s: AiSettings) => void }) {
  const toast = useToast();
  const { scan, rescan } = useScan();
  const initial = (s: AiSettings): Form => ({
    provider: s.provider,
    model: s.provider === "anthropic" ? s.model : "claude-sonnet-5-5",
    openaiModel: s.provider === "openai" ? s.model : "",
    baseUrl: s.provider === "openai" ? (s.baseUrl ?? "") : "",
    apiKey: "",
    localBase: s.provider === "local" ? (s.baseUrl ?? "") : "",
    localModel: s.provider === "local" ? s.model : "",
    toolModel: toolOf(s.provider) ? s.model : "",
  });
  const [form, setForm] = useState<Form>(() => initial(saved));
  const [result, setResult] = useState<{ ok: boolean; message: string } | null>(null);
  const [busy, setBusy] = useState<"test" | "save" | "forget" | null>(null);
  const [confirmForget, setConfirmForget] = useState(false);
  const touched = useRef(false);

  const set = <K extends keyof Form>(k: K) => (v: Form[K]) => {
    touched.current = true;
    setForm((f) => ({ ...f, [k]: v }));
    setResult(null);
  };

  const servers = scan.local?.servers ?? [];
  const tools = scan.tools?.tools ?? [];
  const appleOk = !!scan.apple?.available;
  // A suggestion when nothing is set up yet: preselected in the form, never saved by itself.
  // What stays on this computer comes first, then a signed-in tool.
  const suggestion = saved.ready ? null : suggestionOf(scan);
  useEffect(() => {
    if (touched.current || !suggestion) return;
    if ("server" in suggestion) {
      const s = suggestion.server;
      setForm((f) => ({ ...f, provider: "local", localBase: s.baseUrl, localModel: s.models[0]?.id ?? "" }));
    } else setForm((f) => ({ ...f, provider: suggestion.provider, toolModel: "" }));
    // Only when the scan finishes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scan.busy]);

  const pickTool = (f: FoundTool) => {
    touched.current = true;
    const provider = providerOf(f.tool);
    setForm((x) => ({ ...x, provider, toolModel: provider === saved.provider ? saved.model : "" }));
    setResult(null);
  };

  const pickLocal = (s: LocalServer) => {
    touched.current = true;
    setForm((f) => ({
      ...f,
      provider: "local",
      localBase: s.baseUrl,
      localModel: s.models.some((m) => m.id === f.localModel) ? f.localModel : (s.models[0]?.id ?? ""),
    }));
    setResult(null);
  };

  const p = form.provider;
  const anthropic = p === "anthropic";
  // The saved key belongs to the saved provider.
  const keySaved = saved.hasKey && saved.provider === p;
  const server = servers.find((s) => s.baseUrl === form.localBase) ?? null;
  // The saved model app, when it isn't running now.
  const savedLocalMissing = saved.provider === "local" && !!saved.baseUrl && !servers.some((s) => s.baseUrl === saved.baseUrl);

  const input = (): AiSettingsInput => {
    if (p === "local") return { provider: "local", model: form.localModel.trim(), baseUrl: form.localBase.trim() };
    if (p === "apple") return { provider: "apple" };
    if (toolOf(p)) return { provider: p, model: form.toolModel.trim() || null };
    return {
      provider: p,
      model: anthropic ? form.model : form.openaiModel.trim(),
      // For Anthropic, keep a non-standard address only if one was saved (set with the CLI).
      baseUrl: anthropic ? (saved.provider === "anthropic" ? saved.baseUrl : null) : form.baseUrl.trim(),
      apiKey: form.apiKey.trim() || null,
    };
  };
  const missing =
    p === "anthropic"
      ? !form.apiKey.trim() && !keySaved
      : p === "openai"
        ? !form.baseUrl.trim() || !form.openaiModel.trim()
        : p === "local"
          ? !form.localBase || !form.localModel.trim() || !!server?.needsKey
          : p === "apple"
            ? !appleOk
            : !tools.some((f) => providerOf(f.tool) === p) && saved.provider !== p;
  const missingNote = p === "anthropic" ? t("ai.pasteKeyFirst") : p === "openai" ? t("ai.fillAddressAndModel") : p === "local" ? t("ai.pickModelFirst") : "";

  const run = async (what: "test" | "save") => {
    setBusy(what);
    setResult(null);
    try {
      if (what === "test") {
        const r = await api.testAi(input());
        setResult({ ok: true, message: r.message });
      } else {
        const s = await api.saveAiSettings(input());
        onSaved(s);
        setForm((f) => ({ ...f, apiKey: "" }));
        toast(t("ai.settingsSaved"));
      }
    } catch (e) {
      setResult({ ok: false, message: errorText(e) });
    } finally {
      setBusy(null);
    }
  };

  const forget = async () => {
    if (!confirmForget) return setConfirmForget(true);
    setBusy("forget");
    try {
      await api.clearAiSettings();
      const s = await api.aiSettings();
      onSaved(s);
      touched.current = false;
      setForm(initial(s));
      setResult(null);
      setConfirmForget(false);
      toast(t("ai.settingsForgotten"));
    } catch (e) {
      setResult({ ok: false, message: errorText(e) });
    } finally {
      setBusy(null);
    }
  };

  const link = (href: string, label: string) => (
    <a href={href} target="_blank" rel="noreferrer" className="inline-flex items-center gap-0.5 text-ink underline underline-offset-2">
      {label} <LinkSquare02Icon size={11} aria-hidden />
    </a>
  );

  return (
    <form
      className="flex flex-col gap-5"
      onSubmit={(e) => {
        e.preventDefault();
        if (!missing) void run("save");
      }}
    >
      <FoundOnComputer
        scan={scan}
        rescan={rescan}
        selected={{ provider: p, localBase: form.localBase }}
        suggestion={suggestion}
        onPickTool={pickTool}
        onPickLocal={pickLocal}
        onPickApple={() => set("provider")("apple")}
      >
        {savedLocalMissing && (
          <ChoiceRow
            selected={p === "local" && form.localBase === saved.baseUrl}
            onSelect={() => set("provider")("local")}
            icon={<CpuIcon size={14} />}
            title={saved.model}
            detail={t("ai.localNotRunning", { where: hostPort(saved.baseUrl!) })}
          />
        )}
      </FoundOnComputer>

      <div className="flex flex-col gap-2" role="radiogroup" aria-label={t("ai.keyChoicesTitle")}>
        <h3 className="text-[13px] font-medium">{t("ai.keyChoicesTitle")}</h3>
        <ChoiceRow selected={anthropic} onSelect={() => set("provider")("anthropic")} icon={<Key01Icon size={14} />} title={t("ai.serviceAnthropic")} detail={t("ai.anthropicDetail")} />
        <ChoiceRow selected={p === "openai"} onSelect={() => set("provider")("openai")} icon={<Key01Icon size={14} />} title={t("ai.serviceOther")} detail={t("ai.otherDetail")} />
      </div>

      <p className="text-[12px] text-muted">
        {tr("ai.assistantsLine", {
          link: (
            <a href={routeHref({ name: "settings", tab: "assistants" })} className="text-ink underline underline-offset-2">
              {t("settings.tab.assistants")}
            </a>
          ),
        })}
      </p>

      <div className="flex flex-col gap-4 border-t border-line pt-5">
        <AiPrivacyNote text={aiPrivacyText({ provider: p, baseUrl: p === "openai" ? form.baseUrl : null })} />

        {p === "local" &&
          (server?.needsKey ? (
            <p className="text-[13px]">{t("coreMsg.ai_local_needs_key", { app: server.name })}</p>
          ) : (
            <div className="flex flex-col gap-1.5">
              <label htmlFor="ai-local-model" className="text-[13px] font-medium">
                {t("ai.model")}
              </label>
              {server && server.models.length ? (
                <select
                  id="ai-local-model"
                  value={form.localModel}
                  onChange={(e) => set("localModel")(e.target.value)}
                  className="h-9 rounded-[8px] border border-line-strong bg-surface px-2.5 outline-none focus:border-ink"
                >
                  {server.models.map((m) => (
                    <option key={m.id} value={m.id}>
                      {m.loaded === false ? t("ai.modelNotLoaded", { model: m.id }) : m.id}
                    </option>
                  ))}
                </select>
              ) : (
                <input
                  id="ai-local-model"
                  value={form.localModel}
                  onChange={(e) => set("localModel")(e.target.value)}
                  className="h-9 rounded-[8px] border border-line-strong bg-surface px-2.5 outline-none focus:border-ink"
                />
              )}
              <p className="text-[12px] text-muted">{server && !server.models.length ? t("ai.localNoModelsHint", { app: server.name }) : t("ai.localModelHint")}</p>
            </div>
          ))}

        {p === "apple" && <p className="text-[13px] text-ink-soft">{t("ai.appleNote")}</p>}

        {toolOf(p) && (
          <>
            <p className="text-[12px] text-muted">{t("ai.toolSignInNote")}</p>
            <TextField label={t("ai.modelOptional")} value={form.toolModel} onChange={set("toolModel")} hint={t("ai.toolModelHint", { tool: TOOL_NAME[toolOf(p)!] })} />
          </>
        )}

        {anthropic && (
          <>
            <TextField
              label={t("ai.anthropicKey")}
              kind="password"
              value={form.apiKey}
              onChange={set("apiKey")}
              // i18n-ignore: sample value
              placeholder={keySaved ? t("ai.keySavedPlaceholder") : "sk-ant-…"}
              hint={tr("ai.anthropicKeyHint", { console: link(ANTHROPIC_KEYS, t("ai.anthropicConsole")), pricing: link(ANTHROPIC_PRICING, t("ai.pricingPage")) })}
            />
            <div className="flex flex-col gap-1.5">
              <label htmlFor="ai-model" className="text-[13px] font-medium">
                {t("ai.model")}
              </label>
              <select
                id="ai-model"
                value={form.model}
                onChange={(e) => set("model")(e.target.value)}
                className="h-9 rounded-[8px] border border-line-strong bg-surface px-2.5 outline-none focus:border-ink"
              >
                {saved.models.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.label}
                  </option>
                ))}
                {!saved.models.some((m) => m.id === form.model) && <option value={form.model}>{form.model}</option>}
              </select>
              <p className="text-[12px] text-muted">{t("ai.modelHint")}</p>
            </div>
          </>
        )}

        {p === "openai" && (
          <>
            <TextField
              label={t("ai.address")}
              value={form.baseUrl}
              onChange={set("baseUrl")}
              // i18n-ignore: sample value
              placeholder="https://api.openai.com/v1"
              hint={t("ai.addressHintOther")}
            />
            <TextField label={t("ai.modelName")} value={form.openaiModel} onChange={set("openaiModel")} placeholder="gpt-4o-mini…" hint={t("ai.modelNameHint")} /* i18n-ignore: sample value */ />
            <TextField label={t("ai.apiKeyOptional")} kind="password" value={form.apiKey} onChange={set("apiKey")} placeholder={keySaved ? t("ai.keySavedPlaceholder") : undefined} />
          </>
        )}

        <Outcome result={result} />
        <div className="flex items-center gap-2 pt-1">
          <Button onClick={() => void run("test")} busy={busy === "test"} disabled={missing}>
            {t("ai.test")}
          </Button>
          <Button type="submit" variant="primary" busy={busy === "save"} disabled={missing}>
            {t("common.save")}
          </Button>
          <p className="ms-1 text-[12px] text-muted">{missing ? missingNote : onThisComputer(p) ? t("ai.testLocal") : toolOf(p) ? t("ai.testTool") : t("ai.testCost")}</p>
        </div>
        {!onThisComputer(p) && !toolOf(p) && <p className="text-[12px] text-muted">{t("ai.keyStored")}</p>}
        {(saved.hasKey || saved.ready || saved.image.ready) && (
          <div className="flex flex-col gap-2">
            <div className="flex items-center gap-2">
              <Button variant={confirmForget ? "danger" : "ghost"} busy={busy === "forget"} onClick={() => void forget()}>
                {confirmForget ? t("ai.forgetConfirm") : t("ai.forget")}
              </Button>
              {confirmForget && (
                <Button variant="ghost" onClick={() => setConfirmForget(false)}>
                  {t("ai.keepThem")}
                </Button>
              )}
            </div>
            {confirmForget && (
              <p className="text-[12px] text-ink" role="status">
                {t("ai.forgetExplain")}
              </p>
            )}
          </div>
        )}
      </div>
    </form>
  );
}

function ImageForm({ saved, onSaved }: { saved: AiSettings; onSaved: (s: AiSettings) => void }) {
  const toast = useToast();
  const [baseUrl, setBaseUrl] = useState(saved.image.baseUrl ?? "");
  const [model, setModel] = useState(saved.image.model ?? "");
  const [apiKey, setApiKey] = useState("");
  const [result, setResult] = useState<{ ok: boolean; message: string } | null>(null);
  const [busy, setBusy] = useState<"test" | "save" | "forget" | null>(null);
  const missing = !baseUrl.trim() || !model.trim();
  const input = () => ({ baseUrl: baseUrl.trim(), model: model.trim(), apiKey: apiKey.trim() || null });
  const change = (f: (v: string) => void) => (v: string) => {
    f(v);
    setResult(null);
  };

  const run = async (what: "test" | "save" | "forget") => {
    setBusy(what);
    setResult(null);
    try {
      if (what === "test") setResult({ ok: true, message: (await api.testImageAi(input())).message });
      else if (what === "save") {
        onSaved(await api.saveImageAiSettings(input()));
        setApiKey("");
        toast(t("ai.pictureSettingsSaved"));
      } else {
        onSaved(await api.clearImageAiSettings());
        setBaseUrl("");
        setModel("");
        setApiKey("");
        toast(t("ai.pictureSettingsForgotten"));
      }
    } catch (e) {
      setResult({ ok: false, message: errorText(e) });
    } finally {
      setBusy(null);
    }
  };

  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(e) => {
        e.preventDefault();
        if (!missing) void run("save");
      }}
    >
      <TextField label={t("ai.address")} value={baseUrl} onChange={change(setBaseUrl)} placeholder="https://api.openai.com/v1" /* i18n-ignore: sample value */ />
      <TextField label={t("ai.pictureModel")} value={model} onChange={change(setModel)} placeholder="gpt-image-2" hint={t("ai.modelNameHint")} /* i18n-ignore: sample value */ />
      <TextField
        label={t("ai.apiKey")}
        kind="password"
        value={apiKey}
        onChange={change(setApiKey)}
        placeholder={saved.image.hasKey ? t("ai.keySavedPlaceholder") : undefined}
        hint={t("ai.imageKeyHint")}
      />
      <Outcome result={result} />
      <div className="flex items-center gap-2 pt-1">
        <Button onClick={() => void run("test")} busy={busy === "test"} disabled={missing}>
          {t("ai.test")}
        </Button>
        <Button type="submit" variant="primary" busy={busy === "save"} disabled={missing}>
          {t("common.save")}
        </Button>
        {saved.image.ready && (
          <Button variant="ghost" busy={busy === "forget"} onClick={() => void run("forget")}>
            {t("ai.forgetShort")}
          </Button>
        )}
        <p className="ms-1 text-[12px] text-muted">{t("ai.imageTestNote")}</p>
      </div>
    </form>
  );
}
