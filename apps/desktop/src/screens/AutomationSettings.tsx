// Settings → Automation (additions 0.11): feeds that become posts,
// webhooks that tell other apps what happened, and the local HTTP API.

import { useEffect, useState, type ReactNode } from "react";
import { format, formatDistanceToNow } from "date-fns";
import { Check, Copy, Pencil, Rss, Trash2, Webhook as WebhookIcon } from "lucide-react";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import { PlatformMark } from "../lib/platforms";
import type { Feed, FeedMode, LocalApiStatus, Webhook, WebhookDelivery, WebhookEvent } from "../lib/types";
import { Button, ErrorNote, IconButton, Spinner, TextField, Toggle, useToast } from "../components/ui";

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
      .catch((e: Error) => live && setError(e.message));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [n, postsVersion]);
  return { items, error, reload: () => setN((x) => x + 1), setError };
}

const ago = (iso: string | null) => (iso ? formatDistanceToNow(new Date(iso), { addSuffix: true }) : null);

function RemoveButton({ label, onRemove }: { label: string; onRemove: () => Promise<void> }) {
  const [confirm, setConfirm] = useState(false);
  if (confirm)
    return (
      <Button size="sm" variant="danger" onClick={() => void onRemove()} onBlur={() => setConfirm(false)} autoFocus>
        Remove
      </Button>
    );
  return (
    <IconButton label={label} onClick={() => setConfirm(true)}>
      <Trash2 size={14} />
    </IconButton>
  );
}

