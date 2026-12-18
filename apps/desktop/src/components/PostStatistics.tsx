// The statistics of one published post (Postiz `statistics.tsx`), opened from
// the Analytics screen's list of published posts and from a published post
// in the composer.

import { useCallback, useEffect, useState } from "react";
import { coreMessage, errorText, t } from "../i18n";
import { formatDate } from "../i18n/format";
import { LinkSquare02Icon } from "./icons";
import * as api from "../lib/api";
import type { Channel, Post, PostAnalytics } from "../lib/types";
import { Breakdown, MetricCard, RefreshButton, StatusPanel } from "./analytics";
import { Avatar, ErrorNote, Modal, ModalHeader, Spinner } from "./ui";
import { LinkClicksSection } from "./LinkOptions";

export function PostStatistics({ post, channel, platform, onClose }: { post: Post; channel: Channel; platform: string; onClose: () => void }) {
  const [data, setData] = useState<PostAnalytics | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(
    async (refresh = false) => {
      setBusy(true);
      setError(null);
      try {
        setData(await api.postAnalytics(post.id, refresh));
      } catch (e) {
        setError(errorText(e));
      } finally {
        setBusy(false);
      }
    },
    [post.id],
  );
  useEffect(() => {
    void load();
  }, [load]);

  return (
    <Modal label={t("stats.title")} onClose={onClose} className="w-[640px]">
      <ModalHeader title={t("stats.title")} onClose={onClose}>
        <span className="flex-1" />
        <RefreshButton busy={busy} onClick={() => void load(true)} />
      </ModalHeader>
      <div className="scroll-quiet min-h-0 overflow-y-auto">
        <div className="flex items-start gap-3 border-b border-line px-5 py-4">
          <Avatar channel={channel} size={28} />
          <div className="min-w-0 flex-1">
            <p dir="auto" className="line-clamp-2 text-ink-soft">{post.content || t("analytics.noText")}</p>
            <p className="mt-1 text-[12px] text-muted">
              {channel.name} · {post.publishedAt ? t("stats.publishedAt", { when: formatDate(new Date(post.publishedAt), "d MMM yyyy 'at' HH:mm") }) : t("stats.notPublished")}
              {post.releaseUrl && (
                <>
                  {" · "}
                  <a href={post.releaseUrl} className="inline-flex items-center gap-0.5 text-ink underline-offset-2 hover:underline">
                    {t("stats.openOn", { platform })} <LinkSquare02Icon size={11} aria-hidden />
                  </a>
                </>
              )}
            </p>
          </div>
        </div>
        <div className="px-5 py-4">
          {error && <ErrorNote message={error} onRetry={() => void load()} />}
          {!data && !error && (
            <div className="flex justify-center py-12">
              <Spinner label={t("analytics.readingFrom", { platform })} />
            </div>
          )}
          {data && data.status !== "ok" && (
            <StatusPanel
              status={data.status}
              reason={coreMessage(data.reason, data.reasonCoded)}
              permission={data.permission}
              provider={data.provider}
              channelId={data.channelId}
              platform={platform}
              answer={typeof data.reasonCoded?.params?.answer === "string" ? data.reasonCoded.params.answer : null}
              onRetry={() => void load(true)}
            />
          )}
          {data?.status === "ok" && data.metrics.length === 0 && (
            <p className="py-10 text-center text-muted">{t("stats.noStatsYet", { platform })}</p>
          )}
          {data?.status === "ok" && data.metrics.length > 0 && (
            <>
              <div className="grid grid-cols-3 gap-2.5">
                {data.metrics.map((m) => (
                  <MetricCard key={m.label} metric={m} single={t("stats.sincePublished")} />
                ))}
              </div>
              {data.metrics.some((m) => m.breakdowns?.length) && (
                <div className="mt-5 grid grid-cols-2 gap-6">
                  {data.metrics.flatMap((m) => (m.breakdowns ?? []).map((b) => <Breakdown key={`${m.label}-${b.label}`} metric={m} breakdown={b} />))}
                </div>
              )}
              {data.fetchedAt && <p className="mt-5 text-[12px] text-faint">{t("stats.readAt", { platform, time: formatDate(new Date(data.fetchedAt), "HH:mm") })}</p>}
            </>
          )}
        </div>
        <div className="px-5 pb-5 empty:hidden">
          <LinkClicksSection postId={post.id} />
        </div>
      </div>
    </Modal>
  );
}
