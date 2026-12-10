// Settings → AI: the person's own AI key, provider and model, with a Test
// button (the storage-bucket form is the model for "enter a key, test it").
// Keys go into the system keychain through the core and never come back.

import { useEffect, useState, type ReactNode } from "react";
import { Check, ExternalLink, ShieldCheck } from "lucide-react";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import type { AiProvider, AiSettings, AiSettingsInput } from "../lib/aiTypes";
import { Button, ErrorNote, Segmented, Spinner, TextField, useToast } from "../components/ui";

const ANTHROPIC_KEYS = "https://console.anthropic.com/settings/keys";
const ANTHROPIC_PRICING = "https://www.anthropic.com/pricing";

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
    <div role="status" className="flex items-start gap-3 rounded-[8px] border border-[#cfe9dc] bg-[#f3faf6] px-3 py-2.5">
      <Check size={14} className="mt-0.5 shrink-0 text-st-published" aria-hidden />
      <p className="min-w-0 flex-1 break-words text-[#1d5c40]">{result.message}</p>
    </div>
  ) : (
    <ErrorNote message={result.message} />
  );
}

/** The privacy promise, shown here and in the composer's AI panel. */
export function AiPrivacyNote({ provider }: { provider: string }) {
  return (
    <div className="flex items-start gap-2.5 rounded-[8px] border border-line bg-side px-3 py-2.5" role="note">
      <ShieldCheck size={14} className="mt-0.5 shrink-0" aria-hidden />
      <p className="flex-1 text-[#3d3d3b]">
        Your text is sent to {provider} only when you press an AI button in the composer. Nothing is sent otherwise, and Posta never sends your channels’ passwords or keys.
      </p>
    </div>
  );
}

export function aiProviderName(s: Pick<AiSettings, "provider" | "baseUrl"> | null | undefined): string {
  if (!s || s.provider === "anthropic") return "Anthropic";
  try {
    return s.baseUrl ? new URL(s.baseUrl).host : "the AI service";
  } catch {
    return "the AI service";
  }
}

interface Form {
  provider: AiProvider;
  model: string;
  /** Typed per provider, so switching back and forth keeps both. */
  openaiModel: string;
  baseUrl: string;
  apiKey: string;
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
      .catch((e: Error) => setLoadError(e.message));
  }, [postsVersion]);

  return (
    <>
      <Section
        title="AI writing"
        description="Posta can help you write: improve or shorten a post, fix spelling, change its tone, translate it, draft a post for each platform, or split long text into a thread. It uses your own AI account, so you pay the AI company directly for what you use."
      >
        {loadError ? <ErrorNote message={loadError} /> : !saved ? <Spinner /> : <TextForm saved={saved} onSaved={setSaved} />}
      </Section>
      {saved && (
        <Section
          title="Pictures"
          description="Optional. Make a picture from a description and add it to your media library. This needs a service with an OpenAI-compatible image endpoint, such as OpenAI. Anthropic doesn’t make pictures."
        >
          <ImageForm saved={saved} onSaved={setSaved} />
        </Section>
      )}
    </>
  );
}

