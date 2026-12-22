// The window's frame, after Pond: a title bar and an icon rail on the light
// grey window, and the page on a white sheet beside them. The calendar's
// sheet starts with a pane listing the channels (a filter).

import { Add01Icon, Alert02Icon, AtIcon, BubbleChatIcon, Calendar03Icon, ChartLineData01Icon, Image01Icon, Settings02Icon } from "./icons";
import { t } from "../i18n";
import { formatDate } from "../i18n/format";
import { isTodayZoned, isTomorrowZoned, zoned } from "../lib/zone";
import type { ReactNode } from "react";
import { navigate, routeHref, useStore, type Route } from "../lib/store";
import { Avatar, TestAreaTag } from "./ui";
import { isTestArea, platformLabel } from "../lib/pinterest";
import { GroupFilter, byGroup } from "./ChannelOrg";
import { WorkspaceSwitcher } from "./WorkspaceSwitcher";
import { WindowColourButton } from "./WindowColour";

/** On a Mac the window has no native title bar (tauri.macos.conf.json): the page draws it, with room for the traffic lights. */
export const IS_MAC = typeof navigator !== "undefined" && /Mac/.test(navigator.userAgent);

// ---------------------------------------------------------------- title bar

export function TitleBar({ title, onNewPost }: { title: string; onNewPost?: () => void }) {
  if (!IS_MAC) return <div className="h-frame shrink-0" />;
  return (
    <div data-tauri-drag-region className="flex h-12 shrink-0 items-center gap-1 ps-[84px] pe-3 select-none">
      {onNewPost && (
        <button
          type="button"
          onClick={onNewPost}
          aria-label={t("titleBar.newPost")}
          title={t("titleBar.newPostShortcut")}
          className="flex h-7 w-7 items-center justify-center rounded-btn text-muted transition-colors hover:bg-hover hover:text-ink"
        >
          <Add01Icon size={20} />
        </button>
      )}
      <p data-tauri-drag-region className="ms-2 min-w-0 flex-1 truncate text-[13px] font-medium text-ink-soft">
        {title}
      </p>
      <WindowColourButton />
    </div>
  );
}

// ---------------------------------------------------------------- rail

function RailItem({ href, active, label, icon, onClick, dot }: { href: string; active: boolean; label: string; icon: ReactNode; onClick?: () => void; dot?: boolean }) {
  return (
    <a
      href={href}
      onClick={onClick}
      aria-label={label}
      title={label}
      aria-current={active ? "page" : undefined}
      className={`relative flex h-9 w-9 items-center justify-center rounded-item transition-colors ${active ? "bg-surface text-ink shadow-raised" : "text-muted hover:bg-hover hover:text-ink"}`}
    >
      {icon}
      {dot && <span className="absolute top-[7px] end-[6px] h-[6px] w-[6px] rounded-full bg-accent ring-2 ring-window" aria-hidden />}
    </a>
  );
}

function nextLabel(iso: string) {
  const d = zoned(iso);
  if (isTodayZoned(d)) return t("sidebar.nextToday", { time: formatDate(d, "HH:mm") });
  if (isTomorrowZoned(d)) return t("sidebar.nextTomorrow", { time: formatDate(d, "HH:mm") });
  return t("sidebar.nextOn", { when: formatDate(d, "EEE d MMM 'at' HH:mm") });
}

export function Rail({ route, onCalendar }: { route: Route; onCalendar: () => void }) {
  const { channels } = useStore();
  const reconnect = !!channels?.some((c) => c.needsReconnect);
  const channelsActive = route.name === "channels" || route.name === "channel-setup";
  return (
    <nav aria-label={t("sidebar.navLabel")} className="flex w-[60px] shrink-0 flex-col items-center gap-1 pb-3">
      <div className="mb-2">
        <WorkspaceSwitcher />
      </div>
      <RailItem href={routeHref({ name: "calendar" })} active={route.name === "calendar"} label={t("nav.calendar")} icon={<Calendar03Icon size={20} />} onClick={onCalendar} />
      <RailItem href={routeHref({ name: "media" })} active={route.name === "media"} label={t("nav.media")} icon={<Image01Icon size={20} />} />
      <RailItem href={routeHref({ name: "assistant" })} active={route.name === "assistant"} label={t("nav.assistant")} icon={<BubbleChatIcon size={20} />} />
      <RailItem href={routeHref({ name: "analytics" })} active={route.name === "analytics"} label={t("nav.analytics")} icon={<ChartLineData01Icon size={20} />} />
      <RailItem href={routeHref({ name: "channels" })} active={channelsActive} label={reconnect ? `${t("nav.channels")}: ${t("sidebar.needsReconnecting")}` : t("nav.channels")} icon={<AtIcon size={20} />} dot={reconnect} />
      <div className="flex-1" />
      <RailItem href={routeHref({ name: "settings", tab: "general" })} active={route.name === "settings"} label={t("nav.settings")} icon={<Settings02Icon size={20} />} />
    </nav>
  );
}

