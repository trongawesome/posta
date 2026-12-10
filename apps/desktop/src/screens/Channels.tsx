import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { format } from "date-fns";
import { Check, ChevronRight, Copy, ExternalLink, Info, KeyRound, Loader2, Lock } from "lucide-react";
import * as api from "../lib/api";
import { navigate, routeHref, useStore } from "../lib/store";
import type { Channel, PickableAccount, ProviderInfo, SignInSession } from "../lib/types";
import { PlatformMark, oauthSteps, platformMeta, setupSteps } from "../lib/platforms";
import { Avatar, Button, EmptyState, ErrorNote, IconButton, PageHeader, Spinner, TextField, useToast } from "../components/ui";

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
  const [busy, setBusy] = useState<"remove" | "toggle" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const info = provider(channel.provider);

  const remove = async () => {
    if (!confirm) return setConfirm(true);
    setBusy("remove");
    try {
      await api.removeChannel(channel.id);
      toast(`${channel.name} removed`);
      await reloadChannels();
      postsChanged();
    } catch (e) {
      setError((e as Error).message);
      setBusy(null);
    }
  };

  const toggle = async () => {
    setBusy("toggle");
    setError(null);
    try {
      await api.setChannelDisabled(channel.id, !channel.disabled);
      toast(channel.disabled ? `${channel.name} turned on` : `${channel.name} turned off`);
      await reloadChannels();
      postsChanged();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(null);
    }
  };

  return (
    <li className="flex items-center gap-3 px-4 py-3">
      <span className={channel.disabled ? "opacity-50 grayscale" : ""}>
        <Avatar channel={channel} size={32} />
      </span>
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
      ) : channel.disabled ? (
        <span className="flex items-center gap-1.5 text-[12px] text-muted">
          <span className="h-[7px] w-[7px] rounded-full bg-st-draft" aria-hidden />
          Turned off
        </span>
      ) : (
        <span className="flex items-center gap-1.5 text-[12px] text-muted">
          <span className="h-[7px] w-[7px] rounded-full bg-st-published" aria-hidden />
          Connected
        </span>
      )}
      <div className="flex items-center gap-1">
        {channel.needsReconnect && (
          <Button size="sm" variant="primary" onClick={() => navigate({ name: "channel-setup", provider: channel.provider, reconnect: channel.id })}>
            Reconnect
          </Button>
        )}
        <Button size="sm" variant="ghost" busy={busy === "toggle"} onClick={toggle} title={channel.disabled ? "Send this channel’s posts again" : "Pause this channel. Its posts wait until you turn it back on."}>
          {channel.disabled ? "Turn on" : "Turn off"}
        </Button>
        <Button size="sm" variant={confirm ? "danger" : "ghost"} busy={busy === "remove"} onClick={remove} onBlur={() => setConfirm(false)}>
          {confirm ? "Remove and delete its posts" : "Remove"}
        </Button>
      </div>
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
            <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-[8px] border border-line bg-white">
              <PlatformMark provider={p.id} size={20} />
            </span>
            <span className="min-w-0 flex-1">
              <span className="block font-medium">{p.name}</span>
              <span className="block truncate text-[12px] text-muted">{platformMeta(p.id).effort || (p.authKind === "fields" ? "About 2 minutes" : "Needs a developer app")}</span>
            </span>
            <ChevronRight size={16} className="text-faint" aria-hidden />
          </a>
        </li>
      ))}
    </ul>
  );
}

// ---------------------------------------------------------------- guided setup

export function ChannelSetup({ providerId, reconnect }: { providerId: string; reconnect?: string }) {
  const { provider, providers, channel } = useStore();
  const info = provider(providerId);
  const reconnecting = reconnect ? channel(reconnect) : undefined;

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
        <EmptyState
          title="Posta doesn’t know this platform"
          body="Go back to Channels and pick one from the list."
          action={<Button onClick={() => navigate({ name: "channels" })}>Back to Channels</Button>}
        />
      </div>
    );
  }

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
            {reconnecting ? `Reconnect ${reconnecting.name}` : `Connect ${info.name}`}
          </h1>
        </nav>
      </header>
      <div className="scroll-quiet min-h-0 flex-1 overflow-y-auto">
        {info.authKind === "oauth" ? <OAuthSetup info={info} reconnecting={reconnecting} /> : <FieldsSetup info={info} reconnecting={reconnecting} />}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- paste-a-token platforms

