// Shapes of posta-core's public types (crates/posta-core/src/types.rs), as
// they cross the Tauri boundary. JSON is camelCase, ids are UUID strings,
// times are RFC 3339 UTC strings.
import type { Coded } from "../i18n";

export type AuthKind = "fields" | "oauth";

export interface FieldSpec {
  key: string;
  label: string;
  kind: "text" | "password";
  hint?: string | null;
  /** Value the form starts with (Bluesky's service address). */
  defaultValue?: string | null;
  /** Whether the field must be filled. Core default: true. */
  required?: boolean;
}

/** A per-post option a provider asks for, rendered as a form field. */
export interface SettingField {
  key: string;
  label: string;
  kind: "text" | "textarea" | "number" | "select" | "checkbox";
  required: boolean;
  hint?: string | null;
  /** Fixed choices for select. */
  options: { value: string; label: string }[];
  /** A provider tool (run_provider_tool) that returns the choices as [{value, label}]. */
  optionsTool?: string | null;
  /** Initial value. Left out where the platform's rules forbid a default. */
  defaultValue?: unknown;
  /** Longest text allowed, for text and textarea. */
  maxLength?: number | null;
}

/** Sign-in details of an oauth provider. */
export interface OAuthInfo {
  /** The redirect (callback) address to register in the developer portal. */
  redirectUri: string;
  /** Any port on the loopback address is accepted (the address is shown without one). */
  anyPort: boolean;
  scopes: string[];
  /** The platform signs in through Posta's sign-in page (an https:// address). */
  usesSignInPage?: boolean;
  /** Set (a sentence to show) when that page is turned off in Settings: connecting fails with `sign_in_page_missing`. */
  signInPageMissing?: string | null;
  /** Choices on the setup screen that ask for more permissions at sign-in (off by default). */
  optionalScopes?: ScopeOption[];
}

/** A setup-screen choice that adds permissions to the sign-in (`OAuthInfo.optionalScopes`). */
export interface ScopeOption {
  key: string;
  label: string;
  hint: string;
  scopes: string[];
  /** Where the permissions are added, in words ("Meta app"); may be empty. */
  app?: string;
  /** What to do in the developer app first, one sentence per step (English, from the core). */
  steps?: string[];
  /** The guide section with the same steps, `<file>#<anchor>` under docs/guides; may be empty. */
  guideAnchor?: string;
}

/** A sign-in choice whose permissions were not granted: the channel was connected without it. */
export interface DeclinedOption {
  key: string;
  label: string;
  permissions: string[];
  message: string;
  messageCoded?: Coded | null;
}

export interface ProviderInfo {
  id: string;
  name: string;
  authKind: AuthKind;
  fields: FieldSpec[];
  maxLength: number;
  supportsThreads: boolean;
  supportsMedia: boolean;
  /** How post text is converted before sending: normal, markdown, html or none. */
  editor: string;
  /** Per-post settings the composer shows for this platform. */
  settingsFields: SettingField[];
  /** Dynamic lists the composer can ask for (run_provider_tool). */
  tools: { name: string; description: string }[];
  /** The platform can hold a scheduled post itself, this far ahead. */
  platformScheduling: { minLeadMinutes: number; maxLeadMinutes: number } | null;
  /** Media must be at a public address, so a storage bucket is needed. */
  needsMediaHost: boolean;
  /** After sign-in the user picks which accounts (Pages) to add. */
  accountSelection: boolean;
  oauth: OAuthInfo | null;
  /** Removing a channel asks the platform to end Posta's access. When false the user removes Posta in the platform's settings. */
  revokesAccess?: boolean;
  /** How the platform counts characters, in words. */
  countedAs?: string;
  /** Set when this provider is one of several ways to connect the same platform (group = that platform's id). */
  connectionMethod?: ConnectionMethod;
  /** Sign-in falls back to the app keys saved for this provider (instagram-facebook: facebook). */
  sharesAppWith?: string;
  /** Statistics this platform offers (absent: none yet). */
  analytics?: AnalyticsSupport;
  /** Accounts to mention can be searched (search_mentions). */
  mentionSearch?: boolean;
  /** One sentence about mentions on this platform, shown when typing @. */
  mentionHint?: string;
  /** How a mention is written in the text sent: handle (@id), linkedin (@[Name](urn:li:organization:id)), discord; absent: @Name. */
  mentionFormat?: "handle" | "linkedin" | "discord";
  /** Whether Posta can list the account's posts on the platform (core 0.18). */
  platformPosts?: PlatformPostsInfo;
  /** Whether the text of a published post can be changed there (core 0.18). */
  liveEdit?: LiveEditInfo;
  /** Set when the person signs in on a server they name (Mastodon): begin_server_connect. The `fields` stay as the other way (a pasted token). */
  serverSignIn?: ServerSignInInfo;
  /** False where a post can't repeat (YouTube refuses the same video twice). */
  repeats?: boolean;
  /** A scheduled post the platform already holds can still be edited, moved and deleted from Posta. */
  managesHeld?: boolean;
}

