// Other accounts acting on a post (plugs, 0.16), in the composer. Ported
// from Postiz's internal plugs (x-repost-post-users, linkedin-add-comment,
// linkedin-repost-post-users; delay menu of internal.channels.tsx): after
// a delay, other channels of the same platform repost the post or comment
// on it. Also the state of every action that follows a saved post.

import { useEffect, useId, useState } from "react";
import { coreMessage, errorText, t, type MessageKey } from "../i18n";
import { formatDate } from "../i18n/format";
import { ArrowDown01Icon, RepeatIcon } from "./icons";
import { cancelPlug, postPlugs } from "../lib/plugApi";
import { PLUGS_SETTING, type PlugActivity, type PostPlug } from "../lib/plugTypes";
import { PlatformMark } from "../lib/platforms";
import { useStore } from "../lib/store";
import type { Channel } from "../lib/types";
import { Avatar, Button, Spinner, useToast } from "./ui";
import { usePlugSupport } from "./ChannelPlugs";

/** Postiz's delay choices, in minutes. */
const DELAYS = [0, 60, 120, 180, 480, 720, 900, 1440];
const delayText = (m: number) => (m === 0 ? t("postPlugs.rightAfter") : t("postPlugs.hoursAfter", { count: m / 60 }));

type Settings = Record<string, unknown>;

function readChoices(settings: Settings): PostPlug[] {
  const v = settings[PLUGS_SETTING];
  return Array.isArray(v) ? (v as PostPlug[]) : [];
}

/** The choices for one channel of the post. Shown when the platform has them and another account of it is connected. */
export function PostPlugs({ channel, settings, onChange }: { channel: Channel; settings: Settings; onChange: (v: Settings) => void }) {
  const support = usePlugSupport();
  const { channels } = useStore();
  const caps = support?.find((s) => s.provider === channel.provider);
  const others = (channels ?? []).filter((c) => c.provider === channel.provider && c.id !== channel.id && !c.disabled);
  const choices = readChoices(settings);
  const [open, setOpen] = useState(choices.length > 0);
  const bodyId = useId();
  if (!caps || !(caps.othersRepost || caps.othersComment) || others.length === 0) return null;

  const kinds = [caps.othersRepost && ("repost" as const), caps.othersComment && ("comment" as const)].filter(Boolean) as ("repost" | "comment")[];
  const choiceOf = (kind: "repost" | "comment") => choices.find((c) => c.plug === kind);
  const write = (next: PostPlug[]) => {
    const out = { ...settings };
    const kept = next.filter((c) => c.channelIds.length > 0);
    if (kept.length) out[PLUGS_SETTING] = kept;
    else delete out[PLUGS_SETTING];
    onChange(out);
  };
  const update = (kind: "repost" | "comment", patch: Partial<PostPlug>) => {
    const cur = choiceOf(kind) ?? { plug: kind, channelIds: [], delayMinutes: 0, text: kind === "comment" ? "" : null };
    const next = { ...cur, ...patch };
    write([...choices.filter((c) => c.plug !== kind), next]);
  };
  const toggleAccount = (kind: "repost" | "comment", id: string) => {
    const cur = choiceOf(kind)?.channelIds ?? [];
    update(kind, { channelIds: cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id] });
  };
  const count = choices.reduce((n, c) => n + c.channelIds.length, 0);

  return (
    <section className="rounded-[8px] border border-line">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={bodyId}
        onClick={() => setOpen((o) => !o)}
        className="flex h-10 w-full items-center gap-2 rounded-[8px] px-3.5 text-start hover:bg-subtle"
      >
        <PlatformMark provider={channel.provider} size={14} />
        <span className="font-medium">{t("postPlugs.otherAccounts")}</span>
        <span className="truncate text-muted">{count ? t("postPlugs.chosen", { count }) : t("postPlugs.summary", { channel: channel.name })}</span>
        <span className="flex-1" />
        <ArrowDown01Icon size={15} className={`text-muted transition-transform ${open ? "rotate-180" : ""}`} aria-hidden />
      </button>
      {open && (
        <div id={bodyId} className="flex flex-col gap-4 border-t border-line px-3.5 py-3.5">
          {kinds.map((kind) => {
            const c = choiceOf(kind);
            return (
              <fieldset key={kind} className="flex flex-col gap-2">
                <legend className="mb-1.5 font-medium">{kind === "repost" ? t("postPlugs.repostFrom") : t("postPlugs.commentFrom")}</legend>
                <div className="flex flex-wrap gap-1.5">
                  {others.map((o) => {
                    const on = !!c?.channelIds.includes(o.id);
                    return (
                      <button
                        key={o.id}
                        type="button"
                        aria-pressed={on}
                        onClick={() => toggleAccount(kind, o.id)}
                        className={`flex h-8 items-center gap-1.5 rounded-full border pe-3 ps-1 text-[13px] ${on ? "border-ink bg-selected" : "border-line-strong hover:bg-hover"}`}
                      >
                        <Avatar channel={o} size={22} badge={false} />
                        {o.name}
                      </button>
                    );
                  })}
                </div>
                {c && c.channelIds.length > 0 && (
                  <div className="flex flex-col gap-2">
                    <select
                      aria-label={kind === "repost" ? t("postPlugs.whenRepost") : t("postPlugs.whenComment")}
                      value={c.delayMinutes}
                      onChange={(e) => update(kind, { delayMinutes: Number(e.target.value) })}
                      className="h-9 w-fit rounded-[8px] border border-line-strong bg-surface px-2 text-[13px] outline-none focus:border-ink"
                    >
                      {DELAYS.map((m) => (
                        <option key={m} value={m}>
                          {delayText(m)}
                        </option>
                      ))}
                    </select>
                    {kind === "comment" && (
                      <textarea
                        aria-label={t("postPlugs.comment")}
                        rows={2}
                        value={c.text ?? ""}
                        onChange={(e) => update(kind, { text: e.target.value })}
                        placeholder={t("postPlugs.commentPlaceholder")}
                        className="resize-none rounded-[8px] border border-line-strong bg-surface px-2.5 py-2 outline-none focus:border-ink"
                      />
                    )}
                  </div>
                )}
              </fieldset>
            );
          })}
          <p className="text-[12px] text-muted">{t("postPlugs.onceNote")}</p>
        </div>
      )}
    </section>
  );
}

