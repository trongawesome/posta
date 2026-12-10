import { useStore } from "../lib/store";
import type { ProviderInfo } from "../lib/types";
import { Spinner } from "../components/ui";
import { PlatformList } from "./Channels";

/** Says which platforms are quick and which need a developer app, from what this build really has. */
function FirstRunNote({ providers }: { providers: ProviderInfo[] }) {
  const names = (list: ProviderInfo[]) => {
    const n = list.map((p) => p.name);
    return n.length > 1 ? `${n.slice(0, -1).join(", ")} and ${n[n.length - 1]}` : (n[0] ?? "");
  };
  const quick = providers.filter((p) => p.authKind === "fields" && p.id !== "mock");
  const apps = providers.filter((p) => p.authKind === "oauth");
  if (!quick.length && !apps.length) return null;
  return (
    <p className="mt-6 text-[12px] text-muted">
      {quick.length > 0 && `${names(quick)} ${quick.length > 1 ? "take" : "takes"} about two minutes.`}
      {apps.length > 0 && ` ${names(apps)} ${apps.length > 1 ? "need" : "needs"} a free developer app of your own, and Posta shows you each step.`}
    </p>
  );
}

export function FirstRun() {
  const { providers } = useStore();
  return (
    <div className="scroll-quiet flex min-h-0 flex-1 overflow-y-auto">
      <div className="m-auto flex w-full max-w-[560px] flex-col px-6 py-16">
        <img src="/posta.svg" alt="" className="h-9 w-9" />
        <h1 className="mt-6 text-[20px] font-medium tracking-[-0.01em]">Add your first channel</h1>
        <p className="mt-2 text-muted">
          Posta schedules and sends posts from this computer. There is no account to create: connect a social account and you’re ready to write.
        </p>
        <div className="mt-8">{providers ? <PlatformList providers={providers} /> : <Spinner />}</div>
        <FirstRunNote providers={providers ?? []} />
      </div>
    </div>
  );
}
