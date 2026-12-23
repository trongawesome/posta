// The only module the UI uses for data. One typed function per Tauri command
// (apps/desktop/src-tauri/src/commands.rs). Inside Tauri it calls
// `invoke(name, { args })`; in a plain browser it uses the in-memory mock in
// ./mock.ts, which takes and returns the same shapes.

import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import { PostaError } from "./errors";
import { mock, onMockChange } from "./mock";
import { onMockAgentProgress } from "./agentMock";
import { appMock } from "./mockApp";
import type {
  AppCredentialStatus,
  Attempt,
  BucketConfig,
  Channel,
  ChannelAnalytics,
  ChannelProblem,
  ChannelRemoval,
  ConnectOutcome,
  CopyPost,
  Customer,
  Feed,
  FeedCheck,
  FeedInput,
  LocalApiChange,
  LocalApiStatus,
  Webhook,
  WebhookDelivery,
  WebhookInput,
  Held,
  LateAction,
  Media,
  MentionSearch,
  NewPost,
  Page,
  Post,
  PostFamily,
  PostAnalytics,
  PostPatch,
  PostQuery,
  PostSet,
  PostSetInput,
  PostStatus,
  PlatformPostList,
  RelayCheck,
  RelayForget,
  RelayRoute,
  RelaySetupGuide,
  RelayStatus,
  ProviderInfo,
  Repeat,
  SchedulerStatus,
  SendFrom,
  Series,
  SeriesChange,
  SeriesCreated,
  SeriesPatch,
  SettingField,
  Signature,
  SignatureInput,
  SignInResult,
  SignInSession,
  StorageSettings,
  Tag,
  TagInput,
  Template,
  TemplateInput,
  ThreadEdit,
} from "./types";
import type { EmailSettings, NotificationSettings, OpenTarget, Theme, TimeZoneSetting } from "./types";

import type { AgentApplied, AgentInfo, AgentItem, AgentProgress, AgentThread, AgentThreadInfo } from "./agentTypes";
import type { AiDraft, AiGenerate, AiImageRequest, AiRewrite, AiSettings, AiSettingsInput, AiSplit, AiTestResult, AiThread, AppleStatus, AssistantSetup, CliTool, CommandReport, ImageAiInput, LocalDetection, SetupReport, ToolDetection } from "./aiTypes";

export { PostaError, errorCode } from "./errors";
import { coreText, t } from "../i18n";

export const inTauri: boolean = typeof window !== "undefined" && isTauri();

type Mock = typeof mock;

/** What a command rejects with: `{ code, message }` from the Rust side, or a plain string from Tauri itself. */
function toError(e: unknown): Error {
  if (e instanceof Error) return e;
  if (typeof e === "string") return new PostaError("unknown", e);
  if (e && typeof e === "object" && "message" in e) {
    const o = e as { code?: unknown; message?: unknown; coded?: unknown };
    const coded = o.coded && typeof o.coded === "object" ? (o.coded as { code: string; params: Record<string, unknown> }) : null;
    return new PostaError(typeof o.code === "string" ? o.code : "unknown", String(o.message), coded);
  }
  return new PostaError("unknown", String(e));
}

async function call<K extends keyof Mock>(name: K, args: Parameters<Mock[K]>[0] | Record<string, never> = {}): Promise<Awaited<ReturnType<Mock[K]>>> {
  if (inTauri) {
    try {
      return (await invoke(name, { args })) as Awaited<ReturnType<Mock[K]>>;
    } catch (e) {
      throw toError(e);
    }
  }
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  return (mock[name] as (a: any) => any)(args);
}

// ---------------------------------------------------------------- commands

export const providers = (): Promise<ProviderInfo[]> => call("providers");
export const channels = (): Promise<Channel[]> => call("channels");
export const addChannel = (provider: string, fields: Record<string, string>): Promise<Channel> =>
  call("add_channel", { provider, fields });
/**
 * Removes a channel and its posts. Where the platform documents a way
 * (ProviderInfo.revokesAccess), Posta first asks it to end Posta's access;
 * the result says whether that worked.
 */
/** The platform that already holds a scheduled post, or null. */
export const heldBy = (postId: string): Promise<Held | null> => call("held_by", { id: postId });
/** How many of a channel's scheduled posts its platform publishes even when the channel is removed. */
export const heldCount = (channelId: string): Promise<number> => call("held_count", { id: channelId });
export const removeChannel = (id: string): Promise<ChannelRemoval> => call("disconnect_channel", { id });

export const createPost = (post: NewPost): Promise<Post[]> => call("create_post", post);
export const updatePost = (id: string, patch: PostPatch): Promise<Post> => call("update_post", { id, patch });
export const deletePost = (id: string): Promise<void> => call("delete_post", { id });
export const getPost = (id: string): Promise<Post> => call("get_post", { id });
/**
 * Posts whose time is within [from, to]; either bound may be left out. `tag`: only posts carrying it (case ignored).
 * `search`: words to find (case ignored) in the text, a reply's text, the channel's name or a tag.
 */
export const listPosts = (from?: Date | null, to?: Date | null, status?: PostStatus | null, tag?: string | null, search?: string | null): Promise<Post[]> =>
  call("list_posts", { from: from?.toISOString() ?? null, to: to?.toISOString() ?? null, status: status ?? null, tag: tag ?? null, search: search?.trim() || null });

