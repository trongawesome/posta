import { useEffect, useId, useRef, useState } from "react";
import { format } from "date-fns";
import { Check, ChevronDown, ChevronRight, ExternalLink, KeyRound, Loader2, Lock, Sparkles } from "lucide-react";
import * as api from "../lib/api";
import { navigate, routeHref, useStore } from "../lib/store";
import type { Channel, PickableAccount, ProviderInfo, SignInSession } from "../lib/types";
import { PlatformMark, oauthSteps, platformMeta, setupSteps } from "../lib/platforms";
import { guideFor, visibleSteps, type Guide } from "../lib/guides";
import { CopyBox, GuideBefore, GuideLimits, GuideSteps, GuideTroubleshooting, StepList, type GuideValues } from "../components/Guide";
import { Avatar, Button, EmptyState, ErrorNote, PageHeader, Spinner, TextField, useToast } from "../components/ui";
import { ChannelMenu, GroupsSection, byGroup } from "../components/ChannelOrg";

// ---------------------------------------------------------------- list

export function Channels() {
  const { channels, customers, providers, loadError, reloadChannels } = useStore();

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
              <div className="flex flex-col gap-5">
                {byGroup(channels, customers).map((g) => (
                  <div key={g.id ?? "none"}>
                    {g.name && <h3 className="mb-1.5 text-[12px] font-medium text-muted">{g.name}</h3>}
                    <ul className="divide-y divide-line rounded-[8px] border border-line" aria-label={g.name ?? undefined}>
                      {g.channels.map((c) => (
                        <ChannelRow key={c.id} channel={c} />
                      ))}
                    </ul>
                  </div>
                ))}
              </div>
            )}
          </section>

          <GroupsSection />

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

  const platform = info?.name ?? channel.provider;
  const where = platformMeta(channel.provider).appSettings;
  const removeNote = info?.revokesAccess
    ? `Removing deletes this channel and its posts from Posta. Posta also asks ${platform} to end its access to this account.`
    : `Removing deletes this channel and its posts from Posta. ${platform} isn’t told: Posta can still be listed as allowed in your ${platform} account until you remove it there${where ? ` (${where})` : ""}.`;

  const remove = async () => {
    if (!confirm) return setConfirm(true);
    setBusy("remove");
    try {
      const r = await api.removeChannel(channel.id);
      if (r.revokeSupported && !r.revoked)
        toast(`${channel.name} removed. ${platform} didn’t confirm it ended Posta’s access${r.revokeError ? ` (${r.revokeError.replace(/\.$/, "")})` : ""}. Remove Posta in your ${platform} settings${where ? `: ${where}` : ""}.`);
      else if (r.revoked) toast(`${channel.name} removed, and ${platform} ended Posta’s access`);
      else toast(`${channel.name} removed from Posta. Remember to remove Posta in your ${platform} settings.`);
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
    <li className="flex flex-wrap items-center gap-x-3 gap-y-2 px-4 py-3">
      <span className={channel.disabled ? "opacity-50 grayscale" : ""}>
        <Avatar channel={channel} size={32} />
      </span>
      <div className="min-w-0 flex-1">
        <p className="truncate font-medium">
          {channel.name}
          {channel.customName && <span className="font-normal text-muted"> · {channel.platformName} on {platform}</span>}
        </p>
        <p className="truncate text-muted">
          {info?.name ?? channel.provider}
          {channel.username && ` · ${channel.username}`} · Added {format(new Date(channel.createdAt), "d MMM yyyy")}
        </p>
        <p className="truncate text-[12px] text-faint">
          {channel.timeSlots.length ? `Time slots ${channel.timeSlots.map(api.formatSlot).join(", ")}` : "No time slots"}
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
        {confirm && (
          <Button size="sm" variant="ghost" onMouseDown={(e) => e.preventDefault()} onClick={() => setConfirm(false)}>
            Keep
          </Button>
        )}
        <ChannelMenu channel={channel} />
      </div>
      {confirm && (
        <div className="basis-full pl-11">
          <p className="rounded-[6px] bg-[#fdf3f2] px-3 py-2 text-[12px] text-ink" role="status">
            {removeNote}
          </p>
        </div>
      )}
    </li>
  );
}

