// Analytics: a channel's statistics over 7, 30 or 90 days (the ranges its
// platform offers), read live from the platform, and the statistics of each
// published post. Ported from Postiz `platform.analytics.tsx` and
// `render.analytics.tsx`; route `#/analytics[/<channel>[/post/<post>]]`.

import { useCallback, useEffect, useMemo, useState } from "react";
import { coreMessage, errorText, t } from "../i18n";
import { formatDate } from "../i18n/format";
import { ChartLineData01Icon } from "../components/icons";
import * as api from "../lib/api";
import { navigate, useStore } from "../lib/store";
import type { AnalyticsMetric, Channel, ChannelAnalytics, Post } from "../lib/types";
import { Breakdown, LineChart, MetricCard, RefreshButton, StatusPanel, formatValue, isSeries } from "../components/analytics";
import { PostStatistics } from "../components/PostStatistics";
import { Avatar, EmptyState, ErrorNote, PageHeader, Segmented, Spinner } from "../components/ui";

/** Series first (they have a chart), then single values, as Postiz orders tiles. */
const ordered = (m: AnalyticsMetric[]) => [...m.filter(isSeries), ...m.filter((x) => !isSeries(x))];

function ChannelList({ channels, selected }: { channels: Channel[]; selected: string | undefined }) {
  const { provider } = useStore();
  const withStats = channels.filter((c) => provider(c.provider)?.analytics);
  const without = channels.filter((c) => !provider(c.provider)?.analytics);
  const item = (c: Channel, muted: boolean) => (
    <li key={c.id}>
      <button
        type="button"
        aria-current={selected === c.id ? "true" : undefined}
        onClick={() => navigate({ name: "analytics", channel: c.id })}
        className={`flex h-10 w-full items-center gap-2.5 rounded-[8px] px-2 text-start transition-colors ${selected === c.id ? "bg-selected" : "hover:bg-hover"}`}
      >
        <Avatar channel={c} size={24} />
        <span className="min-w-0 flex-1">
          <span className={`block truncate ${muted ? "text-muted" : ""}`}>{c.name}</span>
          <span className="block truncate text-[11px] text-faint">{provider(c.provider)?.name ?? c.provider}</span>
        </span>
      </button>
    </li>
  );
  return (
    <nav aria-label={t("analytics.channels")} className="scroll-quiet flex w-[232px] shrink-0 flex-col gap-4 overflow-y-auto border-e border-line px-2 py-3">
      <ul className="flex flex-col gap-0.5">{withStats.map((c) => item(c, false))}</ul>
      {without.length > 0 && (
        <div>
          <p className="px-2 pb-1 text-[11px] font-medium text-faint">{t("analytics.noStatsInPosta")}</p>
          <ul className="flex flex-col gap-0.5">{without.map((c) => item(c, true))}</ul>
        </div>
      )}
    </nav>
  );
}

