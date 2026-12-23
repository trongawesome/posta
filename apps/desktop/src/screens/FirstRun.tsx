import { useEffect, useState } from "react";
import * as api from "../lib/api";
import { listed } from "../lib/connectionMethods";
import { useStore } from "../lib/store";
import type { ProviderInfo } from "../lib/types";
import { providerOf, type AiProvider, type AiSettingsInput, type FoundTool, type LocalServer } from "../lib/aiTypes";
import { Button, ErrorNote, Spinner, useToast } from "../components/ui";
import { PlatformList } from "./Channels";
import { AiPrivacyNote, FoundOnComputer, aiPrivacyText, suggestionOf, useScan } from "./AiSettings";
import { errorText, t } from "../i18n";
import { formatList } from "../i18n/format";

/** Says which platforms are quick and which need a developer app, from what this build really has. */
function FirstRunNote({ providers }: { providers: ProviderInfo[] }) {
  const names = (list: ProviderInfo[]) => formatList(list.map((p) => p.name));
  const quick = providers.filter((p) => p.authKind === "fields" && p.id !== "mock");
  const apps = providers.filter((p) => p.authKind === "oauth");
  if (!quick.length && !apps.length) return null;
  return (
    <p className="mt-6 text-[12px] text-muted">
      {quick.length > 0 && t("firstRun.quick", { count: quick.length, names: names(quick) })}
      {apps.length > 0 && ` ${t("firstRun.apps", { count: apps.length, names: names(apps) })}`}
    </p>
  );
}

export function FirstRun() {
  const { providers } = useStore();
  return (
    <div className="scroll-quiet flex min-h-0 flex-1 overflow-y-auto">
      <div className="m-auto flex w-full max-w-[560px] flex-col px-6 py-16">
        <img src="/posta.svg" alt="" className="h-9 w-9" />
        <h1 className="mt-6 text-[20px] font-medium tracking-[-0.01em]">{t("firstRun.title")}</h1>
        <p className="mt-2 text-muted">
          {t("firstRun.intro")}
        </p>
        <div className="mt-8">{providers ? <PlatformList providers={providers} /> : <Spinner />}</div>
        <FirstRunNote providers={listed(providers ?? [])} />
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- the AI step

/**
 * After the first channel, one optional step: pick the AI that writes for
 * you, from what is on this computer. Kept in localStorage: `pending` from
 * a start with no channels until Continue or Skip, then `done`. People who
 * already had channels never see it.
 */
const AI_STEP_KEY = "posta.firstRun.aiStep";

const readStep = (): string | null => {
  try {
    return localStorage.getItem(AI_STEP_KEY);
  } catch {
    return null;
  }
};

const writeStep = (v: "pending" | "done") => {
  try {
    localStorage.setItem(AI_STEP_KEY, v);
  } catch {
    // Not kept: the step is optional.
  }
};

/** Whether to show the AI step now, and how to end it. */
export function useAiStep(channelCount: number | null): { show: boolean; finish: () => void } {
  const [step, setStep] = useState(readStep);
  useEffect(() => {
    if (channelCount === 0 && step === null) {
      writeStep("pending");
      setStep("pending");
    }
  }, [channelCount, step]);
  // Already set up (for example with the CLI): nothing to ask.
  useEffect(() => {
    if (step !== "pending") return;
    let live = true;
    api
      .aiSettings()
      .then((s) => {
        if (live && s.ready) {
          writeStep("done");
          setStep("done");
        }
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [step]);
  return {
    show: step === "pending" && !!channelCount,
    finish: () => {
      writeStep("done");
      setStep("done");
    },
  };
}

type Pick = { provider: AiProvider; tool?: FoundTool; server?: LocalServer };

/** What to save for a pick: a tool with its own default model, a model app's first model, Apple's model. */
const inputOf = (p: Pick): AiSettingsInput =>
  p.server
    ? { provider: "local", model: p.server.models[0]?.id ?? "", baseUrl: p.server.baseUrl }
    : p.provider === "apple"
      ? { provider: "apple" }
      : { provider: p.provider, model: null };

export function FirstRunAi({ onDone }: { onDone: () => void }) {
  const toast = useToast();
  // Looks on this computer only now, while this step is on screen, and on Rescan.
  const { scan, rescan } = useScan();
  const suggestion = suggestionOf(scan);
  const [pick, setPick] = useState<Pick | null>(null);
  const [touched, setTouched] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // The suggestion is ticked once the scan is done, until the person picks.
  useEffect(() => {
    if (touched || scan.busy) return;
    if (!suggestion) setPick(null);
    else if ("server" in suggestion) setPick({ provider: "local", server: suggestion.server });
    else if ("tool" in suggestion) setPick({ provider: suggestion.provider, tool: suggestion.tool });
    else setPick({ provider: "apple" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scan.busy]);

  const choose = (p: Pick) => {
    setTouched(true);
    setPick(p);
    setError(null);
  };
  // A pick that the last Rescan no longer finds can't be saved.
  const stillThere =
    !!pick &&
    (pick.server
      ? !!scan.local?.servers.some((s) => s.baseUrl === pick.server!.baseUrl && !s.needsKey && s.models.length)
      : pick.provider === "apple"
        ? !!scan.apple?.available
        : !!scan.tools?.tools.some((f) => providerOf(f.tool) === pick.provider));

  const save = async () => {
    if (!pick || !stillThere) return;
    setBusy(true);
    setError(null);
    try {
      await api.saveAiSettings(inputOf(pick));
      toast(t("ai.settingsSaved"));
      onDone();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="scroll-quiet flex min-h-0 flex-1 overflow-y-auto">
      <div className="m-auto flex w-full max-w-[560px] flex-col px-6 py-16">
        <img src="/posta.svg" alt="" className="h-9 w-9" />
        <p className="mt-6 text-[12px] font-medium text-muted">{t("firstRun.ai.optional")}</p>
        <h1 className="mt-1 text-[20px] font-medium tracking-[-0.01em]">{t("firstRun.ai.title")}</h1>
        <p className="mt-2 text-muted">{t("firstRun.ai.intro")}</p>
        <div className="mt-6">
          <FoundOnComputer
            scan={scan}
            rescan={rescan}
            selected={{ provider: pick?.provider ?? null, localBase: pick?.server?.baseUrl }}
            suggestion={suggestion}
            onPickTool={(f) => choose({ provider: providerOf(f.tool), tool: f })}
            onPickLocal={(s) => choose({ provider: "local", server: s })}
            onPickApple={() => choose({ provider: "apple" })}
            firstRun
          />
        </div>
        {pick && stillThere && (
          <div className="mt-4 flex flex-col gap-2">
            <AiPrivacyNote text={aiPrivacyText({ provider: pick.provider, baseUrl: null })} />
            {pick.tool && <p className="text-[12px] text-muted">{t("ai.toolSignInNote")}</p>}
          </div>
        )}
        {error && (
          <div className="mt-4">
            <ErrorNote message={error} />
          </div>
        )}
        <div className="mt-6 flex flex-wrap items-center gap-2">
          <Button variant="primary" busy={busy} disabled={!pick || !stillThere || scan.busy} onClick={() => void save()}>
            {t("firstRun.ai.continue")}
          </Button>
          <Button variant="ghost" disabled={busy} onClick={onDone}>
            {t("firstRun.ai.skip")}
          </Button>
          <p className="ms-1 text-[12px] text-muted">{t("firstRun.ai.later")}</p>
        </div>
      </div>
    </div>
  );
}