/**
 * The providers that are ways to connect the same platform as `info`
 * (ProviderInfo.connectionMethod.group), lowest rank first. Just `info` when
 * it is the only way.
 */
function methodsOf(info: ProviderInfo, providers: ProviderInfo[]): ProviderInfo[] {
  const group = info.connectionMethod?.group;
  if (!group) return [info];
  return providers.filter((p) => p.connectionMethod?.group === group).sort((a, b) => (a.connectionMethod?.rank ?? 0) - (b.connectionMethod?.rank ?? 0));
}

/** One entry per platform: of several ways to connect one, the entry is the provider with the platform's own id, if there is one. */
function listed(providers: ProviderInfo[]): ProviderInfo[] {
  return providers.filter((p) => {
    const group = p.connectionMethod?.group;
    if (!group || group === p.id) return true;
    if (providers.some((q) => q.id === group)) return false;
    return methodsOf(p, providers)[0]?.id === p.id;
  });
}

export function PlatformList({ providers }: { providers: ProviderInfo[] }) {
  return (
    <ul className="grid grid-cols-2 gap-2">
      {listed(providers).map((p) => (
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

/** `options`: sign-in choices to turn on at the start (from the Analytics screen's Reconnect button). */
export function ChannelSetup({ providerId, reconnect, options }: { providerId: string; reconnect?: string; options?: string[] }) {
  const { provider, providers, channel } = useStore();
  const info = provider(providerId);
  const reconnecting = reconnect ? channel(reconnect) : undefined;
  const methods = info && providers ? methodsOf(info, providers) : [];
  // Opened from the platform list (the platform's own id): the first method. Opened for one method (a reconnect): that one.
  const [methodId, setMethodId] = useState<string | null>(null);
  const chosen = methods.find((m) => m.id === methodId) ?? (info?.connectionMethod?.group === info?.id ? methods[0] : info) ?? info;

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
        {methods.length > 1 && !reconnecting && chosen && <MethodChoice name={info.name} methods={methods} chosen={chosen.id} onChoose={setMethodId} />}
        {chosen &&
          (chosen.authKind === "oauth" ? (
            <OAuthSetup key={chosen.id} info={chosen} reconnecting={reconnecting} options={options} />
          ) : (
            <FieldsSetup key={chosen.id} info={chosen} reconnecting={reconnecting} />
          ))}
      </div>
    </div>
  );
}

/** A platform with more than one way to connect (Instagram): pick one. Each has its own guide below. */
function MethodChoice({ name, methods, chosen, onChoose }: { name: string; methods: ProviderInfo[]; chosen: string; onChoose: (id: string) => void }) {
  return (
    <fieldset className="mx-auto max-w-[980px] px-6 pt-8">
      <legend className="mb-1 font-medium">How to connect {name}</legend>
      <p className="mb-3 text-muted">Meta offers two setups. Pick the one your Meta app shows. If you are not sure, start with the first.</p>
      <div className="grid grid-cols-2 gap-3">
        {methods.map((m) => {
          const on = m.id === chosen;
          return (
            <label
              key={m.id}
              className={`flex cursor-pointer items-start gap-3 rounded-[8px] border px-4 py-3.5 ${on ? "border-ink bg-white" : "border-line hover:border-line-strong hover:bg-[#fcfcfb]"}`}
            >
              <input type="radio" name="connect-method" checked={on} onChange={() => onChoose(m.id)} className="mt-1 accent-ink" />
              <span>
                <span className="block font-medium">{m.connectionMethod?.label ?? m.name}</span>
                {m.connectionMethod?.description && <span className="mt-0.5 block text-muted">{m.connectionMethod.description}</span>}
              </span>
            </label>
          );
        })}
      </div>
    </fieldset>
  );
}

// ---------------------------------------------------------------- paste-a-token platforms

/** Initial form values: the defaults the provider gives (Bluesky's service address). */
const initialValues = (info: ProviderInfo) => Object.fromEntries(info.fields.filter((f) => f.defaultValue).map((f) => [f.key, f.defaultValue as string]));
const isRequired = (f: ProviderInfo["fields"][number]) => f.required !== false;

function FieldsSetup({ info, reconnecting }: { info: ProviderInfo; reconnecting?: Channel }) {
  const { reloadChannels } = useStore();
  const toast = useToast();
  const [values, setValues] = useState<Record<string, string>>(() => initialValues(info));
  const [focused, setFocused] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [connected, setConnected] = useState<Channel | null>(null);

  const meta = platformMeta(info.id);
  const steps = setupSteps(info);
  const required = info.fields.filter(isRequired);
  const missing = required.filter((f) => !values[f.key]?.trim());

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
        <StepList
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
            <Connected info={info} channels={[connected]} reconnected={!!reconnecting} />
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
                    label={isRequired(f) ? f.label : `${f.label} (optional)`}
                    kind={f.kind}
                    value={values[f.key] ?? ""}
                    placeholder={f.defaultValue ?? undefined}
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
                <p className="text-[12px] text-muted">{missing.length ? `${missing.length} of ${required.length} still to fill in` : "Saved only if the test passes"}</p>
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

/** Where the sign-in happens: Instagram through Facebook signs in on Facebook. */
const signInSite = (info: ProviderInfo) => (info.id === "facebook" || info.sharesAppWith === "facebook" ? "Facebook" : info.name);

/** Who the keys and sign-in go to: Meta for its platforms. */
const META = ["facebook", "instagram", "instagram-facebook", "threads"];
const keysGoTo = (info: ProviderInfo) => (META.includes(info.id) ? "Meta" : info.name);

/**
 * Whether an error is about the app keys themselves (so the key fields are
 * outlined): fields left empty with nothing saved, or the platform refusing
 * the App ID or secret. Errors after a good sign-in (no Pages, a permission
 * not granted) are not.
 */
const isKeyError = (message: string, code: string | null) =>
  (code === "invalid" && /\b(enter|app|client|key)/i.test(message)) ||
  /\b(app(lication)? (id|secret|keys?)|client[ _-]?(id|secret|key)|invalid application)\b/i.test(message);

type Stage =
  | { name: "keys" }
  | { name: "waiting"; session: SignInSession }
  | { name: "choose"; session: SignInSession; accounts: PickableAccount[] }
  | { name: "done"; channels: Channel[] };

function OAuthSetup({ info, reconnecting, options }: { info: ProviderInfo; reconnecting?: Channel; options?: string[] }) {
  const meta = platformMeta(info.id);
  const guide = guideFor(info.id);
  // Facebook, Instagram, TikTok: "Connect with Posta" first, own keys under Advanced.
  const advanced = !!meta.ownKeysAdvanced;
  const [open, setOpen] = useState(!advanced || !!reconnecting);

  return (
    <div className="mx-auto flex max-w-[980px] flex-col gap-6 px-6 py-8">
      {advanced ? <ConnectWithPosta info={info} /> : !reconnecting && <ConnectPaths info={info} />}

      {/* The limits come before any setup step. */}
      {guide && <GuideLimits guide={guide} />}

      {advanced ? (
        <section className="rounded-[8px] border border-line">
          <button
            type="button"
            aria-expanded={open}
            aria-controls="own-keys"
            onClick={() => setOpen((o) => !o)}
            className="flex w-full items-start gap-3 rounded-[8px] px-4 py-3.5 text-left hover:bg-[#fcfcfb]"
          >
            <KeyRound size={15} className="mt-0.5 shrink-0 text-muted" aria-hidden />
            <span className="flex-1">
              <span className="flex items-center gap-2 font-medium">
                Advanced: use my own developer app
                <span className="rounded-full bg-hover px-1.5 py-px text-[11px] font-medium text-muted">Free</span>
              </span>
              <span className="mt-0.5 block text-muted">
                You create an app{meta.portal ? ` at ${meta.portal.label}` : ""} and sign in through it. It stays unreviewed, so read the limits above first.
              </span>
            </span>
            <ChevronDown size={16} className={`mt-0.5 shrink-0 text-muted transition-transform ${open ? "rotate-180" : ""}`} aria-hidden />
          </button>
          {open && (
            <div id="own-keys" className="border-t border-line px-4 py-5">
              <OwnKeys info={info} guide={guide} reconnecting={reconnecting} initialOptions={options} />
            </div>
          )}
        </section>
      ) : (
        <OwnKeys info={info} guide={guide} reconnecting={reconnecting} initialOptions={options} />
      )}
    </div>
  );
}

/** The own-keys path: the guide on the left, the keys and sign-in on the right. */
function OwnKeys({
  info,
  guide,
  reconnecting,
  initialOptions,
}: {
  info: ProviderInfo;
  guide?: Guide;
  reconnecting?: Channel;
  /** Choices to turn on at the start; unknown keys are ignored. */
  initialOptions?: string[];
}) {
  const { reloadChannels } = useStore();
  const toast = useToast();
  const meta = platformMeta(info.id);
  const [values, setValues] = useState<Record<string, string>>({});
  const [saved, setSaved] = useState<{ configured: boolean; fields: Record<string, unknown>; sharedFrom?: string } | null>(null);
  const [stage, setStage] = useState<Stage>({ name: "keys" });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [errorCode, setErrorCode] = useState<string | null>(null);
  const keyError = !!error && isKeyError(error, errorCode);
  // Sign-in choices that ask for more permissions (off by default: a
  // permission the app lacks makes the platform refuse the whole sign-in),
  // unless the screen was opened to add one (Analytics' Reconnect button).
  const scopeOptions = info.oauth?.optionalScopes ?? [];
  const [options, setOptions] = useState<string[]>(() => (initialOptions ?? []).filter((k) => scopeOptions.some((o) => o.key === k)));
  const sessionRef = useRef<string | null>(null);

  // Keys saved from an earlier sign-in: pre-fill the non-secret ones; empty secrets reuse the saved ones.
  useEffect(() => {
    api
      .oauthApp(info.id)
      .then((st) => {
        setSaved(st);
        if (st.configured || st.sharedFrom) setValues((v) => ({ ...Object.fromEntries(Object.entries(st.fields).map(([k, x]) => [k, String(x)])), ...v }));
      })
      .catch(() => setSaved({ configured: false, fields: {} }));
  }, [info.id]);

  // Leaving the screen ends a sign-in that is still waiting.
  useEffect(
    () => () => {
      if (sessionRef.current) void api.cancelSignIn(sessionRef.current).catch(() => {});
    },
    [],
  );

  const redirect = info.oauth?.redirectUri || null;
  const pageMissing = info.oauth?.signInPageMissing ?? null;
  const site = signInSite(info);
  const redirectNote = info.oauth?.anyPort ? (
    `The * stands for any port: ${info.name} accepts any port on this address, and Posta picks a free one each time you sign in. Paste it exactly as shown.`
  ) : info.oauth?.usesSignInPage ? (
    <>
      This is Posta’s sign-in page. {site} only returns to https:// addresses, so this page passes the sign-in back to Posta on this computer. You can change it in{" "}
      <a href={routeHref({ name: "settings", tab: "general" })} className="underline underline-offset-2">
        Settings
      </a>
      .
    </>
  ) : null;
  const redirectMissing = pageMissing ? <SignInPageOff info={info} /> : undefined;
  const values_: GuideValues = { redirect_uri: redirect };
  const helpFor = (key: string) => guide?.fields.find((f) => f.key === key)?.help;
  const required = info.fields.filter(isRequired);
  // Saved keys (this method's own, or those of the platform it shares a Meta app with) fill empty fields.
  const hasSaved = !!saved?.configured || !!saved?.sharedFrom;
  const missing = required.filter((f) => !values[f.key]?.trim() && !hasSaved);

  const finish = async (channels: Channel[]) => {
    sessionRef.current = null;
    setStage({ name: "done", channels });
    toast(reconnecting ? `${channels[0]?.name ?? info.name} reconnected` : `${channels.length} ${info.name} account${channels.length === 1 ? "" : "s"} added`);
    await reloadChannels();
  };

  const clearError = () => {
    setError(null);
    setErrorCode(null);
  };

  const handleResult = async (session: SignInSession, r: Awaited<ReturnType<typeof api.waitForSignIn>>) => {
    clearError();
    if (r.kind === "connected") await finish([r.channel]);
    else setStage({ name: "choose", session, accounts: r.accounts });
  };

  const start = async () => {
    // A new attempt: whatever went wrong last time is no longer on screen.
    clearError();
    setBusy(true);
    try {
      const fields = Object.fromEntries(info.fields.map((f) => [f.key, (values[f.key] ?? "").trim()]));
      const session = await api.startSignIn(info.id, fields, options);
      sessionRef.current = session.id;
      clearError();
      setStage({ name: "waiting", session });
      // The wait runs in the backend; the window stays usable and Cancel ends it.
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
          setErrorCode(api.errorCode(e));
        });
    } catch (e) {
      setError((e as Error).message);
      setErrorCode(api.errorCode(e));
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

  const waiting = stage.name === "waiting" || stage.name === "choose";

  return (
    <div className="grid grid-cols-[minmax(0,1fr)_400px] gap-10">
      <section aria-labelledby="steps-h">
        <h2 id="steps-h" className="font-medium">
          {reconnecting ? `Sign in to ${info.name} again` : "Set up your own app"}
        </h2>
        {reconnecting && <p className="mt-1 text-muted">{info.name} asked Posta to sign in again. Use the same app keys as before. Scheduled posts stay as they are.</p>}
        {guide ? (
          <>
            <GuideBefore guide={guide} />
            <GuideSteps guide={guide} values={values_} options={options} redirectNote={redirectNote} redirectMissing={redirectMissing} activeIndex={waiting ? visibleSteps(guide, options).length - 1 : null} />
            <GuideTroubleshooting guide={guide} values={values_} />
          </>
        ) : (
          <>
            {meta.needs && <p className="mt-1 text-muted">You need: {meta.needs}</p>}
            <PortalLink meta={meta} />
            <StepList
              items={oauthSteps(info).map((s, i, all) => ({
                text: s.text,
                extra: s.redirect ? <CopyBox value={redirect} note={redirectNote} label="Copy the redirect address" missing={redirectMissing} /> : null,
                done: stage.name === "done" || (i < all.length - 1 && stage.name !== "keys"),
                active: waiting && i === all.length - 1,
              }))}
            />
          </>
        )}
      </section>

      <section aria-labelledby="signin-h" className="self-start">
        <div className="rounded-[8px] border border-line">
          {stage.name === "done" ? (
            <Connected info={info} channels={stage.channels} reconnected={!!reconnecting} />
          ) : stage.name === "waiting" ? (
            <Waiting info={info} session={stage.session} onCancel={cancel} onResult={(r) => void handleResult(stage.session, r)} />
          ) : stage.name === "choose" ? (
            <ChooseAccounts info={info} session={stage.session} accounts={stage.accounts} onDone={finish} onCancel={cancel} />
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
              {saved?.configured && <p className="-mt-2 text-[12px] text-muted">Keys from your last sign-in are saved. Leave a field empty to use the saved one.</p>}
              {!saved?.configured && saved?.sharedFrom && (
                <p className="-mt-2 text-[12px] text-muted">
                  Using the keys saved for {saved.sharedFrom}: it is the same Meta app. Leave a field empty to use the saved one, or paste other keys.
                </p>
              )}
              {info.fields.map((f, i) => (
                <TextField
                  key={f.key}
                  label={isRequired(f) ? f.label : `${f.label} (optional)`}
                  kind={f.kind}
                  hint={helpFor(f.key) ?? f.hint}
                  placeholder={hasSaved && f.kind === "password" ? "Saved. Paste a new one to replace it" : (f.defaultValue ?? undefined)}
                  value={values[f.key] ?? ""}
                  onChange={(v) => {
                    setValues((x) => ({ ...x, [f.key]: v }));
                    clearError();
                  }}
                  autoFocus={i === 0}
                  invalid={keyError}
                />
              ))}
              {scopeOptions.map((o) => (
                <label key={o.key} className="flex items-start gap-2.5 rounded-[6px] border border-line px-3 py-2.5">
                  <input
                    type="checkbox"
                    className="mt-0.5"
                    checked={options.includes(o.key)}
                    onChange={(e) => {
                      setOptions((xs) => (e.target.checked ? [...xs, o.key] : xs.filter((x) => x !== o.key)));
                      clearError();
                    }}
                  />
                  <span className="flex-1">
                    <span className="block font-medium">{o.label}</span>
                    <span className="mt-0.5 block text-[12px] text-muted">{o.hint}</span>
                  </span>
                </label>
              ))}
              {error && (errorCode === "sign_in_page_missing" ? <SignInPageOff info={info} /> : <ErrorNote message={error} />)}
              {pageMissing && !error && <SignInPageOff info={info} />}
              <div className="flex flex-col gap-2 pt-1">
                <Button type="submit" variant="primary" busy={busy} disabled={missing.length > 0 || !!pageMissing} className="w-full">
                  <PlatformGlyphOnDark provider={site === "Facebook" ? "facebook" : info.id} />
                  Sign in with {site}
                </Button>
                <p className="text-center text-[12px] text-muted">
                  {pageMissing
                    ? "Turn Posta’s sign-in page back on to sign in"
                    : missing.length
                    ? `${missing.length} of ${required.length} still to fill in`
                    : info.accountSelection
                      ? "Opens your browser so you can approve Posta, then you choose the accounts"
                      : "Opens your browser so you can approve Posta"}
                </p>
              </div>
            </form>
          )}
        </div>
        <p className="mt-3 flex items-start gap-1.5 px-1 text-[12px] text-muted">
          <Lock size={12} className="mt-0.5 shrink-0" aria-hidden />
          Your keys and sign-in stay on this computer and are only sent to {keysGoTo(info)}.
        </p>
      </section>
    </div>
  );
}

/** The sign-in page is turned off in Settings, so this platform can't sign in. */
function SignInPageOff({ info }: { info: ProviderInfo }) {
  return (
    <p className="rounded-[6px] bg-[#fdf6ec] px-3 py-2 text-[12px] text-ink" role="alert">
      {signInSite(info)} only sends you back to an https:// address, so Posta signs in through its sign-in page, and that page is turned off. Turn it back on, or enter your own, in{" "}
      <a href={routeHref({ name: "settings", tab: "general" })} className="font-medium underline underline-offset-2">
        Settings, Sign-in page
      </a>
      .
    </p>
  );
}

function PlatformGlyphOnDark({ provider }: { provider: string }) {
  return (
    <span className="flex h-4 w-4 items-center justify-center rounded-full bg-white" aria-hidden>
      <PlatformMark provider={provider} size={12} />
    </span>
  );
}

/** X and LinkedIn: "Use my own keys (free)" next to "Connect with Posta (paid, coming soon)". */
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
            <span className="mt-0.5 block text-muted">You make your own developer app{meta.portal ? ` at ${meta.portal.label}` : ""} and sign in through it, once.</span>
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
              One click through Posta’s own app. Not available yet.
            </span>
          </span>
        </label>
      </div>
    </fieldset>
  );
}

/** Facebook, Instagram, TikTok: the one-click path is the main option, though not available yet. */
function ConnectWithPosta({ info }: { info: ProviderInfo }) {
  return (
    <section aria-labelledby="posta-connect-h" className="flex items-start gap-4 rounded-[8px] border border-ink bg-white px-5 py-4">
      <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-[8px] border border-line bg-side">
        <Sparkles size={16} aria-hidden />
      </span>
      <div className="min-w-0 flex-1">
        <h2 id="posta-connect-h" className="flex items-center gap-2 font-medium">
          Connect with Posta
          <span className="rounded-full border border-line-strong px-1.5 py-px text-[11px] font-medium text-muted">Paid · coming soon</span>
        </h2>
        <p className="mt-0.5 text-muted">
          Not available yet. It will connect in one click through Posta’s own app, reviewed by {["facebook", "instagram", "threads"].includes(info.id) ? "Meta" : info.name}, so your posts can be public. No developer app to make.
        </p>
      </div>
      <Button variant="primary" disabled title="Not available yet">
        Connect with Posta
      </Button>
    </section>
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
          <p className="mt-0.5 text-muted">Your browser opened {signInSite(info)}’s sign-in page. Approve Posta there and this screen moves on by itself.</p>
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

/** After sign-in, for providers with ProviderInfo.accountSelection: pick one or more accounts. */
function ChooseAccounts({
  info,
  session,
  accounts,
  onDone,
  onCancel,
}: {
  info: ProviderInfo;
  session: SignInSession;
  accounts: PickableAccount[];
  onDone: (c: Channel[]) => void;
  onCancel: () => void;
}) {
  const meta = platformMeta(info.id);
  const [chosen, setChosen] = useState<string[]>(accounts.length === 1 ? [accounts[0].id] : []);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const connect = async () => {
    if (!chosen.length) return;
    setBusy(true);
    setError(null);
    try {
      onDone(await api.chooseAccounts(session.id, chosen));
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
        <legend className="font-medium">{meta.picker ?? "Choose the accounts to add"}</legend>
        <p className="mt-0.5 text-muted">You’re signed in. Pick where Posta should post. Each one becomes a channel.</p>
        {accounts.length === 0 ? (
          <p className="mt-3 rounded-[8px] border border-line px-3 py-3 text-muted">
            {info.name} didn’t list anything you can post to. Check that you are an admin, then sign in again.
          </p>
        ) : (
          <div className="mt-3 flex flex-col gap-1.5">
            {accounts.map((a) => {
              const on = chosen.includes(a.id);
              return (
                <label key={a.id} className={`flex items-center gap-3 rounded-[8px] border px-3 py-2.5 ${on ? "border-ink" : "border-line hover:border-line-strong"}`}>
                  <input
                    type="checkbox"
                    value={a.id}
                    checked={on}
                    onChange={() => setChosen((c) => (on ? c.filter((x) => x !== a.id) : [...c, a.id]))}
                    className="accent-ink"
                  />
                  <Avatar channel={{ id: a.id, name: a.name, provider: info.id, avatarUrl: a.avatarUrl ?? null }} size={28} />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate font-medium">{a.name}</span>
                    {a.username && <span className="block truncate text-[12px] text-muted">@{a.username}</span>}
                  </span>
                </label>
              );
            })}
          </div>
        )}
      </fieldset>
      {error && <ErrorNote message={error} />}
      <div className="flex gap-2">
        <Button type="submit" variant="primary" busy={busy} disabled={!chosen.length}>
          {chosen.length > 1 ? `Connect ${chosen.length}` : "Connect"}
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </form>
  );
}

function Connected({ info, channels, reconnected }: { info: ProviderInfo; channels: Channel[]; reconnected: boolean }) {
  const first = channels[0];
  return (
    <div className="flex flex-col items-center gap-3 px-6 py-10 text-center" role="status">
      <span className="flex h-10 w-10 items-center justify-center rounded-full bg-[#e7f5ee] text-st-published">
        <Check size={20} aria-hidden />
      </span>
      <div>
        <p className="font-medium">
          {reconnected && first ? `${first.name} is connected again` : channels.length > 1 ? `${channels.length} ${info.name} accounts are connected` : `${info.name} is connected`}
        </p>
        <p className="mt-0.5 text-muted">
          Posting as {channels.map((c) => (c.username ? `${c.name} (${c.username})` : c.name)).join(", ")}.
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
