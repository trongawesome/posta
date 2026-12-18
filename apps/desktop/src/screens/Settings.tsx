import { useEffect, useRef, useState, type ReactNode } from "react";
import { Copy01Icon, Tick02Icon } from "../components/icons";
import * as api from "../lib/api";
import { routeHref, useStore, type SettingsTab as Tab } from "../lib/store";
import type { StorageSettings } from "../lib/types";
import { Library, RecurringPosts } from "./LibrarySettings";
import { AiSettingsTab } from "./AiSettings";
import { AppearanceSettings } from "./AppearanceSettings";
import { NotificationSettings } from "./NotificationSettings";
import { Automation } from "./AutomationSettings";
import { LinkSettings } from "./LinkSettings";
import { RelaySettings } from "./RelaySettings";
import { WorkspaceSettings, useWorkspaceScope } from "./WorkspaceSettings";
import { Button, ErrorNote, IconButton, PageHeader, Spinner, TextField, Toggle, useToast } from "../components/ui";
import { errorText, t, tr } from "../i18n";

const TABS: Tab[] = ["general", "recurring", "library", "media-hosting", "relay", "ai", "automation", "links", "assistants", "appearance", "notifications", "workspaces", "about"];

/** A tab's name in the side list. */
const tabLabel = (tab: Tab): string => t(`settings.tab.${tab}`);

export function Settings({ tab }: { tab: Tab }) {
  const scope = useWorkspaceScope();
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <PageHeader title={t("settings.title")} description={scope} />
      <div className="flex min-h-0 flex-1">
        <nav aria-label={t("settings.sectionsLabel")} className="w-[180px] shrink-0 border-e border-line px-3 py-page">
          {TABS.map((id) => (
            <a
              key={id}
              href={routeHref({ name: "settings", tab: id })}
              aria-current={tab === id ? "page" : undefined}
              className={`flex min-h-8 items-center rounded-[8px] px-3 py-1.5 leading-[1.3] ${tab === id ? "bg-hover font-medium" : "text-ink-soft hover:bg-hover"}`}
            >
              {tabLabel(id)}
            </a>
          ))}
        </nav>
        {/* Forms take 8 of the page's 12 columns, from the start edge. */}
        <div className="scroll-quiet @container min-h-0 flex-1 overflow-y-auto">
          <div className="page grid-12">
          <div className="col-span-12 @3xl:col-span-8">
            {tab === "general" && <General />}
            {tab === "recurring" && <RecurringPosts />}
            {tab === "library" && <Library />}
            {tab === "media-hosting" && <MediaHosting />}
            {tab === "relay" && <RelaySettings />}
            {tab === "ai" && <AiSettingsTab />}
            {tab === "automation" && <Automation />}
            {tab === "links" && <LinkSettings />}
            {tab === "assistants" && <Assistants />}
            {tab === "appearance" && <AppearanceSettings />}
            {tab === "notifications" && <NotificationSettings />}
            {tab === "workspaces" && <WorkspaceSettings />}
            {tab === "about" && <About />}
          </div>
          </div>
        </div>
      </div>
    </div>
  );
}

function Section({ title, description, children }: { title: string; description?: ReactNode; children: ReactNode }) {
  return (
    <section className="border-b border-line pb-8 not-first:pt-8 last:border-b-0">
      <h2 className="font-medium">{title}</h2>
      {description && <p className="mt-1 text-muted">{description}</p>}
      <div className="mt-4">{children}</div>
    </section>
  );
}