// ---------------------------------------------------------------- channel pane

export function ChannelPane({ channelFilter, onChannelFilter }: { channelFilter: string | null; onChannelFilter: (id: string | null) => void }) {
  const { channels, customers, inGroup, status, provider } = useStore();
  const groups = byGroup((channels ?? []).filter(inGroup), customers);

  return (
    <aside aria-label={t("nav.channels")} className="flex w-[232px] shrink-0 flex-col border-e border-line">
      <div className="flex h-12 shrink-0 items-center justify-between ps-4 pe-2">
        <a href={routeHref({ name: "channels" })} className="text-[14px] font-medium hover:text-ink-soft">
          {t("nav.channels")}
        </a>
        <a
          href={routeHref({ name: "channels" })}
          aria-label={t("sidebar.addChannel")}
          title={t("sidebar.addChannel")}
          className="flex h-7 w-7 items-center justify-center rounded-btn text-muted hover:bg-hover hover:text-ink"
        >
          <Add01Icon size={20} />
        </a>
      </div>
      <GroupFilter />

      <div className="scroll-quiet flex min-h-0 flex-1 flex-col gap-px overflow-y-auto px-2 pb-2">
        <button
          type="button"
          onClick={() => onChannelFilter(null)}
          aria-pressed={!channelFilter}
          className={`flex h-9 shrink-0 items-center gap-2.5 rounded-btn px-2 text-start transition-colors ${!channelFilter ? "bg-selected" : "hover:bg-hover"}`}
        >
          <span className="flex h-[22px] w-[22px] items-center justify-center text-muted">
            <Calendar03Icon size={20} />
          </span>
          <span className="min-w-0 flex-1 truncate">{t("sidebar.allPosts")}</span>
          {channels && <span className="text-[12px] text-muted tabular-nums">{channels.filter(inGroup).length}</span>}
        </button>
        {groups.map((g) => (
          <div key={g.id ?? "none"} role="group" aria-label={g.name ?? undefined} className="flex flex-col gap-px">
            {g.name && groups.length > 1 && <p className="px-2 pb-1 pt-3 text-[12px] text-muted">{g.name}</p>}
            {g.channels.map((c) => {
              const active = channelFilter === c.id;
              const platform = provider(c.provider)?.name ?? c.provider;
              const label = platformLabel(c.provider, platform);
              // Under a group of the same name the platform says which one it is; elsewhere it follows the name.
              const named = !(g.name && groups.length > 1 && c.name === g.name);
              return (
                <button
                  key={c.id}
                  type="button"
                  onClick={() => {
                    onChannelFilter(active ? null : c.id);
                    navigate({ name: "calendar" });
                  }}
                  aria-pressed={active}
                  title={active ? t("sidebar.showAllChannels") : t("sidebar.showOnlyChannel", { name: `${c.name} · ${platform}` })}
                  className={`flex h-9 shrink-0 items-center gap-2.5 rounded-btn px-2 text-start transition-colors ${active ? "bg-selected" : "hover:bg-hover"}`}
                >
                  <span className={c.disabled ? "opacity-45 grayscale" : ""}>
                    <Avatar channel={c} size={22} />
                  </span>
                  <span className={`min-w-0 flex-1 truncate ${c.disabled ? "text-muted" : ""}`}>
                    {named ? c.name : label}
                    <span className="ms-1.5 text-[12px] text-muted">{named ? label : isTestArea(c.provider) ? "" : (c.username ?? "")}</span>
                  </span>
                  <TestAreaTag provider={c.provider} />
                  {c.disabled && !c.needsReconnect && <span className="text-[11px] text-muted">{t("common.off")}</span>}
                  {c.needsReconnect && <Alert02Icon size={13} className="text-st-review" aria-label={t("sidebar.needsReconnecting")} />}
                </button>
              );
            })}
          </div>
        ))}
        {channels && channels.length === 0 && <p className="px-2 py-1 text-[12px] text-muted">{t("sidebar.noChannels")}</p>}
      </div>

      <div className="border-t border-line px-4 py-3 text-[12px] leading-[18px] text-muted" aria-live="polite">
        {status ? (
          <div className="flex items-start gap-2">
            <span className={`mt-[6px] h-[6px] w-[6px] shrink-0 rounded-full ${status.running ? "bg-st-published" : "bg-st-draft"}`} aria-hidden />
            <div>
              <p className="text-ink-soft">{status.running ? t("sidebar.schedulerRunning") : t("sidebar.schedulerPaused")}</p>
              <p>{status.nextPostAt ? nextLabel(status.nextPostAt) : t("sidebar.nothingScheduled")}</p>
            </div>
          </div>
        ) : (
          <div className="flex items-start gap-2">
            <span className="mt-[6px] h-[6px] w-[6px] shrink-0 rounded-full bg-st-draft" aria-hidden />
            <p>{t("sidebar.schedulerUnknown")}</p>
          </div>
        )}
      </div>
    </aside>
  );
}
