// The calendar's covers: a post as people will see it (its first picture or
// video frame, or its words for a text post), the platforms it goes to as
// overlapping marks, and the time line under it with the status that needs
// the person most. A post sent to several channels is one cover (lib/coverGroups).

import type { ReactNode } from "react";
import { Layers01Icon, PlayIcon } from "./icons";
import { useStore } from "../lib/store";
import type { Post, PostStatus } from "../lib/types";
import { isOverdue } from "./MovePost";
import { PlatformMark } from "../lib/platforms";
import { onlyTestArea } from "../lib/pinterest";
import { previewText } from "../lib/text";
import { zoned } from "../lib/zone";
import { coverKind, failedCount, type CoverGroup } from "../lib/coverGroups";
import { MediaThumb, StatusDot, statusLabel } from "./ui";
import { UploadBar, uploadLabel } from "./Upload";
import { t } from "../i18n";
import { formatDate } from "../i18n/format";

/** The upload of a group's post that is going up now, if any. */
const uploadOf = (g: CoverGroup) => g.posts.find((p) => p.upload)?.upload ?? null;

/** A cover's status as shown: a scheduled post whose time passed shows as late, as in the late notice. */
export function shownStatus(g: CoverGroup): { status: PostStatus; label: string } {
  if (g.status === "scheduled" && g.posts.some(isOverdue)) return { status: "needs_review", label: t("postList.late") };
  const upload = g.status === "publishing" ? uploadOf(g) : null;
  return { status: g.status, label: upload ? uploadLabel(upload) : statusLabel(g.status) };
}

/** "09:00" for a group, on the chosen time zone's clock. */
export const groupTime = (g: CoverGroup) => formatDate(zoned(g.at), "HH:mm");