function General() {
  // Open at login: the autostart plugin inside Tauri.
  const [launch, setLaunch] = useState<boolean | null>(null);
  const [launchError, setLaunchError] = useState<string | null>(null);
  useEffect(() => {
    api
      .getLaunchAtLogin()
      .then(setLaunch)
      .catch((e: Error) => setLaunchError(t("settings.general.launchReadError", { error: errorText(e) })));
  }, []);
  const changeLaunch = async (on: boolean) => {
    const before = launch;
    setLaunch(on);
    setLaunchError(null);
    try {
      await api.setLaunchAtLogin(on);
    } catch (e) {
      setLaunch(before);
      setLaunchError(t("settings.general.launchChangeError", { error: errorText(e) }));
    }
  };
  // The late window lives in core, where the scheduler reads it.
  const [lateWindow, setLateWindow] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api.lateWindowMinutes().then(setLateWindow).catch((e: Error) => setError(errorText(e)));
  }, []);
  const changeLateWindow = async (minutes: number) => {
    const before = lateWindow;
    setLateWindow(minutes);
    setError(null);
    try {
      await api.setLateWindowMinutes(minutes);
    } catch (e) {
      setLateWindow(before);
      setError(errorText(e));
    }
  };
  const choices = [5, 10, 15, 30, 60, 120];
  if (lateWindow !== null && !choices.includes(lateWindow)) choices.push(lateWindow);
  choices.sort((a, b) => a - b);
  return (
    <>
      <Section
        title={t("settings.general.lateTitle")}
        description={t("settings.general.lateDescription")}
      >
        <label htmlFor="late-threshold" className="font-medium">
          {t("settings.general.lateAsk")}
        </label>
        <div className="mt-2 flex items-center gap-2">
          <select
            id="late-threshold"
            value={lateWindow ?? ""}
            disabled={lateWindow === null}
            onChange={(e) => void changeLateWindow(Number(e.target.value))}
            className="h-8 rounded-[8px] border border-line-strong bg-surface px-2 outline-none focus:border-ink"
          >
            {lateWindow === null && <option value="">{t("common.loading")}</option>}
            {choices.map((m) => (
              <option key={m} value={m}>
                {m % 60 === 0 ? t("settings.general.hours", { count: m / 60 }) : t("settings.general.minutes", { count: m })}
              </option>
            ))}
          </select>
          <span className="text-muted">{t("settings.general.lateSuffix")}</span>
        </div>
        {error && (
          <div className="mt-2">
            <ErrorNote message={error} />
          </div>
        )}
      </Section>
      <Section title={t("settings.general.startUpTitle")}>
        <Toggle
          label={t("settings.general.openAtLogin")}
          description={t("settings.general.openAtLoginDescription")}
          checked={!!launch}
          disabled={launch === null}
          onChange={(v) => void changeLaunch(v)}
        />
        {launchError && (
          <div className="mt-2">
            <ErrorNote message={launchError} />
          </div>
        )}
      </Section>
      <SignInPage />
    </>
  );
}

/** The built-in address (oauth::DEFAULT_SIGN_IN_PAGE_URL in the core). */
const BUILT_IN_SIGN_IN_PAGE = "https://posta.undivided.app/oauth/";