function TextForm({ saved, onSaved }: { saved: AiSettings; onSaved: (s: AiSettings) => void }) {
  const toast = useToast();
  const initial = (s: AiSettings): Form => ({
    provider: s.provider,
    model: s.provider === "anthropic" ? s.model : "claude-sonnet-5-5",
    openaiModel: s.provider === "openai" ? s.model : "",
    baseUrl: s.provider === "openai" ? (s.baseUrl ?? "") : "",
    apiKey: "",
  });
  const [form, setForm] = useState<Form>(() => initial(saved));
  const [result, setResult] = useState<{ ok: boolean; message: string } | null>(null);
  const [busy, setBusy] = useState<"test" | "save" | "forget" | null>(null);
  const [confirmForget, setConfirmForget] = useState(false);

  const set = <K extends keyof Form>(k: K) => (v: Form[K]) => {
    setForm((f) => ({ ...f, [k]: v }));
    setResult(null);
  };
  const anthropic = form.provider === "anthropic";
  // The saved key belongs to the saved provider.
  const keySaved = saved.hasKey && saved.provider === form.provider;
  const input = (): AiSettingsInput => ({
    provider: form.provider,
    model: anthropic ? form.model : form.openaiModel.trim(),
    // For Anthropic, keep a non-standard address only if one was saved (set with the CLI).
    baseUrl: anthropic ? (saved.provider === "anthropic" ? saved.baseUrl : null) : form.baseUrl.trim(),
    apiKey: form.apiKey.trim() || null,
  });
  const missing = anthropic ? !form.apiKey.trim() && !keySaved : !form.baseUrl.trim() || !form.openaiModel.trim();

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
        toast("AI settings saved");
      }
    } catch (e) {
      setResult({ ok: false, message: (e as Error).message });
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
      setForm(initial(s));
      setResult(null);
      setConfirmForget(false);
      toast("AI settings and keys forgotten");
    } catch (e) {
      setResult({ ok: false, message: (e as Error).message });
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
      <AiPrivacyNote provider={anthropic ? "Anthropic" : "the AI service you set up here"} />
      <div className="flex flex-col gap-1.5">
        <span className="text-[13px] font-medium">AI service</span>
        <div>
          <Segmented
            label="AI service"
            value={form.provider}
            onChange={set("provider")}
            options={[
              { value: "anthropic", label: "Anthropic (Claude)" },
              { value: "openai", label: "OpenAI or another service" },
            ]}
          />
        </div>
      </div>

      {anthropic ? (
        <>
          <TextField
            label="Anthropic API key"
            kind="password"
            value={form.apiKey}
            onChange={set("apiKey")}
            placeholder={keySaved ? "Saved. Paste a new one to replace it" : "sk-ant-…"}
            hint={
              <>
                Make one in the{" "}
                <a href={ANTHROPIC_KEYS} target="_blank" rel="noreferrer" className="inline-flex items-center gap-0.5 text-ink underline underline-offset-2">
                  Anthropic Console <ExternalLink size={11} aria-hidden />
                </a>{" "}
                under API keys. Anthropic charges per use; see their{" "}
                <a href={ANTHROPIC_PRICING} target="_blank" rel="noreferrer" className="inline-flex items-center gap-0.5 text-ink underline underline-offset-2">
                  pricing page <ExternalLink size={11} aria-hidden />
                </a>
                .
              </>
            }
          />
          <div className="flex flex-col gap-1.5">
            <label htmlFor="ai-model" className="text-[13px] font-medium">
              Model
            </label>
            <select
              id="ai-model"
              value={form.model}
              onChange={(e) => set("model")(e.target.value)}
              className="h-9 rounded-[8px] border border-line-strong bg-white px-2.5 outline-none focus:border-ink"
            >
              {saved.models.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.label}
                </option>
              ))}
              {!saved.models.some((m) => m.id === form.model) && <option value={form.model}>{form.model}</option>}
            </select>
            <p className="text-[12px] text-muted">Sonnet is a good start for social posts. You can change this any time.</p>
          </div>
        </>
      ) : (
        <>
          <TextField
            label="Address"
            value={form.baseUrl}
            onChange={set("baseUrl")}
            placeholder="https://api.openai.com/v1"
            hint="Any service that works like OpenAI’s. For Ollama on this computer, use http://localhost:11434/v1."
          />
          <TextField label="Model name" value={form.openaiModel} onChange={set("openaiModel")} placeholder="gpt-4o-mini, llama3.2…" hint="As the service names it." />
          <TextField
            label="API key (optional for a model on this computer)"
            kind="password"
            value={form.apiKey}
            onChange={set("apiKey")}
            placeholder={keySaved ? "Saved. Paste a new one to replace it" : undefined}
          />
        </>
      )}

      <Outcome result={result} />
      <div className="flex items-center gap-2 pt-1">
        <Button onClick={() => void run("test")} busy={busy === "test"} disabled={missing}>
          Test
        </Button>
        <Button type="submit" variant="primary" busy={busy === "save"} disabled={missing}>
          Save
        </Button>
        <p className="ml-1 text-[12px] text-muted">
          {missing ? (anthropic ? "Paste your API key first." : "Fill in the address and the model name.") : "The test sends one tiny message, which costs a fraction of a cent."}
        </p>
      </div>
      <p className="text-[12px] text-muted">The key is stored in this computer’s keychain. Posta only uses it to send the requests you ask for.</p>
      {(saved.hasKey || saved.ready || saved.image.ready) && (
        <div className="flex flex-col gap-2">
          <div className="flex items-center gap-2">
            <Button variant={confirmForget ? "danger" : "ghost"} busy={busy === "forget"} onClick={() => void forget()}>
              {confirmForget ? "Forget the AI settings and keys" : "Forget AI settings"}
            </Button>
            {confirmForget && (
              <Button variant="ghost" onClick={() => setConfirmForget(false)}>
                Keep them
              </Button>
            )}
          </div>
          {confirmForget && (
            <p className="text-[12px] text-ink" role="status">
              Posta deletes the keys and settings for writing and pictures from this computer. The keys still work in your AI account until you delete them there.
            </p>
          )}
        </div>
      )}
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
        toast("Picture settings saved");
      } else {
        onSaved(await api.clearImageAiSettings());
        setBaseUrl("");
        setModel("");
        setApiKey("");
        toast("Picture settings forgotten");
      }
    } catch (e) {
      setResult({ ok: false, message: (e as Error).message });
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
      <TextField label="Address" value={baseUrl} onChange={change(setBaseUrl)} placeholder="https://api.openai.com/v1" />
      <TextField label="Picture model" value={model} onChange={change(setModel)} placeholder="gpt-image-1" hint="As the service names it." />
      <TextField
        label="API key"
        kind="password"
        value={apiKey}
        onChange={change(setApiKey)}
        placeholder={saved.image.hasKey ? "Saved. Paste a new one to replace it" : undefined}
        hint="Leave empty to use the key above when it’s the same address."
      />
      <Outcome result={result} />
      <div className="flex items-center gap-2 pt-1">
        <Button onClick={() => void run("test")} busy={busy === "test"} disabled={missing}>
          Test
        </Button>
        <Button type="submit" variant="primary" busy={busy === "save"} disabled={missing}>
          Save
        </Button>
        {saved.image.ready && (
          <Button variant="ghost" busy={busy === "forget"} onClick={() => void run("forget")}>
            Forget
          </Button>
        )}
        <p className="ml-1 text-[12px] text-muted">The test checks the key and model without making a picture. Each picture you make is charged by the service.</p>
      </div>
    </form>
  );
}
