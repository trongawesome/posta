import { useState } from "react";
import { format } from "date-fns";
import { Check, ChevronRight, ExternalLink } from "lucide-react";
import * as api from "../lib/api";
import { navigate, routeHref, useStore } from "../lib/store";
import type { Channel, ProviderInfo } from "../lib/types";
import { PlatformMark, platformMeta, setupSteps } from "../lib/platforms";
import { Avatar, Button, EmptyState, ErrorNote, PageHeader, Spinner, TextField, useToast } from "../components/ui";

// ---------------------------------------------------------------- list

export function Channels() {
  const { channels, providers, loadError, reloadChannels } = useStore();

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <PageHeader title="Channels" description="The accounts Posta posts to. Keys stay on this computer." />
      <div className="scroll-quiet min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex max-w-[760px] flex-col gap-10 px-6 py-8">
          {loadError && <ErrorNote message={`Couldn’t load channels. ${loadError}`} onRetry={reloadChannels} />}

          <section aria-labelledby="connected-h">
            <h2 id="connected-h" className="mb-3 font-medium">
              Connected
            </h2>
            {!channels ? (
              <Spinner />
            ) : channels.length === 0 ? (
              <div className="rounded-[8px] border border-line">
                <EmptyState title="No channels yet" body="Pick a platform below to connect your first account." />
              </div>
            ) : (
              <ul className="divide-y divide-line rounded-[8px] border border-line">
                {channels.map((c) => (
                  <ChannelRow key={c.id} channel={c} />
                ))}
              </ul>
            )}
          </section>

          <section aria-labelledby="add-h">
            <h2 id="add-h" className="mb-1 font-medium">
              Add a channel
            </h2>
            <p className="mb-3 text-muted">Use your own keys from each platform. Posta walks you through getting them.</p>
            {providers ? <PlatformList providers={providers} /> : <Spinner />}
          </section>
        </div>
      </div>
    </div>
  );
}

function ChannelRow({ channel }: { channel: Channel }) {
  const { provider, reloadChannels, postsChanged } = useStore();
  const toast = useToast();
  const [confirm, setConfirm] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const info = provider(channel.provider);

  const remove = async () => {
    if (!confirm) return setConfirm(true);
    setBusy(true);
    try {
      await api.removeChannel(channel.id);
      toast(`${channel.name} removed`);
      await reloadChannels();
      postsChanged();
    } catch (e) {
      setError((e as Error).message);
      setBusy(false);
    }
  };

  return (
    <li className="flex items-center gap-3 px-4 py-3">
      <Avatar channel={channel} size={32} />
      <div className="min-w-0 flex-1">
        <p className="truncate font-medium">{channel.name}</p>
        <p className="truncate text-muted">
          {info?.name ?? channel.provider}
          {channel.username && ` · ${channel.username}`} · Added {format(new Date(channel.createdAt), "d MMM yyyy")}
        </p>
        {error && <p className="text-st-failed">{error}</p>}
      </div>
      {channel.needsReconnect ? (
        <span className="flex items-center gap-1.5 text-[12px] text-st-review">
          <span className="h-[7px] w-[7px] rounded-full bg-st-review" aria-hidden />
          Needs reconnecting
        </span>
      ) : (
        <span className="flex items-center gap-1.5 text-[12px] text-muted">
          <span className="h-[7px] w-[7px] rounded-full bg-st-published" aria-hidden />
          Connected
        </span>
      )}
      <Button size="sm" variant={confirm ? "danger" : "ghost"} busy={busy} onClick={remove} onBlur={() => setConfirm(false)}>
        {confirm ? "Remove and delete its posts" : "Remove"}
      </Button>
    </li>
  );
}

export function PlatformList({ providers }: { providers: ProviderInfo[] }) {
  return (
    <ul className="grid grid-cols-2 gap-2">
      {providers.map((p) => (
        <li key={p.id}>
          <a
            href={routeHref({ name: "channel-setup", provider: p.id })}
            className="flex h-full items-center gap-3 rounded-[8px] border border-line px-3.5 py-3 transition-colors hover:border-line-strong hover:bg-[#fcfcfb]"
          >
            <PlatformMark provider={p.id} size={28} />
            <span className="min-w-0 flex-1">
              <span className="block font-medium">{p.name}</span>
              <span className="block truncate text-[12px] text-muted">
                {p.authKind === "fields" ? "About 2 minutes" : "Needs a developer app"}
              </span>
            </span>
            <ChevronRight size={16} className="text-faint" aria-hidden />
          </a>
        </li>
      ))}
    </ul>
  );
}

// ---------------------------------------------------------------- guided setup