const LABEL: Record<string, MessageKey> = {
  planned: "postPlugs.state.planned",
  watching: "postPlugs.state.watching",
  waiting: "postPlugs.state.waiting",
  sending: "postPlugs.state.sending",
  done: "common.done",
  failed: "postPlugs.state.failed",
  unknown: "postPlugs.state.unknown",
  ended: "postPlugs.state.ended",
  stopped: "postPlugs.state.stopped",
  cancelled: "postPlugs.state.cancelled",
};
const COLOR: Record<string, string> = {
  done: "text-st-published",
  failed: "text-st-failed",
  unknown: "text-st-review",
  watching: "text-st-scheduled",
  waiting: "text-st-scheduled",
  sending: "text-st-publishing",
};

function describe(a: PlugActivity, who: string) {
  if (a.source === "likes") return a.plug === "repost" ? t("postPlugs.repostAtLikes", { count: a.threshold ?? 0 }) : t("postPlugs.replyAtLikes", { count: a.threshold ?? 0 });
  return a.plug === "repost" ? t("postPlugs.whoReposts", { who }) : t("postPlugs.whoComments", { who });
}

function detail(a: PlugActivity) {
  if (a.message) return coreMessage(a.message, a.messageCoded);
  if (a.source === "likes") {
    const checks = a.likes != null ? t("postPlugs.likesChecks", { count: a.likes, check: a.checks, max: a.maxChecks }) : t("postPlugs.checks", { check: a.checks, max: a.maxChecks });
    return a.nextAt && a.state === "watching" ? t("postPlugs.nextCheck", { checks, when: formatDate(new Date(a.nextAt), "MMM d, HH:mm") }) : checks;
  }
  if (a.nextAt && a.state === "waiting") return t("postPlugs.at", { when: formatDate(new Date(a.nextAt), "MMM d, HH:mm") });
  if (a.state === "planned" && a.delayMinutes != null) return delayText(a.delayMinutes);
  return a.text ?? "";
}

/** What follows a saved post: like rules and other accounts, with their state. */
export function PostPlugsStatus({ postId }: { postId: string }) {
  const { channel, postsVersion } = useStore();
  const toast = useToast();
  const [items, setItems] = useState<PlugActivity[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const load = () =>
    postPlugs(postId)
      .then(setItems)
      .catch((e: Error) => setError(errorText(e)));
  useEffect(() => {
    void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [postId, postsVersion]);

  if (error) return <p className="text-[12px] text-st-failed">{error}</p>;
  if (!items) return <Spinner label={t("postPlugs.loading")} />;
  if (!items.length) return null;
  const cancel = async (id: string) => {
    setBusy(id);
    try {
      await cancelPlug(id);
      toast(t("postPlugs.state.cancelled"));
      await load();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };
  return (
    <section aria-labelledby="post-plugs-h" className="flex flex-col gap-1.5">
      <h3 id="post-plugs-h" className="flex items-center gap-1.5 text-[12px] font-medium text-muted">
        <RepeatIcon size={13} aria-hidden />
        {t("postPlugs.state.planned")}
      </h3>
      <ul className="flex flex-col divide-y divide-line rounded-[8px] border border-line">
        {items.map((a, i) => {
          const who = channel(a.channelId)?.name ?? t("postPlugs.removedAccount");
          return (
            <li key={a.id || `${a.plug}-${a.channelId}-${i}`} className="flex items-center gap-3 px-3 py-2">
              <div className="min-w-0 flex-1">
                <p className="truncate font-medium">{describe(a, who)}</p>
                <p className="truncate text-[12px] text-muted" title={detail(a)}>
                  {detail(a)}
                </p>
              </div>
              {a.resultUrl && (
                <a href={a.resultUrl} target="_blank" rel="noreferrer" className="text-[12px] text-link underline-offset-2 hover:underline">
                  {t("movePost.open")}
                </a>
              )}
              <span className={`text-[12px] font-medium ${COLOR[a.state] ?? "text-muted"}`}>{LABEL[a.state] ? t(LABEL[a.state]) : a.state}</span>
              {a.id && (a.state === "watching" || a.state === "waiting") && (
                <Button size="sm" variant="ghost" busy={busy === a.id} onClick={() => void cancel(a.id)}>
                  {t("common.cancel")}
                </Button>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