export const importMedia = (path: string): Promise<Media> => call("import_media", { path });
export const listMedia = (): Promise<Media[]> => call("list_media");
export const deleteMedia = (id: string): Promise<void> => call("delete_media", { id });

export const schedulerStatus = (): Promise<SchedulerStatus> => call("scheduler_status");
export const latePosts = (): Promise<Post[]> => call("late_posts");
export const resolveLate = (id: string, action: LateAction): Promise<Post> => call("resolve_late", { id, action });

/** Minutes late a post may be and still be sent without asking. */
export const lateWindowMinutes = (): Promise<number> => call("late_window_minutes");
export const setLateWindowMinutes = (minutes: number): Promise<void> => call("set_late_window_minutes", { minutes });

/** Turn a channel off (nothing is sent to it) or back on. */
export const setChannelDisabled = (id: string, disabled: boolean): Promise<Channel> => call("set_channel_disabled", { id, disabled });
/** The send attempts recorded for a post, oldest first. */
export const attempts = (postId: string): Promise<Attempt[]> => call("attempts", { id: postId });
/** The account's latest posts on the post's platform (reads only). goAhead: the person asked, on a platform that charges for reads. */
export const platformPosts = (id: string, opts: { goAhead?: boolean; refresh?: boolean } = {}): Promise<PlatformPostList> =>
  call("platform_posts", { id, goAhead: opts.goAhead ?? false, refresh: opts.refresh ?? false });
/** Records the post as the one already on the platform (nothing is sent). Ask the person first. */
export const linkPlatformPost = (id: string, remoteId: string): Promise<Post> => call("link_platform_post", { id, remoteId });
/** "It did not go out": a needs_review post back to a draft. */
/** A post waiting for review that did not go out: back to a draft, or scheduled again at `at`. */
export const markNotPublished = (id: string, at: Date | null = null): Promise<Post> =>
  call("mark_not_published", { id, status: at ? "scheduled" : "draft", publishAt: at ? at.toISOString() : null });
/** Changes the text of a published post on the platform (sent once). Ask the person first. */
export const editLivePost = (id: string, content: string): Promise<Post> => call("edit_live_post", { id, content });

// ---------------------------------------------------------------- browser sign-in (posta-core 0.2)

async function providerInfo(id: string): Promise<ProviderInfo> {
  const p = (await providers()).find((x) => x.id === id);
  if (!p) throw new PostaError("invalid", `Unknown platform \`${id}\``);
  return p;
}

/** The redirect address the user registers in their developer app (ProviderInfo.oauth). */
export async function oauthRedirectUri(provider: string): Promise<string> {
  const p = await providerInfo(provider);
  if (!p.oauth) throw new PostaError("invalid", `${p.name} doesn’t sign in through the browser`);
  return p.oauth.redirectUri;
}

/** Whether app keys are saved for an oauth provider, with the non-secret ones to pre-fill. */
export const oauthApp = (provider: string): Promise<AppCredentialStatus> => call("oauth_app", { provider });

/**
 * Starts signing in with the user's own app keys (core `begin_connect`) and
 * opens the platform's sign-in page in the browser. Wait for the result with
 * `waitForSignIn`. Empty fields fall back to the keys saved from an earlier
 * sign-in. Reconnecting needs nothing extra: signing in to the same account
 * updates its channel and clears "needs reconnecting".
 */
/** `options`: keys of the provider's `oauth.optionalScopes` the person turned on. */
export async function startSignIn(provider: string, fields: Record<string, string>, options: string[] = []): Promise<SignInSession> {
  const start = await call("begin_connect", { provider, appFields: fields, options });
  const session: SignInSession = { id: start.sessionId, authorizeUrl: start.authUrl, redirectUri: start.redirectUri };
  await openSignInPage(session);
  return session;
}

/**
 * Starts signing in on the person's own server (Mastodon, core
 * `begin_server_connect`): Posta registers itself there and the server's
 * sign-in page opens in the browser. Then `waitForSignIn`, as above.
 */
export async function startServerSignIn(provider: string, server: string): Promise<SignInSession> {
  const start = await call("begin_server_connect", { provider, server });
  const session: SignInSession = { id: start.sessionId, authorizeUrl: start.authUrl, redirectUri: start.redirectUri };
  await openSignInPage(session);
  return session;
}

/** Opens (again) the sign-in page of a session. The browser mock has no real page to open. */
export async function openSignInPage(session: SignInSession) {
  if (inTauri) await openExternal(session.authorizeUrl);
}

function toResult(o: ConnectOutcome): SignInResult {
  const declined = o.declined ?? [];
  return o.status === "connected" ? { kind: "connected", channel: o.channel, declined } : { kind: "choose", accounts: o.accounts, declined };
}

/** The sign-in choices a channel was granted last time (`optionalScopes` keys), to start a reconnect with. */
export const grantedOptions = (id: string): Promise<string[]> => call("granted_options", { id });

/**
 * Resolves when the browser comes back to Posta; rejects if sign-in fails, times
 * out or is cancelled (code "connect"). The wait runs in the backend's async
 * runtime, so the window stays responsive; `cancelSignIn` ends it.
 */
