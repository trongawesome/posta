// App-wide data that many screens share: channels, providers, scheduler status,
// and a tiny hash router.

import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from "react";
import * as api from "./api";
import { errorText } from "../i18n";
import type { Channel, Customer, ProviderInfo, SchedulerStatus } from "./types";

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
  /** Posts just scheduled or saved from the composer, so the calendar can show them landing in their slot. */
  landed: Landed | null;
  land: (l: Landed) => void;
  provider: (id: string) => ProviderInfo | undefined;
  channel: (id: string) => Channel | undefined;
  /** Customer groups of channels, by name. */
  customers: Customer[] | null;
  /** The group the sidebar, calendar and channel picker are narrowed to (Postiz "Select Customer"); null shows every channel. */
  groupFilter: string | null;
  setGroupFilter: (id: string | null) => void;
  /** Whether a channel is in the group filter (always, with no filter). */
  inGroup: (c: Channel) => boolean;
}

/** Posts that were just scheduled, and when they go out. */
export interface Landed {
  ids: string[];
  /** The publish time, in the user's zone (as the composer shows it). */
  at: Date;
  /** Changes every time, so the same post can land twice. */
  seq: number;
}

const Ctx = createContext<Store | null>(null);

const GROUP_KEY = "posta.groupFilter";

export function StoreProvider({ children }: { children: ReactNode }) {
  const [channels, setChannels] = useState<Channel[] | null>(null);
  const [providers, setProviders] = useState<ProviderInfo[] | null>(null);
  const [customers, setCustomers] = useState<Customer[] | null>(null);
  const [status, setStatus] = useState<SchedulerStatus | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [postsVersion, setPostsVersion] = useState(0);
  const [landed, setLanded] = useState<Landed | null>(null);
  const [groupFilter, setGroupFilterState] = useState<string | null>(() => {
    try {
      return localStorage.getItem(GROUP_KEY);
    } catch {
      return null;
    }
  });
  const setGroupFilter = useCallback((id: string | null) => {
    setGroupFilterState(id);
    try {
      if (id) localStorage.setItem(GROUP_KEY, id);
      else localStorage.removeItem(GROUP_KEY);
    } catch {
      // Not remembered; fine.
    }
  }, []);

  const reloadChannels = useCallback(async () => {
    try {
      const [c, p, g] = await Promise.all([api.channels(), api.providers(), api.customers()]);
      setChannels(c);
      setProviders(p);
      setCustomers(g);
      setLoadError(null);
    } catch (e) {
      setLoadError(errorText(e));
    }
  }, []);

  // Drop the filter when its group is gone.
  useEffect(() => {
    if (groupFilter && customers && !customers.some((g) => g.id === groupFilter)) setGroupFilter(null);
  }, [customers, groupFilter, setGroupFilter]);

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
    landed,
    land: setLanded,
    provider: (id) => providers?.find((p) => p.id === id),
    channel: (id) => channels?.find((c) => c.id === id),
    customers,
    groupFilter,
    setGroupFilter,
    inGroup: (c) => !groupFilter || c.customerId === groupFilter,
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
  | { name: "assistant" }
  | { name: "channels" }
  | { name: "analytics"; channel?: string; post?: string }
  /** `options`: sign-in choices to turn on at the start (`OAuthInfo.optionalScopes` keys). */
  | { name: "channel-setup"; provider: string; reconnect?: string; options?: string[] }
  | { name: "settings"; tab: SettingsTab };

export type SettingsTab = "general" | "recurring" | "library" | "media-hosting" | "relay" | "ai" | "automation" | "links" | "assistants" | "appearance" | "notifications" | "workspaces" | "about";
const SETTINGS_TABS: SettingsTab[] = ["general", "recurring", "library", "media-hosting", "relay", "ai", "automation", "links", "assistants", "appearance", "notifications", "workspaces", "about"];

export function parseHash(hash: string): Route {
  const parts = hash.replace(/^#\/?/, "").split("/").filter(Boolean);
  switch (parts[0]) {
    case "media":
      return { name: "media" };
    case "assistant":
      return { name: "assistant" };
    case "analytics":
      return { name: "analytics", channel: parts[1], post: parts[2] === "post" ? parts[3] : undefined };
    case "channels":
      if (parts[1] === "add" && parts[2]) {
        // #/channels/add/<provider>[/<channel to reconnect>][/with/<choice,choice>]
        const rest = parts.slice(3);
        const w = rest.indexOf("with");
        const options = w >= 0 && rest[w + 1] ? rest[w + 1].split(",").filter(Boolean) : undefined;
        const reconnect = w === 0 ? undefined : rest[0];
        return { name: "channel-setup", provider: parts[2], reconnect, options };
      }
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
    case "assistant":
      return "#/assistant";
    case "channels":
      return "#/channels";
    case "analytics":
      return `#/analytics${r.channel ? `/${r.channel}` : ""}${r.channel && r.post ? `/post/${r.post}` : ""}`;
    case "channel-setup":
      return `#/channels/add/${r.provider}${r.reconnect ? `/${r.reconnect}` : ""}${r.options?.length ? `/with/${r.options.join(",")}` : ""}`;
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
