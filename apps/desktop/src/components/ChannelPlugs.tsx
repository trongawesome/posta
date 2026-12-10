// Like rules per channel (plugs, 0.16), opened from the channel menu.
// Ported from Postiz's global plugs (x-autoRepostPost, x-autoPlugPost,
// bluesky-autoRepostPost, bluesky-autoPlugPost, threads-autoPlugPost):
// when a post of the channel gets enough likes, repost it or reply to it.

import { useEffect, useId, useState } from "react";
import { plugActivity, plugRules, plugSupport, removePlugRule, savePlugRule } from "../lib/plugApi";
import type { PlatformPlugs, PlugActivity, PlugKind, PlugRule } from "../lib/plugTypes";
import { useStore } from "../lib/store";
import type { Channel } from "../lib/types";
import { Button, Modal, ModalHeader, Spinner, useToast } from "./ui";
import { coreMessage, errorText, t, type MessageKey } from "../i18n";
import { formatDate } from "../i18n/format";

let supportCache: Promise<PlatformPlugs[]> | null = null;

/** Which platforms have plugs (read once). */
export function usePlugSupport(): PlatformPlugs[] | null {
  const [support, setSupport] = useState<PlatformPlugs[] | null>(null);
  useEffect(() => {
    let live = true;
    supportCache ??= plugSupport().catch((e) => {
      supportCache = null;
      throw e;
    });
    supportCache.then((s) => live && setSupport(s)).catch(() => live && setSupport([]));
    return () => {
      live = false;
    };
  }, []);
  return support;
}

/** Whether the channel's platform has like rules. */
export function hasLikeRules(support: PlatformPlugs[] | null, provider: string) {
  const s = support?.find((p) => p.provider === provider);
  return !!s && (s.likeRepost || s.likeReply);
}

const STATE_TEXT: Record<string, MessageKey> = {
  watching: "channelPlugs.state.watching",
  sending: "channelPlugs.state.sending",
  done: "channelPlugs.state.done",
  failed: "channelPlugs.state.failed",
  unknown: "channelPlugs.state.unknown",
  ended: "channelPlugs.state.ended",
  stopped: "channelPlugs.state.stopped",
  cancelled: "channelPlugs.state.cancelled",
};

const STATE_COLOR: Record<string, string> = {
  done: "text-st-published",
  failed: "text-st-failed",
  unknown: "text-st-review",
  watching: "text-st-scheduled",
  sending: "text-st-publishing",
};

type Draft = { on: boolean; likes: string; text: string };

