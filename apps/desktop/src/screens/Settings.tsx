import { useEffect, useRef, useState, type ReactNode } from "react";
import { Check, Copy } from "lucide-react";
import * as api from "../lib/api";
import { routeHref, useStore, type SettingsTab as Tab } from "../lib/store";
import type { StorageSettings } from "../lib/types";
import { Library, RecurringPosts } from "./LibrarySettings";
import { AiSettingsTab } from "./AiSettings";
import { AppearanceSettings } from "./AppearanceSettings";
import { NotificationSettings } from "./NotificationSettings";
import { Automation } from "./AutomationSettings";
import { LinkSettings } from "./LinkSettings";
import { WorkspaceSettings, useWorkspaceScope } from "./WorkspaceSettings";
import { Button, ErrorNote, IconButton, PageHeader, Spinner, TextField, Toggle, useToast } from "../components/ui";

const TABS: { id: Tab; label: string }[] = [
  { id: "general", label: "General" },
  { id: "recurring", label: "Recurring posts" },
  { id: "library", label: "Library" },
  { id: "media-hosting", label: "Media hosting" },
  { id: "ai", label: "AI" },
  { id: "automation", label: "Automation" },
  { id: "links", label: "Links" },
  { id: "assistants", label: "Assistants" },
  { id: "appearance", label: "Appearance" },
  { id: "notifications", label: "Notifications" },
  { id: "workspaces", label: "Workspaces" },
  { id: "about", label: "About" },
];

