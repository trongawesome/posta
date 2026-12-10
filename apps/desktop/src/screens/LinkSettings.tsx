// Settings → Links: the person's own link shortener (Dub, Short.io or Kutt).
// The key goes into the system keychain through the core and never comes back.

import { useEffect, useState } from "react";
import { Check, ExternalLink } from "lucide-react";
import * as links from "../lib/composerApi";
import { useStore } from "../lib/store";
import type { ShortenerService, ShortenerSettings } from "../lib/composerTypes";
import { Button, ErrorNote, Segmented, Spinner, TextField, useToast } from "../components/ui";

const SERVICES: { id: ShortenerService; name: string; keys: string; domain: string; domainHint: string }[] = [
  {
    id: "dub",
    name: "Dub",
    keys: "https://app.dub.co/settings/tokens",
    domain: "dub.sh",
    domainHint: "Leave empty to use dub.sh, or enter a domain you added at Dub.",
  },
  {
    id: "shortio",
    name: "Short.io",
    keys: "https://app.short.io/settings/integrations/api-key",
    domain: "",
    domainHint: "The domain you set up at Short.io, such as go.example.com.",
  },
  {
    id: "kutt",
    name: "Kutt",
    keys: "https://kutt.it/settings",
    domain: "kutt.it",
    domainHint: "Leave empty to use kutt.it, or enter your own Kutt domain.",
  },
];

interface Form {
  service: ShortenerService;
  domain: string;
  apiUrl: string;
  apiKey: string;
}

const blank = (service: ShortenerService = "dub"): Form => ({ service, domain: "", apiUrl: "", apiKey: "" });

export function LinkSettings() {
  const { postsVersion } = useStore();
  const toast = useToast();
  const [saved, setSaved] = useState<ShortenerSettings | null | undefined>(undefined);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [form, setForm] = useState<Form>(blank());
  const [busy, setBusy] = useState<"save" | "test" | "remove" | null>(null);
  const [result, setResult] = useState<{ ok: boolean; message: string } | null>(null);
  const [confirmRemove, setConfirmRemove] = useState(false);

  useEffect(() => {
    links
      .linkShortener()
      .then((s) => {
        setSaved(s);
        setLoadError(null);
        if (s) setForm({ service: s.service, domain: s.domain === SERVICES.find((x) => x.id === s.service)?.domain ? "" : s.domain, apiUrl: s.apiUrl ?? "", apiKey: "" });
      })
      .catch((e: Error) => setLoadError(e.message));
  }, [postsVersion]);

  const service = SERVICES.find((s) => s.id === form.service)!;
  const keySaved = !!saved && saved.service === form.service && saved.hasKey;
  const input = () => ({
    service: form.service,
    domain: form.domain.trim() || null,
    apiUrl: form.service === "kutt" ? form.apiUrl.trim() || null : null,
    apiKey: form.apiKey.trim() || null,
  });
  const set = (patch: Partial<Form>) => {
    setForm((f) => ({ ...f, ...patch }));
    setResult(null);
  };

  const run = async (kind: "save" | "test") => {
    setBusy(kind);
    setResult(null);
    try {
      if (kind === "save") {
        const s = await links.setLinkShortener(input());
        setSaved(s);
        setForm((f) => ({ ...f, apiKey: "" }));
        toast(`Saved ${s.name} as your link shortener`);
      } else {
        setResult({ ok: true, message: await links.testLinkShortener(input()) });
      }
    } catch (e) {
      setResult({ ok: false, message: (e as Error).message });
    } finally {
      setBusy(null);
    }
  };

  const remove = async () => {
    if (!confirmRemove) {
      setConfirmRemove(true);
      return;
    }
    setBusy("remove");
    try {
      await links.clearLinkShortener();
      setSaved(null);
      setForm(blank(form.service));
      setResult(null);
      toast("Removed the link shortener");
    } catch (e) {
      setResult({ ok: false, message: (e as Error).message });
    } finally {
      setBusy(null);
      setConfirmRemove(false);
    }
  };

  if (loadError) return <ErrorNote message={loadError} />;
  if (saved === undefined) return <Spinner />;

  return (
    <div className="flex flex-col gap-6">
      <section>
        <h2 className="font-medium">Short links</h2>
        <p className="mt-1 text-muted">
          With a link shortener, the composer can swap the links in a post for short ones when it is sent, and the post’s statistics show how often each was clicked.
          Posta uses your own account: the short links and their clicks live there.
        </p>
        {saved && (
          <p className="mt-3 flex items-center gap-1.5 text-[13px]">
            <Check size={14} className="text-st-published" aria-hidden />
            Using {saved.name} with {saved.domain}
          </p>
        )}
      </section>

      <div className="flex flex-col gap-4">
        <div className="flex flex-col gap-1.5">
          <span className="text-[13px] font-medium">Service</span>
          <Segmented label="Link shortener" value={form.service} onChange={(v) => set({ ...blank(v) })} options={SERVICES.map((s) => ({ value: s.id, label: s.name }))} />
        </div>
        <TextField
          label="API key"
          kind="password"
          value={form.apiKey}
          onChange={(v) => set({ apiKey: v })}
          placeholder={keySaved ? "Saved. Paste a new key to replace it" : `Paste your ${service.name} API key`}
          hint={
            <>
              Kept in your computer’s keychain.{" "}
              <a href={service.keys} target="_blank" rel="noreferrer" className="inline-flex items-center gap-0.5 text-ink underline underline-offset-2">
                Get a key from {service.name} <ExternalLink size={11} aria-hidden />
              </a>
            </>
          }
        />
        <TextField label="Short link domain" value={form.domain} onChange={(v) => set({ domain: v })} placeholder={service.domain || "go.example.com"} hint={service.domainHint} />
        {form.service === "kutt" && (
          <TextField
            label="Kutt server (optional)"
            value={form.apiUrl}
            onChange={(v) => set({ apiUrl: v })}
            placeholder="https://kutt.it/api/v2"
            hint="Only if you run Kutt yourself: the address of its API."
          />
        )}
      </div>

      {result &&
        (result.ok ? (
          <div role="status" className="flex items-start gap-3 rounded-[8px] border border-ok-line bg-ok-bg px-3 py-2.5">
            <Check size={14} className="mt-0.5 shrink-0 text-st-published" aria-hidden />
            <p className="min-w-0 flex-1 break-words text-ok-ink">{result.message}</p>
          </div>
        ) : (
          <ErrorNote message={result.message} />
        ))}

      <div className="flex items-center gap-2">
        <Button variant="primary" onClick={() => void run("save")} busy={busy === "save"} disabled={!!busy || (!form.apiKey.trim() && !keySaved)}>
          Save
        </Button>
        <Button onClick={() => void run("test")} busy={busy === "test"} disabled={!!busy || (!form.apiKey.trim() && !keySaved)}>
          Test key
        </Button>
        <span className="flex-1" />
        {saved && (
          <Button variant={confirmRemove ? "danger" : "ghost"} onClick={() => void remove()} onBlur={() => setConfirmRemove(false)} busy={busy === "remove"} disabled={!!busy && busy !== "remove"}>
            {confirmRemove ? "Click again to remove" : "Remove"}
          </Button>
        )}
      </div>
      <p className="text-[12px] text-faint">
        Testing asks {service.name} to list your links; it makes no new link. Posts that already have short links keep them.
      </p>
    </div>
  );
}
