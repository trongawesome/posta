// Settings → Assistants, below the assistants: makes typing `posta` in a
// terminal work (crates/posta-core/src/terminal_command.rs). The state shown
// is always what the core last found, never what a click should have done.

import { useCallback, useEffect, useState } from "react";
import { RefreshIcon, Tick02Icon } from "../components/icons";
import { Button, ErrorNote, Spinner } from "../components/ui";
import * as api from "../lib/api";
import type { CommandReport, NoServer } from "../lib/aiTypes";
import { PostaError } from "../lib/errors";
import { offersByHand } from "../lib/terminalCommand";
import { errorText, t, tr } from "../i18n";
import { CopyBlock, Path } from "./AssistantSettings";

const NAME = "posta"; // i18n-ignore
const TRY = <Path>posta status</Path>; // i18n-ignore

/** What the state means, in words, under the command's name. */
function StateText({ report, justAdded }: { report: CommandReport; justAdded: boolean }) {
  const { state, place } = report;
  const at = <Path>{place}</Path>;
  switch (state.state) {
    case "added":
      return justAdded ? tr("settings.command.next", { command: TRY }) : null;
    case "notOnPath":
      return tr("settings.command.notOnPath", { place: at, file: <Path>{state.file}</Path> });
    case "unchecked":
      return tr("settings.command.unchecked", { place: at, command: TRY });
    case "broken":
      return tr("settings.command.broken", { place: at, message: state.message });
    case "foreign": {
      const path = <Path>{state.path}</Path>;
      return state.kept ? tr("settings.command.foreign", { path }) : tr("settings.command.hidden", { path });
    }
    case "moved":
      return tr("settings.assistants.moved", { path: <Path>{state.target}</Path> });
    case "notAdded":
      return report.noCommand ? null : tr("settings.command.place", { place: at });
  }
}

/** Why this copy of Posta can't add the command. */
function whyNot(why: NoServer): string {
  switch (why) {
    case "moveToApplications":
      return t("settings.assistants.moveApp");
    case "notIncluded":
      return t("coreMsg.command_not_included");
    case "appImage":
      return t("coreMsg.command_app_image");
  }
}

export function TerminalCommandSettings() {
  const [report, setReport] = useState<CommandReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<"add" | "remove" | "check" | null>(null);
  const [asking, setAsking] = useState(false);
  const [justAdded, setJustAdded] = useState(false);
  const [failed, setFailed] = useState<{ message: string; code: string | null } | null>(null);

  const load = useCallback(async () => {
    setReport(await api.terminalCommandStatus());
    setError(null);
  }, []);
  const start = useCallback(() => {
    setError(null);
    load().catch((e) => setError(errorText(e)));
  }, [load]);
  useEffect(start, [start]);

  const run = async (what: "add" | "remove" | "check", work: () => Promise<void>) => {
    setBusy(what);
    setFailed(null);
    setAsking(false);
    setJustAdded(false);
    try {
      await work();
    } catch (e) {
      setFailed({ message: errorText(e), code: what === "add" && e instanceof PostaError ? (e.coded?.code ?? null) : null });
      if (what !== "check") await load().catch(() => {});
    } finally {
      setBusy(null);
    }
  };
  const add = (replace: boolean) =>
    run("add", async () => {
      setReport(await api.terminalCommandAdd(replace));
      setJustAdded(true);
    });

  const row = (r: CommandReport) => {
    const { state, noCommand } = r;
    const canAdd = !noCommand;
    // There is something to add or repair; whether this copy can is `canAdd`.
    const fits = state.state === "notAdded" || state.state === "moved" || (state.state === "foreign" && !!state.kept);
    const adds = canAdd && fits;
    const addButton = (label: string) => (
      <Button size="sm" variant="primary" busy={busy === "add"} disabled={!!busy} onClick={() => void add(false)}>
        {label}
      </Button>
    );
    return (
      <div className="rounded-btn border border-line px-4 py-3">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
          <div className="min-w-0 flex-1">
            <p className="flex flex-wrap items-baseline gap-x-2">
              <span dir="ltr" className="font-medium">
                {NAME}
              </span>
              {state.state === "added" && (
                <span dir="ltr" className="text-[12px] text-muted">
                  {r.place}
                </span>
              )}
            </p>
            <div className="text-[12px] text-muted empty:hidden" aria-live="polite">
              <StateText report={r} justAdded={justAdded} />
              {adds && r.needsPassword && <> {t("settings.command.password")}</>}
              {fits && noCommand && <p>{whyNot(noCommand)}</p>}
            </div>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            {state.state === "added" && (
              <span className="inline-flex items-center gap-1 text-[12px] text-muted">
                <Tick02Icon size={14} aria-hidden /> {t("settings.assistants.added")}
              </span>
            )}
            {(state.state === "notOnPath" || state.state === "unchecked" || state.state === "broken" || (state.state === "foreign" && !state.kept)) && (
              <Button size="sm" variant="ghost" busy={busy === "check"} disabled={!!busy} onClick={() => void run("check", load)}>
                {busy !== "check" && <RefreshIcon size={12} aria-hidden />}
                {t("settings.assistants.checkAgain")}
              </Button>
            )}
            {r.removable && (
              <Button size="sm" busy={busy === "remove"} disabled={!!busy} onClick={() => void run("remove", async () => setReport(await api.terminalCommandRemove()))}>
                {t("settings.assistants.remove")}
              </Button>
            )}
            {canAdd && state.state === "notAdded" && addButton(t("settings.command.add"))}
            {canAdd && state.state === "moved" && addButton(t("settings.assistants.repair"))}
            {canAdd && state.state === "foreign" && state.kept && !asking && (
              <Button size="sm" busy={busy === "add"} disabled={!!busy} onClick={() => setAsking(true)}>
                {t("settings.assistants.replace")}
              </Button>
            )}
          </div>
        </div>
        {state.state === "foreign" && state.kept && asking && (
          <div className="mt-2 flex flex-wrap items-center justify-end gap-2">
            <p className="me-auto">{tr("settings.command.replaceConfirm", { kept: <Path>{state.kept}</Path> })}</p>
            <Button size="sm" variant="ghost" autoFocus onClick={() => setAsking(false)}>
              {t("common.cancel")}
            </Button>
            <Button size="sm" variant="danger" onClick={() => void add(true)}>
              {t("settings.assistants.replace")}
            </Button>
          </div>
        )}
        {state.state === "notOnPath" && <CopyBlock label={state.file} code={state.line} />}
        {failed && (
          <div className="mt-2">
            <ErrorNote message={failed.message} />
          </div>
        )}
        {failed && r.byHand && offersByHand(failed.code) && <CopyBlock label={t("settings.assistants.runYourself")} code={r.byHand} />}
      </div>
    );
  };

  return (
    <section className="border-t border-line py-8">
      <h2 className="font-medium">{t("settings.command.title")}</h2>
      <p className="mt-1 text-muted">{t("settings.command.description")}</p>
      <div className="mt-4">
        {error && <ErrorNote message={error} onRetry={start} />}
        {!report && !error && <Spinner />}
        {report && row(report)}
      </div>
    </section>
  );
}
