// Keyword replies to comments (0.22), opened from the channel menu of an
// Instagram channel: rules (keywords and a reply), and what was answered.

import { useEffect, useId, useState } from "react";
import { LinkSquare02Icon } from "./icons";
import { replyActivity, replyRules, replyStatus, replySupport, removeReplyRule, saveReplyRule, setReplyRelay } from "../lib/replyApi";
import type { ReplyActivity, ReplyRule, ReplyStatus, ReplySupport } from "../lib/replyTypes";
import * as api from "../lib/api";
import { navigate } from "../lib/store";
import type { Channel } from "../lib/types";
import { Button, Modal, ModalHeader, Spinner, Toggle } from "./ui";
import { coreMessage, errorText, t, type MessageKey } from "../i18n";
import { formatDate } from "../i18n/format";

let supportCache: Promise<ReplySupport> | null = null;

/** Which platforms have comment replies (read once). */
export function useReplySupport(): ReplySupport | null {
  const [support, setSupport] = useState<ReplySupport | null>(null);
  useEffect(() => {
    let live = true;
    supportCache ??= replySupport().catch((e) => {
      supportCache = null;
      throw e;
    });
    supportCache.then((s) => live && setSupport(s)).catch(() => live && setSupport(null));
    return () => {
      live = false;
    };
  }, []);
  return support;
}

/** Whether the channel's platform has comment replies. */
export function hasCommentReplies(support: ReplySupport | null, provider: string) {
  return !!support?.platforms.some((p) => p.provider === provider);
}

const STATE_TEXT: Record<string, MessageKey> = {
  waiting: "channelReplies.state.waiting",
  sending: "channelReplies.state.sending",
  done: "channelReplies.state.done",
  failed: "channelReplies.state.failed",
  unknown: "channelReplies.state.unknown",
  cancelled: "channelReplies.state.cancelled",
};

const STATE_COLOR: Record<string, string> = {
  done: "text-st-published",
  failed: "text-st-failed",
  unknown: "text-st-review",
  waiting: "text-st-scheduled",
  sending: "text-st-publishing",
};

type Draft = { id?: string; keywords: string; reply: string; enabled: boolean };

const splitKeywords = (s: string) =>
  s
    .split(/[,\n]/)
    .map((k) => k.trim())
    .filter(Boolean);

