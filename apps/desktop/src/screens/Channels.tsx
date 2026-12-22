import { useEffect, useId, useRef, useState } from "react";
import { Add01Icon, ArrowDown01Icon, ArrowRight01Icon, Copy01Icon, Key01Icon, LinkSquare02Icon, Loading03Icon, SparklesIcon, SquareLock02Icon, Tick02Icon } from "../components/icons";
import * as api from "../lib/api";
import { navigate, routeHref, useStore } from "../lib/store";
import type { Channel, DeclinedOption, PickableAccount, ProviderInfo, ScopeOption, SignInSession } from "../lib/types";
import { PlatformMark, oauthSteps, platformMeta, setupSteps } from "../lib/platforms";
import { guideFor, SITE_VALUES, visibleSteps, type Guide } from "../lib/guides";
import { CopyBox, GuideBefore, GuideLimits, GuideSteps, GuideTroubleshooting, StepList, type GuideValues } from "../components/Guide";
import { Avatar, Button, EmptyState, ErrorNote, PageHeader, Spinner, TextField, useToast } from "../components/ui";
import { ChannelMenu, GroupsSection, byGroup, useDismiss } from "../components/ChannelOrg";
import { coreMessage, currentLanguage, errorText, t, tr, type MessageKey } from "../i18n";
import { PostaError } from "../lib/errors";
import { formatDate } from "../i18n/format";

// ---------------------------------------------------------------- list

export function Channels() {
  const { channels, customers, providers, loadError, reloadChannels } = useStore();

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <PageHeader title={t("channels.title")} count={channels?.length || undefined} description={t("channels.description")}>
        {providers && channels && channels.length > 0 && <AddChannelMenu providers={providers} />}
      </PageHeader>
      <div className="scroll-quiet @container min-h-0 flex-1 overflow-y-auto">
        <div className="page flex flex-col gap-section">
          {loadError && <ErrorNote message={t("channels.loadError", { error: loadError })} onRetry={reloadChannels} />}

          {!channels ? (
            <Spinner />
          ) : channels.length === 0 ? (
            // No channels yet: the platforms are the page.
            <section aria-labelledby="add-h">
              <h2 id="add-h" className="font-medium">
                {t("channels.empty.title")}
              </h2>
              <p className="mt-0.5 mb-4 text-muted">{t("channels.addDescription")}</p>
              {providers ? <PlatformList providers={providers} /> : <Spinner />}
            </section>
          ) : (
            <section aria-label={t("channels.connectedHeading")} className="-mx-3 flex flex-col gap-4">
              {byGroup(channels, customers).map((g) => (
                <div key={g.id ?? "none"}>
                  {g.name && <h3 className="mb-1 px-3 text-[12px] font-medium text-muted">{g.name}</h3>}
                  <ul aria-label={g.name ?? undefined}>
                    {g.channels.map((c) => (
                      <ChannelRow key={c.id} channel={c} />
                    ))}
                  </ul>
                </div>
              ))}
            </section>
          )}

          <GroupsSection />
        </div>
      </div>
    </div>
  );
}

