import { useEffect, useState, type ReactNode } from "react";
import { Check, Copy } from "lucide-react";
import * as api from "../lib/api";
import { routeHref, type Route } from "../lib/store";
import { ErrorNote, IconButton, PageHeader, Toggle } from "../components/ui";

type Tab = Extract<Route, { name: "settings" }>["tab"];

const TABS: { id: Tab; label: string }[] = [
  { id: "general", label: "General" },
  { id: "assistants", label: "Assistants" },
  { id: "about", label: "About" },
];

export function Settings({ tab }: { tab: Tab }) {
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <PageHeader title="Settings" />
      <div className="flex min-h-0 flex-1">
        <nav aria-label="Settings sections" className="w-[180px] shrink-0 border-r border-line px-2 py-4">
          {TABS.map((t) => (
            <a
              key={t.id}
              href={routeHref({ name: "settings", tab: t.id })}
              aria-current={tab === t.id ? "page" : undefined}
              className={`flex h-8 items-center rounded-[6px] px-2.5 ${tab === t.id ? "bg-hover font-medium" : "text-[#3d3d3b] hover:bg-hover"}`}
            >
              {t.label}
            </a>
          ))}
        </nav>
        <div className="scroll-quiet min-h-0 flex-1 overflow-y-auto">
          <div className="max-w-[640px] px-10 py-8">
            {tab === "general" && <General />}
            {tab === "assistants" && <Assistants />}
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
  const [prefs, setPrefs] = useState(api.loadPreferences);
  const update = (p: Partial<api.Preferences>) => {
    const next = { ...prefs, ...p };
    setPrefs(next);
    api.savePreferences(next);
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
            className="h-8 rounded-[6px] border border-line-strong bg-white px-2 outline-none focus:border-ink"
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
          description="Scheduled posts only go out from this computer while Posta is running."
          checked={prefs.launchAtLogin}
          onChange={(v) => update({ launchAtLogin: v })}
        />
      </Section>
    </>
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
        <p className="text-[#3d3d3b]">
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