export const waitForSignIn = async (sessionId: string): Promise<SignInResult> => toResult(await call("finish_connect", { sessionId }));
/** Finishes sign-in with the address the browser ended up on, pasted by the user. */
export const finishSignInFromUrl = async (sessionId: string, url: string): Promise<SignInResult> =>
  toResult(await call("finish_connect_with_url", { sessionId, url }));
/** Ends a sign-in. Ending one that already ended is fine. */
export const cancelSignIn = (sessionId: string): Promise<void> => call("cancel_connect", { sessionId });
/** After sign-in: connect the chosen Pages or accounts, one channel each. */
export const chooseAccounts = (sessionId: string, accountIds: string[]): Promise<Channel[]> => call("choose_accounts", { sessionId, accountIds });
/** After sign-in: connect one chosen Page or account. */
export const chooseAccount = async (sessionId: string, accountId: string): Promise<Channel> => (await chooseAccounts(sessionId, [accountId]))[0];

// ---------------------------------------------------------------- media hosting

const toStorage = (b: BucketConfig): StorageSettings => ({
  endpoint: b.endpoint,
  region: b.region,
  bucket: b.bucket,
  accessKey: b.accessKeyId,
  secretKey: b.secretAccessKey,
  publicUrl: b.publicBaseUrl ?? null,
  virtualHostStyle: b.virtualHostStyle ?? null,
});

const toBucket = (s: StorageSettings): BucketConfig => ({
  endpoint: s.endpoint,
  region: s.region,
  bucket: s.bucket,
  accessKeyId: s.accessKey,
  // Empty keeps the saved secret.
  secretAccessKey: s.secretKey,
  publicBaseUrl: s.publicUrl?.trim() ? s.publicUrl.trim() : null,
  virtualHostStyle: s.virtualHostStyle ?? null,
});

/** The user's storage bucket for media that needs a public address, or null. The secret comes back empty. */
export const storageSettings = async (): Promise<StorageSettings | null> => {
  const b = await call("media_bucket");
  return b ? toStorage(b) : null;
};
/** Checks and saves the bucket settings. An empty secret keeps the saved one. */
export const saveStorageSettings = async (settings: StorageSettings): Promise<void> => {
  await call("set_media_bucket", { config: toBucket(settings) });
};
/** Uploads, fetches and deletes a small test file. Resolves with a sentence to show, or rejects with the reason. */
export const testStorage = async (settings: StorageSettings): Promise<{ message: string }> => {
  // The core returns only the host it fetched from: the link itself is
  // signed and must not be shown.
  await call("test_media_bucket", { config: toBucket(settings) });
  return { message: t("api.storageTestWorked") };
};
export const clearStorageSettings = (): Promise<void> => call("clear_media_bucket");

// ------------------------------------------------- relay (computer off, 0.19)

/** The relay as Posta last saw it (no network). */
export const relayStatus = (): Promise<RelayStatus> => call("relay_status");
/** The setup steps and the pre-filled Cloudflare token link. */
export const relaySetupGuide = (): Promise<RelaySetupGuide> => call("relay_setup_guide");
/** Checks the Cloudflare token, deploys the relay in that account and tests it. The token stays in the keychain. */
export const relayConnect = (token: string, accountId?: string | null): Promise<RelayStatus> =>
  call("relay_connect", { token, accountId: accountId ?? null });
/** Deploys the relay this Posta carries (same keys, same storage). */
export const relayUpdate = (): Promise<RelayStatus> => call("relay_update");
/** Reaches the relay, runs its self-test and brings results home. */
export const relayCheck = (): Promise<RelayCheck> => call("relay_check");
/** Takes every post back, then deletes the relay and its storage. */
export const relayRemove = (): Promise<void> => call("relay_remove");
/** "Forget this relay": everything comes back without the relay confirming. */
export const relayForget = (): Promise<RelayForget> => call("relay_forget");
/** "Use the relay when possible". */
export const setRelayAuto = (on: boolean): Promise<void> => call("set_relay_auto", { on });
/** Where a saved post is sent from and why. */
export const relayRoute = (id: string): Promise<RelayRoute> => call("relay_route", { id });

// ---------------------------------------------------------------- post checks

/** Per-post options for a platform (privacy, comments and so on): ProviderInfo.settingsFields. */
export const postSettingsFields = async (provider: string): Promise<SettingField[]> => (await providerInfo(provider)).settingsFields;

/** Choices of a setting whose list comes from the account (SettingField.optionsTool). */
export async function settingOptions(channelId: string, tool: string): Promise<{ value: string; label: string }[]> {
  const out = await call("run_provider_tool", { channelId, tool, input: {} });
  if (!Array.isArray(out)) return [];
  return out
    .filter((o): o is { value: unknown; label: unknown } => !!o && typeof o === "object" && "value" in o)
    .map((o) => ({ value: String(o.value), label: String(o.label ?? o.value) }));
}

/** Accounts to mention on the channel's platform (search_mentions). */
export const searchMentions = (channelId: string, query: string): Promise<MentionSearch> => call("search_mentions", { channelId, query });