function CopyField({ label, value, mono = true }: { label: string; value: string; mono?: boolean }) {
  const [copied, setCopied] = useState(false);
  return (
    <div>
      <p className="mb-1.5 text-[12px] text-muted">{label}</p>
      <div className="flex items-center gap-2 rounded-[8px] border border-line bg-side py-1 pr-1 pl-3">
        <code className={`min-w-0 flex-1 overflow-x-auto text-[12px] whitespace-pre ${mono ? "font-mono" : ""}`}>{value}</code>
        <IconButton
          label={copied ? "Copied" : `Copy: ${label}`}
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
          {copied ? <Check size={14} /> : <Copy size={14} />}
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
        <p className="text-muted">Connect a channel first (Channels, then Connect).</p>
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
                {on && <Check size={12} aria-hidden />}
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
const Actions = ({ children }: { children: ReactNode }) => <div className="mt-1.5 -ml-2.5 flex flex-wrap items-center gap-0.5">{children}</div>;

// ---------------------------------------------------------------- feeds

const INTERVALS = [15, 30, 60, 180, 360, 720, 1440];
const intervalLabel = (m: number) => (m < 60 ? `${m} minutes` : m === 60 ? "hour" : m === 1440 ? "day" : `${m / 60} hours`);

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
      if (r.notModified) toast("Nothing new: the feed has not changed");
      else if (r.posts.length === 0) toast("Nothing new in the feed");
      else toast(`${r.newItems} new item${r.newItems === 1 ? "" : "s"}: ${r.posts.length} ${f.mode === "draft" ? "draft" : "post"}${r.posts.length === 1 ? "" : "s"} made`);
    } catch (e) {
      setError((e as Error).message);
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
      setError((e as Error).message);
    } finally {
      setBusy(null);
    }
  };

  return (
    <Section
      title="Post from a feed"
      description="Posta reads the RSS or Atom feed of a blog, newsletter or podcast while it is open, and makes a post for each new item. Items already in the feed when you add it are never posted."
      action={
        !form && (
          <Button size="sm" onClick={() => setForm(NEW_FEED)}>
            Add a feed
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
            toast(isNew ? "Feed added. Items already in it won’t be posted; new ones will." : "Feed saved");
          }}
        />
      )}
      {!items && !error ? (
        <Spinner label="Loading feeds" />
      ) : items && items.length === 0 && !form ? (
        <p className="rounded-[8px] border border-line px-4 py-6 text-center text-muted">No feeds yet.</p>
      ) : (
        <ul>
          {(items ?? []).map((f) => (
            <Row key={f.id}>
              <div className="flex items-start gap-3">
                <Rss size={15} className={`mt-0.5 shrink-0 ${f.enabled ? "text-muted" : "text-faint"}`} aria-hidden />
                <div className="min-w-0 flex-1">
                  <p className={`truncate ${f.enabled ? "" : "text-muted"}`}>
                    {f.title || f.url}
                    {!f.enabled && <span className="ml-2 text-[12px] text-muted">Off</span>}
                  </p>
                  <p className="truncate text-[12px] text-muted">{f.url}</p>
                  <p className="mt-0.5 flex flex-wrap items-center gap-x-2 text-[12px] text-muted">
                    <ChannelMarks ids={f.channelIds} />
                    <span>{f.mode === "draft" ? "Drafts" : "Scheduled at the next free slot"}</span>
                    <span>· checked every {intervalLabel(f.intervalMinutes)}</span>
                  </p>
                  <p className="mt-0.5 text-[12px] text-muted">
                    {f.checkedAt ? `Checked ${ago(f.checkedAt)}` : "Not checked yet"}
                    {f.postedCount > 0 && ` · ${f.postedCount} post${f.postedCount === 1 ? "" : "s"} made`}
                  </p>
                  {f.lastError && <p className="mt-1 text-[12px] text-st-failed">{f.lastError}</p>}
                  {f.note && <p className="mt-1 text-[12px] text-st-review">{f.note}</p>}
                  <Actions>
                    <Button size="sm" variant="ghost" busy={busy === f.id} disabled={!f.enabled} onClick={() => void check(f)}>
                      Check now
                    </Button>
                    <Button size="sm" variant="ghost" disabled={busy === f.id} onClick={() => void toggle(f)}>
                      {f.enabled ? "Turn off" : "Turn on"}
                    </Button>
                    <IconButton
                      label={`Edit ${f.title || "feed"}`}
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
                      <Pencil size={14} />
                    </IconButton>
                    <RemoveButton
                      label={`Remove ${f.title || "feed"}`}
                      onRemove={async () => {
                        try {
                          await api.removeFeed(f.id);
                          reload();
                          toast("Feed removed. Posts it made stay.");
                        } catch (e) {
                          setError((e as Error).message);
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
      setError((e as Error).message);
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
        label="Feed address"
        value={f.url}
        onChange={(v) => set("url", v)}
        placeholder="https://example.com/feed.xml"
        autoFocus
        invalid={!!error}
        hint="Most blogs have one: try the site’s address followed by /feed or /rss."
      />
      <ChannelChoice label="Post to" value={f.channelIds} onChange={(v) => set("channelIds", v)} />
      <label className="flex flex-col gap-1.5">
        <span className="text-[13px] font-medium">Text of each post</span>
        <textarea value={f.template} onChange={(e) => set("template", e.target.value)} rows={3} className="rounded-[8px] border border-line-strong bg-surface px-3 py-2 outline-none focus:border-ink" />
        <span className="text-[12px] text-muted">
          <code className="font-mono">{"{title}"}</code>, <code className="font-mono">{"{link}"}</code> and <code className="font-mono">{"{summary}"}</code> are replaced with the item’s title, address
          and summary.
        </span>
      </label>
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-1.5 text-[13px] font-medium">New items</legend>
        {(
          [
            ["draft", "Save as drafts", "Nothing goes out until you schedule it."],
            ["nextSlot", "Schedule them", "At the channels’ next free time slot. Posts that don’t pass the platform’s checks are saved as drafts."],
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
        <span className="font-medium">Check every</span>
        <select
          value={f.intervalMinutes}
          onChange={(e) => set("intervalMinutes", Number(e.target.value))}
          className="h-8 rounded-[6px] border border-line-strong bg-surface px-2 outline-none focus:border-ink"
        >
          {intervals.map((m) => (
            <option key={m} value={m}>
              {intervalLabel(m)}
            </option>
          ))}
        </select>
      </label>
      <p className="text-[12px] text-muted">At most 5 posts are made per check, so a feed that suddenly lists many new items doesn’t flood your channels. Feeds are read only while Posta is open.</p>
      {error && <ErrorNote message={error} />}
      <div className="flex items-center gap-2">
        <Button type="submit" variant="primary" busy={busy} disabled={!ready}>
          {f.id ? "Save" : "Add feed"}
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
        {!f.id && <p className="ml-1 text-[12px] text-muted">Posta reads the feed once now to check it.</p>}
      </div>
    </form>
  );
}

// ---------------------------------------------------------------- webhooks

const EVENTS: { id: WebhookEvent; label: string }[] = [
  { id: "post.published", label: "A post is published" },
  { id: "post.failed", label: "A post fails" },
  { id: "post.needs_attention", label: "A post needs your attention" },
];
const eventShort: Record<string, string> = {
  "post.published": "published",
  "post.failed": "failed",
  "post.needs_attention": "needs attention",
  test: "test",
};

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
      <span className="w-[92px] shrink-0 text-muted tabular-nums">{format(new Date(d.createdAt), "d MMM HH:mm")}</span>
      <span className="w-[104px] shrink-0">{eventShort[d.event] ?? d.event}</span>
      <span className="min-w-0 flex-1 text-muted">
        {ok ? "Delivered" : d.outcome === "failed" ? "Failed" : "Sending"}
        {d.statusCode ? ` (${d.statusCode})` : ""}
        {d.attempts > 1 ? ` after ${d.attempts} tries` : ""}
        {d.message ? `. ${d.message}` : ""}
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
      setError((e as Error).message);
    }
  };
  const test = async (h: Webhook) => {
    setBusy(h.id);
    try {
      const d = await api.testWebhook(h.id);
      reload();
      if (open === h.id) setLog(await api.webhookDeliveries(h.id));
      if (d.outcome === "delivered") toast(`Test delivered${d.statusCode ? ` (${d.statusCode})` : ""}`);
      else toast(`Not delivered${d.statusCode ? ` (${d.statusCode})` : ""}. The reason is under the webhook.`);
    } catch (e) {
      setError((e as Error).message);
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
      setError((e as Error).message);
    } finally {
      setBusy(null);
    }
  };

  return (
    <Section
      title="Tell other apps (webhooks)"
      description="Posta sends a short message to a web address you choose when a post is published, fails or needs your attention. Use it with Zapier, Make, n8n, Slack or your own server. If the address doesn’t answer, Posta tries again a few times; publishing is never held up."
      action={
        !form && (
          <Button size="sm" onClick={() => setForm(NEW_HOOK)}>
            Add a webhook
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
            toast(isNew ? "Webhook added. Use Send test to try it." : "Webhook saved");
          }}
        />
      )}
      {!items && !error ? (
        <Spinner label="Loading webhooks" />
      ) : items && items.length === 0 && !form ? (
        <p className="rounded-[8px] border border-line px-4 py-6 text-center text-muted">No webhooks yet.</p>
      ) : (
        <ul>
          {(items ?? []).map((h) => (
            <li key={h.id} className="border-b border-line py-3 last:border-b-0">
              <div className="flex items-start gap-3">
                <WebhookIcon size={15} className={`mt-0.5 shrink-0 ${h.enabled ? "text-muted" : "text-faint"}`} aria-hidden />
                <div className="min-w-0 flex-1">
                  <p className={`truncate ${h.enabled ? "" : "text-muted"}`}>
                    {h.name}
                    {!h.enabled && <span className="ml-2 text-[12px] text-muted">Off</span>}
                  </p>
                  <p className="truncate text-[12px] text-muted">{h.url}</p>
                  <p className="mt-0.5 flex flex-wrap items-center gap-x-2 text-[12px] text-muted">
                    <span>When a post is {h.events.map((e) => eventShort[e]).join(", ")}</span>
                    <span>· {h.channelIds.length ? <ChannelMarks ids={h.channelIds} /> : "all channels"}</span>
                    {h.hasSecret && <span>· signed</span>}
                  </p>
                  {h.lastDelivery && (
                    <p className={`mt-0.5 text-[12px] ${h.lastDelivery.outcome === "failed" ? "text-st-failed" : "text-muted"}`}>
                      Last {h.lastDelivery.outcome === "delivered" ? "delivered" : h.lastDelivery.outcome === "failed" ? "failed" : "sending"} {ago(h.lastDelivery.createdAt)}
                      {h.lastDelivery.outcome === "failed" && h.lastDelivery.message ? `: ${h.lastDelivery.message}` : ""}
                    </p>
                  )}
                  <Actions>
                    <Button size="sm" variant="ghost" busy={busy === h.id} onClick={() => void test(h)}>
                      Send test
                    </Button>
                    <Button size="sm" variant="ghost" aria-expanded={open === h.id} onClick={() => void showLog(h.id)}>
                      History
                    </Button>
                    <Button size="sm" variant="ghost" disabled={busy === h.id} onClick={() => void toggle(h)}>
                      {h.enabled ? "Turn off" : "Turn on"}
                    </Button>
                    <IconButton
                      label={`Edit ${h.name}`}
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
                      <Pencil size={14} />
                    </IconButton>
                    <RemoveButton
                      label={`Remove ${h.name}`}
                      onRemove={async () => {
                        try {
                          await api.removeWebhook(h.id);
                          reload();
                          toast("Webhook removed");
                        } catch (e) {
                          setError((e as Error).message);
                        }
                      }}
                    />
                  </Actions>
                </div>
              </div>
              {open === h.id && (
                <div className="mt-2 ml-7 rounded-[8px] bg-side px-3 py-2">
                  {!log ? (
                    <Spinner label="Loading history" />
                  ) : log.length === 0 ? (
                    <p className="py-1 text-[12px] text-muted">Nothing sent yet.</p>
                  ) : (
                    <ul>
                      {log.map((d) => (
                        <DeliveryLine key={d.id} d={d} />
                      ))}
                    </ul>
                  )}
                  <p className="mt-1 text-[12px] text-faint">The last 20 deliveries.</p>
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
      setError((e as Error).message);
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
        label="Address"
        value={f.url}
        onChange={(v) => set("url", v)}
        placeholder="https://hooks.zapier.com/hooks/catch/…"
        autoFocus
        invalid={!!error}
        hint="Posta sends a POST request with JSON to this address."
      />
      <TextField label="Name (optional)" value={f.name} onChange={(v) => set("name", v)} placeholder="Zapier" />
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-1.5 text-[13px] font-medium">Send when</legend>
        {EVENTS.map((ev) => (
          <label key={ev.id} className="flex cursor-pointer items-center gap-2">
            <input
              type="checkbox"
              className="accent-ink"
              checked={f.events.includes(ev.id)}
              onChange={() => set("events", f.events.includes(ev.id) ? f.events.filter((x) => x !== ev.id) : [...f.events, ev.id])}
            />
            {ev.label}
          </label>
        ))}
      </fieldset>
      <div className="flex flex-col gap-2">
        <label className="flex cursor-pointer items-center gap-2">
          <input type="checkbox" className="accent-ink" checked={allChannels} onChange={() => setAllChannels(!allChannels)} />
          Posts on every channel
        </label>
        {!allChannels && <ChannelChoice label="Only posts on" value={f.channelIds} onChange={(v) => set("channelIds", v)} />}
      </div>
      <div className="flex flex-col gap-2">
        <div className="flex items-end gap-2">
          <div className="flex-1">
            <TextField
              label="Signing secret (optional)"
              kind="password"
              value={f.secret}
              onChange={(v) => {
                set("secret", v);
                set("removeSecret", false);
                setMade(null);
              }}
              placeholder={f.hasSecret && !f.removeSecret ? "Saved. Type a new one to replace it" : "16 characters or more"}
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
            Make one
          </Button>
        </div>
        {made && made === f.secret && <CopyField label="Copy it into the receiving app before you save" value={made} />}
        <p className="text-[12px] text-muted">
          With a secret, each request carries an <code className="font-mono">X-Posta-Signature</code> header so the receiver can check the message came from Posta. The secret is kept in your keychain
          and isn’t shown again after you save.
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
            Stop signing (remove the saved secret)
          </label>
        )}
      </div>
      {error && <ErrorNote message={error} />}
      <div className="flex items-center gap-2">
        <Button type="submit" variant="primary" busy={busy} disabled={!ready}>
          {f.id ? "Save" : "Add webhook"}
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          Cancel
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
      .catch((e: Error) => setError(e.message));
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
      if (kind === "port") toast(`Port changed to ${r.status.port}`);
    } catch (e) {
      setError((e as Error).message);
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
      setError((e as Error).message);
    } finally {
      setBusy(null);
    }
  };

  const portNumber = Number(port);
  const portChanged = !!status && port.trim() !== "" && portNumber !== status.port;
  const address = status?.address ?? `http://127.0.0.1:${status?.port ?? 8765}`;

  return (
    <Section
      title="Local API"
      description="Lets scripts and programs on this computer read and schedule posts through a small web API, with an access key. It listens on this computer only (127.0.0.1); web pages and other computers can’t reach it. Off unless you turn it on."
    >
      {!status && !error ? (
        <Spinner />
      ) : !status ? (
        <ErrorNote message={error ?? ""} />
      ) : (
        <div className="flex flex-col gap-4">
          <Toggle
            label="Turn on the local API"
            description={status.enabled ? (status.running ? `Listening at ${status.address}` : "On, but not listening.") : "Off."}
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
              <TextField label="Port" value={port} onChange={(v) => setPort(v.replace(/[^0-9]/g, "").slice(0, 5))} />
            </div>
            <Button type="submit" busy={busy === "port"} disabled={!portChanged}>
              Change port
            </Button>
          </form>
          {token && (
            <div className="flex flex-col gap-2 rounded-[8px] border border-line-strong bg-warn-bg p-3">
              <p className="text-[12px] text-ink">Copy this access key now. Posta keeps it in your keychain and won’t show it again.</p>
              <CopyField label="Access key" value={token} />
            </div>
          )}
          {status.hasToken && (
            <div className="flex flex-wrap items-center gap-2">
              <Button variant={confirmKey ? "danger" : "secondary"} busy={busy === "key"} onBlur={() => setConfirmKey(false)} onClick={() => void newKey()}>
                {confirmKey ? "Make a new key: the old one stops working" : "Make a new access key"}
              </Button>
              {!token && <p className="text-[12px] text-muted">Lost the key? Make a new one.</p>}
            </div>
          )}
          {status.enabled && <CopyField label="Try it in a terminal" value={`curl -H "Authorization: Bearer ${token ?? "<access key>"}" ${address}/v1/channels`} />}
          <p className="text-[12px] text-muted">
            The same rules as the assistant tools apply: posting right away, a time less than a minute away and deleting a scheduled post need <code className="font-mono">"confirm": true</code>. Every
            endpoint is described in <span className="whitespace-nowrap">docs/HTTP-API.md</span> in Posta’s source.
          </p>
        </div>
      )}
    </Section>
  );
}
