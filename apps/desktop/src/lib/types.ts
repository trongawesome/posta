// Shapes of posta-core's public types (crates/posta-core/src/types.rs), as
// they cross the Tauri boundary. JSON is camelCase, ids are UUID strings,
// times are RFC 3339 UTC strings.

export type AuthKind = "fields" | "oauth";

export interface FieldSpec {
  key: string;
  label: string;
  kind: "text" | "password";
  hint?: string | null;
}

export interface ProviderInfo {
  id: string;
  name: string;
  authKind: AuthKind;
  fields: FieldSpec[];
  maxLength: number;
  supportsThreads: boolean;
  supportsMedia: boolean;
}

export interface Channel {
  id: string;
  provider: string;
  name: string;
  username?: string | null;
  avatarUrl?: string | null;
  disabled: boolean;
  needsReconnect: boolean;
  createdAt: string;
}

export type PostStatus =
  | "draft"
  | "scheduled"
  | "publishing"
  | "published"
  | "failed"
  | "needs_review";

export type SendFrom = "this_computer" | "platform" | "cloud";

/** A media item attached to a post: a snapshot of the library entry. */
export interface MediaRef {
  id: string;
  /** Absolute path of the stored copy in the app data folder. */
  path: string;
  mime: string;
  alt?: string | null;
}

export interface Post {
  id: string;
  groupId: string;
  channelId: string;
  parentId?: string | null;
  content: string;
  media: MediaRef[];
  settings: unknown;
  status: PostStatus;
  publishAt?: string | null;
  publishedAt?: string | null;
  releaseUrl?: string | null;
  error?: string | null;
  sendFrom: SendFrom;
  createdAt: string;
  updatedAt: string;
}

export interface Media {
  id: string;
  path: string;
  mime: string;
  size: number;
  width?: number | null;
  height?: number | null;
  alt?: string | null;
  createdAt: string;
}

export interface ChannelOverride {
  content?: string | null;
  settings?: unknown;
}

export interface ThreadItem {
  content: string;
  /** Media library ids. */
  media?: string[];
  /** Wait this many minutes after the previous post in the thread is published. */
  delayMinutes?: number | null;
}

export type PostMode = "draft" | "schedule" | "now";

export interface NewPost {
  channelIds: string[];
  content: string;
  perChannel?: Record<string, ChannelOverride>;
  thread?: ThreadItem[];
  /** Media library ids for the root post. */
  media?: string[];
  publishAt?: string | null;
  mode: PostMode;
}

/** Changes for update_post. Missing fields are left unchanged. */
export interface PostPatch {
  content?: string;
  settings?: unknown;
  /** Media library ids; replaces the post's media. */
  media?: string[];
  publishAt?: string;
  /** Only draft or scheduled may be set by hand. Scheduled on a failed or
   * needs_review post queues it again, with the rest of its thread. */
  status?: "draft" | "scheduled";
}

export interface SchedulerStatus {
  running: boolean;
  nextPostAt: string | null;
  lateCount: number;
}

export type LateAction = "send" | "skip";

// ---------------------------------------------------------------- additions
// The shapes below are what the UI expects from core features that are not
// built yet (OAuth sign-in, media hosting, per-provider post settings) plus
// the attempt log. The browser mock implements all of them.

/** One try at sending a post, from the core's attempt log. */
export interface Attempt {
  attempt: number;
  /** "ok", "failed", "retry", "running" and so on, as the core records it. */
  outcome: string;
  message?: string | null;
}

/** A per-post option a provider asks for, rendered as a form field. */
export interface SettingField {
  key: string;
  label: string;
  kind: "text" | "select" | "toggle" | "checkbox";
  hint?: string | null;
  /** For select. */
  options?: { value: string; label: string }[];
  /** For select: shown as the first, empty choice. No choice is made for the user. */
  placeholder?: string | null;
  /** Initial value. Left out where the platform's rules forbid a default. */
  default?: string | boolean | null;
  required?: boolean;
  /** Show this field only when another field has a truthy value. */
  showIf?: string | null;
}

/** Settings for the user's own storage bucket (S3 compatible). */
export interface StorageSettings {
  endpoint: string;
  region: string;
  bucket: string;
  accessKey: string;
  /** Write only: the core returns an empty string once saved. */
  secretKey: string;
  publicUrl?: string | null;
}

/** An OAuth sign-in in progress. */
export interface SignInSession {
  id: string;
  /** The page opened in the browser. */
  authorizeUrl: string;
  /** The address the platform sends the browser back to. */
  redirectUri: string;
}

/** A Page or account the user can post to, offered after sign-in. */
export interface PickableAccount {
  id: string;
  name: string;
  username?: string | null;
  /** For example "Facebook Page" or "Instagram professional account". */
  kind?: string | null;
}

/** What a finished sign-in gives back: a channel, or accounts to choose from. */
export type SignInResult = { kind: "connected"; channel: Channel } | { kind: "choose"; accounts: PickableAccount[] };

/** One post of a thread as the composer edits it. */
export interface ThreadEdit {
  /** Set for posts that already exist. */
  id?: string | null;
  content: string;
  /** Media library ids. */
  media: string[];
  delayMinutes: number;
}
