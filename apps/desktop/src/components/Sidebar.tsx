import { ChartLine, CalendarDays, Image, Plus, Settings, TriangleAlert } from "lucide-react";
import { t } from "../i18n";
import { formatDate } from "../i18n/format";
import { isTodayZoned, isTomorrowZoned, zoned } from "../lib/zone";
import type { ReactNode } from "react";
import { navigate, routeHref, useStore, type Route } from "../lib/store";
import { Avatar } from "./ui";
import { GroupFilter, byGroup } from "./ChannelOrg";
import { WorkspaceSwitcher } from "./WorkspaceSwitcher";

function NavItem({ href, active, icon, children, onClick }: { href: string; active: boolean; icon: ReactNode; children: ReactNode; onClick?: () => void }) {
  return (
    <a
      href={href}
      onClick={onClick}
      aria-current={active ? "page" : undefined}
      className={`flex h-8 items-center gap-2.5 rounded-[6px] px-2 transition-colors ${active ? "bg-selected font-medium text-ink" : "text-ink-soft hover:bg-hover"}`}
    >
      <span className={active ? "text-ink" : "text-muted"}>{icon}</span>
      {children}
    </a>
  );
}

function nextLabel(iso: string) {
  const d = zoned(iso);
  if (isTodayZoned(d)) return t("sidebar.nextToday", { time: formatDate(d, "HH:mm") });
  if (isTomorrowZoned(d)) return t("sidebar.nextTomorrow", { time: formatDate(d, "HH:mm") });
  return t("sidebar.nextOn", { when: formatDate(d, "EEE d MMM 'at' HH:mm") });
}

export function Sidebar({
  route,
  channelFilter,
  onChannelFilter,
}: {
  route: Route;
  channelFilter: string | null;
  onChannelFilter: (id: string | null) => void;
}) {
  const { channels, customers, inGroup, status } = useStore();
  const groups = byGroup((channels ?? []).filter(inGroup), customers);

  return (
    <nav aria-label={t("sidebar.navLabel")} className="flex w-[224px] shrink-0 flex-col border-e border-line bg-side">
      <WorkspaceSwitcher />

      <div className="flex flex-col gap-0.5 px-2">
        <NavItem href={routeHref({ name: "calendar" })} active={route.name === "calendar" && !channelFilter} icon={<CalendarDays size={16} />} onClick={() => onChannelFilter(null)}>
          {t("nav.calendar")}
        </NavItem>
        <NavItem href={routeHref({ name: "media" })} active={route.name === "media"} icon={<Image size={16} />}>
          {t("nav.media")}
        </NavItem>
        <NavItem href={routeHref({ name: "analytics" })} active={route.name === "analytics"} icon={<ChartLine size={16} />}>
          {t("nav.analytics")}
        </NavItem>
      </div>

      <div className="mt-6 flex items-center justify-between px-4 pb-1">
        <a href={routeHref({ name: "channels" })} className={`text-[12px] font-medium hover:text-ink ${route.name === "channels" || route.name === "channel-setup" ? "text-ink" : "text-muted"}`}>
          {t("nav.channels")}
        </a>
        <a
          href={routeHref({ name: "channels" })}
          aria-label={t("sidebar.addChannel")}
          title={t("sidebar.addChannel")}
          className="flex h-6 w-6 items-center justify-center rounded-[5px] text-muted hover:bg-hover hover:text-ink"
        >
          <Plus size={14} />
        </a>
      </div>
      <GroupFilter />

      <div className="scroll-quiet flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto px-2">
        {groups.map((g) => (
          <div key={g.id ?? "none"} role="group" aria-label={g.name ?? undefined} className="flex flex-col gap-0.5">
            {g.name && groups.length > 1 && <p className="px-2 pb-0.5 pt-2 text-[11px] font-medium text-faint">{g.name}</p>}
            {g.channels.map((c) => {
            const active = route.name === "calendar" && channelFilter === c.id;
            return (
              <button
                key={c.id}
                type="button"
                onClick={() => {
                  onChannelFilter(active ? null : c.id);
                  navigate({ name: "calendar" });
                }}
                aria-pressed={active}
                title={active ? t("sidebar.showAllChannels") : t("sidebar.showOnlyChannel", { name: c.name })}
                className={`flex h-9 items-center gap-2.5 rounded-[6px] px-2 text-start transition-colors ${active ? "bg-selected" : "hover:bg-hover"}`}
              >
                <span className={c.disabled ? "opacity-45 grayscale" : ""}>
                  <Avatar channel={c} size={22} />
                </span>
                <span className={`min-w-0 flex-1 truncate ${c.disabled ? "text-muted" : ""}`}>{c.name}</span>
                {c.disabled && !c.needsReconnect && <span className="text-[11px] text-faint">{t("common.off")}</span>}
                {c.needsReconnect && <TriangleAlert size={13} className="text-st-review" aria-label={t("sidebar.needsReconnecting")} />}
              </button>
            );
            })}
          </div>
        ))}
        {channels && channels.length === 0 && <p className="px-2 py-1 text-[12px] text-muted">{t("sidebar.noChannels")}</p>}
      </div>

      <div className="px-2 pb-2">
        <NavItem href={routeHref({ name: "settings", tab: "general" })} active={route.name === "settings"} icon={<Settings size={16} />}>
          {t("nav.settings")}
        </NavItem>
      </div>

      <div className="border-t border-line px-4 py-3 text-[12px] text-muted" aria-live="polite">
        {status ? (
          <div className="flex items-start gap-2">
            <span className={`mt-[5px] h-[6px] w-[6px] shrink-0 rounded-full ${status.running ? "bg-st-published" : "bg-st-draft"}`} aria-hidden />
            <div>
              <p className="text-ink-soft">{status.running ? t("sidebar.schedulerRunning") : t("sidebar.schedulerPaused")}</p>
              <p>{status.nextPostAt ? nextLabel(status.nextPostAt) : t("sidebar.nothingScheduled")}</p>
            </div>
          </div>
        ) : (
          <div className="flex items-start gap-2">
            <span className="mt-[5px] h-[6px] w-[6px] shrink-0 rounded-full bg-st-draft" aria-hidden />
            <p>{t("sidebar.schedulerUnknown")}</p>
          </div>
        )}
      </div>
    </nav>
  );
}
