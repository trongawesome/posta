import { useStore } from "../lib/store";
import type { ProviderInfo } from "../lib/types";
import { Spinner } from "../components/ui";
import { PlatformList } from "./Channels";
import { t } from "../i18n";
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
        <FirstRunNote providers={providers ?? []} />
      </div>
    </div>
  );
}
