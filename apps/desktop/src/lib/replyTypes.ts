// Keyword replies to comments (additions 0.22). Mirrors
// crates/posta-core/src/comment_replies.rs.

import type { PermissionHint } from "./plugTypes";
import type { Coded } from "../i18n";

export interface ReplyRule {
  id: string;
  channelId: string;
  keywords: string[];
  reply: string;
  enabled: boolean;
  /** List order: the first rule that matches answers. */
  position: number;
  /** Comments made from then on may be answered. */
  since: string;
  createdAt: string;
  updatedAt: string;
}

export interface ReplyRuleInput {
  /** Absent: a new rule, added at the end. */
  id?: string;
  channelId: string;
  keywords: string[];
  reply: string;
  enabled?: boolean;
}

export type ReplyState = "waiting" | "sending" | "done" | "failed" | "unknown" | "cancelled";

export interface ReplyActivity {
  id: string;
  channelId: string;
  ruleId?: string;
  commentId: string;
  mediaId: string;
  mediaUrl?: string;
  /** The commenter's user name (someone else's words). */
  author?: string;
  /** The comment (someone else's words). */
  commentText?: string;
  commentedAt?: string;
  reply: string;
  state: ReplyState;
  attempts: number;
  nextAt?: string;
  message?: string;
  messageCoded?: Coded | null;
  replyId?: string;
  createdAt: string;
  updatedAt: string;
  /** "relay" when the relay answered it (0.24). */
  via?: string | null;
}

export interface ReplyQuery {
  channelId?: string;
  openOnly?: boolean;
  limit?: number;
}

export interface ReplyLimits {
  checkEveryMinutes: number;
  maxPosts: number;
  postDays: number;
  maxCommentAgeHours: number;
  perRun: number;
  perHour: number;
  perDay: number;
  maxRules: number;
  maxKeywords: number;
  maxKeywordChars: number;
  maxReplyChars: number;
}

export interface PlatformReplies {
  provider: string;
  name: string;
  permission: PermissionHint;
}

export interface ReplySupport {
  platforms: PlatformReplies[];
  limits: ReplyLimits;
}

export interface ReplyStatus {
  channelId: string;
  /** `unsupported`, `off` (no rule on), `watching`, `paused` or `stopped`. */
  state: "unsupported" | "off" | "watching" | "paused" | "stopped";
  rulesOn: number;
  needsPermission: boolean;
  needsReconnect: boolean;
  permission?: PermissionHint;
  message?: string;
  messageCoded?: Coded | null;
  pausedUntil?: string;
  checkedAt?: string;
  nextCheckAt?: string;
  limits: ReplyLimits;
  /** Answering at the relay (0.24); absent on platforms without replies. */
  relay?: ReplyRelay | null;
}

/** "Also answer while this computer is off" for one channel (0.24). */
export interface ReplyRelay {
  channelId: string;
  /** The switch is on. */
  wanted: boolean;
  /** Who answers now: this computer, the relay, or being handed over. */
  answerer: "desktop" | "handing" | "relay";
  /** The switch can be turned on; when not, `reason` says why. */
  available: boolean;
  reason?: string;
  reasonCoded?: Coded | null;
  /** The last problem handing over or taking back. */
  message?: string;
  messageCoded?: Coded | null;
}

export interface ReplyRun {
  checked: number;
  seen: number;
  queued: number;
  sent: number;
}