export interface PlatformPostsInfo {
  available: boolean;
  /** Why not, as a sentence (English, from the core). */
  reason?: string | null;
  /** Permissions the listing needs besides posting's. */
  permissions: string[];
  /** The sign-in choice that adds them. */
  option?: string | null;
  /** Set when every listing costs money (X): list only when the person asks. */
  costNote?: string | null;
}

export interface LiveEditInfo {
  available: boolean;
  reason?: string | null;
  /** Thread replies can be changed too. */
  replies: boolean;
}

/** One post on the platform (platform_posts). */
export interface PlatformPost {
  id: string;
  url: string;
  /** Plain text. */
  text: string;
  createdAt?: string | null;
  mediaThumb?: string | null;
  /** Starts like this post and was made after the last attempt. */
  matches: boolean;
  /** The Posta post it is already linked to. */
  linkedPostId?: string | null;
}

export type PlatformPostsStatus = "ok" | "notAvailable" | "needsPermission" | "needsGoAhead";

/** The account's latest posts on the platform of a post's channel. */
export interface PlatformPostList {
  postId: string;
  channelId: string;
  provider: string;
  platform: string;
  status: PlatformPostsStatus;
  reason?: string | null;
  permissions: string[];
  option?: string | null;
  costNote?: string | null;
  posts: PlatformPost[];
  /** The id of the one post that looks like this one. Never linked without a yes. */
  suggestion?: string | null;
  /** This post's status lets it be linked. */
  canLink: boolean;
  fetchedAt?: string | null;
}

/** Sign-in on the person's own server (ProviderInfo.serverSignIn). */
export interface ServerSignInInfo {
  /** The permissions asked for, as the platform names them (write:statuses). */
  scopes: string[];
  /** Where the server sends the browser back; Posta registers it itself. */
  redirectUri: string;
  /** An example address for the form (mastodon.social). */
  example: string;
}

/** An account that can be mentioned. `id` goes into data-mention-id. */
export interface MentionCandidate {
  id: string;
  label: string;
  handle?: string | null;
  avatarUrl?: string | null;
}

/** The answer to search_mentions: at most 10 accounts, and a sentence when the platform couldn't be asked. */
export interface MentionSearch {
  items: MentionCandidate[];
  message?: string | null;
}

/** One way to connect a platform. The setup screen offers the methods of a group, lowest rank first. */
export interface ConnectionMethod {
  group: string;
  label: string;
  description: string;
  rank: number;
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
  // Additions 0.5 (channel organization).
  /** The platform's own name, refreshed on reconnect. */
  platformName: string;
  /** The name set in Posta, if renamed. */
  customName?: string | null;
  platformAvatarUrl?: string | null;
  /** Whether avatarUrl is a picture set in Posta. */
  customPicture: boolean;
  /** The customer group the channel is in. */
  customerId?: string | null;
  /** Preferred posting times: minutes after midnight in the user's time zone, ascending. */
  timeSlots: number[];
}

/** A customer group of channels (Postiz "customers"). */
export interface Customer {
  id: string;
  name: string;
  channelCount: number;
  createdAt: string;
}

export type PostStatus =
  | "draft"
  | "scheduled"
  | "publishing"
  | "published"
  | "failed"
  | "needs_review";

export type SendFrom = "this_computer" | "platform" | "cloud" | "relay";

/** The relay's hold on a post (0.19): being handed over, held, or being taken back. */
export type RelayState = "handing" | "held" | "taking";