function FieldsSetup({ info, reconnecting }: { info: ProviderInfo; reconnecting?: Channel }) {
  const { reloadChannels } = useStore();
  const toast = useToast();
  const [values, setValues] = useState<Record<string, string>>({});
  const [focused, setFocused] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [connected, setConnected] = useState<Channel | null>(null);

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
      toast(reconnecting ? `${ch.name} reconnected` : `1 ${info.name} account added`);
      await reloadChannels();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="mx-auto grid max-w-[980px] grid-cols-[minmax(0,1fr)_400px] gap-10 px-6 py-8">
      <section aria-labelledby="steps-h">
        <h2 id="steps-h" className="font-medium">
          How to get your keys
        </h2>
        {meta.needs && <p className="mt-1 text-muted">You need: {meta.needs}</p>}
        {reconnecting && <p className="mt-1 text-muted">Paste fresh details for {reconnecting.username ?? reconnecting.name}. Its scheduled posts stay as they are.</p>}
        <PortalLink meta={meta} />
        <Steps
          items={steps.map((s) => ({
            text: s.text,
            active: !!s.fieldKey && focused === s.fieldKey,
            done: !!s.fieldKey && !!values[s.fieldKey]?.trim(),
          }))}
        />
      </section>

      <section aria-labelledby="fields-h" className="self-start">
        <div className="rounded-[8px] border border-line">
          {connected ? (
            <Connected info={info} channel={connected} reconnected={!!reconnecting} />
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
                  {busy ? "Testing" : "Test connection"}
                </Button>
                <p className="text-[12px] text-muted">{missing.length ? `${missing.length} of ${info.fields.length} still to fill in` : "Saved only if the test passes"}</p>
              </div>
            </form>
          )}
        </div>
        <p className="mt-3 px-1 text-[12px] text-muted">Your keys are stored on this computer and only sent to {info.name}.</p>
      </section>
    </div>
  );
}

// ---------------------------------------------------------------- OAuth platforms

type Stage = { name: "keys" } | { name: "waiting"; session: SignInSession } | { name: "choose"; session: SignInSession; accounts: PickableAccount[] } | { name: "done"; channel: Channel };

