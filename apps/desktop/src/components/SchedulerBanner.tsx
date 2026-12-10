// A banner while posts of a workspace are not being sent: its data could
// not be opened, its folder has no file locks, or its scheduler stopped on
// an error. The backend keeps the reason (`scheduler_problems`) and emits
// `scheduler-state` when a scheduler stops or starts.

import { useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { ErrorNote } from "./ui";
import { coreMessage, t, type Coded } from "../i18n";

type SchedulerProblem = {
  workspaceId: string;
  workspaceName: string;
  reason: string;
  reasonCoded?: Coded | null;
  /** "Posts in <workspace> are not being sent: <reason>" */
  message: string;
  at: string;
};

const STATE_EVENT = "scheduler-state";
const CHANGED_EVENT = "posta://changed";

export function SchedulerBanner() {
  const [problems, setProblems] = useState<SchedulerProblem[]>([]);

  useEffect(() => {
    if (typeof window === "undefined" || !isTauri()) return;
    let cancelled = false;
    const unlisten: (() => void)[] = [];
    const load = () =>
      invoke<SchedulerProblem[]>("scheduler_problems", { args: {} })
        .then((p) => !cancelled && setProblems(p))
        .catch(() => {});
    load();
    import("@tauri-apps/api/event").then(({ listen }) => {
      for (const name of [STATE_EVENT, CHANGED_EVENT]) {
        listen(name, () => load()).then((u) => (cancelled ? u() : unlisten.push(u)));
      }
    });
    const every = window.setInterval(load, 60_000);
    return () => {
      cancelled = true;
      window.clearInterval(every);
      unlisten.forEach((u) => u());
    };
  }, []);

  if (problems.length === 0) return null;
  return (
    <div className="flex flex-col gap-2 px-4 pt-3">
      {problems.map((p) => (
        <ErrorNote key={p.workspaceId} message={t("schedulerBanner.notSending", { workspace: p.workspaceName, reason: coreMessage(p.reason, p.reasonCoded) })} />
      ))}
    </div>
  );
}