export function Settings({ tab }: { tab: Tab }) {
  const scope = useWorkspaceScope();
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <PageHeader title="Settings" description={scope} />
      <div className="flex min-h-0 flex-1">
        <nav aria-label="Settings sections" className="w-[180px] shrink-0 border-r border-line px-2 py-4">
          {TABS.map((t) => (
            <a
              key={t.id}
              href={routeHref({ name: "settings", tab: t.id })}
              aria-current={tab === t.id ? "page" : undefined}
              className={`flex h-8 items-center rounded-[6px] px-2.5 ${tab === t.id ? "bg-hover font-medium" : "text-ink-soft hover:bg-hover"}`}
            >
              {t.label}
            </a>
          ))}
        </nav>
        <div className="scroll-quiet min-h-0 flex-1 overflow-y-auto">
          <div className="max-w-[640px] px-10 py-8">
            {tab === "general" && <General />}
            {tab === "recurring" && <RecurringPosts />}
            {tab === "library" && <Library />}
            {tab === "media-hosting" && <MediaHosting />}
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
      .catch((e: Error) => setLaunchError(`Couldn’t read the start-up setting. ${e.message ?? e}`));
  }, []);
  const changeLaunch = async (on: boolean) => {
    const before = launch;
    setLaunch(on);
    setLaunchError(null);
    try {
      await api.setLaunchAtLogin(on);
    } catch (e) {
      setLaunch(before);
      setLaunchError(`Couldn’t change the start-up setting. ${(e as Error).message ?? e}`);
    }
  };
  // The late window lives in core, where the scheduler reads it.
  const [lateWindow, setLateWindow] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api.lateWindowMinutes().then(setLateWindow).catch((e: Error) => setError(e.message));
  }, []);
  const changeLateWindow = async (minutes: number) => {
    const before = lateWindow;
    setLateWindow(minutes);
    setError(null);
    try {
      await api.setLateWindowMinutes(minutes);
    } catch (e) {
      setLateWindow(before);
      setError((e as Error).message);
    }
  };
  const choices = [5, 10, 15, 30, 60, 120];
  if (lateWindow !== null && !choices.includes(lateWindow)) choices.push(lateWindow);
  choices.sort((a, b) => a - b);
  return (
    <>
      <Section
        title="Late posts"
        description="When your computer was off or asleep at post time, Posta sends a post that is only a little late. Anything later waits for you to decide."
      >
        <label htmlFor="late-threshold" className="font-medium">
          Ask me when a post is more than
        </label>
        <div className="mt-2 flex items-center gap-2">
          <select
            id="late-threshold"
            value={lateWindow ?? ""}
            disabled={lateWindow === null}
            onChange={(e) => void changeLateWindow(Number(e.target.value))}
            className="h-8 rounded-[6px] border border-line-strong bg-surface px-2 outline-none focus:border-ink"
          >
            {lateWindow === null && <option value="">Loading</option>}
            {choices.map((m) => (
              <option key={m} value={m}>
                {m < 60 ? `${m} minute${m === 1 ? "" : "s"}` : m === 60 ? "1 hour" : m % 60 === 0 ? `${m / 60} hours` : `${m} minutes`}
              </option>
            ))}
          </select>
          <span className="text-muted">late</span>
        </div>
        {error && (
          <div className="mt-2">
            <ErrorNote message={error} />
          </div>
        )}
      </Section>
      <Section title="Start up">
        <Toggle
          label="Open Posta when I log in"
          description="Scheduled posts only go out from this computer while Posta is running. Closing the window keeps Posta running in the menu bar (the system tray on Windows and Linux). Quit it from there."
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
      .catch((e: Error) => live && setError(e.message));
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
      toast(kind === "off" ? "Sign-in page turned off" : kind === "reset" ? "Using the built-in sign-in page" : "Sign-in page saved");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(null);
    }
  };
  const changed = current !== undefined && draft.trim() !== (current ?? "") && !!draft.trim();
  return (
    <Section
      title="Advanced: sign-in page"
      description="LinkedIn, Facebook, Instagram and Threads only send you back to an https:// address after you sign in. That address is a small page that passes the sign-in to Posta on this computer. It is the redirect address you register in those developer apps."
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
              <span className="text-st-review">Turned off. LinkedIn, Facebook, Instagram and Threads can’t be connected until you set an address.</span>
            ) : current === BUILT_IN_SIGN_IN_PAGE ? (
              <span className="text-muted">Using the built-in page.</span>
            ) : (
              <span className="text-muted">Using your own page.</span>
            )}
          </p>
          <TextField
            label="Address"
            value={draft}
            onChange={(v) => {
              setDraft(v);
              setError(null);
            }}
            placeholder={BUILT_IN_SIGN_IN_PAGE}
            hint="If you change it, change the redirect address in each of those developer apps too, or sign-in fails. Channels already connected keep working."
            invalid={!!error}
          />
          {error && <ErrorNote message={error} />}
          <div className="flex flex-wrap items-center gap-2">
            <Button type="submit" variant="primary" busy={busy === "save"} disabled={!changed}>
              Save
            </Button>
            <Button busy={busy === "reset"} disabled={current === BUILT_IN_SIGN_IN_PAGE} onClick={() => void apply("reset", null)}>
              Use the built-in page
            </Button>
            {current !== null && (
              <Button
                variant={confirmOff ? "danger" : "ghost"}
                busy={busy === "off"}
                onBlur={() => setConfirmOff(false)}
                onClick={() => (confirmOff ? void apply("off", "") : setConfirmOff(true))}
              >
                {confirmOff ? "Turn off: those platforms can’t connect" : "Turn off"}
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
      .catch((e: Error) => live && setLoadError(e.message));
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
      setTest({ ok: false, message: (e as Error).message });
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
      toast("Media hosting saved");
    } catch (e) {
      setTest({ ok: false, message: (e as Error).message });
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
      toast("Bucket forgotten");
    } catch (e) {
      setTest({ ok: false, message: (e as Error).message });
    } finally {
      setBusy(null);
    }
  };

  return (
    <Section
      title="Media hosting"
      description="Instagram and Threads don’t accept uploads: they fetch each photo or video from a public web address at the moment of posting, and so do TikTok photo posts. Posta puts the file in your own storage bucket for that moment and deletes it afterwards. Text posts don’t need a bucket."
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
            Any S3-compatible bucket works, for example Cloudflare R2, Backblaze B2, AWS S3 or DigitalOcean Spaces.
            {saved && <span className="text-ink"> A bucket is set up: {saved.bucket}.</span>}
          </p>
          <TextField label="Endpoint" value={form.endpoint} onChange={set("endpoint")} placeholder="https://<account>.r2.cloudflarestorage.com" hint="The S3 API address from your storage provider." />
          <div className="grid grid-cols-2 gap-3">
            <TextField label="Region" value={form.region} onChange={set("region")} placeholder="auto" hint="Use auto for R2." />
            <TextField label="Bucket" value={form.bucket} onChange={set("bucket")} placeholder="posta-media" />
          </div>
          <TextField label="Access key" value={form.accessKey} onChange={set("accessKey")} />
          <TextField
            label="Secret key"
            kind="password"
            value={form.secretKey}
            onChange={set("secretKey")}
            placeholder={saved ? "Saved. Paste a new one to replace it" : undefined}
          />
          <TextField
            label="Public address (optional)"
            value={form.publicUrl ?? ""}
            onChange={set("publicUrl")}
            placeholder="https://media.example.com"
            hint="If your bucket is served from its own web address, put it here. Otherwise Posta uses the endpoint."
          />
          {test &&
            (test.ok ? (
              <div role="status" className="flex items-start gap-3 rounded-[8px] border border-ok-line bg-ok-bg px-3 py-2.5">
                <Check size={14} className="mt-0.5 shrink-0 text-st-published" aria-hidden />
                <p className="min-w-0 flex-1 break-words text-ok-ink">{test.message}</p>
              </div>
            ) : (
              <ErrorNote message={test.message} />
            ))}
          <div className="flex items-center gap-2 pt-1">
            <Button onClick={() => void runTest()} busy={busy === "test"} disabled={missing}>
              Test
            </Button>
            <Button type="submit" variant="primary" busy={busy === "save"} disabled={missing}>
              Save
            </Button>
            <p className="ml-1 text-[12px] text-muted">{missing ? "Fill in the endpoint, region, bucket and both keys." : "The test uploads a tiny file, fetches it and deletes it."}</p>
          </div>
          <p className="text-[12px] text-muted">The keys are stored on this computer. Posta only uses them to upload and delete files in this bucket.</p>
          {saved && (
            <div className="flex flex-col gap-2 border-t border-line pt-4">
              <div className="flex items-center gap-2">
                <Button variant={confirmForget ? "danger" : "ghost"} busy={busy === "forget"} onClick={() => void forget()}>
                  {confirmForget ? "Forget the bucket and its keys" : "Forget this bucket"}
                </Button>
                {confirmForget && (
                  <Button variant="ghost" onClick={() => setConfirmForget(false)}>
                    Keep it
                  </Button>
                )}
              </div>
              {confirmForget && (
                <p className="text-[12px] text-ink" role="status">
                  Posta deletes these settings and keys from this computer. Files already in the bucket stay there, and the bucket and its keys still exist with your storage provider. Posts with media for platforms that need a bucket can’t be sent until you set one up again.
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
      <div className="flex items-center gap-2 rounded-[8px] border border-line bg-side py-1 pr-1 pl-3">
        <code className="min-w-0 flex-1 overflow-x-auto font-mono text-[12px] whitespace-nowrap">{code}</code>
        <IconButton
          label={copied ? "Copied" : `Copy: ${label}`}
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
          {copied ? <Check size={14} /> : <Copy size={14} />}
        </IconButton>
      </div>
    </div>
  );
}

function Assistants() {
  return (
    <>
      <Section
        title="Use Posta from an AI assistant"
        description="Posta comes with a command-line tool and an MCP server, so assistants like Claude Code and Codex can draft and schedule posts for you. Everything they create shows up in your calendar."
      >
        <p className="text-muted">One-click setup is coming. For now, run one of these in a terminal.</p>
      </Section>
      <Section title="Claude Code">
        <CopyBlock label="Add Posta as an MCP server" code="claude mcp add posta -- posta-mcp" />
        <CopyBlock label="Or let Claude use the command-line tool. This lists what it can do" code="posta --help" />
      </Section>
      <Section title="Codex">
        <CopyBlock label="Add Posta as an MCP server" code="codex mcp add posta -- posta-mcp" />
      </Section>
      <Section title="Activity" description="Posts created by an assistant will be listed here.">
        <p className="rounded-[8px] border border-line px-4 py-6 text-center text-muted">No assistant activity yet.</p>
      </Section>
    </>
  );
}

function About() {
  return (
    <>
      <Section title="Posta">
        <dl className="grid grid-cols-[120px_1fr] gap-y-2">
          <dt className="text-muted">Version</dt>
          <dd>0.1.0</dd>
          <dt className="text-muted">Licence</dt>
          <dd>GNU Affero General Public License v3.0 (AGPL-3.0)</dd>
          <dt className="text-muted">Data</dt>
          <dd>Stored on this computer only</dd>
          <dt className="text-muted">Mode</dt>
          <dd>{api.inTauri ? "Desktop app" : "Browser preview with sample data"}</dd>
        </dl>
      </Section>
      <Section title="Credits">
        <p className="text-ink-soft">
          Posta is a local-first scheduler built with{" "}
          <a href="https://github.com/gitroomhq/postiz-app" target="_blank" rel="noreferrer" className="underline underline-offset-2">
            Postiz
          </a>{" "}
          as its reference project. Thank you to the Postiz authors and contributors.
        </p>
      </Section>
    </>
  );
}