/** The relay as Posta last saw it (relay_status). */
export interface RelayStatus {
  setUp: boolean;
  url?: string | null;
  /** Posts go to the relay when it can send them. */
  auto: boolean;
  deployedVersion?: number | null;
  bundledVersion: number;
  updateAvailable: boolean;
  accountName?: string | null;
  /** The R2 bucket bound to it (the media bucket), if any. */
  bucket?: string | null;
  lastContact?: string | null;
  lastProblem?: string | null;
  postsHeld: number;
  relay?: unknown;
  /** The time of the next post it holds. */
  nextRun?: string | null;
  dailyRequestsEstimate: number;
  freeRequestsPerDay: number;
  /** Channels whose comments the relay answers (0.24), their checks a day,
   * and about how many storage rows the relay writes a day. */
  replyChannels?: number;
  replyChecksPerDay?: number;
  dailyRowsWrittenEstimate?: number;
  freeRowsWrittenPerDay?: number;
}

/** What relay_check found. */
/** What "Forget this relay" did. */
export interface RelayForget {
  /** The relay answered and was removed the normal way: nothing was forced. */
  removed: boolean;
  problem?: string | null;
  /** The Worker was deleted from the Cloudflare account. */
  workerDeleted: boolean;
  scheduled: number;
  needsReview: number;
  replyChannels: number;
  repliesUnknown: number;
}

export interface RelayCheck {
  ok: boolean;
  reached: boolean;
  selfTest: boolean;
  problem?: string | null;
  status: RelayStatus;
}

/** The setup steps (relay_setup_guide). */
export interface RelaySetupGuide {
  privacy: string;
  steps: string[];
  tokenUrl: string;
  permissions: string[];
  freePlan: string;
}

/** Where a saved post is sent from and why (relay_route). */
export interface RelayRoute {
  sendFrom: SendFrom;
  reason?: string | null;
}

/** A media item attached to a post: a snapshot of the library entry. */
export interface MediaRef {
  id: string;
  /** Absolute path of the stored copy in the app data folder. */
  path: string;
  mime: string;
  alt?: string | null;
  /** For a video: an image from the library chosen as its cover (0.13). */
  thumbnailId?: string | null;
  /** For a video: the frame chosen as its cover, in milliseconds (0.13). */
  thumbnailMs?: number | null;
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
  /** `error` as a coded message, for its translation. */
  errorCoded?: Coded | null;
  sendFrom: SendFrom;
  /** Set while the relay holds the post (0.19). */
  relayState?: RelayState | null;
  /** Why the post stays on this computer, or came back from the relay. */
  relayNote?: string | null;
  createdAt: string;
  updatedAt: string;
  /** For a thread reply: minutes after the previous post is published. 0 for first posts. */
  delayMinutes?: number;
  /** Set on the occurrences of a recurring post (Series.id). */
  seriesId?: string | null;
  /** Set on a copy: the post it was made from. */
  sourcePostId?: string | null;
  /** How the copy was made. */
  sourceKind?: CopyKind | null;
  /** Tag names on the post's group (every channel of it). */
  tags?: string[];
  /** Set while a `publishing` post is uploaded in pieces: it can still be edited, moved and deleted. */
  upload?: UploadView | null;
  /** Something to know about a sent post that is not an error (a thumbnail the platform refused). */
  note?: string | null;
  noteCoded?: Coded | null;
}

/** Bytes of an upload. */
export interface UploadView {
  sent: number;
  total: number;
}

/** The platform that already holds a scheduled post (held_by). */
export interface Held {
  platform: string;
  /** Deleting the post in Posta deletes it there too. False: the platform still publishes it. */
  deletedThere: boolean;
}

/** A post's thread on its channel and the same post on other channels (post_family). */
export interface PostFamily {
  /** First post first. */
  thread: Post[];
  /** First posts of the same group on other channels. */
  siblings: Post[];
}

/** What removing a channel did on the platform (disconnect_channel). */
export interface ChannelRemoval {
  revokeSupported: boolean;
  revoked: boolean;
  revokeError?: string | null;
  /** Scheduled posts the platform still publishes. */
  stillHeld: number;
}

/** One problem from validate_post_all. */
export interface PostProblem {
  code: string;
  message: string;
  /** `message` as a coded message, for its translation. */
  coded?: Coded | null;
  /** 0 for the first post, n for the n-th thread reply. */
  postIndex?: number | null;
}