function PublishedPosts({ channel, platform, posts, onOpen }: { channel: Channel; platform: string; posts: Post[] | null; onOpen: (p: Post) => void }) {
  if (!posts) return null;
  return (
    <section className="mt-8">
      <h2 className="mb-2 font-medium">{t("analytics.publishedPosts")}</h2>
      {posts.length === 0 ? (
        <p className="text-muted">{t("analytics.nothingPublished")}</p>
      ) : (
        <ul className="divide-y divide-line rounded-[8px] border border-line">
          {posts.slice(0, 20).map((p) => (
            <li key={p.id}>
              <button type="button" onClick={() => onOpen(p)} className="flex w-full items-center gap-3 px-3.5 py-2.5 text-start transition-colors hover:bg-hover">
                <span className="w-[92px] shrink-0 text-[12px] text-muted tabular-nums">{p.publishedAt ? formatDate(new Date(p.publishedAt), "d MMM, HH:mm") : ""}</span>
                <span dir="auto" className="min-w-0 flex-1 truncate">{p.content || t("analytics.noText")}</span>
                <span className="shrink-0 text-[12px] text-muted">{t("analytics.statistics")}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      <p className="mt-2 text-[12px] text-faint">
        {t("analytics.statsSource", { platform, channel: channel.name })}
      </p>
    </section>
  );
}

function ChannelStats({ channel, postId }: { channel: Channel; postId?: string }) {
  const { provider, postsVersion } = useStore();
  const info = provider(channel.provider);
  const platform = info?.name ?? channel.provider;
  const support = info?.analytics;
  const ranges = support?.days ?? [7];
  const [days, setDays] = useState<number>(ranges[0]);
  const [data, setData] = useState<ChannelAnalytics | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [chosen, setChosen] = useState<string | null>(null);
  const [posts, setPosts] = useState<Post[] | null>(null);

  useEffect(() => {
    if (!ranges.includes(days)) setDays(ranges[0]);
  }, [ranges, days]);

  const load = useCallback(
    async (refresh = false) => {
      setBusy(true);
      setError(null);
      try {
        setData(await api.channelAnalytics(channel.id, days, refresh));
      } catch (e) {
        setError(errorText(e));
      } finally {
        setBusy(false);
      }
    },
    [channel.id, days],
  );

  useEffect(() => {
    setData(null);
    void load();
  }, [load]);

  useEffect(() => {
    if (!support?.posts) {
      setPosts(null);
      return;
    }
    api
      .listPosts(null, null, "published")
      .then((all) =>
        setPosts(
          all
            .filter((p) => p.channelId === channel.id && !p.parentId)
            .sort((a, b) => (b.publishedAt ?? "").localeCompare(a.publishedAt ?? "")),
        ),
      )
      .catch(() => setPosts([]));
  }, [channel.id, support?.posts, postsVersion]);

  const metrics = useMemo(() => ordered(data?.metrics ?? []), [data]);
  const series = metrics.filter(isSeries);
  const selected = series.find((m) => m.label === chosen) ?? series[0];
  const openPost = posts?.find((p) => p.id === postId) ?? null;
  // TikTok gives counts as of now: no date range applies to them.
  const snapshot = metrics.length > 0 && metrics.every((m) => m.aggregation === "latest" && !isSeries(m));
  // X gives one total per metric over the posts published in the period.
  const postTotals = metrics.length > 0 && metrics.every((m) => m.aggregation === "sum" && !isSeries(m));

  return (
    <div className="flex min-w-0 flex-1 flex-col">
      <PageHeader
        title={channel.name}
        description={
          data?.status === "ok"
            ? snapshot
              ? t("analytics.asOf", { platform, date: formatDate(new Date(data.to), "d MMM yyyy") })
              : t("analytics.range", { platform, from: formatDate(new Date(data.from), "d MMM"), to: formatDate(new Date(data.to), "d MMM yyyy") })
            : platform
        }
      >
        {support && (
          <>
            <Segmented
              label={t("analytics.period")}
              value={String(days)}
              onChange={(v) => setDays(Number(v))}
              options={ranges.map((d) => ({ value: String(d), label: t("analytics.days", { count: d }) }))}
            />
            <RefreshButton busy={busy} onClick={() => void load(true)} />
          </>
        )}
      </PageHeader>

      <div className="scroll-quiet min-h-0 flex-1 overflow-y-auto p-page">
        {error && <ErrorNote message={error} onRetry={() => void load()} />}
        {!data && !error && (
          <div className="flex justify-center py-16">
            <Spinner label={t("analytics.readingFrom", { platform })} />
          </div>
        )}
        {data && data.status !== "ok" && (
          <StatusPanel
            status={data.status}
            reason={coreMessage(data.reason, data.reasonCoded)}
            permission={data.permission}
            provider={channel.provider}
            channelId={channel.id}
            platform={platform}
            answer={typeof data.reasonCoded?.params?.answer === "string" ? data.reasonCoded.params.answer : null}
            onRetry={() => void load(true)}
          />
        )}
        {data?.status === "ok" && metrics.length === 0 && (
          <EmptyState
            icon={<ChartLineData01Icon size={22} />}
            title={t("analytics.noStatsPeriod")}
            body={t("analytics.noStatsPeriodBody", { platform, count: days })}
          />
        )}
        {data?.status === "ok" && metrics.length > 0 && (
          <>
            <div className="grid grid-cols-[repeat(auto-fill,minmax(188px,1fr))] gap-2.5">
              {metrics.map((m) => (
                <MetricCard key={m.label} metric={m} selected={selected?.label === m.label} onSelect={isSeries(m) ? () => setChosen(m.label) : undefined} />
              ))}
            </div>

            {selected && (
              <section className="mt-6 rounded-[10px] border border-line px-4 pt-4 pb-2">
                <div className="mb-2 flex items-baseline justify-between gap-3">
                  <h2 className="font-medium">{selected.label}</h2>
                  <p className="text-[12px] text-muted tabular-nums">
                    {selected.aggregation === "average" ? t("analytics.averageValue", { value: formatValue(selected.total, selected) }) : t("analytics.totalValue", { value: formatValue(selected.total, selected) })}
                    {selected.previous && t("analytics.previousDays", { count: days, value: formatValue(selected.previous.total, selected) })}
                  </p>
                </div>
                <LineChart metric={selected} />
              </section>
            )}

            {metrics.some((m) => m.breakdowns?.length) && (
              <section className="mt-6 grid grid-cols-2 gap-x-8 gap-y-5">
                {metrics.flatMap((m) => (m.breakdowns ?? []).map((b) => <Breakdown key={`${m.label}-${b.label}`} metric={m} breakdown={b} />))}
              </section>
            )}

            {data.fetchedAt && (
              <p className="mt-4 text-[12px] text-faint">
                {t("analytics.readAtRefresh", { platform, time: formatDate(new Date(data.fetchedAt), "HH:mm") })}
                {snapshot
                  ? ` ${t("analytics.snapshotNote", { platform })}`
                  : postTotals
                    ? ` ${t("analytics.postTotalsNote", { count: days })}${data.comparesPrevious ? "" : ` ${t("analytics.noComparison", { platform })}`}`
                    : !data.comparesPrevious && ` ${t("analytics.noComparison", { platform })}`}
              </p>
            )}
          </>
        )}

        {support?.posts && data?.status === "ok" && (
          <PublishedPosts channel={channel} platform={platform} posts={posts} onOpen={(p) => navigate({ name: "analytics", channel: channel.id, post: p.id })} />
        )}
      </div>

      {openPost && <PostStatistics post={openPost} channel={channel} platform={platform} onClose={() => navigate({ name: "analytics", channel: channel.id })} />}
    </div>
  );
}

export function Analytics({ channelId, postId }: { channelId?: string; postId?: string }) {
  const { channels, provider } = useStore();
  const list = channels ?? [];
  // Default: the first channel whose platform has statistics.
  const fallback = list.find((c) => provider(c.provider)?.analytics) ?? list[0];
  const channel = list.find((c) => c.id === channelId) ?? fallback;

  if (!channels) return null;
  if (!channel)
    return (
      <div className="flex flex-1 flex-col">
        <PageHeader title={t("analytics.title")} />
        <EmptyState icon={<ChartLineData01Icon size={22} />} title={t("analytics.noChannels")} body={t("analytics.noChannelsBody")} />
      </div>
    );

  return (
    <div className="flex min-h-0 flex-1">
      <ChannelList channels={list} selected={channel.id} />
      <ChannelStats key={channel.id} channel={channel} postId={postId} />
    </div>
  );
}