export function Cover({
  group,
  ratio,
  caption = false,
  badges = true,
  textSize = "md",
  className = "",
}: {
  group: CoverGroup;
  ratio: "9/16" | "3/4" | "fill";
  caption?: boolean;
  /** The chips and badges; off for very small covers. */
  badges?: boolean;
  textSize?: "sm" | "md" | "lg";
  className?: string;
}) {
  const { channel } = useStore();
  const p = group.lead;
  const kind = coverKind(p);
  const text = previewText(p.content);
  const bad = failedCount(group);
  const upload = uploadOf(group);
  const provider = channel(p.channelId)?.provider;
  const shape = ratio === "fill" ? "h-full w-full" : ratio === "9/16" ? "aspect-[9/16] w-full" : "aspect-[3/4] w-full";
  const chip =
    !badges ? null : group.mixed && bad ? (
      <CoverChip tone="failed">
        <StatusDot status="failed" />
        {t("cover.failedOf", { count: bad, total: group.posts.length })}
      </CoverChip>
    ) : group.status === "draft" ? (
      <CoverChip>{statusLabel("draft")}</CoverChip>
    ) : group.status === "failed" || group.status === "needs_review" ? (
      <CoverChip tone={group.status === "failed" ? "failed" : undefined}>
        <StatusDot status={group.status} />
        {statusLabel(group.status)}
      </CoverChip>
    ) : upload ? (
      <CoverChip title={`${uploadLabel(upload)}. ${t("upload.keepOn")}`}>
        <StatusDot status="publishing" />
        <span className="tabular-nums">{uploadLabel(upload)}</span>
      </CoverChip>
    ) : null;

  const chips =
    badges && onlyTestArea(group.posts.map((x) => channel(x.channelId)?.provider)) ? (
      <span className="flex flex-col items-start gap-1">
        {chip}
        <CoverChip title={t("testArea.note")}>{t("testArea.label")}</CoverChip>
      </span>
    ) : (
      chip
    );

  if (kind === "text" && !badges) {
    // Too small for words: the platform's mark stands for them.
    return (
      <span className={`grid place-items-center overflow-hidden rounded-[6px] bg-side ${shape} ${className}`}>
        {provider && <PlatformMark provider={provider} size={14} />}
      </span>
    );
  }
  if (kind === "text") {
    const size = textSize === "lg" ? "text-[20px] leading-[28px] line-clamp-[12]" : textSize === "sm" ? "text-[12px] leading-[16px] line-clamp-6" : "text-[14px] leading-[20px] line-clamp-[9]";
    return (
      <span className={`relative flex flex-col gap-2 overflow-hidden rounded-[10px] bg-side p-3 text-start text-ink ${shape} ${className}`}>
        {provider && badges && <PlatformMark provider={provider} size={textSize === "lg" ? 20 : 16} />}
        <span dir="auto" className={`font-medium tracking-[-0.01em] text-pretty wrap-anywhere ${size}`}>
          {text}
        </span>
        {chips && <span className="mt-auto self-start">{chips}</span>}
        {upload && badges && <UploadBar upload={upload} />}
      </span>
    );
  }

  return (
    <span className={`group/cover relative block overflow-hidden rounded-[10px] bg-side ${shape} ${className}`}>
      <MediaThumb
        media={p.media[0]}
        className={`h-full w-full object-cover transition-[transform,filter] duration-500 ease-snap group-hover/cover:scale-[1.03] motion-reduce:transition-none motion-reduce:group-hover/cover:scale-100 ${group.status === "draft" ? "saturate-[.25] brightness-[1.08]" : ""}`}
      />
      {badges && (kind === "video" || p.media.length > 1) && (
        <span className="absolute end-2 top-2 inline-flex h-[22px] min-w-[22px] items-center justify-center gap-1 rounded-full bg-black/45 px-1.5 text-[11px] font-medium text-white backdrop-blur-md">
          {kind === "video" ? (
            <PlayIcon size={11} fill="currentColor" aria-label={t("cover.video")} />
          ) : (
            <>
              <Layers01Icon size={12} aria-hidden />
              <span aria-label={t("cover.photos", { count: p.media.length })}>{p.media.length}</span>
            </>
          )}
        </span>
      )}
      {chips && <span className="absolute start-2 top-2">{chips}</span>}
      {upload && badges && <UploadBar upload={upload} className="absolute inset-x-2 bottom-1.5 z-10" />}
      {caption && text && (
        <span className="absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/60 to-transparent px-2.5 pt-9 pb-2.5 text-start text-[12px] leading-4 font-medium text-white">
          <span dir="auto" className="line-clamp-3">
            {text}
          </span>
        </span>
      )}
    </span>
  );
}

function CoverChip({ tone, title, children }: { tone?: "failed"; title?: string; children: ReactNode }) {
  return (
    <span
      title={title}
      className={`inline-flex h-[22px] items-center gap-1.5 rounded-full bg-elevated px-2 text-[11px] font-medium whitespace-nowrap shadow-control ${tone === "failed" ? "text-danger-ink" : "text-ink"}`}
    >
      {children}
    </span>
  );
}

/** The platforms a group goes to, overlapped like avatars; a failed one has a red ring. */
export function PlatformStack({ posts, size = 14 }: { posts: Post[]; size?: number }) {
  const { channel } = useStore();
  return (
    <span className="inline-flex shrink-0 items-center">
      {posts.map((p, i) => {
        const provider = channel(p.channelId)?.provider;
        if (!provider) return null;
        return (
          <span
            key={p.id}
            className={`grid place-items-center rounded-full bg-surface ${i ? "-ms-[5px]" : ""} ${p.status === "failed" ? "shadow-[0_0_0_1.5px_var(--color-st-failed)]" : "shadow-[0_0_0_1px_var(--color-line)]"}`}
            style={{ width: size + 6, height: size + 6, zIndex: posts.length - i }}
          >
            <PlatformMark provider={provider} size={size} />
          </span>
        );
      })}
    </span>
  );
}

