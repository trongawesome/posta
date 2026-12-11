// The 0.22 commands (keyword replies to comments), in
// src-tauri/src/reply_commands.rs. Inside Tauri they go through `invoke`;
// in a plain browser to ./replyMock.ts.

import { invoke } from "@tauri-apps/api/core";
import { inTauri, PostaError } from "./api";
import { replyMock } from "./replyMock";
import type { ReplyActivity, ReplyQuery, ReplyRelay, ReplyRule, ReplyRuleInput, ReplyRun, ReplyStatus, ReplySupport } from "./replyTypes";

type ReplyMock = typeof replyMock;

async function call<K extends keyof ReplyMock>(name: K, args: Parameters<ReplyMock[K]>[0] | Record<string, never> = {}): Promise<Awaited<ReturnType<ReplyMock[K]>>> {
  if (inTauri) {
    try {
      return (await invoke(name, { args })) as Awaited<ReturnType<ReplyMock[K]>>;
    } catch (e) {
      if (e instanceof Error) throw e;
      if (e && typeof e === "object" && "message" in e) {
        const o = e as { code?: unknown; message?: unknown };
        throw new PostaError(typeof o.code === "string" ? o.code : "unknown", String(o.message));
      }
      throw new PostaError("unknown", String(e));
    }
  }
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  return (replyMock[name] as (a: any) => any)(args);
}

/** Platforms with comment replies, and the limits. */
export const replySupport = (): Promise<ReplySupport> => call("reply_support");
/** Rules of one channel (or all), in list order. */
export const replyRules = (channelId?: string): Promise<ReplyRule[]> => call("reply_rules", { channelId });
/** Creates a rule (no id) or changes one. */
export const saveReplyRule = (rule: ReplyRuleInput): Promise<ReplyRule> => call("save_reply_rule", { rule });
export const removeReplyRule = (id: string): Promise<void> => call("remove_reply_rule", { id });
/** Replies, newest first. */
export const replyActivity = (query: ReplyQuery = {}): Promise<ReplyActivity[]> => call("reply_activity", { query });
/** Whether the channel's comments are being checked, and why not. */
export const replyStatus = (channelId: string): Promise<ReplyStatus> => call("reply_status", { channelId });
/** "Also answer while this computer is off": hands the channel's comments
 * to the relay (on) or takes them back (off). */
export const setReplyRelay = (channelId: string, on: boolean): Promise<ReplyRelay> => call("set_reply_relay", { channelId, on });
/** Checks now (also runs every minute on its own). */
export const runReplies = (): Promise<ReplyRun> => call("run_replies");