/** Advanced: the https:// page LinkedIn, Facebook, Instagram and Threads send the browser back to. */
function SignInPage() {
  const toast = useToast();
  // The connect screens read the address from ProviderInfo.oauth: refetch it after a change.
  // postsVersion moves on every change, including one made outside the app (the CLI).
  const { reloadChannels, postsVersion } = useStore();
  const [current, setCurrent] = useState<string | null | undefined>(undefined);
  const [draft, setDraft] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<"save" | "reset" | "off" | null>(null);
  const [confirmOff, setConfirmOff] = useState(false);
  const currentRef = useRef<string | null | undefined>(undefined);
  useEffect(() => {
    let live = true;
    api
      .signInPageUrl()
      .then((u) => {
        if (!live) return;
        // Keep an address being typed; follow the saved one otherwise.
        const prev = currentRef.current;
        setDraft((d) => (prev === undefined || d.trim() === (prev ?? "") ? (u ?? "") : d));
        currentRef.current = u;
        setCurrent(u);
      })
      .catch((e: Error) => live && setError(errorText(e)));
    return () => {
      live = false;
    };
  }, [postsVersion]);
  const apply = async (kind: "save" | "reset" | "off", url: string | null) => {
    setBusy(kind);
    setError(null);
    try {
      const now = await api.setSignInPageUrl(url);
      currentRef.current = now;
      setCurrent(now);
      setDraft(now ?? "");
      setConfirmOff(false);
      void reloadChannels();
      toast(kind === "off" ? t("settings.signInPage.turnedOffToast") : kind === "reset" ? t("settings.signInPage.builtInToast") : t("settings.signInPage.savedToast"));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };
  const changed = current !== undefined && draft.trim() !== (current ?? "") && !!draft.trim();
  return (
    <Section
      title={t("settings.signInPage.title")}
      description={t("settings.signInPage.description")}
    >
      {current === undefined && !error ? (
        <Spinner />
      ) : (
        <form
          className="flex flex-col gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            if (changed) void apply("save", draft.trim());
          }}
        >
          <p className="text-[12px]" role="status">
            {current === null ? (
              <span className="text-st-review">{t("settings.signInPage.offNote")}</span>
            ) : current === BUILT_IN_SIGN_IN_PAGE ? (
              <span className="text-muted">{t("settings.signInPage.usingBuiltIn")}</span>
            ) : (
              <span className="text-muted">{t("settings.signInPage.usingOwn")}</span>
            )}
          </p>
          <TextField
            label={t("settings.signInPage.address")}
            value={draft}
            onChange={(v) => {
              setDraft(v);
              setError(null);
            }}
            placeholder={BUILT_IN_SIGN_IN_PAGE}
            hint={t("settings.signInPage.addressHint")}
            invalid={!!error}
          />
          {error && <ErrorNote message={error} />}
          <div className="flex flex-wrap items-center gap-2">
            <Button type="submit" variant="primary" busy={busy === "save"} disabled={!changed}>
              {t("common.save")}
            </Button>
            <Button busy={busy === "reset"} disabled={current === BUILT_IN_SIGN_IN_PAGE} onClick={() => void apply("reset", null)}>
              {t("settings.signInPage.useBuiltIn")}
            </Button>
            {current !== null && (
              <Button
                variant={confirmOff ? "danger" : "ghost"}
                busy={busy === "off"}
                onBlur={() => setConfirmOff(false)}
                onClick={() => (confirmOff ? void apply("off", "") : setConfirmOff(true))}
              >
                {confirmOff ? t("settings.signInPage.turnOffConfirm") : t("settings.signInPage.turnOff")}
              </Button>
            )}
          </div>
        </form>
      )}
    </Section>
  );
}

const EMPTY_STORAGE: StorageSettings = { endpoint: "", region: "", bucket: "", accessKey: "", secretKey: "", publicUrl: "" };

