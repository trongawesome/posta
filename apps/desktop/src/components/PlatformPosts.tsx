// Posts on the platform (core 0.18): finding a post that went out without
// Posta knowing, linking it, "it did not go out", and changing the text of
// a live post where the platform allows it. Nothing here publishes at once:
// linking and "did not go out" only change Posta's record (back to a draft,
// or scheduled again for a time the person picks); a live edit changes the
// existing post once. Each of those asks the person first.

import { useCallback, useEffect, useState } from "react";
import { ImageNotFound01Icon, LinkSquare02Icon, PencilEdit02Icon, Search01Icon } from "./icons";
import { coreText, errorText, t } from "../i18n";
import { formatDate } from "../i18n/format";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import { plainToHtml, previewText } from "../lib/text";
import { nowZoned, zoned } from "../lib/zone";
import type { PlatformPost, PlatformPostList, Post } from "../lib/types";
import { MoveDialog, shortWhen } from "./MovePost";
import { Button, ErrorNote, Modal, ModalHeader, Spinner } from "./ui";

/** The platform's name and what it allows, for a post's channel. */
function usePlatform(post: Post) {
  const { channels, provider } = useStore();
  const channel = channels?.find((c) => c.id === post.channelId);
  const info = channel ? provider(channel.provider) : undefined;
  return { name: info?.name ?? "", info };
}

/**
 * "Find it on <platform>": the account's latest posts there, with the one
 * that looks like this post offered as "Is this it?". For a post waiting
 * for review it looks at once (unless the platform charges for reads); for
 * a draft or a failed post it waits for a click ("Already posted it
 * yourself?").
 */
