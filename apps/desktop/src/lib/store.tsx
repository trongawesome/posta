// App-wide data that many screens share: channels, providers, scheduler status,
// and a tiny hash router.

import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from "react";
import * as api from "./api";
import type { Channel, ProviderInfo, SchedulerStatus } from "./types";

interface Store {
  channels: Channel[] | null;
  providers: ProviderInfo[] | null;
  status: SchedulerStatus | null;
  loadError: string | null;
  reloadChannels: () => Promise<void>;
  reloadStatus: () => Promise<void>;
  /** Bumped whenever posts change, so views that list posts can refetch. */
  postsVersion: number;
  postsChanged: () => void;
  provider: (id: string) => ProviderInfo | undefined;
  channel: (id: string) => Channel | undefined;
}

const Ctx = createContext<Store | null>(null);

export function StoreProvider({ children }: { children: ReactNode }) {
  const [channels, setChannels] = useState<Channel[] | null>(null);
  const [providers, setProviders] = useState<ProviderInfo[] | null>(null);
  const [status, setStatus] = useState<SchedulerStatus | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [postsVersion, setPostsVersion] = useState(0);

  const reloadChannels = useCallback(async () => {
    try {
      const [c, p] = await Promise.all([api.channels(), api.providers()]);
      setChannels(c);
      setProviders(p);
      setLoadError(null);
    } catch (e) {
      setLoadError((e as Error).message);
    }
  }, []);

  const reloadStatus = useCallback(async () => {
    try {
      setStatus(await api.schedulerStatus());
    } catch {
      setStatus(null);
    }
  }, []);

  useEffect(() => {
    void reloadChannels();
    void reloadStatus();
    const t = setInterval(reloadStatus, 30_000);
    // The scheduler sent, retried or failed something: refetch what shows it.
    const off = api.onChanged(() => {
      setPostsVersion((v) => v + 1);
      void reloadStatus();
      void reloadChannels();
    });
    return () => {
      clearInterval(t);
      off();
    };
  }, [reloadChannels, reloadStatus]);

  const postsChanged = useCallback(() => {
    setPostsVersion((v) => v + 1);
    void reloadStatus();
  }, [reloadStatus]);

  const value: Store = {
    channels,
    providers,
    status,
    loadError,
    reloadChannels,
    reloadStatus,
    postsVersion,
    postsChanged,
    provider: (id) => providers?.find((p) => p.id === id),
    channel: (id) => channels?.find((c) => c.id === id),
  };
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useStore() {
  const s = useContext(Ctx);
  if (!s) throw new Error("useStore outside StoreProvider");
  return s;
}

// ---------------------------------------------------------------- routing

export type Route =
  | { name: "calendar" }
  | { name: "media" }
  | { name: "channels" }
  | { name: "analytics"; channel?: string; post?: string }
  | { name: "channel-setup"; provider: string; reconnect?: string }
  | { name: "settings"; tab: SettingsTab };

export type SettingsTab = "general" | "media-hosting" | "assistants" | "about";
const SETTINGS_TABS: SettingsTab[] = ["general", "media-hosting", "assistants", "about"];

export function parseHash(hash: string): Route {
  const parts = hash.replace(/^#\/?/, "").split("/").filter(Boolean);
  switch (parts[0]) {
    case "media":
      return { name: "media" };
    case "analytics":
      return { name: "analytics", channel: parts[1], post: parts[2] === "post" ? parts[3] : undefined };
    case "channels":
      if (parts[1] === "add" && parts[2]) return { name: "channel-setup", provider: parts[2], reconnect: parts[3] };
      return { name: "channels" };
    case "settings": {
      const tab = SETTINGS_TABS.find((t) => t === parts[1]) ?? "general";
      return { name: "settings", tab };
    }
    default:
      return { name: "calendar" };
  }
}

export function routeHref(r: Route): string {
  switch (r.name) {
    case "calendar":
      return "#/calendar";
    case "media":
      return "#/media";
    case "channels":
      return "#/channels";
    case "analytics":
      return `#/analytics${r.channel ? `/${r.channel}` : ""}${r.channel && r.post ? `/post/${r.post}` : ""}`;
    case "channel-setup":
      return `#/channels/add/${r.provider}${r.reconnect ? `/${r.reconnect}` : ""}`;
    case "settings":
      return `#/settings/${r.tab}`;
  }
}

export function useRoute(): Route {
  const [route, setRoute] = useState(() => parseHash(window.location.hash));
  useEffect(() => {
    const on = () => setRoute(parseHash(window.location.hash));
    window.addEventListener("hashchange", on);
    return () => window.removeEventListener("hashchange", on);
  }, []);
  return route;
}

export function navigate(r: Route) {
  window.location.hash = routeHref(r);
}