/** The header's Add channel button: the platforms in a menu, searchable, by how long they take. */
function AddChannelMenu({ providers }: { providers: ProviderInfo[] }) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const close = () => {
    setOpen(false);
    setQuery("");
  };
  const ref = useDismiss(open, close);
  const listId = useId();
  const q = query.trim().toLowerCase();
  const shown = listed(providers).filter((p) => !q || p.name.toLowerCase().includes(q));
  // Sections by effort, in the order the platforms come.
  const sections: { label: string; items: ProviderInfo[] }[] = [];
  for (const p of shown) {
    const label = effortOf(p);
    const s = sections.find((x) => x.label === label);
    if (s) s.items.push(p);
    else sections.push({ label, items: [p] });
  }
  const go = (p: ProviderInfo) => {
    close();
    navigate({ name: "channel-setup", provider: p.id });
  };

  return (
    <div ref={ref} className="relative">
      <Button variant="primary" aria-haspopup="dialog" aria-expanded={open} onClick={() => (open ? close() : setOpen(true))}>
        <Add01Icon size={15} aria-hidden />
        {t("channels.addChannel")}
      </Button>
      {open && (
        <div role="dialog" aria-label={t("channels.addHeading")} className="anim-pop absolute end-0 z-30 mt-1.5 w-[320px] rounded-popover bg-elevated p-1.5 shadow-menu">
          <input
            autoFocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && shown[0]) go(shown[0]);
            }}
            placeholder={t("channels.searchPlatforms")}
            aria-label={t("channels.searchPlatforms")}
            aria-controls={listId}
            className="mb-1 h-8 w-full rounded-btn border border-line-strong bg-field px-2.5 outline-none focus:border-accent focus:shadow-[0_0_0_3px_var(--color-accent-tint)]"
          />
          <div id={listId} className="scroll-quiet max-h-[min(420px,60vh)] overflow-y-auto">
            {sections.length === 0 && <p className="px-2.5 py-2 text-muted">{t("channels.noPlatformMatch")}</p>}
            {sections.map((s) => (
              <div key={s.label} role="group" aria-label={s.label}>
                <p className="px-2.5 pt-2 pb-1 text-[11px] font-medium text-faint">{s.label}</p>
                {s.items.map((p) => (
                  <a
                    key={p.id}
                    href={routeHref({ name: "channel-setup", provider: p.id })}
                    onClick={close}
                    className="flex h-9 items-center gap-2.5 rounded-btn px-2.5 hover:bg-hover focus:bg-hover focus:outline-none"
                  >
                    <PlatformMark provider={p.id} size={18} />
                    <span className="flex-1">{p.name}</span>
                    <ArrowRight01Icon size={14} className="text-faint rtl:-scale-x-100" aria-hidden />
                  </a>
                ))}
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

const effortOf = (p: ProviderInfo) => platformMeta(p.id).effort || (p.authKind === "fields" ? t("platform.effort.twoMinutes") : t("platform.effort.developerApp"));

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
    ? t("channels.removeNote.revokes", { platform })
    : where
      ? t("channels.removeNote.notToldWhere", { platform, where })
      : t("channels.removeNote.notTold", { platform });

  // Posts the platform already has go out whatever happens here: said before, not after.
  const [heldPosts, setHeldPosts] = useState(0);
  useEffect(() => {
    if (!confirm) return;
    let live = true;
    api
      .heldCount(channel.id)
      .then((n) => live && setHeldPosts(n))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [confirm, channel.id]);

  const remove = async () => {
    setBusy("remove");
    try {
      const r = await api.removeChannel(channel.id);
      if (r.revokeSupported && !r.revoked)
        toast(
          t("channels.toast.revokeUnconfirmed", {
            name: channel.name,
            platform,
            // The platform's own words, as the core passes them on.
            detail: r.revokeError ? ` (${r.revokeError.replace(/\.$/, "")})` : "",
            where: where ? t("channels.toast.revokeWhere", { where }) : "",
          }),
        );
      else if (r.revoked) toast(t("channels.toast.removedRevoked", { name: channel.name, platform }));
      else toast(t("channels.toast.removed", { name: channel.name, platform }));
      await reloadChannels();
      postsChanged();
    } catch (e) {
      setError(errorText(e));
      setBusy(null);
    }
  };

  const toggle = async () => {
    setBusy("toggle");
    setError(null);
    try {
      await api.setChannelDisabled(channel.id, !channel.disabled);
      toast(channel.disabled ? t("channels.toast.turnedOn", { name: channel.name }) : t("channels.toast.turnedOff", { name: channel.name }));
      await reloadChannels();
      postsChanged();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(null);
    }
  };

  const status = channel.needsReconnect
    ? { label: t("channels.row.needsReconnecting"), dot: "bg-st-review", text: "text-st-review" }
    : channel.disabled
      ? { label: t("channels.row.turnedOff"), dot: "bg-st-draft", text: "text-muted" }
      : { label: t("channels.row.connected"), dot: "bg-st-published", text: "text-muted" };

  return (
    <li className="flex flex-wrap items-center gap-x-3 rounded-btn px-3 hover:bg-subtle">
      <div className="flex min-h-12 min-w-0 flex-1 items-center gap-3 py-2">
        <span className={channel.disabled ? "opacity-50 grayscale" : ""}>
          <Avatar channel={channel} size={30} />
        </span>
        <p className="min-w-0 flex-1 truncate">
          <span className="font-medium">{channel.name}</span>
          <span className="text-muted">
            {" · "}
            {channel.customName ? t("channels.row.platformNameOn", { name: channel.platformName ?? "", platform }) : platform}
            {channel.username && ` · ${channel.username}`}
          </span>
        </p>
        <span className="hidden w-[180px] shrink-0 truncate text-[12px] text-faint @3xl:block" title={t("channels.row.added", { date: formatDate(new Date(channel.createdAt), "d MMM yyyy") })}>
          {channel.timeSlots.length ? t("channels.row.timeSlots", { slots: channel.timeSlots.map(api.formatSlot).join(", ") }) : t("channels.row.noTimeSlots")}
        </span>
        <span className={`flex w-[150px] shrink-0 items-center gap-1.5 text-[12px] ${status.text}`}>
          <span className={`h-[7px] w-[7px] rounded-full ${status.dot}`} aria-hidden />
          {status.label}
        </span>
        <div className="flex w-[124px] shrink-0 items-center justify-end gap-1">
          {busy === "toggle" && <Loading03Icon size={14} className="animate-spin text-muted" aria-label={t("common.loading")} />}
          {channel.needsReconnect && (
            <Button size="sm" variant="primary" onClick={() => navigate({ name: "channel-setup", provider: channel.provider, reconnect: channel.id })}>
              {t("channels.row.reconnect")}
            </Button>
          )}
          <ChannelMenu
            channel={channel}
            extra={[
              { label: channel.disabled ? t("channels.row.turnOn") : t("channels.row.turnOff"), onSelect: () => void toggle() },
              { label: t("common.remove"), danger: true, onSelect: () => setConfirm(true) },
            ]}
          />
        </div>
      </div>
      {error && <p className="basis-full pb-2 ps-[42px] text-st-failed">{error}</p>}
      {confirm && (
        <div className="mb-2 flex basis-full flex-wrap items-center gap-3 rounded-btn bg-danger-bg px-3 py-2 ms-[42px]" role="alertdialog" aria-label={t("common.remove")}>
          <p className="min-w-0 flex-1 text-[12px] text-ink">
            {removeNote}
            {heldPosts > 0 && <> {t("channels.removeNote.held", { platform, count: heldPosts })}</>}
          </p>
          <div className="flex items-center gap-1">
            <Button size="sm" variant="ghost" onClick={() => setConfirm(false)}>
              {t("channels.row.keep")}
            </Button>
            <Button size="sm" variant="danger" busy={busy === "remove"} onClick={remove} autoFocus>
              {t("channels.row.removeConfirm")}
            </Button>
          </div>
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
            className="flex h-full items-center gap-3 rounded-btn border border-line px-3.5 py-3 transition-colors hover:border-line-strong hover:bg-subtle"
          >
            <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-btn border border-line bg-surface">
              <PlatformMark provider={p.id} size={20} />
            </span>
            <span className="min-w-0 flex-1">
              <span className="block font-medium">{p.name}</span>
              <span className="block truncate text-[12px] text-muted">{platformMeta(p.id).effort || (p.authKind === "fields" ? t("platform.effort.twoMinutes") : t("platform.effort.developerApp"))}</span>
            </span>
            <ArrowRight01Icon size={16} className="text-faint rtl:-scale-x-100" aria-hidden />
          </a>
        </li>
      ))}
    </ul>
  );
}

// ---------------------------------------------------------------- guided setup

/** Setup screens on the page grid: the steps on 7 columns, the form on 5; stacked when narrow. */
const SPLIT_MAIN = "col-span-12 min-w-0 @4xl:col-span-7";
const SPLIT_SIDE = "col-span-12 self-start @4xl:col-span-5";

/** `options`: sign-in choices to turn on at the start (from the Analytics screen's Reconnect button). */
export function ChannelSetup({ providerId, reconnect, options }: { providerId: string; reconnect?: string; options?: string[] }) {
  const { provider, providers, channel, channels } = useStore();
  const info = provider(providerId);
  const reconnecting = reconnect ? channel(reconnect) : undefined;
  const methods = info && providers ? methodsOf(info, providers) : [];
  // Opened from the platform list (the platform's own id): the first method,
  // unless another one is already in use. Opened for one method (a reconnect): that one.
  const [methodId, setMethodId] = useState<string | null>(null);
  const fromList = info?.connectionMethod?.group === info?.id;
  const inUse = useMethodInUse(fromList && !reconnecting ? methods : [], channels ?? []);
  const chosen = methods.find((m) => m.id === (methodId ?? inUse)) ?? (fromList ? methods[0] : info) ?? info;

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
        <PageHeader title={t("channels.notFound.header")} />
        <EmptyState
          title={t("channels.notFound.title")}
          body={t("channels.notFound.body")}
          action={<Button onClick={() => navigate({ name: "channels" })}>{t("channels.notFound.back")}</Button>}
        />
      </div>
    );
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <header className="flex h-12 shrink-0 items-center gap-2 border-b border-line px-page">
        <nav aria-label={t("channels.breadcrumb")} className="flex items-center gap-2 text-[15px]">
          <a href={routeHref({ name: "channels" })} className="text-muted hover:text-ink">
            {t("channels.title")}
          </a>
          <ArrowRight01Icon size={14} className="text-faint rtl:-scale-x-100" aria-hidden />
          <h1 className="flex items-center gap-2 font-medium">
            <PlatformMark provider={info.id} size={18} />
            {reconnecting ? t("channels.setup.reconnectTitle", { name: reconnecting.name }) : t("channels.setup.connectTitle", { platform: info.name })}
          </h1>
        </nav>
      </header>
      <div className="scroll-quiet @container min-h-0 flex-1 overflow-y-auto">
        <div className="page flex flex-col gap-section">
        {methods.length > 1 && !reconnecting && chosen && <MethodChoice name={info.name} methods={methods} chosen={chosen.id} onChoose={setMethodId} />}
        {chosen &&
          (chosen.serverSignIn ? (
            <ServerSignInSetup key={chosen.id} info={chosen} reconnecting={reconnecting} />
          ) : chosen.authKind === "oauth" ? (
            <OAuthSetup key={chosen.id} info={chosen} reconnecting={reconnecting} options={options} />
          ) : (
            <FieldsSetup key={chosen.id} info={chosen} reconnecting={reconnecting} />
          ))}
        </div>
      </div>
    </div>
  );
}

/**
 * Of several ways to connect a platform, one other than the first that is
 * already in use: a channel connected that way, or app keys saved for it.
 * Null while looking, or when none is.
 */
