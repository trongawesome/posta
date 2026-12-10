// Settings → Workspaces (Additions 0.17): separate sets of channels, posts,
// media and settings. New, edit, switch, delete (typing the name).

import { useState } from "react";
import { Check, Plus } from "lucide-react";
import { createWorkspace, deleteWorkspace, requestSwitch, updateWorkspace, useWorkspaces } from "../lib/workspaceApi";
import { WORKSPACE_COLORS, type Workspace, type WorkspaceColor, type WorkspaceInput } from "../lib/workspaceTypes";
import { WorkspaceMark } from "../components/WorkspaceSwitcher";
import { Button, ErrorNote, Modal, ModalHeader, Spinner, TextField, useToast } from "../components/ui";
import { SettingsSection } from "./AppearanceSettings";

/** "For the Client A workspace…" under the Settings title once there are several workspaces. */
export function useWorkspaceScope(): string | undefined {
  const list = useWorkspaces();
  const current = list?.find((w) => w.current);
  if (!list || list.length < 2 || !current) return undefined;
  return `For the ${current.name} workspace. The theme in Appearance applies to all of them.`;
}

/** The MCP server name `posta-mcp --print-config --workspace` uses (config.rs `server_name`). */
const mcpName = (name: string) => {
  const slug = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return slug ? `posta-${slug}` : "posta-workspace";
};

