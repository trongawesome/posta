// The 0.16 commands (plugs), in src-tauri/src/plug_commands.rs.
// Inside Tauri they go through `invoke`; in a plain browser to ./plugMock.ts.

import { invoke } from "@tauri-apps/api/core";
import { inTauri, PostaError } from "./api";
import { plugMock } from "./plugMock";
import type { PlatformPlugs, PlugActivity, PlugQuery, PlugRule, PlugRuleInput } from "./plugTypes";

type PlugMock = typeof plugMock;

async function call<K extends keyof PlugMock>(name: K, args: Parameters<PlugMock[K]>[0] | Record<string, never> = {}): Promise<Awaited<ReturnType<PlugMock[K]>>> {
  if (inTauri) {
    try {
      return (await invoke(name, { args })) as Awaited<ReturnType<PlugMock[K]>>;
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
  return (plugMock[name] as (a: any) => any)(args);
}

/** Every platform with at least one plug. */
export const plugSupport = (): Promise<PlatformPlugs[]> => call("plug_support");
/** Like rules, of one channel or all. */
export const plugRules = (channelId?: string): Promise<PlugRule[]> => call("plug_rules", { channelId });
/** Creates or changes the channel's rule for this action. */
export const savePlugRule = (rule: PlugRuleInput): Promise<PlugRule> => call("save_plug_rule", { rule });
export const removePlugRule = (id: string): Promise<void> => call("remove_plug_rule", { id });
/** Actions, newest change first. */
export const plugActivity = (query: PlugQuery = {}): Promise<PlugActivity[]> => call("plug_activity", { query });
/** Every action of one post, planned ones included. */
export const postPlugs = (postId: string): Promise<PlugActivity[]> => call("post_plugs", { postId });
/** Cancels an action that was not sent. */
export const cancelPlug = (id: string): Promise<PlugActivity> => call("cancel_plug", { id });
