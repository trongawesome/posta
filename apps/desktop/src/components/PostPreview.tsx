// The Day and List views' right side: the chosen post large, as people will
// see it, with what can be done next and, for each channel it goes to, how it
// went there. A failed channel says why and opens on its own.

import { useState } from "react";
import { CalendarClockIcon, Copy01Icon, PencilEdit02Icon, RepeatIcon, SentIcon } from "./icons";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import type { Post } from "../lib/types";
import { toPlainText } from "../lib/text";
import { zoned } from "../lib/zone";
import { isOverdue, useCantMove } from "./MovePost";
import { Cover, groupTime } from "./Cover";
import { UploadStatus, uploadLabel } from "./Upload";
import { Avatar, Button, StatusDot, statusLabel, TestAreaTag } from "./ui";
import type { CoverGroup } from "../lib/coverGroups";
import type { ComposerRequest } from "../screens/Calendar";
import { coreMessage, errorText, t } from "../i18n";
import { formatDate, relativeTime } from "../i18n/format";

export function PostPreview({
  group,
  replies,
  onCompose,
  onMove,
}: {
  group: CoverGroup | null;
  replies: number;
  onCompose: (r: ComposerRequest) => void;
  onMove: (g: CoverGroup) => void;
}) {
  const { postsChanged } = useStore();
  const cantMove = useCantMove();
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  if (!group) {
    return <div className="flex min-h-0 flex-1 items-center justify-center p-8 text-muted">{t("preview.empty")}</div>;
  }

  const p = group.lead;
  const all = group.posts;
  const at = zoned(group.at);
  const dated = !!p.publishAt;
  // Due while Posta wasn't running: send now, or keep as a draft (the late notice's choice).
  const late = all.filter(isOverdue);
  const allPosted = all.every((x) => x.status === "published");
  const moveReason = all.map(cantMove).find(Boolean) ?? null;
  // Move is offered (with its reason when refused) only where Edit and Move are the actions.
  const offersMove = late.length === 0 && !allPosted && group.status !== "failed" && group.status !== "needs_review";

  const run = async (name: string, work: () => Promise<void>) => {
    setBusy(name);
    setError(null);
    try {
      await work();
      postsChanged();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };
  const copy = (kind: "republish" | "duplicate") =>
    run(kind, async () => {
      const made = await api.copyPost(p.id, { kind, allChannels: true });
      if (made[0]) onCompose({ postId: made[0].id });
    });
  const resolve = (action: "send" | "skip") =>
    run(action, async () => {
      for (const x of late) await api.resolveLate(x.id, action);
    });

  const edit = (
    <Button onClick={() => onCompose({ postId: p.id })}>
      <PencilEdit02Icon size={14} aria-hidden />
      {t("preview.edit")}
    </Button>
  );
  const duplicate = (
    <Button variant="ghost" busy={busy === "duplicate"} onClick={() => copy("duplicate")}>
      <Copy01Icon size={14} aria-hidden />
      {t("preview.duplicate")}
    </Button>
  );

  return (
    // Laid out by its own width (the window and the list beside it decide
    // it): narrow, the cover sits above the details; wider, beside them.
    <div key={group.key} className="anim-fade @container min-h-0 flex-1 overflow-y-auto">
      <div className="flex flex-col gap-6 p-6 @[600px]:flex-row @[600px]:gap-8 @[600px]:p-8">
        <div className="aspect-[9/16] h-[min(360px,50vh)] shrink-0 self-start overflow-hidden rounded-[18px] shadow-raised @[600px]:h-[min(440px,70vh)] @[800px]:h-[min(560px,70vh)]">
          <Cover group={group} ratio="fill" textSize="lg" className="rounded-[18px]" />
        </div>

        <div className="flex min-w-0 max-w-[440px] flex-1 flex-col gap-5">
          <div>
            <p className="text-[26px] leading-[32px] font-medium tracking-[-0.02em] tabular-nums @[800px]:text-[34px] @[800px]:leading-[40px]">{dated ? groupTime(group) : t("preview.noDate")}</p>
            {dated && (
              <p className="mt-1 text-muted">
                {formatDate(at, "EEEE d MMMM yyyy")} · {relativeTime(new Date(group.at))}
              </p>
            )}
          </div>

          <p dir="auto" className="text-[14px] leading-[22px] whitespace-pre-wrap text-ink-soft">
            {toPlainText(p.content) || t("postList.emptyPost")}
          </p>
          {replies > 0 && <p className="-mt-3 text-[12px] text-muted">{t("preview.replies", { count: replies })}</p>}

          <div className="flex flex-wrap items-center gap-2">
            {late.length > 0 ? (
              <>
                <Button variant="primary" busy={busy === "send"} onClick={() => resolve("send")}>
                  <SentIcon size={14} aria-hidden />
                  {t("preview.sendNow")}
                </Button>
                <Button variant="ghost" busy={busy === "skip"} onClick={() => resolve("skip")}>
                  {t("preview.keepDraft")}
                </Button>
              </>
            ) : allPosted ? (
              <>
                <Button busy={busy === "republish"} onClick={() => copy("republish")}>
                  <RepeatIcon size={14} aria-hidden />
                  {t("preview.postAgain")}
                </Button>
                {duplicate}
              </>
            ) : group.status === "failed" || group.status === "needs_review" ? (
              <>
                {edit}
                {duplicate}
              </>
            ) : (
              <>
                {edit}
                <Button aria-disabled={!!moveReason || undefined} aria-describedby={moveReason ? "preview-move-reason" : undefined} className={moveReason ? "opacity-50" : ""} onClick={() => !moveReason && onMove(group)}>
                  <CalendarClockIcon size={14} aria-hidden />
                  {t("preview.move")}
                </Button>
                {duplicate}
              </>
            )}
          </div>
          {offersMove && moveReason && (
            <p id="preview-move-reason" className="-mt-2 text-[12px] text-muted">
              {moveReason}
            </p>
          )}
          {error && (
            <p role="alert" className="text-danger-ink">
              {error}
            </p>
          )}

          <section aria-label={t("preview.sentTo", { count: all.length })} className="border-t border-line pt-4">
            <h3 className="mb-1 text-[12px] font-medium text-faint">{t("preview.sentTo", { count: all.length })}</h3>
            {all.map((x) => (
              <ChannelRow key={x.id} post={x} onOpen={() => onCompose({ postId: x.id })} />
            ))}
          </section>
        </div>
      </div>
    </div>
  );
}

function ChannelRow({ post, onOpen }: { post: Post; onOpen: () => void }) {
  const { channel } = useStore();
  const ch = channel(post.channelId);
  const why = post.status === "failed" || post.status === "needs_review" ? coreMessage(post.error, post.errorCoded) : post.note ? coreMessage(post.note, post.noteCoded) : null;
  return (
    <div className="border-b border-line/60 py-2 last:border-b-0">
      <div className="flex min-h-8 items-center gap-3">
        {ch && <Avatar channel={ch} size={28} />}
        <span className="flex min-w-0 flex-col leading-[17px]">
          <span className="flex min-w-0 items-center gap-1.5">
            <span className="truncate font-medium">{ch?.name}</span>
            <TestAreaTag provider={ch?.provider} />
          </span>
          {ch?.username && <span className="truncate text-[12px] text-faint">{ch.username}</span>}
        </span>
        <span className="ms-auto inline-flex shrink-0 items-center gap-1.5 text-muted">
          <StatusDot status={post.status} />
          {post.upload ? <span className="tabular-nums">{uploadLabel(post.upload)}</span> : statusLabel(post.status)}
        </span>
        {/* Every channel's own version opens here; a failed one stands out to fix. */}
        <Button size="sm" variant={post.status === "failed" ? undefined : "ghost"} onClick={onOpen}>
          {t("preview.open")}
        </Button>
      </div>
      {post.upload && (
        <div className="mt-1.5 ms-10">
          <UploadStatus upload={post.upload} />
        </div>
      )}
      {why && <p className={`mt-1.5 ms-10 text-[12px] leading-[17px] ${post.status === "failed" ? "text-danger-ink" : "text-muted"}`}>{why}</p>}
    </div>
  );
}
