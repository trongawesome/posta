// Settings → Assistants: adds Posta's MCP server to Claude Code and Codex
// (crates/posta-core/src/assistant_setup.rs). The state shown is always what
// the tool itself last answered.

import { useCallback, useEffect, useState } from "react";
import { ArrowRight01Icon, Copy01Icon, LinkSquare02Icon, RefreshIcon, Tick02Icon } from "../components/icons";
import { Button, ErrorNote, IconButton, Spinner } from "../components/ui";
import * as api from "../lib/api";
import type { AssistantSetup, CliTool, SetupReport } from "../lib/aiTypes";
import { handCommand } from "../lib/assistantSetup";
import { PostaError } from "../lib/errors";
import { errorText, t, tr } from "../i18n";

/** The official install pages. */
const INSTALL: Partial<Record<CliTool, string>> = {
  claude: "https://code.claude.com/docs/en/setup",
  codex: "https://learn.chatgpt.com/docs/codex/cli",
};

const BY_HAND = { cursor: "Cursor", claudeDesktop: "Claude Desktop" } as const;

export function CopyBlock({ label, code }: { label: string; code: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <div className="mt-2">
      <p className="mb-1.5 text-[12px] text-muted">{label}</p>
      <div className="flex items-start gap-2 rounded-btn border border-line bg-side py-1 pe-1 ps-3">
        <pre dir="ltr" className="min-w-0 flex-1 overflow-x-auto py-1 font-mono text-[12px] leading-5">
          {code}
        </pre>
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

export const Path = ({ children }: { children: string }) => (
  <code dir="ltr" className="font-mono text-[12px] break-all">
    {children}
  </code>
);

function ToolRow({
  tool,
  canAdd,
  command,
  onChanged,
  onCheck,
}: {
  tool: AssistantSetup;
  /** This copy of Posta can be added (it has its server, in a place that stays). */
  canAdd: boolean;
  /** What to run by hand if Posta can't. */
  command: string | null;
  onChanged: (next: AssistantSetup) => void;
  onCheck: () => Promise<void>;
}) {
  const [busy, setBusy] = useState<"add" | "remove" | "check" | null>(null);
  const [asking, setAsking] = useState(false);
  const [justAdded, setJustAdded] = useState(false);
  const [failed, setFailed] = useState<{ message: string; code: string | null } | null>(null);
  const { setup, name } = tool;

  const run = async (what: "add" | "remove" | "check", work: () => Promise<void>) => {
    setBusy(what);
    setFailed(null);
    setAsking(false);
    setJustAdded(false);
    try {
      await work();
    } catch (e) {
      setFailed({ message: errorText(e), code: what === "add" && e instanceof PostaError ? (e.coded?.code ?? null) : null });
      // The tool may have changed something before it failed.
      if (what !== "check") await onCheck().catch(() => {});
    } finally {
      setBusy(null);
    }
  };
  const add = (replace: boolean) =>
    run("add", async () => {
      onChanged(await api.assistantSetupAdd(tool.tool, replace));
      setJustAdded(true);
    });
  const remove = () => run("remove", async () => onChanged(await api.assistantSetupRemove(tool.tool)));
  const check = () => run("check", onCheck);

  const byHand = handCommand(tool.tool, setup.state, failed?.code ?? null);
  const install = INSTALL[tool.tool];
  const checkButton = (
    <Button size="sm" variant="ghost" busy={busy === "check"} disabled={!!busy} onClick={() => void check()}>
      {busy !== "check" && <RefreshIcon size={12} aria-hidden />}
      {t("settings.assistants.checkAgain")}
    </Button>
  );
  const removeButton = (
    <Button size="sm" busy={busy === "remove"} disabled={!!busy} onClick={() => void remove()}>
      {t("settings.assistants.remove")}
    </Button>
  );
  const addButton = (label: string, onClick: () => void) =>
    canAdd && (
      <Button size="sm" variant="primary" busy={busy === "add"} disabled={!!busy} onClick={onClick}>
        {label}
      </Button>
    );

  return (
    <li className="border-b border-line px-4 py-3 last:border-b-0">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <div className="min-w-0 flex-1">
          <p className="flex flex-wrap items-baseline gap-x-2">
            <span className="font-medium">{name}</span>
            {tool.place && (
              <span dir="ltr" className="text-[12px] text-muted">
                {tool.place}
              </span>
            )}
          </p>
          <div className="text-[12px] text-muted empty:hidden" aria-live="polite">
            {setup.state === "notFound" && (
              <>
                {t("settings.assistants.notFound")}
                {install && (
                  <>
                    {" · "}
                    <a href={install} target="_blank" rel="noreferrer" className="inline-flex items-center gap-0.5 text-ink underline underline-offset-2">
                      {t("settings.assistants.install", { name })} <LinkSquare02Icon size={11} aria-hidden />
                    </a>
                  </>
                )}
              </>
            )}
            {setup.state === "moved" && tr("settings.assistants.moved", { path: <Path>{setup.command}</Path> })}
            {setup.state === "foreign" && tr("settings.assistants.foreign", { command: <Path>{setup.command}</Path> })}
            {setup.state === "unreadable" && t("settings.assistants.unreadable", { name, message: setup.message })}
            {setup.state === "added" && justAdded && t("settings.assistants.next", { name })}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {setup.state === "added" && (
            <>
              <span className="inline-flex items-center gap-1 text-[12px] text-muted">
                <Tick02Icon size={14} aria-hidden /> {t("settings.assistants.added")}
              </span>
              {removeButton}
            </>
          )}
          {setup.state === "notAdded" && addButton(t("settings.assistants.add"), () => void add(false))}
          {setup.state === "moved" && (
            <>
              {removeButton}
              {addButton(t("settings.assistants.repair"), () => void add(false))}
            </>
          )}
          {setup.state === "foreign" && canAdd && !asking && (
            <Button size="sm" busy={busy === "add"} disabled={!!busy} onClick={() => setAsking(true)}>
              {t("settings.assistants.replace")}
            </Button>
          )}
          {(setup.state === "notFound" || setup.state === "unreadable") && checkButton}
        </div>
      </div>
      {setup.state === "foreign" && asking && (
        <div className="mt-2 flex flex-wrap items-center justify-end gap-2">
          <p className="me-auto">{t("settings.assistants.replaceConfirm")}</p>
          <Button size="sm" variant="ghost" autoFocus onClick={() => setAsking(false)}>
            {t("common.cancel")}
          </Button>
          <Button size="sm" variant="danger" onClick={() => void add(true)}>
            {t("settings.assistants.replace")}
          </Button>
        </div>
      )}
      {failed && (
        <div className="mt-2">
          <ErrorNote message={failed.message} />
        </div>
      )}
      {byHand && command && (
        <CopyBlock label={byHand === "unreadable" ? t("settings.assistants.runIfNone", { name }) : t("settings.assistants.runYourself")} code={command} />
      )}
    </li>
  );
}

export function AssistantSettings() {
  const [report, setReport] = useState<SetupReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [byHand, setByHand] = useState(false);

  const load = useCallback(async () => {
    setReport(await api.assistantSetupStatus());
    setError(null);
  }, []);
  const start = useCallback(() => {
    setError(null);
    load().catch((e) => setError(errorText(e)));
  }, [load]);
  useEffect(start, [start]);

  const manual = (client: string) => report?.manual.find((m) => m.client === client)?.text ?? null;
  // An AppImage can't be added with a click: every assistant is set up by hand.
  const appImage = report?.noServer === "appImage";
  const others = Object.entries(BY_HAND).flatMap(([client, name]) => {
    const text = manual(client);
    return text ? [{ name, text }] : [];
  });

  return (
    <section className="pb-8">
      <h2 className="font-medium">{t("settings.assistants.title")}</h2>
      <p className="mt-1 text-muted">{t("settings.assistants.description")}</p>
      <div className="mt-4">
        {error && <ErrorNote message={error} onRetry={start} />}
        {!report && !error && <Spinner />}
        {report && (
          <>
            {report.noServer === "moveToApplications" && <p className="mb-3">{t("settings.assistants.moveApp")}</p>}
            {report.noServer === "notIncluded" && <p className="mb-3">{t("settings.assistants.notIncluded")}</p>}
            {!appImage && (
              <>
                <ul className="rounded-btn border border-line">
                  {report.tools.map((tool) => (
                    <ToolRow
                      key={tool.tool}
                      tool={tool}
                      canAdd={!report.noServer}
                      command={manual(tool.tool)}
                      onChanged={(next) => setReport((r) => r && { ...r, tools: r.tools.map((x) => (x.tool === next.tool ? next : x)) })}
                      onCheck={load}
                    />
                  ))}
                </ul>
                <p className="mt-3 text-[12px] text-muted">{t("settings.assistants.workspace")}</p>
              </>
            )}
            {others.length > 0 && (
              <div className="mt-4">
                {!appImage && (
                  <button type="button" aria-expanded={byHand} onClick={() => setByHand(!byHand)} className="inline-flex items-center gap-1 rounded-btn font-medium">
                    <ArrowRight01Icon size={14} aria-hidden className={`transition-transform ${byHand ? "rotate-90" : "rtl:-scale-x-100"}`} />
                    {t("settings.assistants.byHand")}
                  </button>
                )}
                {(byHand || appImage) && (
                  <>
                    {appImage &&
                      report.tools.map((x) => {
                        const text = manual(x.tool);
                        return text && <CopyBlock key={x.tool} label={x.name} code={text} />;
                      })}
                    {others.map((x) => (
                      <CopyBlock key={x.name} label={x.name} code={x.text} />
                    ))}
                  </>
                )}
              </div>
            )}
          </>
        )}
      </div>
    </section>
  );
}