export interface ChannelCheck {
  channelId: string;
  problems: PostProblem[];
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
  /** The file's name when it was imported (0.9); null for older files. */
  name?: string | null;
  /** For a video: an image from the library chosen as its cover (0.13). */
  thumbnailId?: string | null;
  /** For a video: the frame chosen as its cover, in milliseconds (0.13). */
  thumbnailMs?: number | null;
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

// ---------------------------------------------------------------- additions 0.5: series and library

/** How a recurring post repeats. Weekdays: 0 = Monday ... 6 = Sunday. */
export type Repeat = { kind: "days"; every: number } | { kind: "weekly"; weekdays: number[] } | { kind: "monthly" };

/** A recurring post. Each occurrence is a real post with `seriesId`; only the next one exists ahead of time. */
export interface Series {
  id: string;
  repeat: Repeat;
  /** The post every occurrence is made from (publishAt = the first time). */
  post: NewPost;
  tags: string[];
  startsAt: string;
  /** The newest occurrence created so far. */
  lastAt: string;
  /** The next times after lastAt (up to five), while it repeats. */
  upcoming: string[];
  stoppedAt?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface SeriesCreated {
  series: Series;
  posts: Post[];
}

/** A change to a whole series. Missing fields stay as they are. */
export interface SeriesPatch {
  post?: NewPost;
  repeat?: Repeat;
  tags?: string[];
}

/** What a series edit or stop did. */
export interface SeriesChange {
  series: Series;
  /** Upcoming occurrences replaced (edit) or deleted (stop). */
  replaced: number;
  /** Occurrences the platform already holds: left as they are. */
  onPlatform: Post[];
  /** Occurrences edited on their own: left as they are. */
  keptEdited: Post[];
}

export interface Tag {
  id: string;
  name: string;
  color: string;
  /** Posts (groups) carrying it. */
  posts: number;
}

export interface TagInput {
  id?: string | null;
  name: string;
  color?: string | null;
}

export interface Template {
  id: string;
  name: string;
  content: string;
  createdAt: string;
  updatedAt: string;
}

export interface TemplateInput {
  id?: string | null;
  name: string;
  content: string;
}

export interface Signature {
  id: string;
  name: string;
  content: string;
  /** Null: every channel. */
  channelId?: string | null;
  /** Added to new posts on its own. One per scope. */
  autoAdd: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface SignatureInput {
  id?: string | null;
  name: string;
  content: string;
  channelId?: string | null;
  autoAdd?: boolean;
}

/** A saved post setup: channels, text, per-channel settings, thread, media and tags. */
export interface SetPost {
  channelIds: string[];
  content: string;
  perChannel?: Record<string, ChannelOverride>;
  thread?: ThreadItem[];
  media?: string[];
  tags?: string[];
}

export interface PostSet {
  id: string;
  name: string;
  post: SetPost;
  createdAt: string;
  updatedAt: string;
}

export interface PostSetInput {
  id?: string | null;
  name: string;
  post: SetPost;
}

/** republish: only sent, failed or needs-review posts. duplicate: any post. */
export type CopyKind = "republish" | "duplicate";

export interface CopyPost {
  kind?: CopyKind;
  /** Default draft. */
  mode?: PostMode;
  publishAt?: string | null;
  /** Copy the post on every channel of its group. */
  allChannels?: boolean;
}

// ---------------------------------------------------------------- additions (posta-core 0.2)

/** begin_connect: open authUrl in the browser, then call finish_connect. */
export interface ConnectStart {
  sessionId: string;
  authUrl: string;
  redirectUri: string;
}

/** An account the signed-in user can add (a Facebook Page, a LinkedIn page). */
export interface AccountOption {
  id: string;
  name: string;
  username?: string | null;
  avatarUrl?: string | null;
}

/** finish_connect: the channel, or the accounts to choose from. */
export type ConnectOutcome =
  | { status: "connected"; channel: Channel; declined?: DeclinedOption[] }
  | { status: "chooseAccount"; sessionId: string; accounts: AccountOption[]; declined?: DeclinedOption[] };

/** Whether app credentials are saved for an oauth provider. Secrets are never returned. */
export interface AppCredentialStatus {
  provider: string;
  configured: boolean;
  /** Saved non-secret values (the client id), to pre-fill the form. */
  fields: Record<string, unknown>;
  /** Nothing saved for this provider, but these values come from the keys saved for this platform (by name); the secret is used without being shown. */
  sharedFrom?: string;
}

/** S3-compatible bucket for media the platforms fetch by URL, as the core stores it. */
export interface BucketConfig {
  endpoint: string;
  region: string;
  bucket: string;
  accessKeyId: string;
  /** Write only: empty when read back; empty on save keeps the saved one. */
  secretAccessKey: string;
  publicBaseUrl?: string | null;
  virtualHostStyle?: boolean | null;
}

// ---------------------------------------------------------------- UI shapes
// What the screens work with. api.ts maps the core shapes above to these.

/** One try at sending a post, from the core's attempt log. */
export interface Attempt {
  attempt: number;
  /** "ok", "failed", "retry", "running" and so on, as the core records it. */
  outcome: string;
  message?: string | null;
  messageCoded?: Coded | null;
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
  /** Kept as saved; the form does not show it. */
  virtualHostStyle?: boolean | null;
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
  avatarUrl?: string | null;
}

/** What a finished sign-in gives back: a channel, or accounts to choose from. */
export type SignInResult = ({ kind: "connected"; channel: Channel } | { kind: "choose"; accounts: PickableAccount[] }) & {
  /** Choices connected without, because their permissions were not granted. */
  declined: DeclinedOption[];
};

/** Why a channel's post can't be scheduled as it is (validate_post). */
export interface ChannelProblem {
  /** The core's error code, for example "invalid" or "media_host_required". */
  code: string;
  message: string;
  /** `message` as a coded message, when it is still the core's English. */
  coded?: Coded | null;
  /** Keys of the post settings the problems are about, to point at them. */
  fields?: string[];
}

/** One post of a thread as the composer edits it. */
export interface ThreadEdit {
  /** Set for posts that already exist. */
  id?: string | null;
  content: string;
  /** Media library ids. */
  media: string[];
  delayMinutes: number;
}

// ---------------------------------------------------------------- Additions 0.12: appearance, notifications, time zone

/** The colour theme. "system" follows the computer. */
export type Theme = "system" | "light" | "dark";

/** The time zone Posta plans in. `zone` is the one picked (null: the computer's). */
export interface TimeZoneSetting {
  zone: string | null;
  /** The zone in use. */
  effective: string;
  /** This computer's zone. */
  computer: string;
}

/** Which kinds of notification to give, for one way of telling. */
export interface NoticeKinds {
  published: boolean;
  failed: boolean;
  attention: boolean;
  reconnect: boolean;
}

export interface NotificationSettings {
  desktop: NoticeKinds;
  email: NoticeKinds;
}

export type SmtpSecurity = "tls" | "starttls" | "none";

/** The person's own mail server. `password` is write-only: empty when read; empty when saving keeps the saved one. */
export interface EmailSettings {
  host: string;
  /** 0 picks the usual port for the security. */
  port: number;
  security: SmtpSecurity;
  username: string;
  password: string;
  passwordSaved?: boolean;
  from: string;
  to: string;
}

/** What a click on a desktop notification opens. */
export type OpenTarget = { kind: "post"; id: string } | { kind: "channels" } | { kind: "calendar" } | { kind: "workspace"; id: string };

// ---------------------------------------------------------------- automation (0.11)

/** What becomes of a feed's new items: a draft each, or scheduled at the channels' next free slot. */
export type FeedMode = "draft" | "nextSlot";

/** An RSS or Atom feed whose new items become posts. */
export interface Feed {
  id: string;
  url: string;
  /** The feed's own title, as last read. */
  title: string;
  channelIds: string[];
  /** Text of each post; {title}, {link} and {summary} are filled in. */
  template: string;
  mode: FeedMode;
  enabled: boolean;
  intervalMinutes: number;
  checkedAt: string | null;
  nextCheckAt: string | null;
  /** Failed checks in a row. */
  failures: number;
  lastError: string | null;
  lastErrorCoded?: Coded | null;
  /** A sentence about the last check that found items. */
  note: string | null;
  noteCoded?: Coded | null;
  postedCount: number;
  lastPostedAt: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface FeedInput {
  /** Absent: a new feed. */
  id?: string | null;
  url: string;
  channelIds: string[];
  template?: string | null;
  mode: FeedMode;
  enabled?: boolean | null;
  intervalMinutes?: number | null;
}

/** What one check of a feed did. */
export interface FeedCheck {
  feed: Feed;
  notModified: boolean;
  newItems: number;
  posts: Post[];
  skipped: number;
}

export type WebhookEvent = "post.published" | "post.failed" | "post.needs_attention" | "test";

export interface WebhookDelivery {
  id: number;
  webhookId: string;
  deliveryId: string;
  event: string;
  postId: string | null;
  outcome: "sending" | "delivered" | "failed";
  attempts: number;
  statusCode: number | null;
  message: string | null;
  messageCoded?: Coded | null;
  createdAt: string;
  finishedAt: string | null;
}

export interface Webhook {
  id: string;
  name: string;
  url: string;
  events: WebhookEvent[];
  /** Empty: posts on every channel. */
  channelIds: string[];
  enabled: boolean;
  /** A signing secret is saved; it is never returned. */
  hasSecret: boolean;
  lastDelivery: WebhookDelivery | null;
  createdAt: string;
  updatedAt: string;
}

export interface WebhookInput {
  id?: string | null;
  name: string;
  url: string;
  events: WebhookEvent[];
  channelIds: string[];
  enabled?: boolean | null;
  /** Absent: keep the saved secret. "": remove it. Otherwise the new secret (16 characters or more). */
  secret?: string | null;
}

export interface LocalApiStatus {
  enabled: boolean;
  port: number;
  running: boolean;
  /** http://127.0.0.1:<port> while running. */
  address: string | null;
  /** Why it could not start. */
  error: string | null;
  hasToken: boolean;
}

/** `token` is set only when a new access key was made: show it once. */
export interface LocalApiChange {
  status: LocalApiStatus;
  token: string | null;
}

// ---------------------------------------------------------------- calendar views and search (0.9)

/** Filters and paging for query_posts (the core's PostQuery). Every field is optional. */
export interface PostQuery {
  from?: string | null;
  to?: string | null;
  status?: PostStatus | null;
  channelId?: string | null;
  /** Leave thread replies out. */
  rootsOnly?: boolean;
  tag?: string | null;
  /** Words to find (case ignored) in the text, a reply's text, the channel's name or a tag. */
  search?: string | null;
  /** Failed, needs review, or scheduled and late. */
  needsAttention?: boolean;
  /** Latest time first. */
  newestFirst?: boolean;
  limit?: number | null;
  offset?: number;
}

/** One page of a list, with the number of matching items. */
export interface Page<T> {
  items: T[];
  total: number;
}

// ---------------------------------------------------------------- analytics

/** What a provider offers (Postiz analyticsDays, analyticsPreviousPeriod, postAnalytics). */
export interface AnalyticsSupport {
  /** The ranges offered, in days. */
  days: number[];
  /** The previous period can be compared. */
  previousPeriod: boolean;
  /** Per-post statistics. */
  posts: boolean;
  /** The permissions reading statistics needs. */
  permissions: string[];
  /** The sign-in choice (optionalScopes key) that asks for them. */
  option: string | null;
}

export type Aggregation = "sum" | "average" | "latest";

export interface AnalyticsPoint {
  /** YYYY-MM-DD */
  date: string;
  value: number;
}

export interface AnalyticsBreakdown {
  label: string;
  values: { label: string; value: number }[];
}

export interface AnalyticsMetric {
  label: string;
  data: AnalyticsPoint[];
  aggregation: Aggregation;
  /** The value is a percentage. */
  percent: boolean;
  breakdowns?: AnalyticsBreakdown[];
  /** The value for the whole period. */
  total: number | null;
  /** The same metric over the period before, where the platform gives it. */
  previous?: { total: number; from: string; to: string };
}

export type AnalyticsStatus = "ok" | "notAvailable" | "needsPermission" | "needsReconnect" | "tryLater";

export interface PermissionHint {
  /** The optionalScopes key to turn on when reconnecting. */
  option: string;
  label: string;
  permissions: string[];
}

export interface ChannelAnalytics {
  channelId: string;
  provider: string;
  days: number;
  status: AnalyticsStatus;
  reason: string | null;
  reasonCoded?: Coded | null;
  permission: PermissionHint | null;
  metrics: AnalyticsMetric[];
  from: string;
  to: string;
  fetchedAt: string | null;
  comparesPrevious: boolean;
}

export interface PostAnalytics {
  postId: string;
  channelId: string;
  provider: string;
  status: AnalyticsStatus;
  reason: string | null;
  reasonCoded?: Coded | null;
  permission: PermissionHint | null;
  metrics: AnalyticsMetric[];
  fetchedAt: string | null;
}