export function PlatformPostsPanel({ post, onChanged }: { post: Post; onChanged: (p: Post) => void }) {
  const { name, info } = usePlatform(post);
  const review = post.status === "needs_review";
  const paid = !!info?.platformPosts?.costNote;
  const [list, setList] = useState<PlatformPostList | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState(review && !paid);
  const [confirming, setConfirming] = useState<string | null>(null);
  const [notSent, setNotSent] = useState(false);
  /** "Schedule it again": picking the time, then the time picked (to confirm). */
  const [picking, setPicking] = useState(false);
  const [again, setAgain] = useState<Date | null>(null);
  const [busy, setBusy] = useState(false);
  const [declined, setDeclined] = useState(false);

  const load = useCallback(
    async (goAhead: boolean, refresh = false) => {
      setLoading(true);
      setError(null);
      try {
        setList(await api.platformPosts(post.id, { goAhead, refresh }));
      } catch (e) {
        setError(errorText(e));
      } finally {
        setLoading(false);
      }
    },
    [post.id],
  );

  useEffect(() => {
    if (open && !list && !loading && !error && !paid) void load(false);
  }, [open, list, loading, error, paid, load]);

  const link = async (remoteId: string) => {
    setBusy(true);
    setError(null);
    try {
      onChanged(await api.linkPlatformPost(post.id, remoteId));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
      setConfirming(null);
    }
  };

  /** Back to a draft (`at` null) or scheduled again at `at`. */
  const markNotSent = async (at: Date | null) => {
    setBusy(true);
    setError(null);
    try {
      onChanged(await api.markNotPublished(post.id, at));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
      setNotSent(false);
      setAgain(null);
    }
  };

  if (!info) return null;
  const available = info.platformPosts?.available ?? false;
  const suggestion = list?.posts.find((p) => p.id === list.suggestion && !declined);

  return (
    <section aria-label={t("platformPosts.title", { platform: name })} className="flex flex-col gap-2 rounded-[8px] border border-line px-3 py-2.5">
      <div className="flex flex-wrap items-center gap-2">
        <h3 className="min-w-0 flex-1 text-[13px] font-medium text-ink">
          {review ? t("platformPosts.reviewTitle", { platform: name }) : t("platformPosts.handTitle", { platform: name })}
        </h3>
        {review && (
          <Button size="sm" variant="ghost" onClick={() => setNotSent(true)} disabled={busy}>
            {t("platformPosts.notSent")}
          </Button>
        )}
        {available && !open && (
          <Button size="sm" onClick={() => setOpen(true)}>
            <Search01Icon size={13} aria-hidden />
            {t("platformPosts.find", { platform: name })}
          </Button>
        )}
        {available && open && list?.status === "ok" && (
          <Button size="sm" variant="ghost" onClick={() => void load(paid, true)} busy={loading}>
            {t("platformPosts.refresh")}
          </Button>
        )}
      </div>

      {notSent && !again && (
        <ConfirmRow
          text={t("platformPosts.notSentChoose")}
          confirmLabel={t("platformPosts.notSentYes")}
          busy={busy}
          onConfirm={() => void markNotSent(null)}
          onCancel={() => setNotSent(false)}
          other={{ label: t("platformPosts.scheduleAgain"), onClick: () => setPicking(true) }}
        />
      )}

      {again && (
        <ConfirmRow
          text={t("platformPosts.scheduleConfirm", { platform: name, when: shortWhen(again) })}
          confirmLabel={t("platformPosts.scheduleYes")}
          busy={busy}
          onConfirm={() => void markNotSent(again)}
          onCancel={() => setAgain(null)}
        />
      )}

      {picking && (
        <MoveDialog
          post={post}
          title={t("platformPosts.scheduleTitle")}
          submitLabel={t("platformPosts.scheduleNext")}
          hint={t("platformPosts.scheduleHint", { platform: name })}
          start={new Date(Math.ceil((nowZoned().getTime() + 15 * 60_000) / 300_000) * 300_000)}
          future
          onClose={() => setPicking(false)}
          onMove={async (at) => {
            setAgain(at);
            return true;
          }}
        />
      )}

      {!available && <p className="text-[12px] text-muted">{info.platformPosts?.reason ?? t("platformPosts.unavailable", { platform: name })}</p>}

      {available && open && paid && !list && !loading && (
        <div className="flex flex-col gap-2">
          <p className="text-[12px] text-muted">{info.platformPosts?.costNote}</p>
          <div>
            <Button size="sm" onClick={() => void load(true)}>
              {t("platformPosts.lookAnyway", { platform: name })}
            </Button>
          </div>
        </div>
      )}

      {loading && !list && <Spinner label={t("platformPosts.looking", { platform: name })} />}
      {error && <ErrorNote message={error} onRetry={() => void load(paid)} />}

      {list && list.status !== "ok" && <p className="text-[12px] text-muted">{list.reason ? coreText(null, list.reason) : t("platformPosts.unavailable", { platform: name })}</p>}

      {list && list.status === "ok" && (
        <>
          {suggestion && list.canLink && (
            <div className="flex flex-col gap-2 rounded-[8px] border border-ok-line bg-ok-bg p-2.5">
              <p className="text-[13px] font-medium text-ok-ink">{t("platformPosts.found", { platform: name })}</p>
              <RemoteRow post={suggestion} />
              {confirming === suggestion.id ? (
                <ConfirmRow text={t("platformPosts.linkConfirm")} confirmLabel={t("platformPosts.linkYes")} busy={busy} onConfirm={() => void link(suggestion.id)} onCancel={() => setConfirming(null)} />
              ) : (
                <div className="flex gap-2">
                  <Button size="sm" variant="primary" onClick={() => setConfirming(suggestion.id)}>
                    {t("platformPosts.yesThisIsIt")}
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => setDeclined(true)}>
                    {t("platformPosts.notThisOne")}
                  </Button>
                </div>
              )}
            </div>
          )}
          {list.posts.length === 0 ? (
            <p className="text-[12px] text-muted">{t("platformPosts.none", { platform: name })}</p>
          ) : (
            <>
              <p className="text-[12px] text-muted">{t("platformPosts.latest", { platform: name })}</p>
              <ul className="flex flex-col divide-y divide-line">
                {list.posts
                  .filter((p) => p.id !== suggestion?.id)
                  .map((p) => (
                    <li key={p.id} className="flex flex-col gap-1.5 py-2">
                      <RemoteRow post={p} />
                      {p.linkedPostId ? (
                        <p className="text-[12px] text-faint">{p.linkedPostId === post.id ? t("platformPosts.linkedHere") : t("platformPosts.linkedElsewhere")}</p>
                      ) : list.canLink && confirming === p.id ? (
                        <ConfirmRow text={t("platformPosts.linkConfirm")} confirmLabel={t("platformPosts.linkYes")} busy={busy} onConfirm={() => void link(p.id)} onCancel={() => setConfirming(null)} />
                      ) : list.canLink ? (
                        <div>
                          <Button size="sm" variant="ghost" onClick={() => setConfirming(p.id)}>
                            {t("platformPosts.thisIsIt")}
                          </Button>
                        </div>
                      ) : null}
                    </li>
                  ))}
              </ul>
            </>
          )}
        </>
      )}
    </section>
  );
}