function OAuthSetup({ info, reconnecting }: { info: ProviderInfo; reconnecting?: Channel }) {
  const { reloadChannels } = useStore();
  const toast = useToast();
  const meta = platformMeta(info.id);
  const [values, setValues] = useState<Record<string, string>>({});
  const [redirect, setRedirect] = useState<string | null>(null);
  const [redirectError, setRedirectError] = useState<string | null>(null);
  const [stage, setStage] = useState<Stage>({ name: "keys" });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const sessionRef = useRef<string | null>(null);

  useEffect(() => {
    api
      .oauthRedirectUri(info.id)
      .then(setRedirect)
      .catch((e: Error) => setRedirectError(e.message));
  }, [info.id]);

  // Leaving the screen ends a sign-in that is still waiting.
  useEffect(
    () => () => {
      if (sessionRef.current) void api.cancelSignIn(sessionRef.current).catch(() => {});
    },
    [],
  );

  const missing = info.fields.filter((f) => !values[f.key]?.trim());
  const steps = oauthSteps(info);

  const finish = async (channel: Channel) => {
    sessionRef.current = null;
    setStage({ name: "done", channel });
    toast(reconnecting ? `${channel.name} reconnected` : `1 ${info.name} account added`);
    await reloadChannels();
  };

  const handleResult = async (session: SignInSession, r: Awaited<ReturnType<typeof api.waitForSignIn>>) => {
    if (r.kind === "connected") await finish(r.channel);
    else setStage({ name: "choose", session, accounts: r.accounts });
  };

  const start = async () => {
    setBusy(true);
    setError(null);
    try {
      const fields = Object.fromEntries(info.fields.map((f) => [f.key, (values[f.key] ?? "").trim()]));
      const session = await api.startSignIn(info.id, fields, reconnecting?.id);
      sessionRef.current = session.id;
      setStage({ name: "waiting", session });
      api
        .waitForSignIn(session.id)
        .then((r) => {
          if (sessionRef.current === session.id) void handleResult(session, r);
        })
        .catch((e: Error) => {
          if (sessionRef.current !== session.id) return;
          sessionRef.current = null;
          setStage({ name: "keys" });
          setError(e.message);
        });
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const cancel = async () => {
    const id = sessionRef.current;
    sessionRef.current = null;
    setStage({ name: "keys" });
    if (id) await api.cancelSignIn(id).catch(() => {});
  };

  return (
    <div className="mx-auto flex max-w-[980px] flex-col gap-8 px-6 py-8">
      {!reconnecting && <ConnectPaths info={info} />}

      <div className="grid grid-cols-[minmax(0,1fr)_400px] gap-10">
        <section aria-labelledby="steps-h">
          <h2 id="steps-h" className="font-medium">
            {reconnecting ? `Sign in to ${info.name} again` : "Set up your own app"}
          </h2>
          {meta.needs && <p className="mt-1 text-muted">You need: {meta.needs}</p>}
          {reconnecting && <p className="mt-1 text-muted">{info.name} asked Posta to sign in again. Use the same app keys as before. Scheduled posts stay as they are.</p>}
          <PortalLink meta={meta} />
          <Steps
            items={steps.map((s, i) => ({
              text: s.redirect ? s.text.split("{redirect}")[0].replace(/[:\s]+$/, ":") : s.text,
              extra: s.redirect ? <RedirectBox value={redirect} error={redirectError} /> : null,
              after: s.redirect ? s.text.split("{redirect}")[1]?.replace(/^\.\s*/, "") : undefined,
              done: stage.name === "done" || (i === steps.length - 1 ? false : stage.name !== "keys"),
              active: (stage.name === "waiting" || stage.name === "choose") && i === steps.length - 1,
            }))}
          />
          {meta.limits && meta.limits.length > 0 && (
            <aside aria-labelledby="limits-h" className="mt-7 rounded-[8px] border border-line bg-side px-4 py-3.5">
              <h3 id="limits-h" className="flex items-center gap-1.5 font-medium">
                <Info size={14} className="text-muted" aria-hidden />
                Good to know with your own app
              </h3>
              <ul className="mt-2 flex list-disc flex-col gap-1.5 pl-5 text-[#3d3d3b] marker:text-faint">
                {meta.limits.map((l) => (
                  <li key={l}>{l}</li>
                ))}
              </ul>
            </aside>
          )}
        </section>

        <section aria-labelledby="signin-h" className="self-start">
          <div className="rounded-[8px] border border-line">
            {stage.name === "done" ? (
              <Connected info={info} channel={stage.channel} reconnected={!!reconnecting} />
            ) : stage.name === "waiting" ? (
              <Waiting info={info} session={stage.session} onCancel={cancel} onResult={(r) => void handleResult(stage.session, r)} />
            ) : stage.name === "choose" ? (
              <ChooseAccount info={info} session={stage.session} accounts={stage.accounts} onDone={finish} onCancel={cancel} />
            ) : (
              <form
                className="flex flex-col gap-4 p-5"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (!missing.length) void start();
                }}
              >
                <h2 id="signin-h" className="font-medium">
                  Paste your app’s keys
                </h2>
                {info.fields.map((f, i) => (
                  <TextField
                    key={f.key}
                    label={f.label}
                    kind={f.kind}
                    hint={f.hint}
                    value={values[f.key] ?? ""}
                    onChange={(v) => {
                      setValues((x) => ({ ...x, [f.key]: v }));
                      setError(null);
                    }}
                    autoFocus={i === 0}
                    invalid={!!error}
                  />
                ))}
                {error && <ErrorNote message={error} />}
                <div className="flex flex-col gap-2 pt-1">
                  <Button type="submit" variant="primary" busy={busy} disabled={missing.length > 0} className="w-full">
                    <PlatformGlyphOnDark provider={info.id} />
                    Sign in with {info.name}
                  </Button>
                  <p className="text-center text-[12px] text-muted">
                    {missing.length ? `${missing.length} of ${info.fields.length} still to fill in` : "Opens your browser so you can approve Posta"}
                  </p>
                </div>
              </form>
            )}
          </div>
          <p className="mt-3 flex items-start gap-1.5 px-1 text-[12px] text-muted">
            <Lock size={12} className="mt-0.5 shrink-0" aria-hidden />
            Your keys and sign-in stay on this computer and are only sent to {info.name}.
          </p>
        </section>
      </div>
    </div>
  );
}

function PlatformGlyphOnDark({ provider }: { provider: string }) {
  return (
    <span className="flex h-4 w-4 items-center justify-center rounded-full bg-white" aria-hidden>
      <PlatformMark provider={provider} size={12} />
    </span>
  );
}