/** What TikTok's posting screen must show for the account (the core's `creator_info` tool). */
export interface CreatorInfo {
  nickname: string | null;
  username: string | null;
  avatarUrl: string | null;
  privacyLevelOptions: { value: string; label: string }[];
  commentDisabled: boolean;
  duetDisabled: boolean;
  stitchDisabled: boolean;
  maxVideoPostDurationSec: number | null;
}

/** Runs the provider's `creator_info` tool for a channel. */
export async function creatorInfo(channelId: string): Promise<CreatorInfo> {
  const o = (await call("run_provider_tool", { channelId, tool: "creator_info", input: {} })) as Record<string, unknown> | null;
  const str = (v: unknown) => (typeof v === "string" && v ? v : null);
  const opts = Array.isArray(o?.privacyLevelOptions) ? (o!.privacyLevelOptions as { value: unknown; label?: unknown }[]) : [];
  return {
    nickname: str(o?.nickname),
    username: str(o?.username),
    avatarUrl: str(o?.avatarUrl),
    privacyLevelOptions: opts.map((x) => ({ value: String(x.value), label: String(x.label ?? x.value) })),
    commentDisabled: o?.commentDisabled === true,
    duetDisabled: o?.duetDisabled === true,
    stitchDisabled: o?.stitchDisabled === true,
    maxVideoPostDurationSec: typeof o?.maxVideoPostDurationSec === "number" ? o.maxVideoPostDurationSec : null,
  };
}

/** Runs every check create_post would run, without saving. Resolves on success. */
export const validatePost = (post: NewPost): Promise<void> => call("validate_post", post);

/** The post setting a core message is about (crates/posta-core/src/messages.rs codes). */
const PROBLEM_FIELDS: Record<string, string> = {
  tiktok_choose_audience: "privacy_level",
  tiktok_title_too_long: "title",
  youtube_title_characters: "title",
  youtube_tags_too_long: "tags",
  pinterest_link: "link",
  pinterest_board_number: "board",
};

/** The DOM id of a channel's post setting, so a problem can point at it. */
export const settingDomId = (channelId: string, key: string) => `setting-${channelId}-${key}`;

/**
 * Every problem of a post, per channel (core validate_post_all), so each can
 * be shown next to the channel it concerns. Channels with no problem map to
 * null. Several problems are joined into one message, thread replies named.
 */
export async function problemsByChannel(post: NewPost): Promise<Record<string, ChannelProblem | null>> {
  let checks;
  try {
    checks = await call("validate_post_all", post);
  } catch (e) {
    // A problem with the whole post (a time in the past): show it on every channel.
    const p = { code: e instanceof PostaError ? e.code : "unknown", message: (e as Error).message, coded: e instanceof PostaError ? e.coded : null };
    return Object.fromEntries(post.channelIds.map((id) => [id, p]));
  }
  return Object.fromEntries(
    checks.map((c) => {
      if (!c.problems.length) return [c.channelId, null];
      const message = c.problems.map((p) => (p.postIndex ? t("api.threadPostProblem", { n: p.postIndex + 1, message: coreText(p.code, p.message, p.coded) }) : coreText(p.code, p.message, p.coded))).join(" ");
      const fields = c.problems.flatMap((p) => (p.coded && PROBLEM_FIELDS[p.coded.code] ? [PROBLEM_FIELDS[p.coded.code]] : []));
      return [c.channelId, { code: c.problems[0].code, message, fields }];
    }),
  );
}

/** Where each channel's post would be sent from if it were saved now: `{channelId: sendFrom}`. */
export const predictSendFrom = (post: NewPost): Promise<Record<string, SendFrom>> => call("predict_send_from", post);

/** A post's whole thread, root first, whichever post of it `postId` is. Replies carry their `delayMinutes`. */
/** A post's thread and the same post on its other channels. */
export const postFamily = (postId: string): Promise<PostFamily> => call("post_family", { id: postId });
export const threadOf = async (postId: string): Promise<Post[]> => (await call("post_family", { id: postId })).thread;

/**
 * Replaces the replies of a saved thread (everything after the root) with
 * `items`, in order, in one step (core save_thread): items with an id are
 * kept and edited, the others added, replies left out deleted. Refused once
 * part of the thread is published. Resolves with the whole thread.
 */
export const saveThread = (rootId: string, items: ThreadEdit[]): Promise<Post[]> => call("save_thread", { rootId, items });

// ---------------------------------------------------------------- recurring posts (additions 0.5)

/**
 * Creates a recurring post: `post` must be scheduled (its publishAt is the
 * first time). The first occurrence is created now, the next ones as their
 * time comes; times missed while Posta was closed become late posts.
 */
export const createSeries = (post: NewPost, repeat: Repeat, tags: string[] = []): Promise<SeriesCreated> =>
  call("create_series", { post, repeat, tags });
export const getSeries = (id: string): Promise<Series> => call("get_series", { id });
export const listSeries = (): Promise<Series[]> => call("list_series");
/** Changes the whole series: upcoming occurrences not edited on their own and not held by the platform are replaced. */
export const updateSeries = (id: string, patch: SeriesPatch): Promise<SeriesChange> => call("update_series", { id, patch });
/** Stops a series: unsent occurrences are deleted, sent ones stay in the history. */
export const stopSeries = (id: string): Promise<SeriesChange> => call("stop_series", { id });

