// Moving a post to another time (additions 0.9): the "…" menu on calendar
// cards with "Move to…", its dialog, and the move itself with an Undo toast.
// Dragging a card in the calendar uses the same `useMovePost`. Every move goes
// through the core's move_post, which runs the rules of an edit.

import { useCallback, useEffect, useId, useRef, useState } from "react";
import { format, isSameYear } from "date-fns";
import { errorText, t } from "../i18n";
import { formatDate } from "../i18n/format";
import { MoreHorizontalIcon } from "./icons";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import type { Post } from "../lib/types";
import { groupPosts, moveAllOrNone, wholeGroup } from "../lib/coverGroups";
import { previewText } from "../lib/text";
import { moveBlock } from "../lib/uploads";
import { nowZoned, unzoned, zoned } from "../lib/zone";
import { Button, IconButton, Modal, ModalHeader, useToast } from "./ui";

const MOVE_REASON = {
  reply: "movePost.reasonReply",
  held: "movePost.reasonHeldByPlatform",
  sending: "movePost.reasonSending",
  published: "movePost.reasonPublished",
  resend: "movePost.reasonOpenToResend",
} as const;

/** Tells why a post can't move, in a few words, or null when it can. */
export function useCantMove(): (p: Post) => string | null {
  const { channel, provider } = useStore();
  return (p) => {
    const why = moveBlock(p, !!provider(channel(p.channelId)?.provider ?? "")?.managesHeld);
    return why && t(MOVE_REASON[why]);
  };
}

/** "Thu 12 Dec, 14:30" (with the year when it is not this year). */
export function shortWhen(d: Date): string {
  const z = zoned(d);
  return formatDate(z, isSameYear(z, nowZoned()) ? "EEE d MMM, HH:mm" : "EEE d MMM yyyy, HH:mm");
}

/**
 * Moves a post and offers Undo. `onError` gets a sentence to show. Resolves
 * true when the move was saved.
 */
export function useMovePost(onError: (message: string) => void) {
  const moveGroup = useMoveGroup(onError);
  return useCallback((post: Post, at: Date | null) => moveGroup([post], at), [moveGroup]);
}

/**
 * Moves the posts of one calendar cover (a post on each of its channels) to
 * the same time, with one Undo that puts every one back. Channels a filter or
 * a page left out move too, so a post is never split across two times; and
 * when one channel is refused, none moves. Resolves true when all were saved.
 */
export function useMoveGroup(onError: (message: string) => void) {
  const toast = useToast();
  const { postsChanged } = useStore();
  return useCallback(
    async (shown: Post[], at: Date | null): Promise<boolean> => {
      let posts = shown;
      try {
        const family = await api.postFamily(shown[0].id);
        posts = wholeGroup(groupPosts(shown, [])[0], family.siblings);
      } catch {
        // Move what is shown; the core still checks each one.
      }
      const back = (p: Post) => (p.publishAt ? new Date(p.publishAt) : null);
      const moved = await moveAllOrNone(
        posts.map((p) => ({ id: p.id, to: at, back: back(p) })),
        api.movePost,
      );
      postsChanged();
      if (!moved.ok) {
        onError(t("movePost.moveFailed", { error: errorText(moved.error) }));
        return false;
      }
      toast(at ? t("movePost.movedTo", { when: shortWhen(at) }) : t("movePost.dateRemoved"), {
        label: t("common.undo"),
        onClick: async () => {
          const undone = await moveAllOrNone(
            posts.map((p) => ({ id: p.id, to: back(p), back: at })),
            api.movePost,
          );
          postsChanged();
          if (undone.ok) toast(t("movePost.moveUndone"));
          else onError(t("movePost.undoFailed", { error: errorText(undone.error) }));
        },
      });
      return true;
    },
    [toast, postsChanged, onError],
  );
}

/** Why a move failed, until dismissed. */
export function MoveError({ message, onDismiss }: { message: string; onDismiss: () => void }) {
  return (
    <div role="alert" className="flex items-start gap-3 rounded-btn border border-danger-line bg-danger-bg px-3 py-2.5">
      <p className="min-w-0 flex-1 break-words text-danger-ink">{message}</p>
      <Button size="sm" variant="ghost" onClick={onDismiss}>
        {t("movePost.dismiss")}
      </Button>
    </div>
  );
}

/** A scheduled post whose time has passed (not sent yet, not held by the platform). */
export const isOverdue = (p: Post) => p.status === "scheduled" && !p.releaseUrl && !!p.publishAt && new Date(p.publishAt).getTime() < Date.now();

