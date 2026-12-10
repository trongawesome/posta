import { useEffect, useState } from "react";
import { Sidebar } from "./components/Sidebar";
import { ErrorNote, Spinner, ToastProvider } from "./components/ui";
import { StoreProvider, useRoute, useStore } from "./lib/store";
import { Analytics } from "./screens/Analytics";
import { Calendar, type ComposerRequest } from "./screens/Calendar";
import { ChannelSetup, Channels } from "./screens/Channels";
import { Composer } from "./screens/Composer";
import { FirstRun } from "./screens/FirstRun";
import { Media } from "./screens/Media";
import { Settings } from "./screens/Settings";

function Shell() {
  const route = useRoute();
  const { channels, loadError, reloadChannels } = useStore();
  const [channelFilter, setChannelFilter] = useState<string | null>(null);
  const [composer, setComposer] = useState<ComposerRequest | null>(null);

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
      if (channels?.length) setComposer({});
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [composer, channels]);

  let main;
  if (!channels && loadError) {
    main = (
      <div className="m-auto w-[420px]">
        <ErrorNote message={`Posta couldn’t load your data. ${loadError}`} onRetry={reloadChannels} />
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
  } else {
    switch (route.name) {
      case "calendar":
        main = <Calendar channelFilter={channelFilter} onCompose={setComposer} />;
        break;
      case "media":
        main = <Media />;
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

  return (
    <div className="flex h-full">
      <Sidebar route={route} channelFilter={channelFilter} onChannelFilter={setChannelFilter} />
      <main className="flex min-w-0 flex-1 flex-col">{main}</main>
      {composer && <Composer key={composer.postId ?? composer.setId ?? "new"} request={composer} onClose={() => setComposer(null)} onOpen={setComposer} />}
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
