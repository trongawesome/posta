// Workspaces (Additions 0.17): the switcher at the top of the sidebar (shown
// once there is a second workspace), and the host that asks before
// switching while a post is open and covers the window while the app
// restarts into the other workspace.

import { useEffect, useRef, useState } from "react";
import { Check, ChevronsUpDown, Loader2, Settings2 } from "lucide-react";
import { routeHref } from "../lib/store";
import { requestSwitch, setSwitchHost, switchWorkspace, useWorkspaces, type SwitchRequest } from "../lib/workspaceApi";
import { colorDot, type Workspace } from "../lib/workspaceTypes";
import { Button, Modal, useToast } from "./ui";
import { errorText, t } from "../i18n";

/** The workspace's emoji, or a small square in its colour with its initial. */
export function WorkspaceMark({ workspace, size = 20 }: { workspace: Pick<Workspace, "name" | "color" | "emoji">; size?: number }) {
  if (workspace.emoji)
    return (
      <span aria-hidden className="inline-flex shrink-0 items-center justify-center leading-none" style={{ width: size, height: size, fontSize: size * 0.78 }}>
        {workspace.emoji}
      </span>
    );
  return (
    <span
      aria-hidden
      className={`inline-flex shrink-0 items-center justify-center rounded-[5px] font-semibold text-on-ink ${colorDot(workspace.color)}`}
      style={{ width: size, height: size, fontSize: Math.round(size * 0.55) }}
    >
      {workspace.name.trim().charAt(0).toUpperCase() || "?"}
    </span>
  );
}

function Brand() {
  return (
    <div className="flex h-14 items-center gap-2 px-4">
      <img src="/posta.svg" alt="" className="logo-mark h-5 w-5" />
      <span className="text-[14px] font-semibold tracking-[-0.01em]">Posta</span>
    </div>
  );
}

export function WorkspaceSwitcher() {
  const list = useWorkspaces();
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [open]);

  const current = list?.find((w) => w.current);
  if (!list || list.length < 2 || !current) return <Brand />;

  return (
    <div ref={box} className="relative flex h-14 items-center px-2">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={t("workspaceSwitcher.buttonLabel", { name: current.name })}
        className="flex h-9 w-full items-center gap-2 rounded-[6px] px-2 text-start transition-colors hover:bg-hover"
      >
        <WorkspaceMark workspace={current} />
        <span className="min-w-0 flex-1 truncate text-[14px] font-semibold tracking-[-0.01em]">{current.name}</span>
        <ChevronsUpDown size={14} className="shrink-0 text-muted" aria-hidden />
      </button>
      {open && (
        <div role="menu" aria-label={t("workspaceSwitcher.title")} className="anim-pop absolute top-[52px] end-2 start-2 z-30 rounded-[8px] border border-line bg-surface p-1 shadow-[0_12px_32px_-8px_rgba(0,0,0,0.25)]">
          <p className="px-2 pt-1.5 pb-1 text-[11px] font-medium text-faint">{t("workspaceSwitcher.title")}</p>
          {list.map((w) => (
            <button
              key={w.id}
              type="button"
              role="menuitemradio"
              aria-checked={w.current}
              onClick={() => {
                setOpen(false);
                if (!w.current) requestSwitch({ id: w.id });
              }}
              className="flex h-8 w-full items-center gap-2 rounded-[5px] px-2 text-start hover:bg-hover"
            >
              <WorkspaceMark workspace={w} size={18} />
              <span className="min-w-0 flex-1 truncate">{w.name}</span>
              {w.current && <Check size={14} className="shrink-0 text-ink" aria-hidden />}
            </button>
          ))}
          <div className="my-1 border-t border-line" />
          <a
            role="menuitem"
            href={routeHref({ name: "settings", tab: "workspaces" })}
            onClick={() => setOpen(false)}
            className="flex h-8 items-center gap-2 rounded-[5px] px-2 text-ink-soft hover:bg-hover"
          >
            <Settings2 size={14} className="text-muted" aria-hidden />
            {t("workspaceSwitcher.manage")}
          </a>
        </div>
      )}
    </div>
  );
}

/**
 * Takes switch requests: asks first when a post is open in the editor (it
 * would close without saving) or when the request came from a notification,
 * then covers the window while the app restarts into the workspace.
 */
export function WorkspaceSwitchHost({ editorOpen }: { editorOpen: boolean }) {
  const list = useWorkspaces();
  const toast = useToast();
  const [asking, setAsking] = useState<SwitchRequest | null>(null);
  const [opening, setOpening] = useState<Workspace | null>(null);
  const editorRef = useRef(editorOpen);
  editorRef.current = editorOpen;
  const listRef = useRef(list);
  listRef.current = list;

  const go = async (id: string) => {
    setAsking(null);
    const w = listRef.current?.find((x) => x.id === id) ?? null;
    setOpening(w ?? { id, name: t("workspaceSwitcher.theWorkspace"), current: false, isDefault: false, path: "" });
    try {
      await switchWorkspace(id);
    } catch (e) {
      setOpening(null);
      toast(t("workspaceSwitcher.switchFailed", { error: errorText(e) }));
    }
  };

  useEffect(() => {
    setSwitchHost((r) => {
      if (r.ask || editorRef.current) setAsking(r);
      else void go(r.id);
    });
    return () => setSwitchHost(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const target = asking ? list?.find((w) => w.id === asking.id) : null;
  return (
    <>
      {asking && (
        <Modal label={t("workspaceSwitcher.switchWorkspace")} onClose={() => setAsking(null)} className="w-[min(420px,100%)]">
          <div className="p-5">
            <h2 className="text-[15px] font-medium">{target ? t("workspaceSwitcher.switchTo", { name: target.name }) : t("workspaceSwitcher.switchToThis")}</h2>
            <p className="mt-2 text-muted">
              {editorOpen
                ? t("workspaceSwitcher.unsavedWarning")
                : t("workspaceSwitcher.notificationNote")}
            </p>
            <div className="mt-5 flex justify-end gap-2">
              <Button onClick={() => setAsking(null)}>{editorOpen ? t("workspaceSwitcher.keepEditing") : t("workspaceSwitcher.notNow")}</Button>
              <Button variant={editorOpen ? "danger" : "primary"} onClick={() => void go(asking.id)}>
                {editorOpen ? t("workspaceSwitcher.discardAndSwitch") : t("workspaceSwitcher.switch")}
              </Button>
            </div>
          </div>
        </Modal>
      )}
      {opening && (
        <div role="status" className="anim-fade fixed inset-0 z-50 flex flex-col items-center justify-center gap-3 bg-surface">
          <WorkspaceMark workspace={opening} size={32} />
          <p className="flex items-center gap-2 text-[14px] font-medium">
            <Loader2 size={14} className="animate-spin text-muted" aria-hidden />
            {t("workspaceSwitcher.opening", { name: opening.name })}
          </p>
        </div>
      )}
    </>
  );
}
