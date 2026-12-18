// Settings → Workspaces (Additions 0.17): separate sets of channels, posts,
// media and settings. New, edit, switch, delete (typing the name).

import { useState } from "react";
import { Add01Icon, Tick02Icon } from "../components/icons";
import { createWorkspace, deleteWorkspace, requestSwitch, updateWorkspace, useWorkspaces } from "../lib/workspaceApi";
import { WORKSPACE_COLORS, type Workspace, type WorkspaceColor, type WorkspaceInput } from "../lib/workspaceTypes";
import { WorkspaceMark } from "../components/WorkspaceSwitcher";
import { Button, ErrorNote, Modal, ModalHeader, Spinner, TextField, useToast } from "../components/ui";
import { SettingsSection } from "./AppearanceSettings";
import { errorText, t, tr } from "../i18n";

/** "For the Client A workspace…" under the Settings title once there are several workspaces. */
export function useWorkspaceScope(): string | undefined {
  const list = useWorkspaces();
  const current = list?.find((w) => w.current);
  if (!list || list.length < 2 || !current) return undefined;
  return t("workspaces.scope", { name: current.name });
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
        title={t("workspaces.title")}
        description={t("workspaces.description")}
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
                    {w.current ? t("workspaces.openNow") : t("workspaces.stillSends")}
                    {w.isDefault && ` · ${t("workspaces.originalData")}`}
                  </p>
                </div>
                {!w.current && (
                  <Button size="sm" onClick={() => requestSwitch({ id: w.id })}>
                    {t("workspaces.switch")}
                  </Button>
                )}
                <Button size="sm" variant="ghost" onClick={() => setEditing(w)}>
                  {t("common.edit")}
                </Button>
                {!w.isDefault && (
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={w.current}
                    title={w.current ? t("workspaces.deleteOpenHint") : undefined}
                    onClick={() => setDeleting(w)}
                    className="text-st-failed"
                  >
                    {t("workspaces.deleteMenu")}
                  </Button>
                )}
              </li>
            ))}
          </ul>
        )}
        <div className="mt-4">
          <Button onClick={() => setEditing("new")}>
            <Add01Icon size={14} aria-hidden />
            {t("workspaces.newMenu")}
          </Button>
        </div>
      </SettingsSection>
      <SettingsSection
        title={t("workspaces.cliTitle")}
        description={tr("workspaces.cliDescription", {
          command: <code className="font-mono text-[12px]">posta</code>,
          flag: <code className="font-mono text-[12px]">--workspace</code>,
        })}
      >
        {open && !open.isDefault && (
          <div>
            <p className="text-[12px] text-muted">{t("workspaces.forClaudeCode", { name: open.name })}</p>
            <code className="mt-1.5 block overflow-x-auto rounded-[8px] bg-hover px-3 py-2 font-mono text-[12px] whitespace-nowrap select-all">
              {`claude mcp add ${mcpName(open.name)} -- posta-mcp --workspace ${shellQuote(open.name)}` /* i18n-ignore: a command to paste */}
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
        toast(t("workspaces.savedToast", { name: w.name }));
      } else {
        const w = await createWorkspace(form);
        toast(t("workspaces.createdToast", { name: w.name }));
      }
      onClose();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const title = workspace ? t("workspaces.editTitle") : t("workspaces.newTitle");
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
        <TextField label={t("workspaces.name")} value={form.name} onChange={(name) => setForm({ ...form, name })} placeholder={t("workspaces.namePlaceholder")} autoFocus />
        <div className="flex items-end gap-6">
          <fieldset>
            <legend className="text-[13px] font-medium">{t("workspaces.colour")}</legend>
            <div role="radiogroup" aria-label={t("workspaces.colour")} className="mt-2 flex gap-1.5">
              {WORKSPACE_COLORS.map((c) => {
                const on = (form.color ?? null) === c.id;
                return (
                  <button
                    key={c.id}
                    type="button"
                    role="radio"
                    aria-checked={on}
                    aria-label={t(`workspaces.color.${c.id}`)}
                    title={t(`workspaces.color.${c.id}`)}
                    onClick={() => setForm({ ...form, color: on ? null : (c.id as WorkspaceColor) })}
                    className={`flex h-7 w-7 items-center justify-center rounded-full ${c.dot} ${on ? "ring-2 ring-ink ring-offset-2 ring-offset-surface" : ""}`}
                  >
                    {on && <Tick02Icon size={13} className="text-on-ink" aria-hidden />}
                  </button>
                );
              })}
            </div>
          </fieldset>
          <div className="w-[120px]">
            <TextField label={t("workspaces.emoji")} value={form.emoji ?? ""} onChange={(v) => setForm({ ...form, emoji: v || null })} />
          </div>
        </div>
        <div className="flex items-center gap-3 rounded-[8px] bg-subtle px-3 py-2.5">
          <WorkspaceMark workspace={{ name: form.name || "?", color: form.color, emoji: form.emoji }} size={22} />
          <span className="truncate font-medium">{form.name.trim() || t("workspaces.namePreview")}</span>
        </div>
        {!workspace && <p className="text-[12px] text-muted">{t("workspaces.startsEmpty")}</p>}
        {error && <ErrorNote message={error} />}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="primary" busy={busy} disabled={!form.name.trim()}>
            {workspace ? t("common.save") : t("workspaces.create")}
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
      toast(t("workspaces.deletedToast", { name: workspace.name }));
      onClose();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal label={t("workspaces.deleteLabel", { name: workspace.name })} onClose={onClose} className="w-[min(440px,100%)]">
      <ModalHeader title={t("workspaces.deleteTitle", { name: workspace.name })} onClose={onClose} />
      <form
        className="flex flex-col gap-4 p-5"
        onSubmit={(e) => {
          e.preventDefault();
          if (matches) void remove();
        }}
      >
        <p className="text-ink-soft">
          {t("workspaces.deleteBody")}
        </p>
        <TextField label={t("workspaces.typeToConfirm", { name: workspace.name })} value={typed} onChange={setTyped} autoFocus />
        {error && <ErrorNote message={error} />}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button type="submit" variant="danger" busy={busy} disabled={!matches} className="disabled:opacity-45">
            {t("workspaces.delete")}
          </Button>
        </div>
      </form>
    </Modal>
  );
}