// ---------------------------------------------------------------- copies and tags (additions 0.5)

/** Republish (sent, failed or needs-review posts) or duplicate (any post) as a new linked post, a draft by default. */
export const copyPost = (id: string, copy: CopyPost = {}): Promise<Post[]> => call("copy_post", { id, copy });
/** Sets a post's tags by name (on every channel of its group); unknown names are created. */
export const setPostTags = (id: string, tags: string[]): Promise<Post> => call("set_post_tags", { id, tags });
export const listTags = (): Promise<Tag[]> => call("list_tags");
export const saveTag = (tag: TagInput): Promise<Tag> => call("save_tag", { tag });
export const deleteTag = (id: string): Promise<void> => call("delete_tag", { id });

// ---------------------------------------------------------------- library (additions 0.5)

export const listTemplates = (): Promise<Template[]> => call("list_templates");
export const saveTemplate = (template: TemplateInput): Promise<Template> => call("save_template", { template });
export const deleteTemplate = (id: string): Promise<void> => call("delete_template", { id });

export const listSignatures = (): Promise<Signature[]> => call("list_signatures");
/** Turning auto-add on turns it off for the other signature of the same scope. */
export const saveSignature = (signature: SignatureInput): Promise<Signature> => call("save_signature", { signature });
export const deleteSignature = (id: string): Promise<void> => call("delete_signature", { id });

export const listSets = (): Promise<PostSet[]> => call("list_sets");
export const saveSet = (set: PostSetInput): Promise<PostSet> => call("save_set", { set });
export const deleteSet = (id: string): Promise<void> => call("delete_set", { id });

// ---------------------------------------------------------------- sign-in page

/** The address of Posta's sign-in page in effect, or null when it is turned off. */
export const signInPageUrl = (): Promise<string | null> => call("sign_in_page_url");
/** Saves an https:// address, turns the page off with "", or goes back to the built-in address with null. Resolves with the address now in effect. */
export const setSignInPageUrl = (url: string | null): Promise<string | null> => call("set_sign_in_page_url", { url });

/** A channel's statistics over the last `days` days, read live from the platform (kept for an hour unless `refresh`). */
export const channelAnalytics = (channelId: string, days: number, refresh = false): Promise<ChannelAnalytics> =>
  call("channel_analytics", { channelId, days, refresh });
/** A published post's statistics. */
export const postAnalytics = (postId: string, refresh = false): Promise<PostAnalytics> => call("post_analytics", { postId, refresh });
// ---------------------------------------------------------------- channel organization (0.5)

/** Shows the channel under `name` in Posta; null or "" goes back to the platform's name. */
export const setChannelName = (id: string, name: string | null): Promise<Channel> => call("set_channel_name", { id, name });

/**
 * Asks for a picture and shows it for the channel in Posta (the core scales and
 * crops it to a square). Resolves to null when the user cancels.
 */
export async function pickChannelPicture(id: string): Promise<Channel | null> {
  if (inTauri) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({ multiple: false, directory: false, title: t("dialog.choosePicture"), filters: [{ name: t("dialog.pictures"), extensions: ["jpg", "jpeg", "png", "gif", "webp"] }] });
    const path = Array.isArray(picked) ? picked[0] : picked;
    return path ? call("set_channel_picture", { id, path }) : null;
  }
  const file = await new Promise<File | null>((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = "image/*";
    input.onchange = () => resolve(input.files?.[0] ?? null);
    input.addEventListener("cancel", () => resolve(null));
    input.click();
  });
  if (!file) return null;
  const path = await new Promise<string>((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result));
    r.onerror = () => reject(new Error(`Could not read ${file.name}.`));
    r.readAsDataURL(file);
  });
  return call("set_channel_picture", { id, path });
}
/** Goes back to the platform's picture. */
export const resetChannelPicture = (id: string): Promise<Channel> => call("set_channel_picture", { id, path: null });

/** Sets a channel's posting times (minutes after local midnight); null goes back to the defaults. */
export const setTimeSlots = (id: string, slots: number[] | null): Promise<Channel> => call("set_time_slots", { id, slots });

/** The next time slot of these channels (all channels that are on, if none) that none of their posts is at. Never in the past. */
export const nextFreeSlot = async (channelIds: string[]): Promise<Date> => new Date(await call("next_free_slot", { channelIds }));

export const customers = (): Promise<Customer[]> => call("customers");
/** Creates a group, or returns the one with this name (case ignored). */
export const createCustomer = (name: string): Promise<Customer> => call("create_customer", { name });
export const renameCustomer = (id: string, name: string): Promise<Customer> => call("rename_customer", { id, name });
/** Deletes a group. Its channels stay, without a group. */
export const deleteCustomer = (id: string): Promise<void> => call("delete_customer", { id });
/** Puts a channel in a group, or in none with null. */
export const setChannelCustomer = (id: string, customerId: string | null): Promise<Channel> => call("set_channel_customer", { id, customerId });

// ---------------------------------------------------------------- calendar views and search (0.9)

/** A page of posts with every filter of the core's PostQuery (the calendar's list view). */
export const queryPosts = (query: PostQuery): Promise<Page<Post>> => call("query_posts", { query });

