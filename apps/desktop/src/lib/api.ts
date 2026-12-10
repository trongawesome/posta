// The only module the UI uses for data. One typed function per Tauri command
// (apps/desktop/src-tauri/src/commands.rs). Inside Tauri it calls
// `invoke(name, { args })`; in a plain browser it uses the in-memory mock in
// ./mock.ts, which takes and returns the same shapes.

import { convertFileSrc, invoke, isTauri } from "@tauri-apps/api/core";
import { mock, onMockChange, sendFromFor } from "./mock";
import type {
  Attempt,
  Channel,
  LateAction,
  Media,
  NewPost,
  Post,
  PostPatch,
  PostStatus,
  ProviderInfo,
  SchedulerStatus,
  SendFrom,
  SettingField,
  SignInResult,
  SignInSession,
  StorageSettings,
  ThreadEdit,
} from "./types";

export const inTauri: boolean = typeof window !== "undefined" && isTauri();

type Mock = typeof mock;

async function call<K extends keyof Mock>(name: K, args: Parameters<Mock[K]>[0] | Record<string, never> = {}): Promise<Awaited<ReturnType<Mock[K]>>> {
  if (inTauri) {
    try {
      return (await invoke(name, { args })) as Awaited<ReturnType<Mock[K]>>;
    } catch (e) {
      throw new Error(typeof e === "string" ? e : e instanceof Error ? e.message : String(e));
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
export const removeChannel = (id: string): Promise<void> => call("remove_channel", { id });

export const createPost = (post: NewPost): Promise<Post[]> => call("create_post", post);
export const updatePost = (id: string, patch: PostPatch): Promise<Post> => call("update_post", { id, patch });
export const deletePost = (id: string): Promise<void> => call("delete_post", { id });
export const getPost = (id: string): Promise<Post> => call("get_post", { id });
/** Posts whose time is within [from, to]; either bound may be left out. */
export const listPosts = (from?: Date | null, to?: Date | null, status?: PostStatus | null): Promise<Post[]> =>
  call("list_posts", { from: from?.toISOString() ?? null, to: to?.toISOString() ?? null, status: status ?? null });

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

// ---------------------------------------------------------------- not in core yet
//
// These need core features that are being built (OAuth sign-in, media
// hosting, per-provider post settings, editing a saved thread). The browser
// mock implements them; inside Tauri they fail with NotAvailableError until
// the matching command exists. Names match the planned Tauri commands.

export class NotAvailableError extends Error {
  constructor(what: string) {
    super(`${what} isn’t available in this version of Posta yet.`);
    this.name = "NotAvailableError";
  }
}

async function future<K extends keyof Mock>(name: K, what: string, args: Parameters<Mock[K]>[0] | Record<string, never> = {}): Promise<Awaited<ReturnType<Mock[K]>>> {
  if (inTauri) throw new NotAvailableError(what);
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  return (mock[name] as (a: any) => any)(args);
}

/** The redirect address the user registers in their developer app. */
export const oauthRedirectUri = (provider: string): Promise<string> => future("oauth_redirect_uri", "Signing in with this platform", { provider });

/**
 * Starts signing in with the user's own app keys and opens the platform's
 * sign-in page in the browser. Wait for the result with `waitForSignIn`.
 */
export async function startSignIn(provider: string, fields: Record<string, string>, reconnectChannelId?: string | null): Promise<SignInSession> {
  const session = await future("start_sign_in", "Signing in with this platform", { provider, fields, reconnectChannelId: reconnectChannelId ?? null });
  await openSignInPage(session);
  return session;
}

/** Opens (again) the sign-in page of a session. The browser mock has no real page to open. */
export async function openSignInPage(session: SignInSession) {
  if (inTauri) await openExternal(session.authorizeUrl);
}

/** Resolves when the browser comes back to Posta; rejects if sign-in fails or is cancelled. */
export const waitForSignIn = (sessionId: string): Promise<SignInResult> => future("wait_for_sign_in", "Signing in with this platform", { sessionId });
/** Finishes sign-in with the address the browser ended up on, pasted by the user. */
export const finishSignInFromUrl = (sessionId: string, url: string): Promise<SignInResult> =>
  future("finish_sign_in_from_url", "Signing in with this platform", { sessionId, url });
export const cancelSignIn = (sessionId: string): Promise<void> => future("cancel_sign_in", "Signing in with this platform", { sessionId });
/** After sign-in: connect the chosen Page or account. */
export const chooseAccount = (sessionId: string, accountId: string): Promise<Channel> => future("choose_account", "Signing in with this platform", { sessionId, accountId });

/** The user's storage bucket for media that needs a public address, or null. */
export const storageSettings = (): Promise<StorageSettings | null> => future("storage_settings", "Media hosting");
export const saveStorageSettings = (settings: StorageSettings): Promise<void> => future("save_storage_settings", "Media hosting", { settings });
/** Uploads and deletes a small test file. Resolves with a sentence to show, or rejects with the reason. */
export const testStorage = (settings: StorageSettings): Promise<{ message: string }> => future("test_storage", "Media hosting", { settings });

/** Per-post options for a platform (privacy, comments and so on). */
export const postSettingsFields = (provider: string): Promise<SettingField[]> => future("post_settings_fields", "Post settings for this platform", { provider });

/** A post's whole thread, root first, whichever post of it `postId` is. Uses list_posts, so it works everywhere. */
export async function threadOf(postId: string): Promise<Post[]> {
  const post = await getPost(postId);
  const all = await listPosts(null, null, null);
  const group = all.filter((p) => p.groupId === post.groupId && p.channelId === post.channelId);
  const root = group.find((p) => !p.parentId) ?? post;
  const chain = [root];
  for (;;) {
    const next = group.find((p) => p.parentId === chain[chain.length - 1].id);
    if (!next) return chain;
    chain.push(next);
  }
}

/** Minutes between a thread post and the one before it, read from their times. */
export function inferredDelay(prev: Post, post: Post): number {
  if (!prev.publishAt || !post.publishAt) return 0;
  return Math.max(0, Math.round((new Date(post.publishAt).getTime() - new Date(prev.publishAt).getTime()) / 60_000));
}

/**
 * Replaces the replies of a saved thread (everything after the root) with
 * `items`, in order. Inside Tauri this works today for editing, reordering
 * and removing replies (update_post and delete_post); adding replies or
 * changing a delay needs a core command (TODO(core): `save_thread`).
 */
export async function saveThread(rootId: string, items: ThreadEdit[]): Promise<void> {
  if (!inTauri) return mock.save_thread({ rootId, items });
  const chain = await threadOf(rootId);
  const replies = chain.slice(1);
  if (items.length > replies.length) throw new NotAvailableError("Adding posts to a thread that’s already saved");
  items.forEach((it, i) => {
    if (it.delayMinutes !== inferredDelay(chain[i], replies[i])) throw new NotAvailableError("Changing the wait between saved thread posts");
  });
  for (let i = 0; i < items.length; i++) {
    const was = replies[i];
    const media = items[i].media;
    const sameMedia = media.length === was.media.length && media.every((m, j) => m === was.media[j].id);
    if (was.content !== items[i].content || !sameMedia) await updatePost(was.id, { content: items[i].content, media });
  }
  // Deleting a reply deletes the rest of the thread after it too.
  if (items.length < replies.length) await deletePost(replies[items.length].id);
}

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

const MEDIA_EXTENSIONS = ["jpg", "jpeg", "png", "gif", "webp", "mp4", "mov", "m4v", "webm"];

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
      title: "Add photos or videos",
      filters: [{ name: "Photos and videos", extensions: MEDIA_EXTENSIONS }],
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
    out.push(await mock.import_media({ path, mime: f.type || "application/octet-stream", size: f.size }));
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
    if (!a || !/^https?:/i.test(a.href)) return;
    e.preventDefault();
    void openExternal(a.href);
  });
}

/**
 * Where a new post for this platform will be sent from. Shown in the composer
 * before a post exists; saved posts carry `sendFrom` from core.
 * TODO(core): expose this from posta-core so the rule lives in one place.
 */
export function expectedSendFrom(provider: string): SendFrom {
  return sendFromFor(provider);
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
