// Settings → Links: the person's own link shortener (Dub, Short.io or Kutt).
// The key goes into the system keychain through the core and never comes back.

import { useEffect, useState } from "react";
import { LinkSquare02Icon, Tick02Icon } from "../components/icons";
import * as links from "../lib/composerApi";
import { useStore } from "../lib/store";
import type { ShortenerService, ShortenerSettings } from "../lib/composerTypes";
import { Button, ErrorNote, Segmented, Spinner, TextField, useToast } from "../components/ui";
import { coreMessage, errorText, t } from "../i18n";

const SERVICES: { id: ShortenerService; name: string; keys: string; domain: string; domainHint: () => string }[] = [
  {
    id: "dub",
    name: "Dub",
    keys: "https://app.dub.co/settings/tokens",
    domain: "dub.sh",
    domainHint: () => t("links.domainHintDub"),
  },
  {
    id: "shortio",
    name: "Short.io",
    keys: "https://app.short.io/settings/integrations/api-key",
    domain: "",
    domainHint: () => t("links.domainHintShortio"),
  },
  {
    id: "kutt",
    name: "Kutt",
    keys: "https://kutt.it/settings",
    domain: "kutt.it",
    domainHint: () => t("links.domainHintKutt"),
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
      .catch((e: Error) => setLoadError(errorText(e)));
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
        toast(t("links.savedToast", { name: s.name }));
      } else {
        // The core says "<service> accepted the key"; the same sentence in the interface language.
        const said = await links.testLinkShortener(input());
        setResult({ ok: true, message: coreMessage(said, { code: "shortener_accepted", params: { service: service.name } }) });
      }
    } catch (e) {
      setResult({ ok: false, message: errorText(e) });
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
      toast(t("links.removedToast"));
    } catch (e) {
      setResult({ ok: false, message: errorText(e) });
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
        <h2 className="font-medium">{t("links.title")}</h2>
        <p className="mt-1 text-muted">
          {t("links.description")}
        </p>
        {saved && (
          <p className="mt-3 flex items-center gap-1.5 text-[13px]">
            <Tick02Icon size={14} className="text-st-published" aria-hidden />
            {t("links.using", { name: saved.name, domain: saved.domain })}
          </p>
        )}
      </section>

      <div className="flex flex-col gap-4">
        <div className="flex flex-col gap-1.5">
          <span className="text-[13px] font-medium">{t("links.service")}</span>
          <Segmented label={t("links.shortener")} value={form.service} onChange={(v) => set({ ...blank(v) })} options={SERVICES.map((s) => ({ value: s.id, label: s.name }))} />
        </div>
        <TextField
          label={t("links.apiKey")}
          kind="password"
          value={form.apiKey}
          onChange={(v) => set({ apiKey: v })}
          placeholder={keySaved ? t("links.keySaved") : t("links.pasteKey", { name: service.name })}
          hint={
            <>
              {t("links.keptInKeychain")}{" "}
              <a href={service.keys} target="_blank" rel="noreferrer" className="inline-flex items-center gap-0.5 text-ink underline underline-offset-2">
                {t("links.getKey", { name: service.name })} <LinkSquare02Icon size={11} aria-hidden />
              </a>
            </>
          }
        />
        <TextField
          label={t("links.domain")}
          value={form.domain}
          onChange={(v) => set({ domain: v })}
          placeholder={service.domain || "go.example.com"} // i18n-ignore: an example domain
          hint={service.domainHint()}
        />
        {form.service === "kutt" && (
          <TextField
            label={t("links.kuttServer")}
            value={form.apiUrl}
            onChange={(v) => set({ apiUrl: v })}
            placeholder="https://kutt.it/api/v2" // i18n-ignore: the default address
            hint={t("links.kuttServerHint")}
          />
        )}
      </div>

      {result &&
        (result.ok ? (
          <div role="status" className="flex items-start gap-3 rounded-[8px] border border-ok-line bg-ok-bg px-3 py-2.5">
            <Tick02Icon size={14} className="mt-0.5 shrink-0 text-st-published" aria-hidden />
            <p className="min-w-0 flex-1 break-words text-ok-ink">{result.message}</p>
          </div>
        ) : (
          <ErrorNote message={result.message} />
        ))}

      <div className="flex items-center gap-2">
        <Button variant="primary" onClick={() => void run("save")} busy={busy === "save"} disabled={!!busy || (!form.apiKey.trim() && !keySaved)}>
          {t("common.save")}
        </Button>
        <Button onClick={() => void run("test")} busy={busy === "test"} disabled={!!busy || (!form.apiKey.trim() && !keySaved)}>
          {t("links.testKey")}
        </Button>
        <span className="flex-1" />
        {saved && (
          <Button variant={confirmRemove ? "danger" : "ghost"} onClick={() => void remove()} onBlur={() => setConfirmRemove(false)} busy={busy === "remove"} disabled={!!busy && busy !== "remove"}>
            {confirmRemove ? t("links.removeConfirm") : t("common.remove")}
          </Button>
        )}
      </div>
      <p className="text-[12px] text-faint">
        {t("links.testExplains", { name: service.name })}
      </p>
    </div>
  );
}
