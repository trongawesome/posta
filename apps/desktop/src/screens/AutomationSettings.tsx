// Settings → Automation (additions 0.11): feeds that become posts,
// webhooks that tell other apps what happened, and the local HTTP API.

import { useEffect, useState, type ReactNode } from "react";
import { Copy01Icon, Delete02Icon, PencilEdit02Icon, RssIcon, Tick02Icon, WebhookIcon } from "../components/icons";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import { PlatformMark } from "../lib/platforms";
import type { Feed, FeedMode, LocalApiStatus, Webhook, WebhookDelivery, WebhookEvent } from "../lib/types";
import { Button, ErrorNote, IconButton, Spinner, TextField, Toggle, useToast } from "../components/ui";
import { coreMessage, errorText, t, tr } from "../i18n";
import { formatDate, relativeTime } from "../i18n/format";

export function Automation() {
  return (
    <>
      <Feeds />
      <Webhooks />
      <LocalApi />
    </>
  );
}

// ---------------------------------------------------------------- shared bits

function Section({ title, description, action, children }: { title: string; description?: ReactNode; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="border-b border-line pb-8 not-first:pt-8 last:border-b-0">
      <div className="flex items-start gap-4">
        <div className="flex-1">
          <h2 className="font-medium">{title}</h2>
          {description && <p className="mt-1 text-muted">{description}</p>}
        </div>
        {action}
      </div>
      <div className="mt-4">{children}</div>
    </section>
  );
}