/** "Use my own keys (free)" next to "Connect with Posta (paid, coming soon)". */
function ConnectPaths({ info }: { info: ProviderInfo }) {
  const meta = platformMeta(info.id);
  return (
    <fieldset>
      <legend className="sr-only">How to connect {info.name}</legend>
      <div className="grid grid-cols-2 gap-3">
        <label className="flex cursor-default items-start gap-3 rounded-[8px] border border-ink bg-white px-4 py-3.5">
          <input type="radio" name="connect-path" defaultChecked className="mt-1 accent-ink" />
          <span>
            <span className="flex items-center gap-2 font-medium">
              <KeyRound size={14} aria-hidden />
              Use my own keys
              <span className="rounded-full bg-hover px-1.5 py-px text-[11px] font-medium text-muted">Free</span>
            </span>
            <span className="mt-0.5 block text-muted">You make your own developer app{meta.portal ? ` at ${meta.portal.label}` : ""} and sign in through it. Takes about 15 minutes, once.</span>
          </span>
        </label>
        <label className="flex items-start gap-3 rounded-[8px] border border-line bg-side px-4 py-3.5 text-muted" aria-disabled="true">
          <input type="radio" name="connect-path" disabled className="mt-1" aria-describedby="paid-why" />
          <span>
            <span className="flex items-center gap-2 font-medium">
              Connect with Posta
              <span className="rounded-full border border-line-strong px-1.5 py-px text-[11px] font-medium">Paid · coming soon</span>
            </span>
            <span id="paid-why" className="mt-0.5 block">
              One click through Posta’s reviewed app, so posts can be public. Not available yet.
            </span>
          </span>
        </label>
      </div>
    </fieldset>
  );
}

function PortalLink({ meta }: { meta: ReturnType<typeof platformMeta> }) {
  if (!meta.portal) return null;
  return (
    <a
      href={meta.portal.url}
      target="_blank"
      rel="noreferrer"
      className="mt-3 inline-flex h-8 items-center gap-1.5 rounded-[6px] border border-line-strong px-3 font-medium hover:bg-hover"
    >
      Open {meta.portal.label}
      <ExternalLink size={13} aria-hidden />
    </a>
  );
}

function Steps({ items }: { items: { text: string; extra?: ReactNode; after?: string; active?: boolean; done?: boolean }[] }) {
  return (
    <ol className="mt-6 flex flex-col">
      {items.map((s, i) => (
        <li key={i} className="relative flex gap-3 pb-5 last:pb-0">
          {i < items.length - 1 && <span className="absolute top-7 bottom-1 left-[11px] w-px bg-line" aria-hidden />}
          <span
            className={`relative flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-[12px] font-medium transition-colors ${
              s.done ? "bg-ink text-white" : s.active ? "border border-ink bg-white text-ink" : "border border-line-strong bg-white text-muted"
            }`}
            aria-hidden
          >
            {s.done ? <Check size={12} /> : i + 1}
          </span>
          <div className="min-w-0 flex-1 pt-0.5">
            <p className={`transition-colors ${s.active ? "text-ink" : "text-[#3d3d3b]"}`}>{s.text}</p>
            {s.extra}
            {s.after && <p className="mt-2 text-[#3d3d3b]">{s.after}</p>}
          </div>
        </li>
      ))}
    </ol>
  );
}

function RedirectBox({ value, error }: { value: string | null; error: string | null }) {
  const [copied, setCopied] = useState(false);
  if (error) return <p className="mt-2 text-[12px] text-muted">{error} The address will be shown here once it is.</p>;
  return (
    <div className="mt-2 flex items-center gap-2 rounded-[8px] border border-line bg-side py-1 pr-1 pl-3">
      <code className="min-w-0 flex-1 overflow-x-auto font-mono text-[12px] whitespace-nowrap">{value ?? "…"}</code>
      <IconButton
        label={copied ? "Copied" : "Copy the redirect address"}
        disabled={!value}
        onClick={async () => {
          if (!value) return;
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
  );
}

function Waiting({
  info,
  session,
  onCancel,
  onResult,
}: {
  info: ProviderInfo;
  session: SignInSession;
  onCancel: () => void;
  onResult: (r: Awaited<ReturnType<typeof api.waitForSignIn>>) => void;
}) {
  const [pasting, setPasting] = useState(false);
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inputId = useId();

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      onResult(await api.finishSignInFromUrl(session.id, url.trim()));
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex flex-col gap-4 p-5" role="status" aria-live="polite">
      <div className="flex items-start gap-3">
        <Loader2 size={18} className="mt-0.5 shrink-0 animate-spin text-muted" aria-hidden />
        <div>
          <p className="font-medium">Waiting for you to approve Posta</p>
          <p className="mt-0.5 text-muted">Your browser opened {info.name}’s sign-in page. Approve Posta there and this screen moves on by itself.</p>
        </div>
      </div>
      <div className="flex gap-2">
        <Button onClick={() => void api.openSignInPage(session)}>
          Open the page again
          <ExternalLink size={13} aria-hidden />
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
      </div>
      <div className="border-t border-line pt-3">
        {!pasting ? (
          <button type="button" className="text-[12px] text-muted underline underline-offset-2 hover:text-ink" onClick={() => setPasting(true)}>
            Browser didn’t come back? Paste the address instead
          </button>
        ) : (
          <form
            className="flex flex-col gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              if (url.trim()) void submit();
            }}
          >
            <label htmlFor={inputId} className="text-[13px] font-medium">
              Address from your browser
            </label>
            <p className="text-[12px] text-muted">After you approve Posta, copy the whole address from the browser’s address bar and paste it here.</p>
            <input
              id={inputId}
              autoFocus
              value={url}
              onChange={(e) => {
                setUrl(e.target.value);
                setError(null);
              }}
              placeholder={`${session.redirectUri}?code=…`}
              spellCheck={false}
              aria-invalid={!!error || undefined}
              className={`h-9 rounded-[8px] border bg-white px-3 font-mono text-[12px] outline-none focus:border-ink ${error ? "border-st-failed" : "border-line-strong"}`}
            />
            {error && <ErrorNote message={error} />}
            <div>
              <Button type="submit" variant="primary" busy={busy} disabled={!url.trim()}>
                Continue
              </Button>
            </div>
          </form>
        )}
      </div>
    </div>
  );
}

