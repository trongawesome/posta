// The assistant in a plain browser (screenshots, design work): a scripted
// AI that looks at the channels and proposes a post. Same shapes as the
// Tauri commands in src-tauri/src/agent_commands.rs.

import type { AgentApplied, AgentInfo, AgentItem, AgentProgress, AgentThread, AgentThreadInfo } from "./agentTypes";

type Listener = (jobId: string, progress: AgentProgress) => void;
const listeners = new Set<Listener>();
const stopped = new Set<string>();

export function onMockAgentProgress(cb: Listener): () => void {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

const delay = (ms: number) => new Promise((r) => setTimeout(r, ms));

export function makeAgentMock(deps: { channels: () => { id: string; name: string; provider: string }[] }) {
  const send = (jobId: string, p: AgentProgress) => listeners.forEach((l) => l(jobId, p));
  const threads = new Map<string, AgentThread>();
  const info = (th: AgentThread): AgentThreadInfo => ({ id: th.id, title: th.title, createdAt: th.createdAt ?? th.updatedAt, updatedAt: th.updatedAt });
  return {
    async agent_threads(): Promise<AgentThreadInfo[]> {
      return [...threads.values()].map(info).sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
    },
    async agent_thread(args: { id: string }): Promise<AgentThread> {
      const th = threads.get(args.id);
      if (!th) throw Object.assign(new Error("Could not find that conversation."), { code: "not_found" });
      return structuredClone(th);
    },
    async save_agent_thread(args: { thread: AgentThread }): Promise<AgentThread> {
      const th = { ...args.thread, createdAt: args.thread.createdAt ?? new Date().toISOString(), updatedAt: new Date().toISOString() };
      threads.set(th.id, structuredClone(th));
      return th;
    },
    async delete_agent_thread(args: { id: string }): Promise<void> {
      threads.delete(args.id);
    },

    async agent_info(): Promise<AgentInfo> {
      await delay(60);
      return { ready: true, service: "Claude Code", model: "sonnet", problem: null };
    },

    async agent_turn(args: { history: AgentItem[]; language: string; jobId: string }): Promise<AgentItem[]> {
      const { jobId } = args;
      const out: AgentItem[] = [];
      const emit = (item: AgentItem) => {
        out.push(item);
        send(jobId, { kind: "item", item });
      };
      const check = () => {
        if (stopped.delete(jobId)) throw Object.assign(new Error("Stopped."), { code: "ai_cancelled" });
      };
      send(jobId, { kind: "thinking", step: 1 });
      await delay(700);
      check();
      const chans = deps.channels();
      send(jobId, { kind: "running", name: "list_channels", title: "List channels" });
      await delay(400);
      emit({
        kind: "tool",
        name: "list_channels",
        title: "List channels",
        arguments: {},
        ok: true,
        result: JSON.stringify({ channels: chans.map((c) => ({ id: c.id, name: c.name, platform: c.provider })) }),
      });
      send(jobId, { kind: "thinking", step: 2 });
      await delay(900);
      check();
      const target = chans.slice(0, 2);
      const text =
        "Behind the scenes at the studio this week: three new glaze tests came out of the kiln, and the blue one is our favourite so far. 💙\n\nWhich one should we make next?";
      emit({
        kind: "assistant",
        text: `Here's a draft for **${target.map((c) => c.name).join(" and ")}**:\n\n> ${text.replace(/\n\n/g, "\n> \n> ")}\n\nI've set it for tomorrow at 09:00, your best time last month. Apply the card below to schedule it, or tell me what to change.`,
      });
      emit({
        kind: "proposal",
        id: `p${Date.now()}`,
        name: "create_post",
        title: "Create post",
        summary: `Schedule the post on ${target.map((c) => c.name).join(" and ")} for tomorrow at 09:00`,
        status: "pending",
        arguments: { channelIds: target.map((c) => c.id), content: text, mode: "schedule", publishAt: new Date(Date.now() + 86_400_000).toISOString() },
      });
      return out;
    },

    async agent_apply(_args: { name: string; arguments: Record<string, unknown> }): Promise<AgentApplied> {
      void _args;
      await delay(500);
      return { ok: true, result: "Saved. It is scheduled and will go out from this computer." };
    },
  };
}

/** `ai_cancel` in the browser also stops a scripted turn. */
export function stopMockTurn(jobId: string) {
  stopped.add(jobId);
}