/**
 * Moves a post (the first of its thread) to another time; unsent replies keep
 * their waits. Only drafts and scheduled posts move, a scheduled post not to
 * a time that has passed. `null` takes the time off a draft.
 */
export const movePost = (id: string, at: Date | null): Promise<Post> => call("move_post", { id, at: at?.toISOString() ?? null });

/** A page of the media library, newest first; `search` finds files by name (or alt text), case ignored. */
export const searchMedia = (search: string | null, limit: number | null = null, offset = 0): Promise<Page<Media>> =>
  call("search_media", { search: search?.trim() || null, limit, offset });

// Automation (0.11): feeds, webhooks, the local HTTP API, media from a web address.
export const feeds = (): Promise<Feed[]> => call("feeds");
/** Adding a feed reads it once and marks what is there as seen: only later items become posts. */
export const saveFeed = (feed: FeedInput): Promise<Feed> => call("save_feed", { feed });
export const removeFeed = (id: string): Promise<void> => call("remove_feed", { id });
export const checkFeed = (id: string): Promise<FeedCheck> => call("check_feed", { id });
export const webhooks = (): Promise<Webhook[]> => call("webhooks");
export const saveWebhook = (webhook: WebhookInput): Promise<Webhook> => call("save_webhook", { webhook });
export const removeWebhook = (id: string): Promise<void> => call("remove_webhook", { id });
/** Sends a test event now (one try) and returns how it went. */
export const testWebhook = (id: string): Promise<WebhookDelivery> => call("test_webhook", { id });
/** The last 20 deliveries, newest first. */
export const webhookDeliveries = (id: string): Promise<WebhookDelivery[]> => call("webhook_deliveries", { id });
export const localApiStatus = (): Promise<LocalApiStatus> => call("local_api_status");
/** Turns the local API on or off, or changes its port. A new key comes back once, when one is made. */
export const setLocalApi = (enabled: boolean, port?: number): Promise<LocalApiChange> => call("set_local_api", { enabled, port });
/** A new access key; the old one stops working at once. Shown once. */
export const regenerateLocalApiToken = (): Promise<string> => call("regenerate_local_api_token");
/** Downloads an image or video into the media library. */
export const uploadMediaFromUrl = (url: string): Promise<Media> => call("upload_media_from_url", { url });