function ChooseAccount({
  info,
  session,
  accounts,
  onDone,
  onCancel,
}: {
  info: ProviderInfo;
  session: SignInSession;
  accounts: PickableAccount[];
  onDone: (c: Channel) => void;
  onCancel: () => void;
}) {
  const meta = platformMeta(info.id);
  const [chosen, setChosen] = useState<string | null>(accounts.length === 1 ? accounts[0].id : null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const name = useId();

  const connect = async () => {
    if (!chosen) return;
    setBusy(true);
    setError(null);
    try {
      onDone(await api.chooseAccount(session.id, chosen));
    } catch (e) {
      setError((e as Error).message);
      setBusy(false);
    }
  };

  return (
    <form
      className="flex flex-col gap-4 p-5"
      onSubmit={(e) => {
        e.preventDefault();
        void connect();
      }}
    >
      <fieldset>
        <legend className="font-medium">{meta.picker ?? "Choose the account"}</legend>
        <p className="mt-0.5 text-muted">You’re signed in. Pick where Posta should post.</p>
        {accounts.length === 0 ? (
          <p className="mt-3 rounded-[8px] border border-line px-3 py-3 text-muted">
            {info.name} didn’t list anything you can post to. Check that you are an admin, then sign in again.
          </p>
        ) : (
          <div className="mt-3 flex flex-col gap-1.5">
            {accounts.map((a) => (
              <label
                key={a.id}
                className={`flex items-center gap-3 rounded-[8px] border px-3 py-2.5 ${chosen === a.id ? "border-ink" : "border-line hover:border-line-strong"}`}
              >
                <input type="radio" name={name} value={a.id} checked={chosen === a.id} onChange={() => setChosen(a.id)} className="accent-ink" />
                <Avatar channel={{ id: a.id, name: a.name, provider: info.id, avatarUrl: null }} size={28} />
                <span className="min-w-0 flex-1">
                  <span className="block truncate font-medium">{a.name}</span>
                  <span className="block truncate text-[12px] text-muted">{[a.username && `@${a.username}`, a.kind].filter(Boolean).join(" · ")}</span>
                </span>
              </label>
            ))}
          </div>
        )}
      </fieldset>
      {error && <ErrorNote message={error} />}
      <div className="flex gap-2">
        <Button type="submit" variant="primary" busy={busy} disabled={!chosen}>
          Connect
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </form>
  );
}

function Connected({ info, channel, reconnected }: { info: ProviderInfo; channel: Channel; reconnected: boolean }) {
  return (
    <div className="flex flex-col items-center gap-3 px-6 py-10 text-center" role="status">
      <span className="flex h-10 w-10 items-center justify-center rounded-full bg-[#e7f5ee] text-st-published">
        <Check size={20} aria-hidden />
      </span>
      <div>
        <p className="font-medium">{reconnected ? `${channel.name} is connected again` : `${info.name} is connected`}</p>
        <p className="mt-0.5 text-muted">
          Posting as {channel.name}
          {channel.username ? ` (${channel.username})` : ""}.
        </p>
      </div>
      <div className="mt-2 flex gap-2">
        <Button variant="primary" onClick={() => navigate({ name: "calendar" })}>
          Go to calendar
        </Button>
        <Button onClick={() => navigate({ name: "channels" })}>{reconnected ? "Back to channels" : "Add another"}</Button>
      </div>
    </div>
  );
}