const shellQuote = (s: string) => (/^[A-Za-z0-9._-]+$/.test(s) ? s : `'${s.replace(/'/g, `'\\''`)}'`);

export function WorkspaceSettings() {
  const list = useWorkspaces();
  const open = list?.find((w) => w.current);
  const [editing, setEditing] = useState<Workspace | "new" | null>(null);
  const [deleting, setDeleting] = useState<Workspace | null>(null);

  return (
    <>
      <SettingsSection
        title="Workspaces"
        description="Keep clients, or personal and work, completely apart. Each workspace has its own channels, posts, media and settings, including the time zone, notifications, AI keys, link shortener and storage bucket. The theme is the same everywhere."
      >
        {!list ? (
          <Spinner />
        ) : (
          <ul className="divide-y divide-line rounded-[8px] border border-line">
            {list.map((w) => (
              <li key={w.id} className="flex items-center gap-3 px-3 py-2.5">
                <WorkspaceMark workspace={w} size={22} />
                <div className="min-w-0 flex-1">
                  <p className="truncate font-medium">{w.name}</p>
                  <p className="text-[12px] text-muted">
                    {w.current ? "Open now" : "Its posts still go out while Posta is open"}
                    {w.isDefault && " · Your original Posta data"}
                  </p>
                </div>
                {!w.current && (
                  <Button size="sm" onClick={() => requestSwitch({ id: w.id })}>
                    Switch
                  </Button>
                )}
                <Button size="sm" variant="ghost" onClick={() => setEditing(w)}>
                  Edit
                </Button>
                {!w.isDefault && (
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={w.current}
                    title={w.current ? "Switch to another workspace to delete this one" : undefined}
                    onClick={() => setDeleting(w)}
                    className="text-st-failed"
                  >
                    Delete…
                  </Button>
                )}
              </li>
            ))}
          </ul>
        )}
        <div className="mt-4">
          <Button onClick={() => setEditing("new")}>
            <Plus size={14} aria-hidden />
            New workspace…
          </Button>
        </div>
      </SettingsSection>
      <SettingsSection
        title="Assistants and the command line"
        description={
          <>
            The <code className="font-mono text-[12px]">posta</code> command and AI assistants work in the workspace that was open last unless you name another with{" "}
            <code className="font-mono text-[12px]">--workspace</code>. An assistant connection reaches one workspace; add one for each workspace it should work in.
          </>
        }
      >
        {open && !open.isDefault && (
          <div>
            <p className="text-[12px] text-muted">For Claude Code and {open.name}:</p>
            <code className="mt-1.5 block overflow-x-auto rounded-[6px] bg-hover px-3 py-2 font-mono text-[12px] whitespace-nowrap select-all">
              claude mcp add {mcpName(open.name)} -- posta-mcp --workspace {shellQuote(open.name)}
            </code>
          </div>
        )}
      </SettingsSection>
      {editing && <WorkspaceDialog workspace={editing === "new" ? null : editing} onClose={() => setEditing(null)} />}
      {deleting && <DeleteDialog workspace={deleting} onClose={() => setDeleting(null)} />}
    </>
  );
}

function WorkspaceDialog({ workspace, onClose }: { workspace: Workspace | null; onClose: () => void }) {
  const toast = useToast();
  const [form, setForm] = useState<WorkspaceInput>({
    name: workspace?.name ?? "",
    color: workspace?.color ?? (workspace ? null : "blue"),
    emoji: workspace?.emoji ?? null,
  });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      if (workspace) {
        const w = await updateWorkspace(workspace.id, form);
        toast(`Saved ${w.name}`);
      } else {
        const w = await createWorkspace(form);
        toast(`Created ${w.name}`);
      }
      onClose();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  const title = workspace ? "Edit workspace" : "New workspace";
  return (
    <Modal label={title} onClose={onClose} className="w-[min(440px,100%)]">
      <ModalHeader title={title} onClose={onClose} />
      <form
        className="flex flex-col gap-5 p-5"
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <TextField label="Name" value={form.name} onChange={(name) => setForm({ ...form, name })} placeholder="Client A" autoFocus />
        <div className="flex items-end gap-6">
          <fieldset>
            <legend className="text-[13px] font-medium">Colour</legend>
            <div role="radiogroup" aria-label="Colour" className="mt-2 flex gap-1.5">
              {WORKSPACE_COLORS.map((c) => {
                const on = (form.color ?? null) === c.id;
                return (
                  <button
                    key={c.id}
                    type="button"
                    role="radio"
                    aria-checked={on}
                    aria-label={c.label}
                    title={c.label}
                    onClick={() => setForm({ ...form, color: on ? null : (c.id as WorkspaceColor) })}
                    className={`flex h-7 w-7 items-center justify-center rounded-full ${c.dot} ${on ? "ring-2 ring-ink ring-offset-2 ring-offset-surface" : ""}`}
                  >
                    {on && <Check size={13} className="text-on-ink" aria-hidden />}
                  </button>
                );
              })}
            </div>
          </fieldset>
          <div className="w-[120px]">
            <TextField label="Emoji (optional)" value={form.emoji ?? ""} onChange={(v) => setForm({ ...form, emoji: v || null })} />
          </div>
        </div>
        <div className="flex items-center gap-3 rounded-[8px] bg-subtle px-3 py-2.5">
          <WorkspaceMark workspace={{ name: form.name || "?", color: form.color, emoji: form.emoji }} size={22} />
          <span className="truncate font-medium">{form.name.trim() || "Workspace name"}</span>
        </div>
        {!workspace && <p className="text-[12px] text-muted">It starts empty: connect its channels after switching to it.</p>}
        {error && <ErrorNote message={error} />}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" busy={busy} disabled={!form.name.trim()}>
            {workspace ? "Save" : "Create workspace"}
          </Button>
        </div>
      </form>
    </Modal>
  );
}

function DeleteDialog({ workspace, onClose }: { workspace: Workspace; onClose: () => void }) {
  const toast = useToast();
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const matches = typed.trim() === workspace.name;
  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      await deleteWorkspace(workspace.id, typed);
      toast(`Deleted ${workspace.name}`);
      onClose();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal label={`Delete ${workspace.name}`} onClose={onClose} className="w-[min(440px,100%)]">
      <ModalHeader title={`Delete ${workspace.name}?`} onClose={onClose} />
      <form
        className="flex flex-col gap-4 p-5"
        onSubmit={(e) => {
          e.preventDefault();
          if (matches) void remove();
        }}
      >
        <p className="text-ink-soft">
          This deletes the workspace’s channels, posts, media and settings, and removes its saved sign-ins and keys from this computer. Nothing is deleted on the social platforms. It can’t be undone.
        </p>
        <TextField label={`Type ${workspace.name} to confirm`} value={typed} onChange={setTyped} autoFocus />
        {error && <ErrorNote message={error} />}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="danger" busy={busy} disabled={!matches} className="disabled:opacity-45">
            Delete workspace
          </Button>
        </div>
      </form>
    </Modal>
  );
}
