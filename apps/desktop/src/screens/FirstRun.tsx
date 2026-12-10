import { useStore } from "../lib/store";
import { Spinner } from "../components/ui";
import { PlatformList } from "./Channels";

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
        <p className="mt-6 text-[12px] text-muted">Bluesky, Mastodon and Telegram take about two minutes. The others need a free developer app, and Posta shows you each step.</p>
      </div>
    </div>
  );
}