/** The "…" menu of a post card: open it, or move it to another time. */
export function PostMenu({ post, onOpen, onMove, reason: groupReason, className = "" }: { post: Post; onOpen: () => void; onMove: () => void; /** Why the whole cover can't move (every channel), when it is more than `post`. */ reason?: string | null; className?: string }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      setOpen(false);
      ref.current?.querySelector<HTMLButtonElement>("button")?.focus();
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);
  const cantMove = useCantMove();
  const reason = groupReason !== undefined ? groupReason : cantMove(post);
  const item = "flex min-h-8 w-full items-center gap-2 rounded-inner px-2 py-1.5 text-left hover:bg-hover focus:bg-hover focus:outline-none";
  return (
    // The caller places it (absolute on a card, relative in a row); the menu hangs from it.
    <div ref={ref} className={className || "relative"} onClick={(e) => e.stopPropagation()} draggable={false} onDragStart={(e) => e.preventDefault()}>
      <IconButton
        label={t("movePost.moreFor", { text: previewText(post.content).slice(0, 40) })}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className="h-6 w-6 bg-surface/90 hover:bg-hover"
      >
        <MoreHorizontalIcon size={14} />
      </IconButton>
      {open && (
        <div role="menu" aria-label={t("movePost.options")} className="anim-pop absolute end-0 z-30 mt-1 w-56 rounded-popover bg-elevated p-1 text-[13px] shadow-menu">
          <button type="button" role="menuitem" autoFocus className={item} onClick={() => (setOpen(false), onOpen())}>
            {t("movePost.open")}
          </button>
          <button
            type="button"
            role="menuitem"
            aria-disabled={reason ? true : undefined}
            className={`${item} ${reason ? "cursor-not-allowed text-faint hover:bg-transparent" : ""}`}
            onClick={() => {
              if (reason) return;
              setOpen(false);
              onMove();
            }}
          >
            <span className="flex flex-1 flex-col">
              {t("movePost.moveTo")}
              {reason && <span className="text-[11px] text-muted">{reason}</span>}
            </span>
          </button>
        </div>
      )}
    </div>
  );
}

/**
 * Pick a new date and time for a post; the keyboard way to do what dragging
 * does. Also used to pick the time of a post scheduled again (`title`,
 * `submitLabel`, `hint`, `start`, `future` change the wording, the time it
 * starts from, and refuse a past time whatever the post's status).
 */
export function MoveDialog({
  post,
  onClose,
  onMove,
  title = t("movePost.title"),
  submitLabel = t("movePost.move"),
  hint,
  start: from,
  future = false,
}: {
  post: Post;
  onClose: () => void;
  onMove: (at: Date) => Promise<boolean>;
  title?: string;
  submitLabel?: string;
  hint?: string;
  start?: Date;
  future?: boolean;
}) {
  const start = from ?? (post.publishAt ? zoned(post.publishAt) : nowZoned());
  const [value, setValue] = useState(start);
  const [busy, setBusy] = useState(false);
  const dateId = useId();
  const timeId = useId();
  const past = (future || post.status === "scheduled") && unzoned(value).getTime() < Date.now();
  const cls = `h-9 rounded-btn border bg-field px-2.5 text-[13px] outline-none focus:border-ink ${past ? "border-st-failed" : "border-line-strong"}`;
  const submit = async () => {
    if (past) return;
    setBusy(true);
    const ok = await onMove(unzoned(value));
    setBusy(false);
    if (ok) onClose();
  };
  return (
    <Modal label={title} onClose={onClose} className="w-[420px]">
      <ModalHeader title={title} onClose={onClose} />
      <form
        className="flex flex-col gap-4 px-4 py-4"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        <p dir="auto" className="line-clamp-2 text-muted">{previewText(post.content) || t("postList.emptyPost")}</p>
        <div className="flex items-end gap-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor={dateId} className="text-[13px] font-medium">
              {t("movePost.date")}
            </label>
            <input
              id={dateId}
              type="date"
              data-autofocus=""
              className={cls}
              value={format(value, "yyyy-MM-dd")}
              onChange={(e) => {
                if (!e.target.value) return;
                const [y, m, d] = e.target.value.split("-").map(Number);
                const n = new Date(value);
                n.setFullYear(y, m - 1, d);
                setValue(n);
              }}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor={timeId} className="text-[13px] font-medium">
              {t("movePost.time")}
            </label>
            <input
              id={timeId}
              type="time"
              className={cls}
              value={format(value, "HH:mm")}
              onChange={(e) => {
                if (!e.target.value) return;
                const [h, mi] = e.target.value.split(":").map(Number);
                const n = new Date(value);
                n.setHours(h, mi, 0, 0);
                setValue(n);
              }}
            />
          </div>
        </div>
        {past ? (
          <p role="alert" className="text-[12px] text-st-failed">
            {t("movePost.timePassed")}
          </p>
        ) : (
          <p className="text-[12px] text-muted">
            {hint ?? (post.status === "draft" ? t("movePost.staysDraft") : t("movePost.sentThen"))}
            {post.seriesId ? ` ${t("movePost.leavesSeries")}` : ""}
          </p>
        )}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="primary" busy={busy} disabled={past}>
            {submitLabel}
          </Button>
        </div>
      </form>
    </Modal>
  );
}