function useMethodInUse(methods: ProviderInfo[], channels: Channel[]): string | null {
  const others = methods.slice(1).map((m) => m.id);
  const withChannel = others.find((id) => channels.some((c) => c.provider === id)) ?? null;
  const [withKeys, setWithKeys] = useState<string | null>(null);
  const key = others.join(",");
  useEffect(() => {
    if (!key || withChannel) return;
    let live = true;
    Promise.all(key.split(",").map((id) => api.oauthApp(id).then((s) => (s.configured ? id : null), () => null))).then((found) => {
      if (live) setWithKeys(found.find(Boolean) ?? null);
    });
    return () => {
      live = false;
    };
  }, [key, withChannel]);
  return withChannel ?? withKeys;
}

/**
 * A platform with more than one way to connect (Instagram). The first way
 * is shown; a link under it opens the other one, for the people it is for.
 */
function MethodChoice({ name, methods, chosen, onChoose }: { name: string; methods: ProviderInfo[]; chosen: string; onChoose: (id: string) => void }) {
  const first = methods[0];
  const current = methods.find((m) => m.id === chosen) ?? first;
  // Two ways: the chosen one, and a link to the other. More: a list to pick from.
  if (methods.length > 2)
    return (
      <div>
        <h2 className="mb-2 font-medium">{t("channels.setup.howToConnect", { platform: name })}</h2>
        <div role="radiogroup" aria-label={t("channels.setup.howToConnect", { platform: name })} className="flex flex-col gap-2">
          {methods.map((m) => (
            <button
              key={m.id}
              type="button"
              role="radio"
              aria-checked={m.id === current.id}
              onClick={() => onChoose(m.id)}
              className={`flex items-start gap-3 rounded-item border px-4 py-3.5 text-start transition-colors ${m.id === current.id ? "border-accent bg-accent-tint/40" : "border-line hover:bg-subtle"}`}
            >
              <span className={`mt-[3px] flex h-4 w-4 shrink-0 items-center justify-center rounded-full border ${m.id === current.id ? "border-accent" : "border-line-strong"}`} aria-hidden>
                {m.id === current.id && <span className="h-2 w-2 rounded-full bg-accent" />}
              </span>
              <span>
                <span className="block font-medium">{m.connectionMethod?.label ?? m.name}</span>
                {m.connectionMethod?.description && <span className="mt-0.5 block text-muted">{m.connectionMethod.description}</span>}
              </span>
            </button>
          ))}
        </div>
      </div>
    );
  const other = current.id === first.id ? methods[1] : first;
  return (
    <div>
      <h2 className="mb-2 font-medium">{t("channels.setup.howToConnect", { platform: name })}</h2>
      <div className="rounded-btn border border-line px-4 py-3.5">
        <p className="font-medium">{current.connectionMethod?.label ?? current.name}</p>
        {current.connectionMethod?.description && <p className="mt-0.5 text-muted">{current.connectionMethod.description}</p>}
      </div>
      <button
        type="button"
        onClick={() => onChoose(other.id)}
        className="mt-2 rounded-[4px] px-1 text-[12px] text-muted underline underline-offset-2 hover:text-ink"
      >
        {current.id === first.id ? t("channels.setup.methodOther") : t("channels.setup.methodBack")}
      </button>
    </div>
  );
}

// ---------------------------------------------------------------- paste-a-token platforms

/** Initial form values: the defaults the provider gives (Bluesky's service address). */
const initialValues = (info: ProviderInfo) => Object.fromEntries(info.fields.filter((f) => f.defaultValue).map((f) => [f.key, f.defaultValue as string]));
const isRequired = (f: ProviderInfo["fields"][number]) => f.required !== false;

function FieldsSetup({ info, reconnecting }: { info: ProviderInfo; reconnecting?: Channel }) {
  const { reloadChannels } = useStore();
  const toast = useToast();
  const stepsH = useId();
  const fieldsH = useId();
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
      toast(reconnecting ? t("channels.toast.reconnected", { name: ch.name }) : t("channels.toast.accountsAdded", { count: 1, platform: info.name }));
      await reloadChannels();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="grid-12 gap-y-8">
      <section aria-labelledby={stepsH} className={SPLIT_MAIN}>
        <h2 id={stepsH} className="font-medium">
          {t("channels.setup.howToGetKeys")}
        </h2>
        {meta.needs && <p className="mt-1 text-muted">{t("channels.setup.youNeed", { needs: meta.needs })}</p>}
        {reconnecting && <p className="mt-1 text-muted">{t("channels.setup.pasteFresh", { name: reconnecting.username ?? reconnecting.name })}</p>}
        <PortalLink meta={meta} />
        <StepList
          items={steps.map((s) => ({
            text: s.text,
            active: !!s.fieldKey && focused === s.fieldKey,
            done: !!s.fieldKey && !!values[s.fieldKey]?.trim(),
          }))}
        />
      </section>

      <section aria-labelledby={fieldsH} className={SPLIT_SIDE}>
        <div className="rounded-btn border border-line">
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
              <h2 id={fieldsH} className="font-medium">
                {t("channels.setup.pasteDetails")}
              </h2>
              {info.fields.map((f, i) => (
                <div key={f.key} onFocus={() => setFocused(f.key)} onBlur={() => setFocused(null)}>
                  <TextField
                    label={isRequired(f) ? f.label : t("channels.setup.optionalField", { label: f.label })}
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
                  {busy ? t("channels.setup.testing") : t("channels.setup.testConnection")}
                </Button>
                <p className="text-[12px] text-muted">{missing.length ? t("channels.setup.stillToFill", { missing: missing.length, total: required.length }) : t("channels.setup.savedIfPasses")}</p>
              </div>
            </form>
          )}
        </div>
        <p className="mt-3 px-1 text-[12px] text-muted">{t("channels.setup.keysStored", { platform: info.name })}</p>
      </section>
    </div>
  );
}

// ---------------------------------------------------------------- sign in on your own server (Mastodon)

/** Plain words for the permissions a server sign-in asks for; unknown ones are shown as the platform names them. */
const SCOPE_TEXT: Record<string, MessageKey> = {
  "read:accounts": "channels.server.scope.readAccounts",
  "read:statuses": "channels.server.scope.readStatuses",
  "write:statuses": "channels.server.scope.writeStatuses",
  "write:media": "channels.server.scope.writeMedia",
};

type ServerStage = { name: "address" } | { name: "waiting"; session: SignInSession } | { name: "done"; channels: Channel[] };

/**
 * Mastodon: the person types their server's address and signs in there.
 * Posta registers itself on the server (core begin_server_connect), so no
 * developer app or keys. Pasting an access token stays under Advanced, for
 * servers that don't let apps register.
 */
