import { useEffect, useState } from "react";
import { ChannelPane, Rail, TitleBar } from "./components/Sidebar";
import { ErrorNote, Spinner, ToastProvider } from "./components/ui";
import { StoreProvider, navigate, useRoute, useStore } from "./lib/store";
import { onOpenRequest } from "./lib/api";
import { Analytics } from "./screens/Analytics";
import { Calendar, type ComposerRequest } from "./screens/Calendar";
import { ChannelSetup, Channels } from "./screens/Channels";
import { Composer } from "./screens/Composer";
import { FirstRun, FirstRunAi, useAiStep } from "./screens/FirstRun";
import { Media } from "./screens/Media";
import { Assistant } from "./screens/Assistant";
import { Settings } from "./screens/Settings";
import { WorkspaceSwitchHost } from "./components/WorkspaceSwitcher";
import { SchedulerBanner } from "./components/SchedulerBanner";
import { requestSwitch } from "./lib/workspaceApi";
import { t } from "./i18n";

function Shell() {
  const route = useRoute();
  const { channels, loadError, reloadChannels } = useStore();
  const [channelFilter, setChannelFilter] = useState<string | null>(null);
  const [composer, setComposer] = useState<ComposerRequest | null>(null);
  const aiStep = useAiStep(channels ? channels.length : null);

  // Drop the filter if its channel was removed.
  useEffect(() => {
    if (channelFilter && channels && !channels.some((c) => c.id === channelFilter)) setChannelFilter(null);
  }, [channels, channelFilter]);

  // "N" opens a new post from anywhere outside a text field.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (e.key.toLowerCase() !== "n" || e.metaKey || e.ctrlKey || e.altKey || composer) return;
      if (t.closest("input, textarea, select, [contenteditable]")) return;
      if (!channels?.length) return;
      // Otherwise the "n" lands in the new post's text box.
      e.preventDefault();
      setComposer({});
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [composer, channels]);

  // A click on a desktop notification: open the post, or the page it is about.
  useEffect(
    () =>
      onOpenRequest((t) => {
        if (t.kind === "post") setComposer({ postId: t.id });
        else if (t.kind === "workspace") requestSwitch({ id: t.id, ask: true });
        else navigate({ name: t.kind });
      }),
    [],
  );

  let main;
  if (!channels && loadError) {
    main = (
      <div className="m-auto w-[420px]">
        <ErrorNote message={t("app.loadFailed", { error: loadError })} onRetry={reloadChannels} />
      </div>
    );
  } else if (!channels) {
    main = (
      <div className="m-auto">
        <Spinner />
      </div>
    );
  } else if (channels.length === 0 && (route.name === "calendar" || route.name === "media")) {
    main = <FirstRun />;
  } else if (aiStep.show && route.name === "calendar") {
    main = <FirstRunAi onDone={aiStep.finish} />;
  } else {
    switch (route.name) {
      case "calendar":
        main = <Calendar channelFilter={channelFilter} onCompose={setComposer} />;
        break;
      case "media":
        main = <Media />;
        break;
      case "assistant":
        main = <Assistant onOpenPost={(postId) => setComposer({ postId })} />;
        break;
      case "channels":
        main = <Channels />;
        break;
      case "analytics":
        main = <Analytics channelId={route.channel} postId={route.post} />;
        break;
      case "channel-setup":
        main = (
          <ChannelSetup
            key={`${route.provider}/${route.reconnect ?? ""}/${route.options?.join(",") ?? ""}`}
            providerId={route.provider}
            reconnect={route.reconnect}
            options={route.options}
          />
        );
        break;
      case "settings":
        main = <Settings tab={route.tab} />;
        break;
    }
  }

  const pageTitle =
    route.name === "calendar"
      ? channelFilter
        ? channels?.find((c) => c.id === channelFilter)?.name ?? t("nav.calendar")
        : t("nav.calendar")
      : route.name === "channel-setup"
        ? t("nav.channels")
        : t(`nav.${route.name}`);
  const showChannels = route.name === "calendar" && !!channels?.length && !aiStep.show;

  return (
    <div className="flex h-full flex-col bg-side">
      <TitleBar title={pageTitle} onNewPost={channels?.length ? () => setComposer({}) : undefined} />
      <div className="flex min-h-0 flex-1">
        <Rail route={route} onCalendar={() => setChannelFilter(null)} />
        <div className="me-2 mb-2 flex min-w-0 flex-1 overflow-hidden rounded-sheet bg-surface shadow-sheet">
          {showChannels && <ChannelPane channelFilter={channelFilter} onChannelFilter={setChannelFilter} />}
          <main className="flex min-w-0 flex-1 flex-col">
            <SchedulerBanner />
            {main}
          </main>
        </div>
      </div>
      {composer && <Composer key={composer.postId ?? composer.setId ?? "new"} request={composer} onClose={() => setComposer(null)} onOpen={setComposer} />}
      <WorkspaceSwitchHost editorOpen={!!composer} />
    </div>
  );
}

export default function App() {
  return (
    <StoreProvider>
      <ToastProvider>
        <Shell />
      </ToastProvider>
    </StoreProvider>
  );
}