/** The dialog: one row per action the platform offers. */
export function ChannelPlugsDialog({ channel, onClose }: { channel: Channel; onClose: () => void }) {
  const support = usePlugSupport();
  const toast = useToast();
  const { provider } = useStore();
  const caps = support?.find((s) => s.provider === channel.provider);
  const platform = caps?.name ?? provider(channel.provider)?.name ?? channel.provider;
  const [rules, setRules] = useState<PlugRule[] | null>(null);
  const [activity, setActivity] = useState<PlugActivity[]>([]);
  const [drafts, setDrafts] = useState<Record<string, Draft>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = async () => {
    const [r, a] = await Promise.all([plugRules(channel.id), plugActivity({ channelId: channel.id, limit: 20 })]);
    setRules(r);
    setActivity(a.filter((x) => x.source === "likes"));
    const d: Record<string, Draft> = {};
    for (const kind of ["repost", "reply"] as const) {
      const rule = r.find((x) => x.plug === kind);
      d[kind] = { on: !!rule?.enabled, likes: String(rule?.likes ?? 10), text: rule?.text ?? "" };
    }
    setDrafts(d);
  };

  useEffect(() => {
    load().catch((e: Error) => setError(errorText(e)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [channel.id]);

  const kinds: PlugKind[] = caps ? ([caps.likeRepost && "repost", caps.likeReply && "reply"].filter(Boolean) as PlugKind[]) : [];

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      for (const kind of kinds) {
        const d = drafts[kind];
        const rule = rules?.find((r) => r.plug === kind);
        if (!d.on && !rule) continue;
        const likes = Number(d.likes);
        if (!d.on && rule) {
          await removePlugRule(rule.id);
          continue;
        }
        await savePlugRule({ channelId: channel.id, plug: kind, likes, text: kind === "reply" ? d.text : null, enabled: true });
      }
      toast(t("channelPlugs.saved"));
      onClose();
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };

  const set = (kind: string, patch: Partial<Draft>) => setDrafts((d) => ({ ...d, [kind]: { ...d[kind], ...patch } }));

  return (
    <Modal label={t("channelOrg.menu.plugs")} onClose={onClose} className="w-[480px]">
      <ModalHeader title={t("channelOrg.menu.plugs")} onClose={onClose} />
      <div className="flex max-h-[70vh] flex-col gap-4 overflow-y-auto px-4 py-4">
        <p className="text-muted">
          {t("channelPlugs.description", { name: channel.name, platform, checks: caps?.maxChecks ?? 3, hours: caps?.checkEveryHours ?? 6 })}
        </p>
        {caps?.readCost && <p className="rounded-[8px] border border-line bg-warn-bg px-3 py-2 text-[12px] text-ink-soft">{t("channelPlugs.readCost", { cost: caps.readCost })}</p>}
        {caps?.likesPermission && (
          <p className="text-[12px] text-muted">
            {t("channelPlugs.likesPermission", { permission: caps.likesPermission.label })}
          </p>
        )}
        {!rules || !support ? (
          <Spinner label={t("common.loading")} />
        ) : kinds.length === 0 ? (
          <p className="text-muted">{t("channelPlugs.notSupported", { platform })}</p>
        ) : (
          kinds.map((kind) => <RuleRow key={kind} kind={kind} draft={drafts[kind]} onChange={(p) => set(kind, p)} />)
        )}
        {error && (
          <p className="text-[12px] text-st-failed" role="alert">
            {error}
          </p>
        )}
        {activity.length > 0 && (
          <section aria-labelledby="plug-recent" className="flex flex-col gap-1.5">
            <h3 id="plug-recent" className="text-[12px] font-medium text-muted">
              {t("channelPlugs.recentPosts")}
            </h3>
            <ul className="flex flex-col divide-y divide-line rounded-[8px] border border-line">
              {activity.slice(0, 8).map((a) => (
                <li key={a.id} className="flex items-center gap-3 px-3 py-2 text-[12px]">
                  <span className="flex-1 truncate">{a.plug === "repost" ? t("channelPlugs.activity.repost") : t("channelPlugs.activity.reply")}</span>
                  <span className="text-muted tabular-nums">
                    {a.likes != null ? t("channelPlugs.activity.likes", { likes: a.likes, count: a.threshold ?? 0 }) : t("channelPlugs.activity.checks", { checks: a.checks, count: a.maxChecks })}
                    {a.state === "watching" && a.nextAt ? t("channelPlugs.activity.next", { when: formatDate(new Date(a.nextAt), "MMM d, HH:mm") }) : ""}
                  </span>
                  <span className={`w-28 text-end font-medium ${STATE_COLOR[a.state] ?? "text-muted"}`} title={a.message ? coreMessage(a.message, a.messageCoded) : undefined}>
                    {STATE_TEXT[a.state] ? t(STATE_TEXT[a.state]) : a.state}
                  </span>
                </li>
              ))}
            </ul>
          </section>
        )}
      </div>
      <div className="flex items-center justify-end gap-2 border-t border-line px-4 py-3">
        <Button variant="ghost" onClick={onClose}>
          {t("common.cancel")}
        </Button>
        <Button variant="primary" onClick={() => void save()} busy={busy} disabled={!rules || kinds.length === 0}>
          {t("common.save")}
        </Button>
      </div>
    </Modal>
  );
}

function RuleRow({ kind, draft, onChange }: { kind: PlugKind; draft: Draft; onChange: (p: Partial<Draft>) => void }) {
  const id = useId();
  if (!draft) return null;
  const label = kind === "repost" ? t("channelPlugs.rule.repost") : t("channelPlugs.rule.reply");
  return (
    <div className="flex flex-col gap-2.5 rounded-[8px] border border-line px-3.5 py-3">
      <label className="flex cursor-pointer items-center gap-2.5">
        <input type="checkbox" checked={draft.on} onChange={(e) => onChange({ on: e.target.checked })} className="accent-[var(--color-ink)]" />
        <span className="font-medium">{label}</span>
      </label>
      {draft.on && (
        <div className="flex flex-col gap-2.5 ps-6">
          <div className="flex items-center gap-2">
            <label htmlFor={`${id}-likes`} className="text-muted">
              {t("channelPlugs.rule.whenItHas")}
            </label>
            <input
              id={`${id}-likes`}
              type="number"
              min={1}
              inputMode="numeric"
              value={draft.likes}
              onChange={(e) => onChange({ likes: e.target.value })}
              className="h-8 w-20 rounded-[6px] border border-line-strong bg-surface px-2 tabular-nums outline-none focus:border-ink"
            />
            <span className="text-muted">{t("channelPlugs.rule.likesOrMore", { count: Number(draft.likes) || 0 })}</span>
          </div>
          {kind === "reply" && (
            <div className="flex flex-col gap-1">
              <label htmlFor={`${id}-text`} className="text-[12px] text-muted">
                {t("channelPlugs.rule.replyWith")}
              </label>
              <textarea
                id={`${id}-text`}
                rows={3}
                value={draft.text}
                onChange={(e) => onChange({ text: e.target.value })}
                placeholder={t("channelPlugs.rule.replyPlaceholder")}
                className="resize-none rounded-[8px] border border-line-strong bg-surface px-2.5 py-2 outline-none focus:border-ink"
              />
            </div>
          )}
        </div>
      )}
    </div>
  );
}