/** Loads a list, and again after any change (postsVersion moves then). */
function useList<T>(load: () => Promise<T[]>) {
  const { postsVersion } = useStore();
  const [items, setItems] = useState<T[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [n, setN] = useState(0);
  useEffect(() => {
    let live = true;
    load()
      .then((x) => {
        if (!live) return;
        setItems(x);
        setError(null);
      })
      .catch((e: Error) => live && setError(errorText(e)));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [n, postsVersion]);
  return { items, error, reload: () => setN((x) => x + 1), setError };
}

const ago = (iso: string | null) => (iso ? relativeTime(new Date(iso)) : null);

function RemoveButton({ label, onRemove }: { label: string; onRemove: () => Promise<void> }) {
  const [confirm, setConfirm] = useState(false);
  if (confirm)
    return (
      <Button size="sm" variant="danger" onClick={() => void onRemove()} onBlur={() => setConfirm(false)} autoFocus>
        {t("common.remove")}
      </Button>
    );
  return (
    <IconButton label={label} onClick={() => setConfirm(true)}>
      <Delete02Icon size={14} />
    </IconButton>
  );
}

function CopyField({ label, value, mono = true }: { label: string; value: string; mono?: boolean }) {
  const [copied, setCopied] = useState(false);
  return (
    <div>
      <p className="mb-1.5 text-[12px] text-muted">{label}</p>
      <div className="flex items-center gap-2 rounded-[8px] border border-line bg-side py-1 pe-1 ps-3">
        <code className={`min-w-0 flex-1 overflow-x-auto text-[12px] whitespace-pre ${mono ? "font-mono" : ""}`}>{value}</code>
        <IconButton
          label={copied ? t("common.copied") : t("settings.copyLabel", { label })}
          onClick={async () => {
            try {
              await navigator.clipboard.writeText(value);
              setCopied(true);
              setTimeout(() => setCopied(false), 1500);
            } catch {
              /* clipboard not available */
            }
          }}
        >
          {copied ? <Tick02Icon size={14} /> : <Copy01Icon size={14} />}
        </IconButton>
      </div>
    </div>
  );
}

/** Checkbox chips for channels. */
function ChannelChoice({ value, onChange, label, hint }: { value: string[]; onChange: (v: string[]) => void; label: string; hint?: string }) {
  const { channels } = useStore();
  const list = (channels ?? []).filter((c) => !c.disabled || value.includes(c.id));
  return (
    <fieldset className="flex flex-col gap-1.5">
      <legend className="mb-1.5 text-[13px] font-medium">{label}</legend>
      {list.length === 0 ? (
        <p className="text-muted">{t("automation.connectFirst")}</p>
      ) : (
        <div className="flex flex-wrap gap-1.5">
          {list.map((c) => {
            const on = value.includes(c.id);
            return (
              <label
                key={c.id}
                className={`flex h-7 cursor-pointer items-center gap-1.5 rounded-full border px-2.5 text-[12px] transition-colors has-focus-visible:ring-2 has-focus-visible:ring-ink/20 ${on ? "border-ink bg-hover font-medium" : "border-line-strong bg-surface text-muted hover:bg-hover hover:text-ink"}`}
              >
                <input type="checkbox" className="sr-only" checked={on} onChange={() => onChange(on ? value.filter((x) => x !== c.id) : [...value, c.id])} />
                {on && <Tick02Icon size={12} aria-hidden />}
                <PlatformMark provider={c.provider} size={12} />
                {c.name}
              </label>
            );
          })}
        </div>
      )}
      {hint && <p className="text-[12px] text-muted">{hint}</p>}
    </fieldset>
  );
}

function ChannelMarks({ ids }: { ids: string[] }) {
  const { channel } = useStore();
  return (
    <span className="inline-flex items-center gap-1">
      {ids.map((id) => {
        const c = channel(id);
        return c ? <PlatformMark key={id} provider={c.provider} size={12} /> : null;
      })}
    </span>
  );
}

const Row = ({ children }: { children: ReactNode }) => <li className="border-b border-line py-3 last:border-b-0">{children}</li>;

/** Small actions under a row's text. */
const Actions = ({ children }: { children: ReactNode }) => <div className="mt-1.5 -ms-2.5 flex flex-wrap items-center gap-0.5">{children}</div>;

// ---------------------------------------------------------------- feeds

const INTERVALS = [15, 30, 60, 180, 360, 720, 1440];
const intervalLabel = (m: number) =>
  m < 60 ? t("automation.interval.minutes", { count: m }) : m === 60 ? t("automation.interval.hour") : m === 1440 ? t("automation.interval.day") : t("automation.interval.hours", { count: m / 60 });

interface FeedForm {
  id: string | null;
  url: string;
  channelIds: string[];
  template: string;
  mode: FeedMode;
  intervalMinutes: number;
  enabled: boolean;
}

const NEW_FEED: FeedForm = {
  id: null,
  url: "",
  channelIds: [],
  template: "{title}\n\n{link}",
  mode: "draft",
  intervalMinutes: 60,
  enabled: true,
};

function Feeds() {
  const toast = useToast();
  const { postsChanged } = useStore();
  const { items, error, reload, setError } = useList(api.feeds);
  const [form, setForm] = useState<FeedForm | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const check = async (f: Feed) => {
    setBusy(f.id);
    try {
      const r = await api.checkFeed(f.id);
      postsChanged();
      reload();
      if (r.notModified) toast(t("automation.feed.notModified"));
      else if (r.posts.length === 0) toast(t("automation.feed.nothingNew"));
      else
        toast(
          t("automation.feed.checkResult", {
            items: t("automation.feed.newItems", { count: r.newItems }),
            made: f.mode === "draft" ? t("automation.feed.draftsMade", { count: r.posts.length }) : t("automation.feed.postsMade", { count: r.posts.length }),
          }),
        );
    } catch (e) {
      setError(errorText(e));
      reload();
    } finally {
      setBusy(null);
    }
  };
  const toggle = async (f: Feed) => {
    setBusy(f.id);
    try {
      await api.saveFeed({ ...f, enabled: !f.enabled });
      reload();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Section
      title={t("automation.feed.title")}
      description={t("automation.feed.description")}
      action={
        !form && (
          <Button size="sm" onClick={() => setForm(NEW_FEED)}>
            {t("automation.feed.add")}
          </Button>
        )
      }
    >
      {error && (
        <div className="mb-3">
          <ErrorNote message={error} />
        </div>
      )}
      {form && (
        <FeedEditor
          initial={form}
          onCancel={() => setForm(null)}
          onSaved={(_f, isNew) => {
            setForm(null);
            reload();
            toast(isNew ? t("automation.feed.addedToast") : t("automation.feed.savedToast"));
          }}
        />
      )}
      {!items && !error ? (
        <Spinner label={t("automation.feed.loading")} />
      ) : items && items.length === 0 && !form ? (
        <p className="rounded-[8px] border border-line px-4 py-6 text-center text-muted">{t("automation.feed.none")}</p>
      ) : (
        <ul>
          {(items ?? []).map((f) => (
            <Row key={f.id}>
              <div className="flex items-start gap-3">
                <RssIcon size={15} className={`mt-0.5 shrink-0 ${f.enabled ? "text-muted" : "text-faint"}`} aria-hidden />
                <div className="min-w-0 flex-1">
                  <p className={`truncate ${f.enabled ? "" : "text-muted"}`}>
                    {f.title || f.url}
                    {!f.enabled && <span className="ms-2 text-[12px] text-muted">{t("common.off")}</span>}
                  </p>
                  <p className="truncate text-[12px] text-muted">{f.url}</p>
                  <p className="mt-0.5 flex flex-wrap items-center gap-x-2 text-[12px] text-muted">
                    <ChannelMarks ids={f.channelIds} />
                    <span>{f.mode === "draft" ? t("automation.feed.modeDrafts") : t("automation.feed.modeNextSlot")}</span>
                    <span>· {t("automation.feed.checkedEvery", { interval: intervalLabel(f.intervalMinutes) })}</span>
                  </p>
                  <p className="mt-0.5 text-[12px] text-muted">
                    {f.checkedAt ? t("automation.feed.checkedAgo", { when: ago(f.checkedAt) ?? "" }) : t("automation.feed.notChecked")}
                    {f.postedCount > 0 && ` · ${t("automation.feed.postsMade", { count: f.postedCount })}`}
                  </p>
                  {f.lastError && <p className="mt-1 text-[12px] text-st-failed">{coreMessage(f.lastError, f.lastErrorCoded)}</p>}
                  {f.note && <p className="mt-1 text-[12px] text-st-review">{coreMessage(f.note, f.noteCoded)}</p>}
                  <Actions>
                    <Button size="sm" variant="ghost" busy={busy === f.id} disabled={!f.enabled} onClick={() => void check(f)}>
                      {t("automation.feed.checkNow")}
                    </Button>
                    <Button size="sm" variant="ghost" disabled={busy === f.id} onClick={() => void toggle(f)}>
                      {f.enabled ? t("automation.turnOff") : t("automation.turnOn")}
                    </Button>
                    <IconButton
                      label={f.title ? t("automation.feed.editNamed", { name: f.title }) : t("automation.feed.edit")}
                      onClick={() =>
                        setForm({
                          id: f.id,
                          url: f.url,
                          channelIds: f.channelIds,
                          template: f.template,
                          mode: f.mode,
                          intervalMinutes: f.intervalMinutes,
                          enabled: f.enabled,
                        })
                      }
                    >
                      <PencilEdit02Icon size={14} />
                    </IconButton>
                    <RemoveButton
                      label={f.title ? t("automation.feed.removeNamed", { name: f.title }) : t("automation.feed.remove")}
                      onRemove={async () => {
                        try {
                          await api.removeFeed(f.id);
                          reload();
                          toast(t("automation.feed.removedToast"));
                        } catch (e) {
                          setError(errorText(e));
                        }
                      }}
                    />
                  </Actions>
                </div>
              </div>
            </Row>
          ))}
        </ul>
      )}
    </Section>
  );
}

function FeedEditor({ initial, onCancel, onSaved }: { initial: FeedForm; onCancel: () => void; onSaved: (f: Feed, isNew: boolean) => void }) {
  const [f, setF] = useState(initial);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const set = <K extends keyof FeedForm>(k: K, v: FeedForm[K]) => {
    setF((x) => ({ ...x, [k]: v }));
    setError(null);
  };
  const intervals = INTERVALS.includes(f.intervalMinutes) ? INTERVALS : [...INTERVALS, f.intervalMinutes].sort((a, b) => a - b);
  const save = async () => {
    setBusy(true);
    try {
      const saved = await api.saveFeed({
        id: f.id,
        url: f.url.trim(),
        channelIds: f.channelIds,
        template: f.template,
        mode: f.mode,
        intervalMinutes: f.intervalMinutes,
        enabled: f.enabled,
      });
      onSaved(saved, !f.id);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const ready = !!f.url.trim() && f.channelIds.length > 0;
  return (
    <form
      className="mb-4 flex flex-col gap-4 rounded-[10px] border border-line p-4"
      onSubmit={(e) => {
        e.preventDefault();
        if (ready) void save();
      }}
    >
      <TextField
        label={t("automation.feed.address")}
        value={f.url}
        onChange={(v) => set("url", v)}
        placeholder="https://example.com/feed.xml" // i18n-ignore: an example address
        autoFocus
        invalid={!!error}
        hint={t("automation.feed.addressHint")}
      />
      <ChannelChoice label={t("automation.feed.postTo")} value={f.channelIds} onChange={(v) => set("channelIds", v)} />
      <label className="flex flex-col gap-1.5">
        <span className="text-[13px] font-medium">{t("automation.feed.textOfPost")}</span>
        <textarea value={f.template} onChange={(e) => set("template", e.target.value)} rows={3} className="rounded-[8px] border border-line-strong bg-surface px-3 py-2 outline-none focus:border-ink" />
        <span className="text-[12px] text-muted">
          {tr("automation.feed.templateHelp", { title: mono("{title}"), link: mono("{link}"), summary: mono("{summary}") })}
        </span>
      </label>
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-1.5 text-[13px] font-medium">{t("automation.feed.newItemsLegend")}</legend>
        {(
          [
            ["draft", t("automation.feed.saveAsDrafts"), t("automation.feed.saveAsDraftsHelp")],
            ["nextSlot", t("automation.feed.scheduleThem"), t("automation.feed.scheduleThemHelp")],
          ] as const
        ).map(([mode, label, help]) => (
          <label key={mode} className="flex cursor-pointer items-start gap-2">
            <input type="radio" name="feed-mode" className="mt-1 accent-ink" checked={f.mode === mode} onChange={() => set("mode", mode)} />
            <span>
              {label}
              <span className="block text-[12px] text-muted">{help}</span>
            </span>
          </label>
        ))}
      </fieldset>
      <label className="flex items-center gap-2">
        <span className="font-medium">{t("automation.feed.checkEvery")}</span>
        <select
          value={f.intervalMinutes}
          onChange={(e) => set("intervalMinutes", Number(e.target.value))}
          className="h-8 rounded-[8px] border border-line-strong bg-surface px-2 outline-none focus:border-ink"
        >
          {intervals.map((m) => (
            <option key={m} value={m}>
              {intervalLabel(m)}
            </option>
          ))}
        </select>
      </label>
      <p className="text-[12px] text-muted">{t("automation.feed.atMostFive")}</p>
      {error && <ErrorNote message={error} />}
      <div className="flex items-center gap-2">
        <Button type="submit" variant="primary" busy={busy} disabled={!ready}>
          {f.id ? t("common.save") : t("automation.feed.addButton")}
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          {t("common.cancel")}
        </Button>
        {!f.id && <p className="ms-1 text-[12px] text-muted">{t("automation.feed.readsOnce")}</p>}
      </div>
    </form>
  );
}

// ---------------------------------------------------------------- webhooks

const EVENTS: WebhookEvent[] = ["post.published", "post.failed", "post.needs_attention"];
const eventLabel = (e: WebhookEvent): string =>
  e === "post.published" ? t("automation.event.published") : e === "post.failed" ? t("automation.event.failed") : t("automation.event.needsAttention");
/** An event in a few words ("published"); an unknown one as the core names it. */
const eventShort = (e: string): string =>
  e === "post.published"
    ? t("automation.event.short.published")
    : e === "post.failed"
      ? t("automation.event.short.failed")
      : e === "post.needs_attention"
        ? t("automation.event.short.needsAttention")
        : e === "test"
          ? t("automation.event.short.test")
          : e;

/** Example text in a code font. */
const mono = (s: string) => <code className="font-mono">{s}</code>;

interface HookForm {
  id: string | null;
  name: string;
  url: string;
  events: WebhookEvent[];
  channelIds: string[];
  enabled: boolean;
  hasSecret: boolean;
  /** "" with removeSecret: remove; "" otherwise: keep. */
  secret: string;
  removeSecret: boolean;
}

const NEW_HOOK: HookForm = {
  id: null,
  name: "",
  url: "",
  events: ["post.published", "post.failed", "post.needs_attention"],
  channelIds: [],
  enabled: true,
  hasSecret: false,
  secret: "",
  removeSecret: false,
};

const newSecret = () => Array.from(crypto.getRandomValues(new Uint8Array(24)), (b) => b.toString(16).padStart(2, "0")).join("");

function DeliveryLine({ d }: { d: WebhookDelivery }) {
  const ok = d.outcome === "delivered";
  return (
    <li className="flex items-baseline gap-2 py-1 text-[12px]">
      <span className={`h-1.5 w-1.5 shrink-0 translate-y-[-1px] rounded-full ${ok ? "bg-st-published" : d.outcome === "failed" ? "bg-st-failed" : "bg-st-publishing"}`} aria-hidden />
      <span className="w-[92px] shrink-0 text-muted tabular-nums">{formatDate(new Date(d.createdAt), "d MMM HH:mm")}</span>
      <span className="w-[104px] shrink-0">{eventShort(d.event)}</span>
      <span className="min-w-0 flex-1 text-muted">
        {ok ? t("automation.delivery.delivered") : d.outcome === "failed" ? t("automation.delivery.failed") : t("automation.delivery.sending")}
        {d.statusCode ? ` (${d.statusCode})` : ""}
        {d.attempts > 1 ? ` ${t("automation.delivery.afterTries", { count: d.attempts })}` : ""}
        {d.message ? `. ${coreMessage(d.message, d.messageCoded)}` : ""}
      </span>
    </li>
  );
}

function Webhooks() {
  const toast = useToast();
  const { items, error, reload, setError } = useList(api.webhooks);
  const [form, setForm] = useState<HookForm | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const [log, setLog] = useState<WebhookDelivery[] | null>(null);

  const showLog = async (id: string) => {
    if (open === id) return setOpen(null);
    setOpen(id);
    setLog(null);
    try {
      setLog(await api.webhookDeliveries(id));
    } catch (e) {
      setError(errorText(e));
    }
  };
  const test = async (h: Webhook) => {
    setBusy(h.id);
    try {
      const d = await api.testWebhook(h.id);
      reload();
      if (open === h.id) setLog(await api.webhookDeliveries(h.id));
      if (d.outcome === "delivered") toast(d.statusCode ? t("automation.webhook.testDeliveredStatus", { status: String(d.statusCode) }) : t("automation.webhook.testDelivered"));
      else toast(d.statusCode ? t("automation.webhook.notDeliveredStatus", { status: String(d.statusCode) }) : t("automation.webhook.notDelivered"));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };
  const toggle = async (h: Webhook) => {
    setBusy(h.id);
    try {
      await api.saveWebhook({
        id: h.id,
        name: h.name,
        url: h.url,
        events: h.events,
        channelIds: h.channelIds,
        enabled: !h.enabled,
      });
      reload();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Section
      title={t("automation.webhook.title")}
      description={t("automation.webhook.description")}
      action={
        !form && (
          <Button size="sm" onClick={() => setForm(NEW_HOOK)}>
            {t("automation.webhook.add")}
          </Button>
        )
      }
    >
      {error && (
        <div className="mb-3">
          <ErrorNote message={error} />
        </div>
      )}
      {form && (
        <HookEditor
          initial={form}
          onCancel={() => setForm(null)}
          onSaved={(isNew) => {
            setForm(null);
            reload();
            toast(isNew ? t("automation.webhook.addedToast") : t("automation.webhook.savedToast"));
          }}
        />
      )}
      {!items && !error ? (
        <Spinner label={t("automation.webhook.loading")} />
      ) : items && items.length === 0 && !form ? (
        <p className="rounded-[8px] border border-line px-4 py-6 text-center text-muted">{t("automation.webhook.none")}</p>
      ) : (
        <ul>
          {(items ?? []).map((h) => (
            <li key={h.id} className="border-b border-line py-3 last:border-b-0">
              <div className="flex items-start gap-3">
                <WebhookIcon size={15} className={`mt-0.5 shrink-0 ${h.enabled ? "text-muted" : "text-faint"}`} aria-hidden />
                <div className="min-w-0 flex-1">
                  <p className={`truncate ${h.enabled ? "" : "text-muted"}`}>
                    {h.name}
                    {!h.enabled && <span className="ms-2 text-[12px] text-muted">{t("common.off")}</span>}
                  </p>
                  <p className="truncate text-[12px] text-muted">{h.url}</p>
                  <p className="mt-0.5 flex flex-wrap items-center gap-x-2 text-[12px] text-muted">
                    <span>{t("automation.webhook.whenPost", { events: h.events.map((e) => eventShort(e)).join(", ") })}</span>
                    <span>· {h.channelIds.length ? <ChannelMarks ids={h.channelIds} /> : t("automation.webhook.allChannels")}</span>
                    {h.hasSecret && <span>· {t("automation.webhook.signed")}</span>}
                  </p>
                  {h.lastDelivery && (
                    <p className={`mt-0.5 text-[12px] ${h.lastDelivery.outcome === "failed" ? "text-st-failed" : "text-muted"}`}>
                      {t(
                        h.lastDelivery.outcome === "delivered"
                          ? "automation.webhook.lastDelivered"
                          : h.lastDelivery.outcome === "failed"
                            ? "automation.webhook.lastFailed"
                            : "automation.webhook.lastSending",
                        { when: ago(h.lastDelivery.createdAt) ?? "" },
                      )}
                      {h.lastDelivery.outcome === "failed" && h.lastDelivery.message ? `: ${coreMessage(h.lastDelivery.message, h.lastDelivery.messageCoded)}` : ""}
                    </p>
                  )}
                  <Actions>
                    <Button size="sm" variant="ghost" busy={busy === h.id} onClick={() => void test(h)}>
                      {t("automation.webhook.sendTest")}
                    </Button>
                    <Button size="sm" variant="ghost" aria-expanded={open === h.id} onClick={() => void showLog(h.id)}>
                      {t("automation.webhook.history")}
                    </Button>
                    <Button size="sm" variant="ghost" disabled={busy === h.id} onClick={() => void toggle(h)}>
                      {h.enabled ? t("automation.turnOff") : t("automation.turnOn")}
                    </Button>
                    <IconButton
                      label={t("automation.webhook.editNamed", { name: h.name })}
                      onClick={() =>
                        setForm({
                          id: h.id,
                          name: h.name,
                          url: h.url,
                          events: h.events,
                          channelIds: h.channelIds,
                          enabled: h.enabled,
                          hasSecret: h.hasSecret,
                          secret: "",
                          removeSecret: false,
                        })
                      }
                    >
                      <PencilEdit02Icon size={14} />
                    </IconButton>
                    <RemoveButton
                      label={t("automation.webhook.removeNamed", { name: h.name })}
                      onRemove={async () => {
                        try {
                          await api.removeWebhook(h.id);
                          reload();
                          toast(t("automation.webhook.removedToast"));
                        } catch (e) {
                          setError(errorText(e));
                        }
                      }}
                    />
                  </Actions>
                </div>
              </div>
              {open === h.id && (
                <div className="mt-2 ms-7 rounded-[8px] bg-side px-3 py-2">
                  {!log ? (
                    <Spinner label={t("automation.webhook.loadingHistory")} />
                  ) : log.length === 0 ? (
                    <p className="py-1 text-[12px] text-muted">{t("automation.webhook.nothingSent")}</p>
                  ) : (
                    <ul>
                      {log.map((d) => (
                        <DeliveryLine key={d.id} d={d} />
                      ))}
                    </ul>
                  )}
                  <p className="mt-1 text-[12px] text-faint">{t("automation.webhook.last20")}</p>
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
    </Section>
  );
}

function HookEditor({ initial, onCancel, onSaved }: { initial: HookForm; onCancel: () => void; onSaved: (isNew: boolean) => void }) {
  const [f, setF] = useState(initial);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [allChannels, setAllChannels] = useState(initial.channelIds.length === 0);
  const [made, setMade] = useState<string | null>(null);
  const set = <K extends keyof HookForm>(k: K, v: HookForm[K]) => {
    setF((x) => ({ ...x, [k]: v }));
    setError(null);
  };
  const save = async () => {
    setBusy(true);
    try {
      const secret = f.removeSecret ? "" : f.secret.trim() ? f.secret.trim() : undefined;
      await api.saveWebhook({
        id: f.id,
        name: f.name.trim(),
        url: f.url.trim(),
        events: f.events,
        channelIds: allChannels ? [] : f.channelIds,
        enabled: f.enabled,
        secret,
      });
      onSaved(!f.id);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const ready = !!f.url.trim() && f.events.length > 0 && (allChannels || f.channelIds.length > 0);
  return (
    <form
      className="mb-4 flex flex-col gap-4 rounded-[10px] border border-line p-4"
      onSubmit={(e) => {
        e.preventDefault();
        if (ready) void save();
      }}
    >
      <TextField
        label={t("automation.webhook.address")}
        value={f.url}
        onChange={(v) => set("url", v)}
        placeholder="https://hooks.zapier.com/hooks/catch/…" // i18n-ignore: an example address
        autoFocus
        invalid={!!error}
        hint={t("automation.webhook.addressHint")}
      />
      <TextField
        label={t("automation.webhook.name")}
        value={f.name}
        onChange={(v) => set("name", v)}
        placeholder="Zapier" // i18n-ignore: a product name as the example
      />
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-1.5 text-[13px] font-medium">{t("automation.webhook.sendWhen")}</legend>
        {EVENTS.map((ev) => (
          <label key={ev} className="flex cursor-pointer items-center gap-2">
            <input
              type="checkbox"
              className="accent-ink"
              checked={f.events.includes(ev)}
              onChange={() => set("events", f.events.includes(ev) ? f.events.filter((x) => x !== ev) : [...f.events, ev])}
            />
            {eventLabel(ev)}
          </label>
        ))}
      </fieldset>
      <div className="flex flex-col gap-2">
        <label className="flex cursor-pointer items-center gap-2">
          <input type="checkbox" className="accent-ink" checked={allChannels} onChange={() => setAllChannels(!allChannels)} />
          {t("automation.webhook.everyChannel")}
        </label>
        {!allChannels && <ChannelChoice label={t("automation.webhook.onlyPostsOn")} value={f.channelIds} onChange={(v) => set("channelIds", v)} />}
      </div>
      <div className="flex flex-col gap-2">
        <div className="flex items-end gap-2">
          <div className="flex-1">
            <TextField
              label={t("automation.webhook.secret")}
              kind="password"
              value={f.secret}
              onChange={(v) => {
                set("secret", v);
                set("removeSecret", false);
                setMade(null);
              }}
              placeholder={f.hasSecret && !f.removeSecret ? t("automation.webhook.secretSaved") : t("automation.webhook.secretLength")}
            />
          </div>
          <Button
            onClick={() => {
              const s = newSecret();
              setMade(s);
              set("secret", s);
              set("removeSecret", false);
            }}
          >
            {t("automation.webhook.makeSecret")}
          </Button>
        </div>
        {made && made === f.secret && <CopyField label={t("automation.webhook.copySecret")} value={made} />}
        <p className="text-[12px] text-muted">
          {tr("automation.webhook.secretHelp", { header: mono("X-Posta-Signature") })}
        </p>
        {f.hasSecret && (
          <label className="flex cursor-pointer items-center gap-2 text-[12px]">
            <input
              type="checkbox"
              className="accent-ink"
              checked={f.removeSecret}
              onChange={() =>
                setF((x) => ({
                  ...x,
                  removeSecret: !x.removeSecret,
                  secret: "",
                }))
              }
            />
            {t("automation.webhook.stopSigning")}
          </label>
        )}
      </div>
      {error && <ErrorNote message={error} />}
      <div className="flex items-center gap-2">
        <Button type="submit" variant="primary" busy={busy} disabled={!ready}>
          {f.id ? t("common.save") : t("automation.webhook.addButton")}
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          {t("common.cancel")}
        </Button>
      </div>
    </form>
  );
}

// ---------------------------------------------------------------- local API

function LocalApi() {
  const toast = useToast();
  const [status, setStatus] = useState<LocalApiStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [port, setPort] = useState("");
  const [busy, setBusy] = useState<"toggle" | "port" | "key" | null>(null);
  const [token, setToken] = useState<string | null>(null);
  const [confirmKey, setConfirmKey] = useState(false);

  useEffect(() => {
    api
      .localApiStatus()
      .then((s) => {
        setStatus(s);
        setPort(String(s.port));
      })
      .catch((e: Error) => setError(errorText(e)));
  }, []);

  const apply = async (kind: "toggle" | "port", enabled: boolean, p?: number) => {
    setBusy(kind);
    setError(null);
    try {
      const r = await api.setLocalApi(enabled, p);
      setStatus(r.status);
      setPort(String(r.status.port));
      if (r.token) setToken(r.token);
      if (!enabled) setToken(null);
      if (kind === "port") toast(t("automation.api.portChanged", { port: String(r.status.port) }));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };
  const newKey = async () => {
    if (!confirmKey) return setConfirmKey(true);
    setBusy("key");
    setError(null);
    try {
      setToken(await api.regenerateLocalApiToken());
      setStatus((s) => (s ? { ...s, hasToken: true } : s));
      setConfirmKey(false);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const portNumber = Number(port);
  const portChanged = !!status && port.trim() !== "" && portNumber !== status.port;
  const address = status?.address ?? `http://127.0.0.1:${status?.port ?? 8765}`;

  return (
    <Section
      title={t("automation.api.title")}
      description={t("automation.api.description")}
    >
      {!status && !error ? (
        <Spinner />
      ) : !status ? (
        <ErrorNote message={error ?? ""} />
      ) : (
        <div className="flex flex-col gap-4">
          <Toggle
            label={t("automation.api.turnOn")}
            description={status.enabled ? (status.running ? t("automation.api.listening", { address: status.address ?? "" }) : t("automation.api.onNotListening")) : t("automation.api.off")}
            checked={status.enabled}
            disabled={busy !== null}
            onChange={(v) => void apply("toggle", v)}
          />
          {status.enabled && status.error && <ErrorNote message={status.error} />}
          {error && <ErrorNote message={error} />}
          <form
            className="flex items-end gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              if (portChanged) void apply("port", status.enabled, portNumber);
            }}
          >
            <div className="w-[140px]">
              <TextField label={t("automation.api.port")} value={port} onChange={(v) => setPort(v.replace(/[^0-9]/g, "").slice(0, 5))} />
            </div>
            <Button type="submit" busy={busy === "port"} disabled={!portChanged}>
              {t("automation.api.changePort")}
            </Button>
          </form>
          {token && (
            <div className="flex flex-col gap-2 rounded-[8px] border border-line-strong bg-warn-bg p-3">
              <p className="text-[12px] text-ink">{t("automation.api.copyKeyNow")}</p>
              <CopyField label={t("automation.api.accessKey")} value={token} />
            </div>
          )}
          {status.hasToken && (
            <div className="flex flex-wrap items-center gap-2">
              <Button variant={confirmKey ? "danger" : "secondary"} busy={busy === "key"} onBlur={() => setConfirmKey(false)} onClick={() => void newKey()}>
                {confirmKey ? t("automation.api.newKeyConfirm") : t("automation.api.newKey")}
              </Button>
              {!token && <p className="text-[12px] text-muted">{t("automation.api.lostKey")}</p>}
            </div>
          )}
          {status.enabled && <CopyField label={t("automation.api.tryIt")} value={`curl -H "Authorization: Bearer ${token ?? t("automation.api.accessKeyPlaceholder")}" ${address}/v1/channels`} />}
          <p className="text-[12px] text-muted">
            {tr("automation.api.rules", {
              confirm: mono('"confirm": true'), // i18n-ignore: JSON to send
              file: <span className="whitespace-nowrap">{"docs/HTTP-API.md"}</span>,
            })}
          </p>
        </div>
      )}
    </Section>
  );
}