function ServerSignInSetup({ info, reconnecting }: { info: ProviderInfo; reconnecting?: Channel }) {
  const { reloadChannels } = useStore();
  const toast = useToast();
  const ssi = info.serverSignIn!;
  const [server, setServer] = useState("");
  const [stage, setStage] = useState<ServerStage>({ name: "address" });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [errorCode, setErrorCode] = useState<string | null>(null);
  const [advanced, setAdvanced] = useState(false);
  const sessionRef = useRef<string | null>(null);
  const advancedRef = useRef<HTMLElement | null>(null);
  const stepsH = useId();
  const signinH = useId();
  const scopesH = useId();

  // Leaving the screen ends a sign-in that is still waiting.
  useEffect(
    () => () => {
      if (sessionRef.current) void api.cancelSignIn(sessionRef.current).catch(() => {});
    },
    [],
  );

  const clearError = () => {
    setError(null);
    setErrorCode(null);
  };

  const finish = async (channels: Channel[]) => {
    sessionRef.current = null;
    setStage({ name: "done", channels });
    toast(reconnecting ? t("channels.toast.reconnected", { name: channels[0]?.name ?? info.name }) : t("channels.toast.accountsAdded", { count: channels.length, platform: info.name }));
    await reloadChannels();
  };

  const onResult = (r: Awaited<ReturnType<typeof api.waitForSignIn>>) => {
    // A server sign-in has one account; "choose" does not happen.
    if (r.kind === "connected") void finish([r.channel]);
  };

  const start = async () => {
    clearError();
    setBusy(true);
    try {
      const session = await api.startServerSignIn(info.id, server.trim());
      sessionRef.current = session.id;
      setStage({ name: "waiting", session });
      api
        .waitForSignIn(session.id)
        .then((r) => {
          if (sessionRef.current === session.id) onResult(r);
        })
        .catch((e: Error) => {
          if (sessionRef.current !== session.id) return;
          sessionRef.current = null;
          setStage({ name: "address" });
          setError(errorText(e));
          setErrorCode(api.errorCode(e));
        });
    } catch (e) {
      setError(errorText(e));
      setErrorCode(api.errorCode(e));
    } finally {
      setBusy(false);
    }
  };

  const cancel = async () => {
    const id = sessionRef.current;
    sessionRef.current = null;
    setStage({ name: "address" });
    if (id) await api.cancelSignIn(id).catch(() => {});
  };

  const openAdvanced = () => {
    setAdvanced(true);
    requestAnimationFrame(() => advancedRef.current?.scrollIntoView({ block: "start", behavior: "smooth" }));
  };

  const waiting = stage.name === "waiting";
  const steps = [t("channels.server.step.address"), t("channels.server.step.register", { platform: info.name }), t("channels.server.step.signIn"), t("channels.server.step.back")];

  return (
    <div className="flex flex-col gap-section">
      <div className="grid-12 gap-y-8">
        <section aria-labelledby={stepsH} className={SPLIT_MAIN}>
          <h2 id={stepsH} className="font-medium">
            {reconnecting ? t("channels.setup.signInAgain", { platform: info.name }) : t("channels.server.howTitle")}
          </h2>
          <p className="mt-1 text-muted">{reconnecting ? t("channels.setup.askedToSignIn", { platform: info.name }) : t("channels.server.intro", { platform: info.name })}</p>
          <StepList
            items={steps.map((text, i) => ({
              text,
              done: stage.name === "done" || (waiting && i < steps.length - 1),
              active: waiting && i === steps.length - 1,
            }))}
          />
          <h3 id={scopesH} className="mt-6 font-medium">
            {t("channels.server.permissionsTitle")}
          </h3>
          <ul aria-labelledby={scopesH} className="mt-2 flex flex-col gap-1.5">
            {ssi.scopes.map((s) => (
              <li key={s} className="flex items-start gap-2">
                <Tick02Icon size={14} className="mt-0.5 shrink-0 text-muted" aria-hidden />
                <span>
                  {SCOPE_TEXT[s] ? t(SCOPE_TEXT[s]) : s} <code className="ms-1 rounded-[4px] bg-hover px-1 py-px font-mono text-[11px] text-muted">{s}</code>
                </span>
              </li>
            ))}
          </ul>
          <p className="mt-3 text-[12px] text-muted">{t("channels.server.permissionsNote", { platform: info.name })}</p>
        </section>

        <section aria-labelledby={signinH} className={SPLIT_SIDE}>
          <div className="rounded-btn border border-line">
            {stage.name === "done" ? (
              <Connected info={info} channels={stage.channels} reconnected={!!reconnecting} />
            ) : stage.name === "waiting" ? (
              <Waiting info={info} session={stage.session} onCancel={cancel} onResult={onResult} />
            ) : (
              <form
                className="flex flex-col gap-4 p-5"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (server.trim()) void start();
                }}
              >
                <h2 id={signinH} className="font-medium">
                  {t("channels.server.formTitle", { platform: info.name })}
                </h2>
                <TextField
                  label={t("channels.server.addressLabel")}
                  hint={t("channels.server.addressHint")}
                  placeholder={ssi.example}
                  value={server}
                  onChange={(v) => {
                    setServer(v);
                    clearError();
                  }}
                  autoFocus
                  invalid={errorCode === "invalid"}
                />
                {error && (
                  <div className="flex flex-col gap-2">
                    <ErrorNote message={error} />
                    {errorCode !== "invalid" && (
                      <button type="button" className="self-start text-[12px] text-muted underline underline-offset-2 hover:text-ink" onClick={openAdvanced}>
                        {t("channels.server.useTokenInstead")}
                      </button>
                    )}
                  </div>
                )}
                <div className="flex flex-col gap-2 pt-1">
                  <Button type="submit" variant="primary" busy={busy} disabled={!server.trim()} className="w-full">
                    <PlatformGlyphOnDark provider={info.id} />
                    {t("channels.setup.signInWith", { site: info.name })}
                  </Button>
                  <p className="text-center text-[12px] text-muted">{server.trim() ? t("channels.setup.opensBrowser") : t("channels.server.typeAddressFirst")}</p>
                </div>
              </form>
            )}
          </div>
          <p className="mt-3 flex items-start gap-1.5 px-1 text-[12px] text-muted">
            <SquareLock02Icon size={12} className="mt-0.5 shrink-0" aria-hidden />
            {t("channels.server.staysHere", { platform: info.name })}
          </p>
        </section>
      </div>

      <section ref={advancedRef} className="rounded-btn border border-line">
        <button
          type="button"
          aria-expanded={advanced}
          aria-controls="server-token"
          onClick={() => setAdvanced((o) => !o)}
          className="flex w-full items-start gap-3 rounded-btn px-4 py-3.5 text-start hover:bg-subtle"
        >
          <Key01Icon size={15} className="mt-0.5 shrink-0 text-muted" aria-hidden />
          <span className="flex-1">
            <span className="block font-medium">{t("channels.server.advancedTitle")}</span>
            <span className="mt-0.5 block text-muted">{t("channels.server.advancedNote", { platform: info.name })}</span>
          </span>
          <ArrowDown01Icon size={16} className={`mt-0.5 shrink-0 text-muted transition-transform ${advanced ? "rotate-180" : ""}`} aria-hidden />
        </button>
        {advanced && (
          <div id="server-token" className="border-t border-line px-4 py-5">
            <FieldsSetup info={info} reconnecting={reconnecting} />
          </div>
        )}
      </section>
    </div>
  );
}

// ---------------------------------------------------------------- OAuth platforms

/** Where the sign-in happens: Instagram through Facebook signs in on Facebook. */
const signInSite = (info: ProviderInfo) => (info.id === "facebook" || info.sharesAppWith === "facebook" ? "Facebook" : info.name);

/** Who the keys and sign-in go to: Meta for its platforms. */
const META = ["facebook", "instagram", "instagram-facebook", "instagram-unified", "threads"];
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
  /** `chosen`: the sign-in choices this sign-in asked for (`optionalScopes` keys). */
  | { name: "waiting"; session: SignInSession; chosen: string[] }
  | { name: "choose"; session: SignInSession; accounts: PickableAccount[] }
  /** Signed in through Posta's sign-in page: the account is shown and stays off until the user says it is the right one. */
  | { name: "confirm"; channel: Channel }
  | { name: "done"; channels: Channel[] };