function MediaHosting() {
  const toast = useToast();
  // Moves on every change, including a bucket saved or cleared with the CLI.
  const { postsVersion } = useStore();
  const [saved, setSaved] = useState<StorageSettings | null | undefined>(undefined);
  const [form, setForm] = useState<StorageSettings>(EMPTY_STORAGE);
  // The person edited the form: a change from outside doesn't overwrite it.
  const [dirty, setDirty] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [test, setTest] = useState<{ ok: boolean; message: string } | null>(null);
  const [busy, setBusy] = useState<"test" | "save" | "forget" | null>(null);
  const [confirmForget, setConfirmForget] = useState(false);

  useEffect(() => {
    let live = true;
    api
      .storageSettings()
      .then((s) => {
        if (!live) return;
        setSaved(s);
        setLoadError(null);
        if (!dirty) setForm(s ? { ...EMPTY_STORAGE, ...s, publicUrl: s.publicUrl ?? "" } : EMPTY_STORAGE);
      })
      .catch((e: Error) => live && setLoadError(errorText(e)));
    return () => {
      live = false;
    };
    // `dirty` is read, not watched: only outside changes reload.
  }, [postsVersion]);

  const set = (k: keyof StorageSettings) => (v: string) => {
    setForm((f) => ({ ...f, [k]: v }));
    setDirty(true);
    setTest(null);
  };
  const clean = (): StorageSettings => ({
    endpoint: form.endpoint.trim(),
    region: form.region.trim(),
    bucket: form.bucket.trim(),
    accessKey: form.accessKey.trim(),
    secretKey: form.secretKey.trim(),
    publicUrl: form.publicUrl?.trim() || null,
    // Not on the form: keep what was saved.
    virtualHostStyle: form.virtualHostStyle ?? null,
  });
  const secretMissing = !form.secretKey.trim() && !saved;
  const missing = !form.endpoint.trim() || !form.region.trim() || !form.bucket.trim() || !form.accessKey.trim() || secretMissing;

  const runTest = async () => {
    setBusy("test");
    setTest(null);
    try {
      const r = await api.testStorage(clean());
      setTest({ ok: true, message: r.message });
    } catch (e) {
      setTest({ ok: false, message: errorText(e) });
    } finally {
      setBusy(null);
    }
  };
  const save = async () => {
    setBusy("save");
    try {
      await api.saveStorageSettings(clean());
      setSaved(clean());
      setForm((f) => ({ ...f, secretKey: "" }));
      setDirty(false);
      toast(t("settings.mediaHosting.savedToast"));
    } catch (e) {
      setTest({ ok: false, message: errorText(e) });
    } finally {
      setBusy(null);
    }
  };

  const forget = async () => {
    if (!confirmForget) return setConfirmForget(true);
    setBusy("forget");
    try {
      await api.clearStorageSettings();
      setSaved(null);
      setForm(EMPTY_STORAGE);
      setDirty(false);
      setTest(null);
      setConfirmForget(false);
      toast(t("settings.mediaHosting.forgottenToast"));
    } catch (e) {
      setTest({ ok: false, message: errorText(e) });
    } finally {
      setBusy(null);
    }
  };

  return (
    <Section
      title={t("settings.mediaHosting.title")}
      description={t("settings.mediaHosting.description")}
    >
      {loadError ? (
        <ErrorNote message={loadError} />
      ) : saved === undefined ? (
        <Spinner />
      ) : (
        <form
          className="flex flex-col gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            if (!missing) void save();
          }}
        >
          <p className="text-muted">
            {t("settings.mediaHosting.anyBucket")}
            {saved && <span className="text-ink"> {t("settings.mediaHosting.bucketSetUp", { bucket: saved.bucket })}</span>}
          </p>
          <TextField
            label={t("settings.mediaHosting.endpoint")}
            value={form.endpoint}
            onChange={set("endpoint")}
            placeholder="https://<account>.r2.cloudflarestorage.com" // i18n-ignore: an example address
            hint={t("settings.mediaHosting.endpointHint")}
          />
          <div className="grid grid-cols-2 gap-3">
            <TextField
              label={t("settings.mediaHosting.region")}
              value={form.region}
              onChange={set("region")}
              placeholder="auto" // i18n-ignore: the value R2 needs
              hint={t("settings.mediaHosting.regionHint")}
            />
            <TextField
              label={t("settings.mediaHosting.bucket")}
              value={form.bucket}
              onChange={set("bucket")}
              placeholder="posta-media" // i18n-ignore: an example bucket name
            />
          </div>
          <TextField label={t("settings.mediaHosting.accessKey")} value={form.accessKey} onChange={set("accessKey")} />
          <TextField
            label={t("settings.mediaHosting.secretKey")}
            kind="password"
            value={form.secretKey}
            onChange={set("secretKey")}
            placeholder={saved ? t("settings.mediaHosting.secretSaved") : undefined}
          />
          <TextField
            label={t("settings.mediaHosting.publicAddress")}
            value={form.publicUrl ?? ""}
            onChange={set("publicUrl")}
            placeholder="https://media.example.com" // i18n-ignore: an example address
            hint={t("settings.mediaHosting.publicAddressHint")}
          />
          {test &&
            (test.ok ? (
              <div role="status" className="flex items-start gap-3 rounded-[8px] border border-ok-line bg-ok-bg px-3 py-2.5">
                <Tick02Icon size={14} className="mt-0.5 shrink-0 text-st-published" aria-hidden />
                <p className="min-w-0 flex-1 break-words text-ok-ink">{test.message}</p>
              </div>
            ) : (
              <ErrorNote message={test.message} />
            ))}
          <div className="flex items-center gap-2 pt-1">
            <Button onClick={() => void runTest()} busy={busy === "test"} disabled={missing}>
              {t("settings.mediaHosting.test")}
            </Button>
            <Button type="submit" variant="primary" busy={busy === "save"} disabled={missing}>
              {t("common.save")}
            </Button>
            <p className="ms-1 text-[12px] text-muted">{missing ? t("settings.mediaHosting.fillIn") : t("settings.mediaHosting.testExplains")}</p>
          </div>
          <p className="text-[12px] text-muted">{t("settings.mediaHosting.keysStored")}</p>
          {saved && (
            <div className="flex flex-col gap-2 border-t border-line pt-4">
              <div className="flex items-center gap-2">
                <Button variant={confirmForget ? "danger" : "ghost"} busy={busy === "forget"} onClick={() => void forget()}>
                  {confirmForget ? t("settings.mediaHosting.forgetConfirm") : t("settings.mediaHosting.forget")}
                </Button>
                {confirmForget && (
                  <Button variant="ghost" onClick={() => setConfirmForget(false)}>
                    {t("settings.mediaHosting.keepIt")}
                  </Button>
                )}
              </div>
              {confirmForget && (
                <p className="text-[12px] text-ink" role="status">
                  {t("settings.mediaHosting.forgetExplains")}
                </p>
              )}
            </div>
          )}
        </form>
      )}
    </Section>
  );
}

