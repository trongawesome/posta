// Browser-preview versions of the workspace commands (workspace_commands.rs).
// The list is kept in localStorage; switching reloads the page, as the app
// restarts into the other workspace. The preview's posts and channels are
// the same sample data in every workspace.

import { PostaError } from "./errors";
import type { Workspace, WorkspaceInput } from "./workspaceTypes";

const KEY = "posta.mock.workspaces";
const delay = (ms = 150) => new Promise((r) => setTimeout(r, ms));

interface Stored {
  current: string;
  list: Omit<Workspace, "current" | "isDefault" | "path">[];
}

function load(): Stored {
  try {
    const raw = localStorage.getItem(KEY);
    if (raw) return JSON.parse(raw) as Stored;
  } catch {
    // Fresh list.
  }
  return { current: "default", list: [{ id: "default", name: "Default", color: null, emoji: null }] };
}

function save(s: Stored) {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    // Not kept; fine.
  }
}

const view = (s: Stored): Workspace[] =>
  s.list.map((w) => ({
    ...w,
    current: w.id === s.current,
    isDefault: w.id === "default",
    path: w.id === "default" ? "~/Library/Application Support/posta" : `~/Library/Application Support/posta/workspaces/${w.id}`,
  }));

function clean(s: Stored, input: WorkspaceInput, except?: string): WorkspaceInput {
  const name = input.name.trim().replace(/\s+/g, " ");
  if (!name) throw new PostaError("invalid", "Give the workspace a name.");
  if (name.length > 60) throw new PostaError("invalid", "Keep the workspace name under 60 characters.");
  if (s.list.some((w) => w.id !== except && w.name.toLowerCase() === name.toLowerCase()))
    throw new PostaError("invalid", `There is already a workspace called "${name}". Pick another name.`);
  const emoji = input.emoji?.trim() || null;
  if (emoji && ([...new Intl.Segmenter().segment(emoji)].length !== 1 || /[\p{L}\p{N}]/u.test(emoji)))
    throw new PostaError("invalid", "Use a single emoji.");
  return { name, color: input.color, emoji };
}

export const workspaceMock = {
  async workspaces(): Promise<Workspace[]> {
    await delay(60);
    return view(load());
  },
  async create_workspace(args: { workspace: WorkspaceInput }): Promise<Workspace> {
    await delay();
    const s = load();
    const w = { id: Math.random().toString(16).slice(2, 14), ...clean(s, args.workspace), createdAt: new Date().toISOString() };
    s.list.push(w);
    save(s);
    return view(s).find((x) => x.id === w.id)!;
  },
  async update_workspace(args: { id: string; workspace: WorkspaceInput }): Promise<Workspace> {
    await delay();
    const s = load();
    const i = s.list.findIndex((w) => w.id === args.id);
    if (i < 0) throw new PostaError("not_found", "Could not find that workspace. It may have been deleted.");
    s.list[i] = { ...s.list[i], ...clean(s, args.workspace, args.id) };
    save(s);
    return view(s)[i];
  },
  async switch_workspace(args: { id: string }): Promise<Workspace> {
    await delay();
    const s = load();
    if (!s.list.some((w) => w.id === args.id)) throw new PostaError("not_found", "Could not find that workspace. It may have been deleted.");
    s.current = args.id;
    save(s);
    // The app restarts into it; the preview reloads.
    setTimeout(() => location.reload(), 600);
    return view(s).find((w) => w.id === args.id)!;
  },
  async delete_workspace(args: { id: string; confirmName: string }): Promise<Workspace> {
    await delay(400);
    const s = load();
    const w = view(s).find((x) => x.id === args.id);
    if (!w) throw new PostaError("not_found", "Could not find that workspace. It may have been deleted.");
    if (w.isDefault) throw new PostaError("invalid", "The Default workspace can’t be deleted.");
    if (w.current) throw new PostaError("invalid", "Switch to another workspace before deleting this one.");
    if (args.confirmName.trim() !== w.name) throw new PostaError("invalid", `Type the workspace name, ${w.name}, to delete it.`);
    s.list = s.list.filter((x) => x.id !== args.id);
    save(s);
    return w;
  },
};