export function ChannelRepliesDialog({ channel, onClose }: { channel: Channel; onClose: () => void }) {
  const support = useReplySupport();
  const [rules, setRules] = useState<ReplyRule[] | null>(null);
  const [status, setStatus] = useState<ReplyStatus | null>(null);
  const [activity, setActivity] = useState<ReplyActivity[]>([]);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const caps = support?.platforms.find((p) => p.provider === channel.provider);
  const limits = support?.limits ?? status?.limits;

  const load = async () => {
    const [r, s, a] = await Promise.all([replyRules(channel.id), replyStatus(channel.id), replyActivity({ channelId: channel.id, limit: 30 })]);
    setRules(r);
    setStatus(s);
    setActivity(a);
  };

  useEffect(() => {
    load().catch((e: Error) => setError(errorText(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [channel.id]);

  const act = async (what: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await what();
      await load();
      return true;
    } catch (e) {
      setError(errorText(e));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const saveDraft = async () => {
    if (!draft) return;
    const ok = await act(() => saveReplyRule({ id: draft.id, channelId: channel.id, keywords: splitKeywords(draft.keywords), reply: draft.reply, enabled: draft.enabled }));
    if (ok) setDraft(null);
  };

  const toggle = (r: ReplyRule, enabled: boolean) => act(() => saveReplyRule({ id: r.id, channelId: channel.id, keywords: r.keywords, reply: r.reply, enabled }));

  const permission = status?.permission ?? caps?.permission;
  const reconnect = () => {
    onClose();
    navigate({ name: "channel-setup", provider: channel.provider, reconnect: channel.id, options: permission ? [permission.option] : undefined });
  };
  const choice = permission?.label || t("channelReplies.theCommentsChoice");
  const stopped = status && (status.needsPermission || status.needsReconnect);

  return (
    <Modal label={t("channelOrg.menu.replies")} onClose={onClose} className="w-[560px]">
      <ModalHeader title={t("channelOrg.menu.replies")} onClose={onClose} />
      <div className="flex max-h-[72vh] flex-col gap-4 overflow-y-auto px-4 py-4">
        <p className="text-muted">{t("channelReplies.description", { name: channel.name })}</p>
        <p className="rounded-[8px] border border-line bg-warn-bg px-3 py-2 text-[12px] text-ink-soft">
          {t("channelReplies.onlyWhileOpen", { minutes: limits?.checkEveryMinutes ?? 5, posts: limits?.maxPosts ?? 10 })}
        </p>

        {stopped ? (
          <div className="flex flex-col gap-2 rounded-[8px] border border-line px-3.5 py-3">
            <p className="font-medium">{status.needsPermission ? t("channelReplies.needsPermissionTitle") : t("channelReplies.needsReconnectTitle")}</p>
            <p className="text-[12px] text-muted">{status.needsPermission ? t("channelReplies.needsPermissionBody", { choice }) : status.message ? coreMessage(status.message, status.messageCoded) : ""}</p>
            <div>
              <Button variant="primary" size="sm" onClick={reconnect}>
                {t("channelReplies.reconnect")}
              </Button>
            </div>
          </div>
        ) : (
          <p className="text-[12px] text-muted">
            {t("channelReplies.permissionNote", { choice })}{" "}
            <button type="button" onClick={reconnect} className="underline underline-offset-2 hover:text-ink">
              {t("channelReplies.reconnectToGrant")}
            </button>
          </p>
        )}

        {status && !stopped && status.state !== "off" && <StatusLine status={status} />}

        {status?.relay && <RelaySwitch status={status} busy={busy} onChange={(on) => void act(() => setReplyRelay(channel.id, on))} />}

        <section aria-labelledby="reply-rules" className="flex flex-col gap-2">
          <div className="flex items-center justify-between">
            <h3 id="reply-rules" className="text-[12px] font-medium text-muted">
              {t("channelReplies.rules")}
            </h3>
            {!draft && rules && (
              <Button size="sm" onClick={() => setDraft({ keywords: "", reply: "", enabled: true })} disabled={!!limits && rules.length >= limits.maxRules}>
                {t("channelReplies.addRule")}
              </Button>
            )}
          </div>
          {!rules ? (
            <Spinner label={t("common.loading")} />
          ) : rules.length === 0 && !draft ? (
            <p className="text-muted">{t("channelReplies.noRules")}</p>
          ) : (
            <>
              <ul className="flex flex-col gap-2">
                {rules.map((r) =>
                  draft?.id === r.id ? (
                    <li key={r.id}>
                      <RuleEditor draft={draft} maxChars={limits?.maxReplyChars ?? 300} busy={busy} onChange={setDraft} onSave={() => void saveDraft()} onCancel={() => setDraft(null)} />
                    </li>
                  ) : (
                    <li key={r.id} className="flex flex-col gap-2 rounded-[8px] border border-line px-3.5 py-3">
                      <Toggle checked={r.enabled} disabled={busy} onChange={(on) => void toggle(r, on)} label={t("channelReplies.whenAComment", { keywords: r.keywords.map((k) => `“${k}”`).join(t("channelReplies.or")) })} />
                      <p className="whitespace-pre-wrap text-ink-soft">{r.reply}</p>
                      <div className="flex gap-2">
                        <Button size="sm" variant="ghost" disabled={busy || !!draft} onClick={() => setDraft({ id: r.id, keywords: r.keywords.join(", "), reply: r.reply, enabled: r.enabled })}>
                          {t("channelReplies.edit")}
                        </Button>
                        <Button size="sm" variant="ghost" disabled={busy} onClick={() => void act(() => removeReplyRule(r.id))}>
                          {t("channelReplies.remove")}
                        </Button>
                      </div>
                    </li>
                  ),
                )}
                {draft && !draft.id && (
                  <li>
                    <RuleEditor draft={draft} maxChars={limits?.maxReplyChars ?? 300} busy={busy} onChange={setDraft} onSave={() => void saveDraft()} onCancel={() => setDraft(null)} />
                  </li>
                )}
              </ul>
              {rules.length > 1 && <p className="text-[12px] text-muted">{t("channelReplies.order")}</p>}
            </>
          )}
        </section>

        {error && (
          <p className="text-[12px] text-st-failed" role="alert">
            {error}
          </p>
        )}

        <section aria-labelledby="reply-activity" className="flex flex-col gap-1.5">
          <h3 id="reply-activity" className="text-[12px] font-medium text-muted">
            {t("channelReplies.recent")}
          </h3>
          {activity.length === 0 ? (
            <p className="text-[12px] text-muted">{t("channelReplies.noActivity")}</p>
          ) : (
            <ul className="flex flex-col divide-y divide-line rounded-[8px] border border-line">
              {activity.map((a) => (
                <li key={a.id} className="flex flex-col gap-1 px-3 py-2 text-[12px]">
                  <div className="flex items-center gap-2">
                    <span className="min-w-0 truncate font-medium" title={a.author ? `@${a.author}` : undefined}>
                      {a.author ? `@${a.author}` : t("channelReplies.someone")}
                    </span>
                    {a.commentedAt && <span className="shrink-0 whitespace-nowrap text-muted tabular-nums">{formatDate(new Date(a.commentedAt), "MMM d, HH:mm")}</span>}
                    <span className="flex-1" />
                    <span className={`shrink-0 font-medium ${STATE_COLOR[a.state] ?? "text-muted"}`} title={a.message ? coreMessage(a.message, a.messageCoded) : undefined}>
                      {STATE_TEXT[a.state] ? t(STATE_TEXT[a.state]) : a.state}
                    </span>
                    {a.mediaUrl && (
                      <button type="button" onClick={() => void api.openExternal(a.mediaUrl!)} className="inline-flex items-center gap-1 text-muted hover:text-ink" aria-label={t("channelReplies.openPost")}>
                        <LinkSquare02Icon size={12} aria-hidden />
                      </button>
                    )}
                  </div>
                  {a.commentText && <p className="line-clamp-2 [overflow-wrap:anywhere] text-ink-soft">{a.commentText}</p>}
                  <p className="line-clamp-2 [overflow-wrap:anywhere] text-muted">
                    {t("channelReplies.replied")} {a.reply}
                  </p>
                  {a.message && a.state !== "done" && <p className="text-muted">{coreMessage(a.message, a.messageCoded)}</p>}
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
      <div className="flex items-center justify-end gap-2 border-t border-line px-4 py-3">
        <Button variant="ghost" onClick={onClose}>
          {t("common.close")}
        </Button>
      </div>
    </Modal>
  );
}

function StatusLine({ status }: { status: ReplyStatus }) {
  const text =
    status.state === "paused"
      ? t("channelReplies.status.paused", { when: status.pausedUntil ? formatDate(new Date(status.pausedUntil), "MMM d, HH:mm") : "" })
      : status.state === "stopped"
        ? t("channelReplies.status.stopped")
        : status.checkedAt
          ? t("channelReplies.status.checked", { when: formatDate(new Date(status.checkedAt), "HH:mm") })
          : t("channelReplies.status.soon");
  return (
    <div className="text-[12px]">
      <p className={status.state === "watching" ? "text-muted" : "font-medium text-st-review"}>{text}</p>
      {status.message && <p className="text-muted">{coreMessage(status.message, status.messageCoded)}</p>}
    </div>
  );
}

/** "Also answer while this computer is off" (0.24). */
function RelaySwitch({ status, busy, onChange }: { status: ReplyStatus; busy: boolean; onChange: (on: boolean) => void }) {
  const r = status.relay!;
  const who = r.answerer === "relay" ? t("channelReplies.relay.atRelay") : r.answerer === "handing" ? t("channelReplies.relay.handing") : null;
  const why = !r.available && !r.wanted && r.reason ? coreMessage(r.reason, r.reasonCoded) : null;
  return (
    <div className="flex flex-col gap-1.5 rounded-[8px] border border-line px-3.5 py-3">
      <Toggle
        checked={r.wanted}
        disabled={busy || (!r.available && !r.wanted)}
        onChange={onChange}
        label={t("channelReplies.relay.switch")}
        description={t("channelReplies.relay.privacy")}
      />
      {who && <p className="text-[12px] text-muted">{who}</p>}
      {why && <p className="text-[12px] text-muted">{why}</p>}
      {r.message && <p className="text-[12px] text-st-review">{coreMessage(r.message, r.messageCoded)}</p>}
    </div>
  );
}

function RuleEditor({
  draft,
  maxChars,
  busy,
  onChange,
  onSave,
  onCancel,
}: {
  draft: Draft;
  maxChars: number;
  busy: boolean;
  onChange: (d: Draft) => void;
  onSave: () => void;
  onCancel: () => void;
}) {
  const id = useId();
  const count = [...draft.reply.trim()].length;
  const ready = splitKeywords(draft.keywords).length > 0 && count > 0 && count <= maxChars;
  return (
    <div className="flex flex-col gap-2.5 rounded-[8px] border border-line-strong px-3.5 py-3">
      <div className="flex flex-col gap-1">
        <label htmlFor={`${id}-k`} className="text-[12px] font-medium">
          {t("channelReplies.keywords")}
        </label>
        <input
          id={`${id}-k`}
          value={draft.keywords}
          onChange={(e) => onChange({ ...draft, keywords: e.target.value })}
          placeholder={t("channelReplies.keywordsPlaceholder")}
          data-autofocus=""
          className="h-8 rounded-[8px] border border-line-strong bg-surface px-2 outline-none focus:border-ink"
        />
        <p className="text-[12px] text-muted">{t("channelReplies.keywordsHint")}</p>
      </div>
      <div className="flex flex-col gap-1">
        <label htmlFor={`${id}-r`} className="text-[12px] font-medium">
          {t("channelReplies.replyWith")}
        </label>
        <textarea
          id={`${id}-r`}
          rows={3}
          value={draft.reply}
          onChange={(e) => onChange({ ...draft, reply: e.target.value })}
          placeholder={t("channelReplies.replyPlaceholder")}
          className="resize-none rounded-[8px] border border-line-strong bg-surface px-2.5 py-2 outline-none focus:border-ink"
        />
        <p className={`text-end text-[12px] tabular-nums ${count > maxChars ? "text-st-failed" : "text-muted"}`}>{t("channelReplies.chars", { used: count, max: maxChars })}</p>
        <p className="text-[12px] text-muted">{t("channelReplies.publicNote")}</p>
      </div>
      <div className="flex justify-end gap-2">
        <Button size="sm" variant="ghost" onClick={onCancel}>
          {t("common.cancel")}
        </Button>
        <Button size="sm" variant="primary" busy={busy} disabled={!ready} onClick={onSave}>
          {t("common.save")}
        </Button>
      </div>
    </div>
  );
}