/** "HH:MM" for a slot (minutes after midnight). */
export const formatSlot = (m: number) => `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;

// ---------------------------------------------------------------- events

/** The event the backend emits when post statuses may have changed. */
export const CHANGED_EVENT = "posta://changed";

/**
 * Calls `cb` whenever the backend says posts or channels may have changed
 * (the scheduler sent or failed a post). Returns an unsubscribe function.
 */
export function onChanged(cb: () => void): () => void {
  if (!inTauri) return onMockChange(cb);
  let unlisten: (() => void) | undefined;
  let cancelled = false;
  import("@tauri-apps/api/event").then(({ listen }) =>
    listen(CHANGED_EVENT, () => cb()).then((u) => {
      if (cancelled) u();
      else unlisten = u;
    }),
  );
  return () => {
    cancelled = true;
    unlisten?.();
  };
}

// ---------------------------------------------------------------- helpers

/** A URL the webview can display for a media file. */
export function mediaUrl(m: { path: string }): string {
  if (!inTauri || /^(data:|blob:|https?:|asset:)/.test(m.path)) return m.path;
  return convertFileSrc(m.path);
}

/** The extensions Posta can import, from the core (one list for every app). */
export const mediaExtensions = (): Promise<string[]> => call("media_extensions");

/**
 * Asks for photos or videos and imports them into the library. Inside Tauri
 * this opens the system file dialog and imports by path; in the browser it
 * uses a file input and the mock. Resolves to [] when the user cancels.
 */
export async function pickAndImportMedia(): Promise<Media[]> {
  if (inTauri) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({
      multiple: true,
      directory: false,
      title: t("dialog.addMedia"),
      filters: [{ name: t("dialog.photosAndVideos"), extensions: await mediaExtensions() }],
    });
    const paths = picked === null ? [] : Array.isArray(picked) ? picked : [picked];
    const out: Media[] = [];
    for (const p of paths) out.push(await importMedia(p));
    return out;
  }
  const files = await new Promise<File[]>((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = "image/*,video/*";
    input.multiple = true;
    input.onchange = () => resolve([...(input.files ?? [])]);
    input.addEventListener("cancel", () => resolve([]));
    input.click();
  });
  return importBrowserFiles(files);
}

/**
 * Import files picked or dropped in the browser. Only the mock can do this:
 * inside Tauri, files arrive as paths (file dialog or the webview drag-drop
 * event) and go through `importMedia(path)`.
 */
export async function importBrowserFiles(files: File[]): Promise<Media[]> {
  if (inTauri) {
    throw new Error("Drag files from Finder onto this window to add them.");
  }
  const out: Media[] = [];
  for (const f of files) {
    const path = await new Promise<string>((resolve, reject) => {
      const r = new FileReader();
      r.onload = () => resolve(String(r.result));
      r.onerror = () => reject(new Error(`Could not read ${f.name}.`));
      r.readAsDataURL(f);
    });
    out.push(await mock.import_media({ path, mime: f.type || "application/octet-stream", size: f.size, name: f.name }));
  }
  return out;
}

/** Opens a web address in the system browser (a new tab in browser mode). */
export async function openExternal(url: string) {
  if (inTauri) {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl(url);
  } else {
    window.open(url, "_blank", "noopener,noreferrer");
  }
}

/**
 * Inside Tauri, links to web pages would otherwise try to load in the app
 * window. Send every http(s) link click to the system browser instead.
 */
export function routeExternalLinks() {
  if (!inTauri) return;
  document.addEventListener("click", (e) => {
    if (e.defaultPrevented || e.button !== 0) return;
    const a = (e.target as Element | null)?.closest?.("a[href]") as HTMLAnchorElement | null;
    // Posta's own pages stay in the window: in development they are http://localhost too.
    if (!a || !/^https?:/i.test(a.href) || a.origin === location.origin) return;
    e.preventDefault();
    void openExternal(a.href);
  });
}

/** Whether Posta opens at login (the Tauri autostart plugin; localStorage in the browser). */
export async function getLaunchAtLogin(): Promise<boolean> {
  if (inTauri) {
    const { isEnabled } = await import("@tauri-apps/plugin-autostart");
    return isEnabled();
  }
  return loadPreferences().launchAtLogin;
}

export async function setLaunchAtLogin(on: boolean): Promise<void> {
  if (inTauri) {
    const autostart = await import("@tauri-apps/plugin-autostart");
    if (on) await autostart.enable();
    else await autostart.disable();
    return;
  }
  savePreferences({ ...loadPreferences(), launchAtLogin: on });
}

// UI preferences that are not part of core. Kept in localStorage.
export interface Preferences {
  launchAtLogin: boolean;
}

const PREFS_KEY = "posta.preferences";

export function loadPreferences(): Preferences {
  const fallback: Preferences = { launchAtLogin: false };
  try {
    const parsed = JSON.parse(localStorage.getItem(PREFS_KEY) ?? "{}");
    return { launchAtLogin: !!parsed.launchAtLogin || fallback.launchAtLogin };
  } catch {
    return fallback;
  }
}

export function savePreferences(p: Preferences) {
  localStorage.setItem(PREFS_KEY, JSON.stringify(p));
}

// ---------------------------------------------------------------- AI writing (0.10)
// Text goes to the chosen AI service only through these calls, each started
// by the person pressing a button.

export const aiSettings = (): Promise<AiSettings> => call("ai_settings");
/** Saves the settings; an empty key keeps the saved one. */
export const saveAiSettings = (settings: AiSettingsInput): Promise<AiSettings> => call("set_ai_settings", { settings });
export const clearAiSettings = (): Promise<void> => call("clear_ai_settings");
/** Tests what is typed (or, with nothing, the saved settings) with a tiny request. */
export const testAi = (settings?: AiSettingsInput): Promise<AiTestResult> => call("test_ai", { settings: settings ?? null });
export const saveImageAiSettings = (settings: ImageAiInput): Promise<AiSettings> => call("set_image_ai_settings", { settings });
export const clearImageAiSettings = (): Promise<AiSettings> => call("clear_image_ai_settings");
export const testImageAi = (settings?: ImageAiInput): Promise<AiTestResult> => call("test_image_ai", { settings: settings ?? null });
/** `jobId` lets `aiCancel` stop the request (the model on this computer stops working on it). */
export const aiRewrite = (request: AiRewrite, jobId?: string): Promise<string> => call("ai_rewrite", { request, jobId: jobId ?? null });
export const aiGenerate = (request: AiGenerate, jobId?: string): Promise<AiDraft[]> => call("ai_generate", { request, jobId: jobId ?? null });
export const aiSplit = (request: AiSplit, jobId?: string): Promise<AiThread> => call("ai_split", { request, jobId: jobId ?? null });
export const aiImage = (request: AiImageRequest): Promise<Media> => call("ai_image", { request });
export const aiCancel = (jobId: string): Promise<boolean> => call("ai_cancel", { jobId });
// ---------------------------------------------------------------- assistant (posta-agent)

/** Which AI the assistant uses (the one in Settings → AI), or why it can't start. */
export const agentInfo = (): Promise<AgentInfo> => call("agent_info");
/** One turn: `history` ends with the person's message. Returns the new items; `aiCancel(jobId)` stops it. */
export const agentTurn = (history: AgentItem[], language: string, jobId: string): Promise<AgentItem[]> =>
  call("agent_turn", { history, language, jobId });
/** Runs a change the person applied. */
export const agentApply = (name: string, args: Record<string, unknown>): Promise<AgentApplied> => call("agent_apply", { name, arguments: args });

/** The workspace's conversations, newest first. */
export const agentThreads = (): Promise<AgentThreadInfo[]> => call("agent_threads");
export const agentThread = (id: string): Promise<AgentThread> => call("agent_thread", { id });
export const saveAgentThread = (thread: AgentThread): Promise<AgentThread> => call("save_agent_thread", { thread });
export const deleteAgentThread = (id: string): Promise<void> => call("delete_agent_thread", { id });

/** What the turn `jobId` is doing while it runs. Returns an unsubscribe function. */
export function onAgentProgress(cb: (jobId: string, progress: AgentProgress) => void): () => void {
  if (!inTauri) return onMockAgentProgress(cb);
  let unlisten: (() => void) | undefined;
  let cancelled = false;
  import("@tauri-apps/api/event").then(({ listen }) =>
    listen<{ jobId: string; progress: AgentProgress }>("agent-progress", (e) => cb(e.payload.jobId, e.payload.progress)).then((u) => {
      if (cancelled) u();
      else unlisten = u;
    }),
  );
  return () => {
    cancelled = true;
    unlisten?.();
  };
}

/** Looks for model apps on this computer (127.0.0.1 and ::1, their usual ports only; no text sent). */
export const detectLocalAi = (): Promise<LocalDetection> => call("detect_local_ai");
export const appleAiStatus = (): Promise<AppleStatus> => call("apple_ai_status");
/** Finds Claude Code, Codex and Gemini CLI on this computer, with sign-in state and plan usage (no sign-in is read). */
export const detectAiTools = (): Promise<ToolDetection> => call("detect_ai_tools");

/** Whether Posta's MCP server is added to Claude Code and Codex, and what to copy for other assistants. */
export const assistantSetupStatus = (): Promise<SetupReport> => call("assistant_setup_status");
/** Adds Posta, or repairs an old entry. `replace`: also an entry named posta that isn't Posta's. */
export const assistantSetupAdd = (tool: CliTool, replace: boolean): Promise<AssistantSetup> => call("assistant_setup_add", { tool, replace });
export const assistantSetupRemove = (tool: CliTool): Promise<AssistantSetup> => call("assistant_setup_remove", { tool });

/** Whether typing `posta` in a new terminal starts this copy of Posta. */
export const terminalCommandStatus = (): Promise<CommandReport> => call("terminal_command_status");
/** Adds the command, or repairs an old one. `replace`: also when another program has the name (it is kept beside it). */
export const terminalCommandAdd = (replace: boolean): Promise<CommandReport> => call("terminal_command_add", { replace });
export const terminalCommandRemove = (): Promise<CommandReport> => call("terminal_command_remove");

// ---------------------------------------------------------------- Additions 0.12: appearance, notifications, time zone
// Commands in src-tauri/src/app_commands.rs; browser versions in ./mockApp.ts.

type AppMock = typeof appMock;

async function callApp<K extends keyof AppMock>(name: K, args: Parameters<AppMock[K]>[0] | Record<string, never> = {}): Promise<Awaited<ReturnType<AppMock[K]>>> {
  if (inTauri) {
    try {
      return (await invoke(name, { args })) as Awaited<ReturnType<AppMock[K]>>;
    } catch (e) {
      throw toError(e);
    }
  }
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  return (appMock[name] as (a: any) => any)(args);
}

/** The time zone setting: the zone picked (null: this computer's), the one in use, and the computer's. */
export const timeZone = (): Promise<TimeZoneSetting> => callApp("time_zone");
/** Picks the zone for the calendar, the time picker, time slots and repeats; null follows the computer. */
export const setTimeZone = (zone: string | null): Promise<TimeZoneSetting> => callApp("set_time_zone", { zone });
/** Every zone name the core accepts. */
export const timeZones = (): Promise<string[]> => callApp("time_zones");
/** Saves the theme where the window can read it at the next start (the page reads localStorage). */
export const saveTheme = (theme: Theme): Promise<Theme> => callApp("set_theme", { theme });
export const notificationSettings = (): Promise<NotificationSettings> => callApp("notification_settings");
export const setNotificationSettings = (settings: NotificationSettings): Promise<NotificationSettings> => callApp("set_notification_settings", { settings });
/** Shows one sample desktop notification (the computer may ask for permission first). */
export const sendTestNotification = (): Promise<void> => callApp("send_test_notification");
export const emailSettings = (): Promise<EmailSettings | null> => callApp("email_settings");
export const setEmailSettings = (settings: EmailSettings): Promise<EmailSettings> => callApp("set_email_settings", { settings });
export const clearEmailSettings = (): Promise<void> => callApp("clear_email_settings");
/** Sends a test email with these settings (or the saved ones); resolves to the address it went to. */
export const sendTestEmail = (settings: EmailSettings | null): Promise<string> => callApp("send_test_email", { settings });

/**
 * Tells the app side the interface language ("system" follows the computer),
 * so the tray menu and desktop notifications use it too. Nothing in the browser.
 */
export const saveInterfaceLanguage = (language: string): Promise<string | null> =>
  inTauri ? (invoke("set_interface_language", { args: { language } }) as Promise<string>).catch(() => null) : Promise.resolve(null);

/** The event a click on a desktop notification sends. */
export const OPEN_EVENT = "posta://open";

/** Calls `cb` when a desktop notification is clicked, with what it is about. Never in the browser. */
export function onOpenRequest(cb: (t: OpenTarget) => void): () => void {
  if (!inTauri) return () => {};
  let unlisten: (() => void) | undefined;
  let cancelled = false;
  import("@tauri-apps/api/event").then(({ listen }) =>
    listen<OpenTarget>(OPEN_EVENT, (e) => cb(e.payload)).then((u) => {
      if (cancelled) u();
      else unlisten = u;
    }),
  );
  return () => {
    cancelled = true;
    unlisten?.();
  };
}
