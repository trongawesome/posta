// The workspace commands (Additions 0.17), in src-tauri/src/workspace_commands.rs.
// Inside Tauri they go through `invoke`; in a plain browser to ./workspaceMock.ts.

import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { inTauri, PostaError } from "./api";
import { workspaceMock } from "./workspaceMock";
import type { Workspace, WorkspaceInput } from "./workspaceTypes";

type WorkspaceMock = typeof workspaceMock;

async function call<K extends keyof WorkspaceMock>(name: K, args: Parameters<WorkspaceMock[K]>[0] | Record<string, never> = {}): Promise<Awaited<ReturnType<WorkspaceMock[K]>>> {
  if (inTauri) {
    try {
      return (await invoke(name, { args })) as Awaited<ReturnType<WorkspaceMock[K]>>;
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
  return (workspaceMock[name] as (a: any) => any)(args);
}

// ---------------------------------------------------------------- the list, shared by the switcher and Settings

let cached: Workspace[] | null = null;
const listeners = new Set<(w: Workspace[]) => void>();

/** Reads the list again and tells every `useWorkspaces`. */
export async function reloadWorkspaces(): Promise<Workspace[]> {
  const list = await call("workspaces");
  cached = list;
  listeners.forEach((l) => l(list));
  return list;
}

/** Every workspace (null while loading); `current` is the one shown. */
export function useWorkspaces(): Workspace[] | null {
  const [list, setList] = useState<Workspace[] | null>(cached);
  useEffect(() => {
    listeners.add(setList);
    if (!cached) reloadWorkspaces().catch(() => {});
    return () => {
      listeners.delete(setList);
    };
  }, []);
  return list;
}

export const createWorkspace = async (workspace: WorkspaceInput): Promise<Workspace> => {
  const w = await call("create_workspace", { workspace });
  await reloadWorkspaces();
  return w;
};

export const updateWorkspace = async (id: string, workspace: WorkspaceInput): Promise<Workspace> => {
  const w = await call("update_workspace", { id, workspace });
  await reloadWorkspaces();
  return w;
};

/** Deletes a workspace that isn't shown; `confirmName` is the name as typed. */
export const deleteWorkspace = async (id: string, confirmName: string): Promise<Workspace> => {
  const w = await call("delete_workspace", { id, confirmName });
  await reloadWorkspaces();
  return w;
};

/** Makes `id` current; the app then restarts into it (the browser preview reloads). */
export const switchWorkspace = (id: string): Promise<Workspace> => call("switch_workspace", { id });

// ---------------------------------------------------------------- switching from anywhere

export interface SwitchRequest {
  id: string;
  /** Ask before switching even with nothing open (a click on another workspace's notification). */
  ask?: boolean;
}

let host: ((r: SwitchRequest) => void) | null = null;

/** Called by <WorkspaceSwitchHost>, which asks first when work is open. */
export function setSwitchHost(fn: ((r: SwitchRequest) => void) | null) {
  host = fn;
}

/** Switch to workspace `id`, through the host (which saves or asks first). */
export function requestSwitch(r: SwitchRequest) {
  if (host) host(r);
  else void switchWorkspace(r.id);
}
