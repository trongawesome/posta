// Plugs (additions 0.16): like rules per channel and the actions that
// follow a post. Mirrors crates/posta-core/src/plugs.rs.

export type PlugKind = "repost" | "reply" | "comment";

export type PlugState = "planned" | "watching" | "waiting" | "sending" | "done" | "failed" | "unknown" | "ended" | "stopped" | "cancelled";

export interface PermissionHint {
  option: string;
  label: string;
  permissions: string[];
}

/** One platform's plugs. */
export interface PlatformPlugs {
  provider: string;
  name: string;
  likeRepost: boolean;
  likeReply: boolean;
  othersRepost: boolean;
  othersComment: boolean;
  /** Set when reading likes costs money (X). */
  readCost?: string;
  maxChecks: number;
  checkEveryHours: number;
  /** The sign-in choice reading likes needs (Threads). */
  likesPermission?: PermissionHint;
}

export interface PlugRule {
  id: string;
  channelId: string;
  plug: PlugKind;
  likes: number;
  text: string | null;
  enabled: boolean;
  since: string;
  createdAt: string;
  updatedAt: string;
}

export interface PlugRuleInput {
  channelId: string;
  plug: PlugKind;
  likes: number;
  text?: string | null;
  enabled?: boolean;
}

/** One choice in a post's settings (`settings.plugs`). */
export interface PostPlug {
  plug: "repost" | "comment";
  channelIds: string[];
  delayMinutes: number;
  text?: string | null;
}

export const PLUGS_SETTING = "plugs";

export interface PlugActivity {
  /** Empty for a planned action. */
  id: string;
  source: "likes" | "post";
  plug: PlugKind;
  postId: string;
  channelId: string;
  state: PlugState;
  ruleId?: string;
  threshold?: number;
  likes?: number;
  checks: number;
  maxChecks: number;
  delayMinutes?: number;
  text?: string;
  nextAt?: string;
  message?: string;
  /** `message` as a coded message, for its translation. */
  messageCoded?: import("../i18n").Coded | null;
  resultUrl?: string;
  updatedAt?: string;
}

export interface PlugQuery {
  channelId?: string;
  postId?: string;
  openOnly?: boolean;
  limit?: number;
}