function CopyBlock({ label, code }: { label: string; code: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="mt-2">
      <p className="mb-1.5 text-[12px] text-muted">{label}</p>
      <div className="flex items-center gap-2 rounded-[8px] border border-line bg-side py-1 pe-1 ps-3">
        <code className="min-w-0 flex-1 overflow-x-auto font-mono text-[12px] whitespace-nowrap">{code}</code>
        <IconButton
          label={copied ? t("common.copied") : t("settings.copyLabel", { label })}
          onClick={async () => {
            try {
              await navigator.clipboard.writeText(code);
              setCopied(true);
              setTimeout(() => setCopied(false), 1500);
            } catch {
              /* clipboard not available */
            }
          }}
        >
          {copied ? <Tick02Icon size={14} /> : <Copy01Icon size={14} />}
        </IconButton>
      </div>
    </div>
  );
}

function Assistants() {
  return (
    <>
      <Section
        title={t("settings.assistants.title")}
        description={t("settings.assistants.description")}
      >
        <p className="text-muted">{t("settings.assistants.comingSoon")}</p>
      </Section>
      <Section title="Claude Code">
        <CopyBlock label={t("settings.assistants.addMcp")} code="claude mcp add posta -- posta-mcp" />
        <CopyBlock label={t("settings.assistants.useCli")} code="posta --help" />
      </Section>
      <Section title="Codex">
        <CopyBlock label={t("settings.assistants.addMcp")} code="codex mcp add posta -- posta-mcp" />
      </Section>
      <Section title={t("settings.assistants.activityTitle")} description={t("settings.assistants.activityDescription")}>
        <p className="rounded-[8px] border border-line px-4 py-6 text-center text-muted">{t("settings.assistants.noActivity")}</p>
      </Section>
    </>
  );
}

function About() {
  return (
    <>
      <Section title="Posta">
        <dl className="grid grid-cols-[120px_1fr] gap-y-2">
          <dt className="text-muted">{t("settings.about.version")}</dt>
          <dd>0.1.0</dd>
          <dt className="text-muted">{t("settings.about.licence")}</dt>
          <dd>GNU Affero General Public License v3.0 (AGPL-3.0)</dd>
          <dt className="text-muted">{t("settings.about.data")}</dt>
          <dd>{t("settings.about.dataValue")}</dd>
          <dt className="text-muted">{t("settings.about.mode")}</dt>
          <dd>{api.inTauri ? t("settings.about.desktopApp") : t("settings.about.browserPreview")}</dd>
        </dl>
      </Section>
      <Section title={t("settings.about.creditsTitle")}>
        <p className="text-ink-soft">
          {tr("settings.about.credits", {
            postiz: (
              <a href="https://github.com/gitroomhq/postiz-app" target="_blank" rel="noreferrer" className="underline underline-offset-2">
                Postiz
              </a>
            ),
          })}
        </p>
      </Section>
    </>
  );
}