function RemoteRow({ post }: { post: PlatformPost }) {
  const [broken, setBroken] = useState(false);
  return (
    <div className="flex gap-2.5">
      {post.mediaThumb && !broken ? (
        <img src={post.mediaThumb} alt="" onError={() => setBroken(true)} className="h-10 w-10 shrink-0 rounded-[8px] border border-line object-cover" />
      ) : (
        <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-[8px] border border-line bg-subtle text-faint" aria-hidden>
          <ImageNotFound01Icon size={14} />
        </span>
      )}
      <div className="min-w-0 flex-1">
        <p className="line-clamp-2 text-[13px] text-ink-soft">{post.text || t("platformPosts.noText")}</p>
        <p className="mt-0.5 flex flex-wrap items-center gap-x-3 text-[12px] text-muted">
          {post.createdAt && <span className="tabular-nums">{formatDate(zoned(post.createdAt), "EEE d MMM, HH:mm")}</span>}
          {post.url && (
            <a href={post.url} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 text-ink underline underline-offset-2">
              {t("platformPosts.open")} <LinkSquare02Icon size={11} aria-hidden />
            </a>
          )}
        </p>
      </div>
    </div>
  );
}

function ConfirmRow({
  text,
  confirmLabel,
  busy,
  onConfirm,
  onCancel,
  other,
}: {
  text: string;
  confirmLabel: string;
  busy: boolean;
  onConfirm: () => void;
  onCancel: () => void;
  /** A second choice beside the first (not a confirmation of its own). */
  other?: { label: string; onClick: () => void };
}) {
  return (
    <div className="flex flex-col gap-2 rounded-[8px] bg-subtle p-2" role="group">
      <p className="text-[12px] text-ink-soft">{text}</p>
      <div className="flex flex-wrap gap-2">
        <Button size="sm" variant="primary" onClick={onConfirm} busy={busy}>
          {confirmLabel}
        </Button>
        {other && (
          <Button size="sm" onClick={other.onClick} disabled={busy}>
            {other.label}
          </Button>
        )}
        <Button size="sm" variant="ghost" onClick={onCancel} disabled={busy}>
          {t("common.cancel")}
        </Button>
      </div>
    </div>
  );
}

/**
 * "Edit live post": changes the text of a published post on the platform,
 * where the platform allows it. Asks before sending; sent once.
 */
export function EditLivePost({ post, onChanged }: { post: Post; onChanged: (p: Post) => void }) {
  const { name, info } = usePlatform(post);
  const [open, setOpen] = useState(false);
  const [text, setText] = useState("");
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const edit = info?.liveEdit;
  if (post.status !== "published" || !edit) return null;
  if (!edit.available || (post.parentId && !edit.replies)) {
    return <p className="text-[12px] text-muted">{edit.available ? t("platformPosts.editRepliesNo", { platform: name }) : (edit.reason ?? t("platformPosts.editNo", { platform: name }))}</p>;
  }
  const start = () => {
    setText(previewText(post.content));
    setConfirming(false);
    setError(null);
    setOpen(true);
  };
  const send = async () => {
    setBusy(true);
    setError(null);
    try {
      const changed = await api.editLivePost(post.id, plainToHtml(text));
      setOpen(false);
      onChanged(changed);
    } catch (e) {
      setError(errorText(e));
      setConfirming(false);
    } finally {
      setBusy(false);
    }
  };
  const title = t("platformPosts.editTitle", { platform: name });
  return (
    <>
      <button type="button" onClick={start} className="ms-3 inline-flex items-center gap-1 text-ink underline underline-offset-2">
        <PencilEdit02Icon size={12} aria-hidden /> {t("platformPosts.edit")}
      </button>
      {open && (
        <Modal label={title} onClose={() => !busy && setOpen(false)} className="w-[min(560px,100%)]">
          <ModalHeader title={title} onClose={() => !busy && setOpen(false)} />
          <div className="flex flex-col gap-3 px-5 py-4">
            <p className="text-[12px] text-muted">{t("platformPosts.editHint", { platform: name })}</p>
            <textarea
              value={text}
              onChange={(e) => {
                setText(e.target.value);
                setConfirming(false);
              }}
              rows={6}
              aria-label={t("platformPosts.editLabel")}
              className="w-full resize-y rounded-[8px] border border-line-strong bg-surface px-3 py-2 text-[13px] text-ink outline-none focus:border-ink"
            />
            {error && <ErrorNote message={error} />}
            {confirming ? (
              <ConfirmRow text={t("platformPosts.editConfirm", { platform: name })} confirmLabel={t("platformPosts.editYes", { platform: name })} busy={busy} onConfirm={() => void send()} onCancel={() => setConfirming(false)} />
            ) : (
              <div className="flex justify-end gap-2">
                <Button variant="ghost" onClick={() => setOpen(false)}>
                  {t("common.cancel")}
                </Button>
                <Button variant="primary" onClick={() => setConfirming(true)} disabled={!text.trim() || text.trim() === previewText(post.content).trim()}>
                  {t("platformPosts.editSave", { platform: name })}
                </Button>
              </div>
            )}
          </div>
        </Modal>
      )}
    </>
  );
}