export function ChannelSetup({ providerId }: { providerId: string }) {
  const { provider, providers, reloadChannels } = useStore();
  const toast = useToast();
  const info = provider(providerId);
  const [values, setValues] = useState<Record<string, string>>({});
  const [focused, setFocused] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [connected, setConnected] = useState<Channel | null>(null);

  if (!providers) {
    return (
      <div className="flex flex-1 items-center justify-center">
        <Spinner />
      </div>
    );
  }
  if (!info) {
    return (
      <div className="flex flex-1 flex-col">
        <PageHeader title="Platform not found" />
        <EmptyState title="Posta doesn’t know this platform" body="Go back to Channels and pick one from the list." action={<Button onClick={() => navigate({ name: "channels" })}>Back to Channels</Button>} />
      </div>
    );
  }

  const meta = platformMeta(info.id);
  const steps = setupSteps(info);
  const missing = info.fields.filter((f) => !values[f.key]?.trim());

  const connect = async () => {
    setBusy(true);
    setError(null);
    try {
      const fields = Object.fromEntries(info.fields.map((f) => [f.key, (values[f.key] ?? "").trim()]));
      const ch = await api.addChannel(info.id, fields);
      setConnected(ch);
      toast(`1 ${info.name} account added`);
      await reloadChannels();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <header className="flex h-14 shrink-0 items-center gap-2 border-b border-line px-6">
        <nav aria-label="Breadcrumb" className="flex items-center gap-2 text-[15px]">
          <a href={routeHref({ name: "channels" })} className="text-muted hover:text-ink">
            Channels
          </a>
          <ChevronRight size={14} className="text-faint" aria-hidden />
          <h1 className="flex items-center gap-2 font-medium">
            <PlatformMark provider={info.id} size={18} />
            Connect {info.name}
          </h1>
        </nav>
      </header>

      <div className="scroll-quiet min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto grid max-w-[980px] grid-cols-[minmax(0,1fr)_400px] gap-10 px-6 py-8">
          {/* Steps */}
          <section aria-labelledby="steps-h">
            <h2 id="steps-h" className="font-medium">
              How to get your keys
            </h2>
            {meta.needs && <p className="mt-1 text-muted">You need: {meta.needs}</p>}
            {meta.portal && (
              <a
                href={meta.portal.url}
                target="_blank"
                rel="noreferrer"
                className="mt-3 inline-flex h-8 items-center gap-1.5 rounded-[6px] border border-line-strong px-3 font-medium hover:bg-hover"
              >
                Open {meta.portal.label}
                <ExternalLink size={13} aria-hidden />
              </a>
            )}
            <ol className="mt-6 flex flex-col">
              {steps.map((s, i) => {
                const active = !!s.fieldKey && focused === s.fieldKey;
                const done = !!s.fieldKey && !!values[s.fieldKey]?.trim();
                return (
                  <li key={i} className="relative flex gap-3 pb-5 last:pb-0">
                    {i < steps.length - 1 && <span className="absolute top-7 bottom-1 left-[11px] w-px bg-line" aria-hidden />}
                    <span
                      className={`relative flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-[12px] font-medium transition-colors ${
                        done ? "bg-ink text-white" : active ? "border border-ink bg-white text-ink" : "border border-line-strong bg-white text-muted"
                      }`}
                      aria-hidden
                    >
                      {done ? <Check size={12} /> : i + 1}
                    </span>
                    <p className={`pt-0.5 transition-colors ${active ? "text-ink" : "text-[#3d3d3b]"}`}>{s.text}</p>
                  </li>
                );
              })}
            </ol>
          </section>

          {/* Fields */}
          <section aria-labelledby="fields-h" className="self-start">
            <div className="rounded-[8px] border border-line">
              {connected ? (
                <div className="flex flex-col items-center gap-3 px-6 py-10 text-center" role="status">
                  <span className="flex h-10 w-10 items-center justify-center rounded-full bg-[#e7f5ee] text-st-published">
                    <Check size={20} aria-hidden />
                  </span>
                  <div>
                    <p className="font-medium">{info.name} is connected</p>
                    <p className="mt-0.5 text-muted">
                      Posting as {connected.name}
                      {connected.username ? ` (${connected.username})` : ""}.
                    </p>
                  </div>
                  <div className="mt-2 flex gap-2">
                    <Button variant="primary" onClick={() => navigate({ name: "calendar" })}>
                      Go to calendar
                    </Button>
                    <Button onClick={() => navigate({ name: "channels" })}>Add another</Button>
                  </div>
                </div>
              ) : (
                <form
                  className="flex flex-col gap-4 p-5"
                  onSubmit={(e) => {
                    e.preventDefault();
                    if (!missing.length) void connect();
                  }}
                >
                  <h2 id="fields-h" className="font-medium">
                    Paste your details
                  </h2>
                  {info.fields.map((f, i) => (
                    <div key={f.key} onFocus={() => setFocused(f.key)} onBlur={() => setFocused(null)}>
                      <TextField
                        label={f.label}
                        kind={f.kind}
                        value={values[f.key] ?? ""}
                        onChange={(v) => {
                          setValues((x) => ({ ...x, [f.key]: v }));
                          setError(null);
                        }}
                        autoFocus={i === 0}
                        invalid={!!error}
                      />
                    </div>
                  ))}
                  {error && <ErrorNote message={error} />}
                  <div className="flex items-center gap-3 pt-1">
                    <Button type="submit" variant="primary" busy={busy} disabled={missing.length > 0}>
                      {busy ? (info.authKind === "oauth" ? "Waiting for approval" : "Testing") : info.authKind === "oauth" ? `Connect ${info.name}` : "Test connection"}
                    </Button>
                    <p className="text-[12px] text-muted">
                      {missing.length ? `${missing.length} of ${info.fields.length} still to fill in` : info.authKind === "oauth" ? "Opens your browser to approve" : "Saved only if the test passes"}
                    </p>
                  </div>
                </form>
              )}
            </div>
            <p className="mt-3 px-1 text-[12px] text-muted">Your keys are stored on this computer and only sent to {info.name}.</p>
          </section>
        </div>
      </div>
    </div>
  );
}