/**
 * One group's line under a cover: status dot, time, how many failed,
 * platforms. The line opens the first channel; each platform mark opens its
 * own channel's version. Overlapping marks spread apart while pointed at, so
 * each is easy to hit.
 */
export function TimeLine({
  group,
  active = false,
  showPosted = false,
  onFocus,
  onOpen,
  onOpenPost,
}: {
  group: CoverGroup;
  active?: boolean;
  showPosted?: boolean;
  onFocus?: () => void;
  onOpen: () => void;
  /** Opens one channel's version; without it the marks only show. */
  onOpenPost?: (postId: string) => void;
}) {
  const { channel, provider: providerInfo } = useStore();
  const time = groupTime(group);
  const bad = group.posts.filter((p) => p.status === "failed" || p.status === "needs_review").length;
  const posted = showPosted && group.status === "published" && group.posts.length === 1;
  const names = group.posts.map((p) => channel(p.channelId)?.name).filter(Boolean).join(", ");
  const shown = shownStatus(group);
  return (
    <div
      onMouseEnter={onFocus}
      className={`group/line relative -mx-1.5 flex h-[26px] min-w-0 items-center gap-2 rounded-[6px] px-1.5 whitespace-nowrap transition-colors ${active ? "bg-hover text-ink" : "text-ink-soft hover:bg-hover hover:text-ink"}`}
    >
      <button
        type="button"
        onClick={onOpen}
        onFocus={onFocus}
        aria-label={t("calendar.cardLabelChannel", { status: shown.label, channel: names, time })}
        className="absolute inset-0 rounded-[6px] focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ink"
      />
      <span className="pointer-events-none flex min-w-0 flex-1 items-center gap-2">
        <StatusDot status={shown.status} />
        {posted ? (
          // "Posted 09:30" where the column has room (a container query on the time lines), "09:30" where it hasn't.
          <>
            <span className="shrink-0 tabular-nums @[130px]/times:hidden">{time}</span>
            <span className="hidden shrink-0 tabular-nums @[130px]/times:inline">{t("cover.postedAt", { time })}</span>
          </>
        ) : (
          <span className="shrink-0 tabular-nums">{time}</span>
        )}
        {group.status === "publishing" && uploadOf(group) && <span className="hidden min-w-0 truncate text-[12px] text-muted tabular-nums @[170px]/times:inline">{shown.label}</span>}
        {group.mixed && bad > 0 && <span className="hidden min-w-0 truncate text-[12px] text-danger-ink @[170px]/times:inline">{t("cover.failedCount", { count: bad })}</span>}
      </span>
      {group.posts.length > 1 && onOpenPost ? (
        <span className="relative flex shrink-0 items-center">
          {group.posts.map((p, i) => {
            const ch = channel(p.channelId);
            if (!ch) return null;
            const label = t("cover.openOn", { platform: providerInfo(ch.provider)?.name ?? ch.provider, channel: ch.username ?? ch.name });
            return (
              <button
                key={p.id}
                type="button"
                onClick={() => onOpenPost(p.id)}
                onFocus={onFocus}
                aria-label={label}
                title={label}
                className={`grid h-5 w-5 place-items-center rounded-full bg-surface transition-[margin,box-shadow] duration-150 ease-snap hover:z-20 hover:shadow-[0_0_0_1.5px_var(--color-ink)] focus-visible:z-20 focus-visible:outline-2 focus-visible:outline-ink ${i ? "-ms-[5px] group-hover/line:ms-0.5 group-focus-within/line:ms-0.5" : ""} ${p.status === "failed" ? "shadow-[0_0_0_1.5px_var(--color-st-failed)]" : "shadow-[0_0_0_1px_var(--color-line)]"}`}
                style={{ zIndex: group.posts.length - i }}
              >
                <PlatformMark provider={ch.provider} size={14} />
              </button>
            );
          })}
        </span>
      ) : (
        <span className="pointer-events-none flex shrink-0">
          <PlatformStack posts={group.posts} />
        </span>
      )}
    </div>
  );
}