function OAuthSetup({ info, reconnecting, options }: { info: ProviderInfo; reconnecting?: Channel; options?: string[] }) {
  const meta = platformMeta(info.id);
  const guide = guideFor(info.id);

  return (
    <div className="flex flex-col gap-section">
      {!reconnecting && (
        <div className="flex flex-col gap-5">
          <ComingLater info={info} />
          <div className="flex flex-wrap items-end gap-x-6 gap-y-3">
            <div className="min-w-0 flex-1">
              <h2 className="text-[20px] leading-[28px] font-semibold tracking-[-0.01em]">{t("channels.setup.ownAppTitle", { company: keysGoTo(info) })}</h2>
              <p className="mt-0.5 text-muted">{meta.portal ? t("channels.setup.ownAppNoteAt", { portal: meta.portal.label }) : t("channels.setup.ownAppNote")}</p>
            </div>
            {meta.portal && (
              <a href={meta.portal.url} target="_blank" rel="noreferrer" className="inline-flex h-8 items-center gap-1.5 rounded-full px-3.5 font-medium shadow-control hover:bg-hover">
                {t("channels.setup.openPortal", { portal: meta.portal.label })}
                <LinkSquare02Icon size={13} aria-hidden />
              </a>
            )}
          </div>
        </div>
      )}

      {/* The limits come before any setup step; the line above already says what Connect with Posta will do. */}
      {guide && <GuideLimits guide={guide} skip={(l) => l.includes("Connect with Posta")} />}

      <OwnKeys info={info} guide={guide} reconnecting={reconnecting} initialOptions={options} />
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
  // Ticked choices whose permission the person says is in their app ("I've
  // added it"); Connect waits for every ticked one.
  const [confirmed, setConfirmed] = useState<string[]>([]);
  // On a reconnect: the choices the channel was granted last time, ticked at the start.
  const [granted, setGranted] = useState<string[]>([]);
  // A sign-in with choices that did not come back, was cancelled or was
  // refused for a permission: what to offer (connect without, or how to add it).
  const [trouble, setTrouble] = useState<{ keys: string[]; message?: string } | null>(null);
  // Choices connected without, because their permissions were not granted.
  const [declined, setDeclined] = useState<DeclinedOption[]>([]);
  const [scrollTo, setScrollTo] = useState<string | null>(null);
  const choiceRefs = useRef<Record<string, HTMLDivElement | null>>({});
  const sessionRef = useRef<string | null>(null);
  const unconfirmed = options.filter((k) => !confirmed.includes(k));

  // Reconnecting: start with only what the platform granted last time (not
  // what was asked for). Choices the screen was opened with stay ticked.
  useEffect(() => {
    if (!reconnecting || !scopeOptions.length) return;
    let live = true;
    api
      .grantedOptions(reconnecting.id)
      .then((keys) => {
        if (!live) return;
        const known = keys.filter((k) => scopeOptions.some((o) => o.key === k));
        setGranted(known);
        setOptions((xs) => [...xs, ...known.filter((k) => !xs.includes(k))]);
        setConfirmed((xs) => [...xs, ...known.filter((k) => !xs.includes(k))]);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [reconnecting?.id, info.id]);

  // "Show me how to add it": once the form is back, bring the steps into view.
  useEffect(() => {
    if (!scrollTo || stage.name !== "keys") return;
    const el = choiceRefs.current[scrollTo];
    el?.scrollIntoView({ block: "center", behavior: "smooth" });
    el?.querySelector<HTMLInputElement>("input[data-confirm]")?.focus({ preventScroll: true });
    setScrollTo(null);
  }, [scrollTo, stage.name]);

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
    t("channels.setup.anyPortNote", { platform: info.name })
  ) : info.oauth?.usesSignInPage ? (
    tr("channels.setup.signInPageNote", {
      site,
      settings: (
        <a href={routeHref({ name: "settings", tab: "general" })} className="underline underline-offset-2">
          {t("channels.setup.settingsLink")}
        </a>
      ),
    })
  ) : null;
  const redirectMissing = pageMissing ? <SignInPageOff info={info} /> : undefined;
  const values_: GuideValues = { ...SITE_VALUES, redirect_uri: redirect };
  const helpFor = (key: string) => guide?.fields.find((f) => f.key === key)?.help;
  const required = info.fields.filter(isRequired);
  // Saved keys (this method's own, or those of the platform it shares a Meta app with) fill empty fields.
  const hasSaved = !!saved?.configured || !!saved?.sharedFrom;
  const missing = required.filter((f) => !values[f.key]?.trim() && !hasSaved);

  const finish = async (channels: Channel[]) => {
    sessionRef.current = null;
    setStage({ name: "done", channels });
    toast(reconnecting ? t("channels.toast.reconnected", { name: channels[0]?.name ?? info.name }) : t("channels.toast.accountsAdded", { count: channels.length, platform: info.name }));
    await reloadChannels();
  };

  const clearError = () => {
    setError(null);
    setErrorCode(null);
  };

  const handleResult = async (session: SignInSession, r: Awaited<ReturnType<typeof api.waitForSignIn>>) => {
    clearError();
    setTrouble(null);
    setDeclined(r.declined);
    if (r.kind === "connected" && info.oauth?.usesSignInPage && !reconnecting) {
      // The sign-in came back through the web page: show whose account it
      // is before anything can be posted to it. Off until confirmed.
      sessionRef.current = null;
      try {
        const off = await api.setChannelDisabled(r.channel.id, true);
        setStage({ name: "confirm", channel: off });
      } catch (e) {
        setStage({ name: "confirm", channel: r.channel });
        setError(errorText(e));
      }
      await reloadChannels();
    } else if (r.kind === "connected") await finish([r.channel]);
    else setStage({ name: "choose", session, accounts: r.accounts });
  };

  const confirmAccount = async (yes: boolean, channel: Channel) => {
    clearError();
    try {
      if (yes) await finish([await api.setChannelDisabled(channel.id, false)]);
      else {
        await api.removeChannel(channel.id);
        setStage({ name: "keys" });
        await reloadChannels();
      }
    } catch (e) {
      setError(errorText(e));
    }
  };

  const start = async (chosen: string[] = options) => {
    // A new attempt: whatever went wrong last time is no longer on screen.
    clearError();
    setTrouble(null);
    setBusy(true);
    try {
      const fields = Object.fromEntries(info.fields.map((f) => [f.key, (values[f.key] ?? "").trim()]));
      const session = await api.startSignIn(info.id, fields, chosen);
      sessionRef.current = session.id;
      clearError();
      setStage({ name: "waiting", session, chosen });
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
          // With choices: a refused permission, a cancel or a time-out offers
          // to connect without them (the core's code says which, never the words).
          const code = e instanceof PostaError ? e.coded?.code : undefined;
          if (chosen.length && code === "sign_in_scope_refused") {
            setTrouble({ keys: chosen, message: errorText(e) });
            return;
          }
          if (chosen.length && (code === "sign_in_cancelled" || code === "sign_in_timed_out")) setTrouble({ keys: chosen });
          setError(errorText(e));
          setErrorCode(api.errorCode(e));
        });
    } catch (e) {
      setError(errorText(e));
      setErrorCode(api.errorCode(e));
    } finally {
      setBusy(false);
    }
  };

  const cancel = async () => {
    const id = sessionRef.current;
    sessionRef.current = null;
    if (stage.name === "waiting" && stage.chosen.length) setTrouble({ keys: stage.chosen });
    setStage({ name: "keys" });
    if (id) await api.cancelSignIn(id).catch(() => {});
  };

  /** "Connect without statistics": the same sign-in again, without those choices. */
  const connectWithout = async (keys: string[]) => {
    const id = sessionRef.current;
    sessionRef.current = null;
    if (id) await api.cancelSignIn(id).catch(() => {});
    const rest = options.filter((k) => !keys.includes(k));
    setOptions(rest);
    await start(rest);
  };

  /** "Show me how to add it": back to the form, the steps open and "I've added it" unticked. */
  const showHow = async (keys: string[]) => {
    const id = sessionRef.current;
    sessionRef.current = null;
    setStage({ name: "keys" });
    setTrouble(null);
    clearError();
    setOptions((xs) => [...xs, ...keys.filter((k) => !xs.includes(k))]);
    setConfirmed((xs) => xs.filter((k) => !keys.includes(k)));
    setGranted((xs) => xs.filter((k) => !keys.includes(k)));
    setScrollTo(keys[0] ?? null);
    if (id) await api.cancelSignIn(id).catch(() => {});
  };

  const choicesOf = (keys: string[]) => scopeOptions.filter((o) => keys.includes(o.key));

  const waiting = stage.name === "waiting" || stage.name === "choose";

  // Side by side when there is room; in a narrow window the sign-in box comes after the steps.
  return (
    <div className="grid-12 gap-y-8">
      <section aria-labelledby="steps-h" className={`${SPLIT_MAIN} [overflow-wrap:anywhere]`}>
        {/* The page's own heading names this path; the steps keep a heading for screen readers. */}
        <h2 id="steps-h" className={reconnecting ? "font-medium" : "sr-only"}>
          {reconnecting ? t("channels.setup.signInAgain", { platform: info.name }) : t("channels.setup.setUpOwnApp")}
        </h2>
        {reconnecting && <p className="mt-1 text-muted">{t("channels.setup.askedToSignIn", { platform: info.name })}</p>}
        {guide ? (
          <>
            <GuideBefore guide={guide} />
            <GuideSteps guide={guide} values={values_} options={options} redirectNote={redirectNote} redirectMissing={redirectMissing} activeIndex={waiting ? visibleSteps(guide, options).length - 1 : null} />
            <GuideTroubleshooting guide={guide} values={values_} />
          </>
        ) : (
          <>
            {meta.needs && <p className="mt-1 text-muted">{t("channels.setup.youNeed", { needs: meta.needs })}</p>}
            <PortalLink meta={meta} />
            <StepList
              items={oauthSteps(info).map((s, i, all) => ({
                text: s.text,
                extra: s.redirect ? <CopyBox value={redirect} note={redirectNote} label={t("channels.setup.copyRedirect")} missing={redirectMissing} /> : null,
                done: stage.name === "done" || (i < all.length - 1 && stage.name !== "keys"),
                active: waiting && i === all.length - 1,
              }))}
            />
          </>
        )}
      </section>

      <section aria-labelledby="signin-h" className={SPLIT_SIDE}>
        <div className="rounded-btn border border-line">
          {stage.name === "done" ? (
            <Connected info={info} channels={stage.channels} reconnected={!!reconnecting} declined={declined} />
          ) : stage.name === "confirm" ? (
            <ConfirmAccount info={info} channel={stage.channel} error={error} onAnswer={(yes) => confirmAccount(yes, stage.channel)} />
          ) : stage.name === "waiting" ? (
            <Waiting
              info={info}
              session={stage.session}
              onCancel={cancel}
              onResult={(r) => void handleResult(stage.session, r)}
              chosen={choicesOf(stage.chosen.filter((k) => !granted.includes(k)))}
              onWithout={(keys) => void connectWithout(keys)}
              onShowHow={(keys) => void showHow(keys)}
            />
          ) : stage.name === "choose" ? (
            <ChooseAccounts info={info} session={stage.session} accounts={stage.accounts} onDone={finish} onCancel={cancel} />
          ) : (
            <form
              className="flex flex-col gap-4 p-5"
              onSubmit={(e) => {
                e.preventDefault();
                if (!missing.length && !unconfirmed.length) void start();
              }}
            >
              <h2 id="signin-h" className="font-medium">
                {t("channels.setup.pasteAppKeys")}
              </h2>
              {saved?.configured && <p className="-mt-2 text-[12px] text-muted">{t("channels.setup.keysSaved")}</p>}
              {!saved?.configured && saved?.sharedFrom && (
                <p className="-mt-2 text-[12px] text-muted">
                  {t("channels.setup.sharedKeys", { platform: saved.sharedFrom })}
                </p>
              )}
              {info.fields.map((f, i) => (
                <TextField
                  key={f.key}
                  label={isRequired(f) ? f.label : t("channels.setup.optionalField", { label: f.label })}
                  kind={f.kind}
                  hint={helpFor(f.key) ?? f.hint}
                  placeholder={hasSaved && f.kind === "password" ? t("channels.setup.savedPlaceholder") : (f.defaultValue ?? undefined)}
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
                <ScopeChoice
                  key={o.key}
                  option={o}
                  site={site}
                  platform={info.name}
                  checked={options.includes(o.key)}
                  confirmed={confirmed.includes(o.key)}
                  granted={granted.includes(o.key)}
                  boxRef={(el) => {
                    choiceRefs.current[o.key] = el;
                  }}
                  onToggle={(on) => {
                    setOptions((xs) => (on ? [...xs, o.key] : xs.filter((x) => x !== o.key)));
                    if (!on) setGranted((xs) => xs.filter((x) => x !== o.key));
                    clearError();
                    setTrouble(null);
                  }}
                  onConfirm={(on) => setConfirmed((xs) => (on ? [...xs, o.key] : xs.filter((x) => x !== o.key)))}
                />
              ))}
              {trouble && (
                <ScopeTrouble
                  site={site}
                  chosen={choicesOf(trouble.keys)}
                  message={trouble.message}
                  after
                  onWithout={(keys) => void connectWithout(keys)}
                  onShowHow={(keys) => void showHow(keys)}
                />
              )}
              {error && (errorCode === "sign_in_page_missing" ? <SignInPageOff info={info} /> : <ErrorNote message={error} />)}
              {pageMissing && !error && <SignInPageOff info={info} />}
              <div className="flex flex-col gap-2 pt-1">
                <Button type="submit" variant="primary" busy={busy} disabled={missing.length > 0 || !!pageMissing || unconfirmed.length > 0} className="w-full">
                  <PlatformGlyphOnDark provider={site === "Facebook" ? "facebook" : info.id} />
                  {t("channels.setup.signInWith", { site })}
                </Button>
                <p className="text-center text-[12px] text-muted">
                  {pageMissing
                    ? t("channels.setup.turnPageOn")
                    : missing.length
                    ? t("channels.setup.stillToFill", { missing: missing.length, total: required.length })
                    : unconfirmed.length
                    ? t("channels.scope.confirmFirst", { label: choicesOf(unconfirmed)[0]?.label ?? "" })
                    : info.accountSelection
                      ? t("channels.setup.opensBrowserChoose")
                      : t("channels.setup.opensBrowser")}
                </p>
              </div>
            </form>
          )}
        </div>
        <p className="mt-3 flex items-start gap-1.5 px-1 text-[12px] text-muted">
          <SquareLock02Icon size={12} className="mt-0.5 shrink-0" aria-hidden />
          {t("channels.setup.keysAndSignInStay", { recipient: keysGoTo(info) })}
        </p>
      </section>
    </div>
  );
}

/** The setup guides, where `ScopeOption.guideAnchor` points. */
const GUIDES_URL = "https://github.com/trongawesome/posta/blob/HEAD/docs/guides/";

/** Permission names in a sentence ("a, b and c"), the language's way. */
const listOf = (names: string[]) => new Intl.ListFormat(currentLanguage(), { type: "conjunction" }).format(names);

/** The developer app a choice's permissions go in, in words. */
const appOf = (chosen: ScopeOption[]) => chosen.find((o) => o.app)?.app ?? t("channels.scope.yourApp");

/**
 * A sign-in choice that asks for more permissions. Ticked, it shows what to
 * do in the developer app first (the core's steps), and Connect waits for
 * "I've added it": a permission the app lacks makes the platform stop the
 * whole sign-in on its own page.
 */
function ScopeChoice({
  option,
  site,
  platform,
  checked,
  confirmed,
  granted,
  boxRef,
  onToggle,
  onConfirm,
}: {
  option: ScopeOption;
  site: string;
  platform: string;
  checked: boolean;
  confirmed: boolean;
  granted: boolean;
  boxRef: (el: HTMLDivElement | null) => void;
  onToggle: (on: boolean) => void;
  onConfirm: (on: boolean) => void;
}) {
  const stepsId = useId();
  const steps = option.steps ?? [];
  return (
    <div ref={boxRef} className={`rounded-btn border ${checked ? "border-line-strong" : "border-line"}`}>
      <label className="flex items-start gap-2.5 px-3 py-2.5">
        <input type="checkbox" className="mt-0.5 accent-ink" checked={checked} onChange={(e) => onToggle(e.target.checked)} aria-describedby={checked && !granted ? stepsId : undefined} />
        <span className="flex-1">
          <span className="block font-medium">{option.label}</span>
          {/* Ticked, the steps below replace the hint. */}
          {(!checked || granted) && <span className="mt-0.5 block text-[12px] text-muted">{granted && checked ? t("channels.scope.grantedBefore", { platform }) : option.hint}</span>}
        </span>
      </label>
      {checked && !granted && (
        <div id={stepsId} className="mx-2 mb-2 flex flex-col gap-2.5 rounded-btn bg-warn-bg px-3 py-2.5">
          <div>
            <p className="font-medium text-ink">{t("channels.scope.firstTitle", { app: appOf([option]) })}</p>
            <p className="mt-0.5 text-[12px] text-ink-soft">{t("channels.scope.firstBody", { site })}</p>
          </div>
          {steps.length > 0 && (
            <ol className="flex flex-col gap-1">
              {steps.map((s, i) => (
                <li key={i} className="flex gap-2 text-[12px] text-ink-soft">
                  <span className="w-3.5 shrink-0 text-end font-medium text-ink tabular-nums" aria-hidden>
                    {i + 1}.
                  </span>
                  <span className="min-w-0 flex-1">{s}</span>
                </li>
              ))}
            </ol>
          )}
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-[12px] text-muted">{t("channels.scope.permissionLabel")}</span>
            {option.scopes.map((s) => (
              <PermissionChip key={s} name={s} />
            ))}
          </div>
          {option.guideAnchor && (
            <a href={GUIDES_URL + option.guideAnchor} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 self-start text-[12px] text-ink underline underline-offset-2">
              {t("channels.scope.guideLink")}
              <LinkSquare02Icon size={11} aria-hidden />
            </a>
          )}
          <label className="flex items-center gap-2 border-t border-line-strong pt-2.5 font-medium">
            <input type="checkbox" data-confirm className="accent-ink" checked={confirmed} onChange={(e) => onConfirm(e.target.checked)} />
            {t("channels.scope.added")}
          </label>
        </div>
      )}
    </div>
  );
}

/** A permission name to copy exactly, as the developer dashboard lists it. */
function PermissionChip({ name }: { name: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      title={t("channels.scope.copyPermission", { permission: name })}
      aria-label={t("channels.scope.copyPermission", { permission: name })}
      onClick={async () => {
        try {
          await navigator.clipboard.writeText(name);
          setCopied(true);
          setTimeout(() => setCopied(false), 1500);
        } catch {
          /* clipboard not available */
        }
      }}
      className="inline-flex h-6 items-center gap-1 rounded-inner border border-line-strong bg-surface px-1.5 font-mono text-[11.5px] text-ink hover:bg-hover"
    >
      {name}
      {copied ? <Tick02Icon size={11} aria-hidden /> : <Copy01Icon size={11} className="text-muted" aria-hidden />}
    </button>
  );
}

/**
 * A sign-in with choices that is still waiting, was cancelled or timed out,
 * or came back refusing a permission: most likely the app lacks one. Offers
 * the same sign-in without the choices, or the steps to add them.
 */
function ScopeTrouble({
  site,
  chosen,
  message,
  after,
  onWithout,
  onShowHow,
}: {
  site: string;
  chosen: ScopeOption[];
  /** The core's message, when the platform said so itself (`sign_in_scope_refused`). */
  message?: string;
  /** The sign-in has ended (cancelled or timed out), rather than still waiting. */
  after?: boolean;
  onWithout: (keys: string[]) => void;
  onShowHow: (keys: string[]) => void;
}) {
  if (!chosen.length) return null;
  const keys = chosen.map((o) => o.key);
  const vars = { site, app: appOf(chosen), permission: listOf(chosen.flatMap((o) => o.scopes)) };
  const one = chosen.length === 1 ? chosen[0] : null;
  const without = !one
    ? t("channels.scope.withoutAll")
    : one.key === "analytics"
      ? t("channels.scope.without.analytics")
      : one.key === "comments"
        ? t("channels.scope.without.comments")
        : t("channels.scope.withoutChoice", { label: one.label });
  return (
    <div role="alert" className="flex flex-col gap-2.5 rounded-btn border border-line-strong bg-warn-bg px-3 py-2.5">
      <p className="text-ink">{message ?? (after ? t("channels.scope.troubleAfter", vars) : t("channels.scope.troubleQuestion", vars))}</p>
      <div className="flex flex-wrap gap-2">
        <Button size="sm" variant="primary" onClick={() => onWithout(keys)}>
          {without}
        </Button>
        <Button size="sm" onClick={() => onShowHow(keys)}>
          {t("channels.scope.showHow")}
        </Button>
      </div>
    </div>
  );
}

/** The sign-in page is turned off in Settings, so this platform can't sign in. */
function SignInPageOff({ info }: { info: ProviderInfo }) {
  return (
    <p className="rounded-btn bg-warn-bg px-3 py-2 text-[12px] text-ink" role="alert">
      {tr("channels.setup.signInPageOff", {
        site: signInSite(info),
        settings: (
          <a href={routeHref({ name: "settings", tab: "general" })} className="font-medium underline underline-offset-2">
            {t("channels.setup.signInPageSettingsLink")}
          </a>
        ),
      })}
    </p>
  );
}

function PlatformGlyphOnDark({ provider }: { provider: string }) {
  return (
    <span className="flex h-4 w-4 items-center justify-center rounded-full bg-surface" aria-hidden>
      <PlatformMark provider={provider} size={12} />
    </span>
  );
}

/** One line on the one-click way that is coming, before the own-app setup that works today. */
function ComingLater({ info }: { info: ProviderInfo }) {
  return (
    <p className="flex items-center gap-2.5 rounded-item bg-side px-3.5 py-2.5 text-ink-soft">
      <SparklesIcon size={15} className="shrink-0 text-muted" aria-hidden />
      <span className="min-w-0 flex-1">{t("channels.setup.comingLater", { reviewer: keysGoTo(info) })}</span>
      <span className="shrink-0 rounded-full border border-line-strong px-2 py-px text-[11px] font-medium text-muted">{t("channels.setup.comingSoon")}</span>
    </p>
  );
}

function PortalLink({ meta }: { meta: ReturnType<typeof platformMeta> }) {
  if (!meta.portal) return null;
  return (
    <a
      href={meta.portal.url}
      target="_blank"
      rel="noreferrer"
      className="mt-3 inline-flex h-8 items-center gap-1.5 rounded-btn border border-line-strong px-3 font-medium hover:bg-hover"
    >
      {t("channels.setup.openPortal", { portal: meta.portal.label })}
      <LinkSquare02Icon size={13} aria-hidden />
    </a>
  );
}

function Waiting({
  info,
  session,
  onCancel,
  onResult,
  chosen = [],
  onWithout,
  onShowHow,
}: {
  info: ProviderInfo;
  session: SignInSession;
  onCancel: () => void;
  onResult: (r: Awaited<ReturnType<typeof api.waitForSignIn>>) => void;
  /** The sign-in choices this sign-in asked for. */
  chosen?: ScopeOption[];
  onWithout?: (keys: string[]) => void;
  onShowHow?: (keys: string[]) => void;
}) {
  // Asking for a permission the platform hasn't granted before: Facebook
  // may show "Invalid Scopes" on its own page, which never comes back to
  // Posta, so the way out is shown from the start rather than after a wait.
  const slow = chosen.length > 0;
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
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex flex-col gap-4 p-5" role="status" aria-live="polite">
      <div className="flex items-start gap-3">
        <Loading03Icon size={18} className="mt-0.5 shrink-0 animate-spin text-muted" aria-hidden />
        <div>
          <p className="font-medium">{t("channels.waiting.title")}</p>
          <p className="mt-0.5 text-muted">{t("channels.waiting.body", { site: signInSite(info) })}</p>
        </div>
      </div>
      <div className="flex gap-2">
        <Button onClick={() => void api.openSignInPage(session)}>
          {t("channels.waiting.openAgain")}
          <LinkSquare02Icon size={13} aria-hidden />
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          {t("common.cancel")}
        </Button>
      </div>
      {slow && onWithout && onShowHow && <ScopeTrouble site={signInSite(info)} chosen={chosen} onWithout={onWithout} onShowHow={onShowHow} />}
      <div className="border-t border-line pt-3">
        {!pasting ? (
          <button type="button" className="text-[12px] text-muted underline underline-offset-2 hover:text-ink" onClick={() => setPasting(true)}>
            {t("channels.waiting.pasteInstead")}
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
              {t("channels.waiting.addressLabel")}
            </label>
            <p className="text-[12px] text-muted">{t("channels.waiting.addressHelp")}</p>
            <input
              id={inputId}
              autoFocus
              value={url}
              onChange={(e) => {
                setUrl(e.target.value);
                setError(null);
              }}
              // i18n-ignore: an example web address, not words
              placeholder={`${session.redirectUri}?code=…`}
              spellCheck={false}
              aria-invalid={!!error || undefined}
              className={`h-9 rounded-btn border bg-field px-3 font-mono text-[12px] outline-none focus:border-ink ${error ? "border-st-failed" : "border-line-strong"}`}
            />
            {error && <ErrorNote message={error} />}
            <div>
              <Button type="submit" variant="primary" busy={busy} disabled={!url.trim()}>
                {t("channels.waiting.continue")}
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
      setError(errorText(e));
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
        <legend className="font-medium">{meta.picker ?? t("channels.choose.title")}</legend>
        <p className="mt-0.5 text-muted">{t("channels.choose.body")}</p>
        {accounts.length === 0 ? (
          <p className="mt-3 rounded-btn border border-line px-3 py-3 text-muted">
            {t("channels.choose.nothingListed", { platform: info.name })}
          </p>
        ) : (
          <div className="mt-3 flex flex-col gap-1.5">
            {accounts.map((a) => {
              const on = chosen.includes(a.id);
              return (
                <label key={a.id} className={`flex items-center gap-3 rounded-btn border px-3 py-2.5 ${on ? "border-ink" : "border-line hover:border-line-strong"}`}>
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
          {chosen.length > 1 ? t("channels.choose.connectCount", { count: chosen.length }) : t("channels.choose.connect")}
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          {t("common.cancel")}
        </Button>
      </div>
    </form>
  );
}

/** After a sign-in through Posta's sign-in page: whose account came back, before Posta posts to it. */
function ConfirmAccount({ info, channel, error, onAnswer }: { info: ProviderInfo; channel: Channel; error: string | null; onAnswer: (yes: boolean) => Promise<void> }) {
  const [busy, setBusy] = useState<"yes" | "no" | null>(null);
  const answer = async (yes: boolean) => {
    setBusy(yes ? "yes" : "no");
    await onAnswer(yes);
    setBusy(null);
  };
  return (
    <div className="flex flex-col gap-4 p-5" role="status">
      <h2 id="signin-h" className="font-medium">
        {t("channels.confirmAccount.title")}
      </h2>
      <div className="flex items-center gap-3 rounded-btn border border-line px-3 py-2.5">
        <Avatar channel={channel} size={36} />
        <span className="min-w-0 flex-1">
          <span className="block truncate font-medium">{channel.name}</span>
          {channel.username && <span className="block truncate text-[12px] text-muted">@{channel.username}</span>}
        </span>
      </div>
      <p className="text-muted">{t("channels.confirmAccount.body", { platform: info.name })}</p>
      {error && <ErrorNote message={error} />}
      <div className="flex gap-2">
        <Button variant="primary" busy={busy === "yes"} disabled={!!busy} onClick={() => void answer(true)}>
          {t("channels.confirmAccount.yes")}
        </Button>
        <Button variant="ghost" busy={busy === "no"} disabled={!!busy} onClick={() => void answer(false)}>
          {t("channels.confirmAccount.no")}
        </Button>
      </div>
    </div>
  );
}

function Connected({ info, channels, reconnected, declined = [] }: { info: ProviderInfo; channels: Channel[]; reconnected: boolean; declined?: DeclinedOption[] }) {
  const first = channels[0];
  return (
    <div className="flex flex-col items-center gap-3 px-6 py-10 text-center" role="status">
      <span className="flex h-10 w-10 items-center justify-center rounded-full bg-ok-bg text-st-published">
        <Tick02Icon size={20} aria-hidden />
      </span>
      <div>
        <p className="font-medium">
          {reconnected && first
            ? t("channels.connected.again", { name: first.name })
            : channels.length > 1
              ? t("channels.connected.many", { count: channels.length, platform: info.name })
              : t("channels.connected.one", { platform: info.name })}
        </p>
        <p className="mt-0.5 text-muted">
          {t("channels.connected.postingAs", { accounts: channels.map((c) => (c.username ? `${c.name} (${c.username})` : c.name)).join(", ") })}
        </p>
      </div>
      {declined.map((d) => (
        <p key={d.key} className="rounded-btn border border-line-strong bg-warn-bg px-3 py-2 text-start text-[12px] text-ink">
          {coreMessage(d.message, d.messageCoded)}
        </p>
      ))}
      <div className="mt-2 flex gap-2">
        <Button variant="primary" onClick={() => navigate({ name: "calendar" })}>
          {t("channels.connected.goToCalendar")}
        </Button>
        <Button onClick={() => navigate({ name: "channels" })}>{reconnected ? t("channels.connected.backToChannels") : t("channels.connected.addAnother")}</Button>
      </div>
    </div>
  );
}
