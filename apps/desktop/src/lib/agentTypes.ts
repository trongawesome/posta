// The assistant (crates/posta-agent, src-tauri/src/agent_commands.rs).

/** One entry of a conversation, as the backend reads and returns it. */
export type AgentItem =
  | { kind: "user"; text: string }
  | { kind: "assistant"; text: string }
  /** A read tool the assistant ran. */
  | { kind: "tool"; name: string; title: string; arguments: Record<string, unknown>; result: string; ok: boolean }
  /** A change the assistant proposes; it runs only when the person applies it. */
  | {
      kind: "proposal";
      id: string;
      name: string;
      title: string;
      arguments: Record<string, unknown>;
      summary: string;
      status: ProposalStatus;
      result?: string;
    };

export type ProposalStatus = "pending" | "applied" | "failed" | "dismissed" | "opened";

export type AgentProgress =
  | { kind: "thinking"; step: number }
  | { kind: "running"; name: string; title: string }
  | { kind: "item"; item: AgentItem };

export interface AgentInfo {
  ready: boolean;
  service: string | null;
  model: string | null;
  problem: string | null;
}

export interface AgentApplied {
  ok: boolean;
  result: string;
}

/** A conversation, as kept in the workspace. */
export interface AgentThread {
  id: string;
  title: string;
  createdAt?: string;
  updatedAt: string;
  items: AgentItem[];
}

/** A conversation in the list. */
export interface AgentThreadInfo {
  id: string;
  title: string;
  createdAt: string;
  updatedAt: string;
}
