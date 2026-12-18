// The assistant (Pond's "Fish" idea, for posts): chat with your own AI, the
// one in Settings → AI. It reads Posta at once (channels, posts, media,
// statistics) and proposes changes as cards; nothing changes until you
// click Apply. Conversations are kept in the workspace (posta-core assistant.rs).

import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Add01Icon, AlertCircleIcon, ArrowRight01Icon, ArrowUp02Icon, Attachment01Icon, BubbleChatIcon, Cancel01Icon, Delete02Icon, LinkSquare02Icon, SquareIcon, Tick02Icon } from "../components/icons";
import { Button, IconButton, MediaThumb, useToast } from "../components/ui";
import { agentApply, agentInfo, agentThread, agentThreads, agentTurn, aiCancel, deleteAgentThread, listMedia, onAgentProgress, pickAndImportMedia, saveAgentThread } from "../lib/api";
import type { Media, SetPost } from "../lib/types";
import type { ComposerRequest } from "./Calendar";
import type { AgentInfo, AgentItem, AgentProgress, AgentThread, AgentThreadInfo } from "../lib/agentTypes";
import { navigate, routeHref } from "../lib/store";
import { useWorkspaces } from "../lib/workspaceApi";
import { LANGUAGES } from "../i18n/languages";
import { currentLanguage, errorText, t } from "../i18n";
import { formatDate } from "../i18n/format";
import { zoned } from "../lib/zone";

// ---------------------------------------------------------------- storage

/** Where conversations were kept before they moved into the workspace's database. */
const oldStoreKey = (workspace: string) => `posta.assistant.${workspace}`;

/** Moves conversations kept in this window's storage (earlier builds) into the workspace, once. */
async function moveOldThreads(workspace: string | null) {
  for (const key of [workspace ? oldStoreKey(workspace) : null, oldStoreKey("default")]) {
    if (!key) continue;
    let list: AgentThread[] = [];
    try {
      const raw = localStorage.getItem(key);
      list = raw ? (JSON.parse(raw) as AgentThread[]) : [];
    } catch {
      continue;
    }
    if (!Array.isArray(list)) continue;
    for (const th of [...list].reverse()) {
      if (th && typeof th.id === "string") await saveAgentThread({ ...th, createdAt: th.createdAt ?? th.updatedAt }).catch(() => {});
    }
    localStorage.removeItem(key);
  }
}

const newId = () => `t${Date.now().toString(36)}${Math.random().toString(36).slice(2, 7)}`;

function titleFrom(text: string) {
  const one = text.replace(/\s+/g, " ").trim();
  return one.length > 60 ? `${one.slice(0, 57)}…` : one;
}

const infoOf = (th: AgentThread): AgentThreadInfo => ({ id: th.id, title: th.title, createdAt: th.createdAt ?? th.updatedAt, updatedAt: th.updatedAt });

// ---------------------------------------------------------------- screen

export function Assistant({ onCompose }: { onCompose: (r: ComposerRequest) => void }) {
  const workspaces = useWorkspaces();
  const workspace = workspaces?.find((w) => w.current)?.id ?? null;
  const toast = useToast();
  const [list, setList] = useState<AgentThreadInfo[] | null>(null);
  const [current, setCurrent] = useState<AgentThread | null>(null);
  const [info, setInfo] = useState<AgentInfo | null>(null);
  /** Conversations read or written in this window, by id. */
  const cache = useRef(new Map<string, AgentThread>());
  /** Saves go one after another, so an older save can't land last. */
  const saving = useRef<Promise<unknown>>(Promise.resolve());
  // Changes only when the person picks a conversation (not when a new one is
  // saved mid-turn), so a running turn keeps its view.
  const [view, setView] = useState(0);

  const pick = useCallback(async (id: string | null) => {
    setView((v) => v + 1);
    if (!id) return setCurrent(null);
    const known = cache.current.get(id);
    if (known) return setCurrent(known);
    try {
      const th = (await agentThread(id)) as AgentThread;
      cache.current.set(id, th);
      setCurrent(th);
    } catch (e) {
      toast(errorText(e));
    }
  }, [toast]);

  // The workspace's conversations (moving older ones in first).
  const started = useRef(false);
  useEffect(() => {
    if (!workspaces || started.current) return;
    started.current = true;
    void (async () => {
      await moveOldThreads(workspace);
      const all = await agentThreads().catch(() => [] as AgentThreadInfo[]);
      setList(all);
      if (all[0]) void pick(all[0].id);
    })();
  }, [workspaces, workspace, pick]);

  useEffect(() => {
    let live = true;
    agentInfo()
      .then((i) => live && setInfo(i))
      .catch((e) => live && setInfo({ ready: false, service: null, model: null, problem: errorText(e) }));
    return () => {
      live = false;
    };
  }, []);

  const persist = (th: AgentThread) => {
    saving.current = saving.current.then(() => saveAgentThread(th)).catch(() => {});
  };

  const update = useCallback((id: string, change: (th: AgentThread) => AgentThread) => {
    const base = cache.current.get(id);
    if (!base) return;
    const next = { ...change(base), updatedAt: new Date().toISOString() };
    cache.current.set(id, next);
    setCurrent((c) => (c && c.id === id ? next : c));
    setList((l) => [infoOf(next), ...(l ?? []).filter((x) => x.id !== id)]);
    persist(next);
  }, []);

  const create = (firstText: string): string => {
    const now = new Date().toISOString();
    const th: AgentThread = { id: newId(), title: titleFrom(firstText), createdAt: now, updatedAt: now, items: [] };
    cache.current.set(th.id, th);
    setCurrent(th);
    setList((l) => [infoOf(th), ...(l ?? [])]);
    persist(th);
    return th.id;
  };

  const remove = async (id: string) => {
    try {
      await deleteAgentThread(id);
    } catch (e) {
      return toast(errorText(e));
    }
    cache.current.delete(id);
    const rest = (list ?? []).filter((x) => x.id !== id);
    setList(rest);
    if (current?.id === id) void pick(rest[0]?.id ?? null);
  };

  const threads = list ?? [];
  const currentId = current?.id ?? null;

  return (
    <div className="flex min-h-0 flex-1">
      <aside aria-label={t("assistant.conversations")} className="flex w-[260px] shrink-0 flex-col border-e border-line">
        <div className="flex h-12 shrink-0 items-center justify-between ps-4 pe-2">
          <h1 className="text-[14px] font-medium">{t("nav.assistant")}</h1>
          <IconButton label={t("assistant.newConversation")} onClick={() => void pick(null)}>
            <Add01Icon size={16} />
          </IconButton>
        </div>
        <div className="scroll-quiet flex min-h-0 flex-1 flex-col gap-px overflow-y-auto px-2 pb-2">
          {list && threads.length === 0 && <p className="px-2 py-1 text-[12px] text-muted">{t("assistant.noConversations")}</p>}
          {threads.map((th) => (
            <div key={th.id} className={`group flex h-12 shrink-0 items-center gap-1 rounded-[8px] ps-2.5 pe-1 transition-colors ${th.id === currentId ? "bg-selected" : "hover:bg-hover"}`}>
              <button type="button" onClick={() => void pick(th.id)} className="flex min-w-0 flex-1 flex-col items-start text-start" aria-current={th.id === currentId ? "true" : undefined}>
                <span className="w-full truncate">{th.title || t("assistant.untitled")}</span>
                <span className="text-[12px] leading-[16px] text-faint">{formatDate(new Date(th.updatedAt), "d MMM, HH:mm")}</span>
              </button>
              <IconButton label={t("assistant.deleteConversation")} className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100" onClick={() => void remove(th.id)}>
                <Delete02Icon size={14} />
              </IconButton>
            </div>
          ))}
        </div>
      </aside>
      <Conversation key={view} thread={current} info={info} onCreate={create} onUpdate={update} onCompose={onCompose} />
    </div>
  );
}

// ---------------------------------------------------------------- conversation

/** Everything the assistant can do, with examples (docs/guides/assistant.md). */
const GUIDE_URL = "https://github.com/trongawesome/posta/blob/HEAD/docs/guides/assistant.md";

const SUGGESTIONS = ["assistant.suggest.week", "assistant.suggest.draft", "assistant.suggest.failed", "assistant.suggest.best"] as const;

function Conversation({
  thread,
  info,
  onCreate,
  onUpdate,
  onCompose,
}: {
  thread: AgentThread | null;
  info: AgentInfo | null;
  onCreate: (firstText: string) => string;
  onUpdate: (id: string, change: (th: AgentThread) => AgentThread) => void;
  onCompose: (r: ComposerRequest) => void;
}) {
  const toast = useToast();
  const [draft, setDraft] = useState("");
  const [job, setJob] = useState<{ id: string; threadId: string } | null>(null);
  const [status, setStatus] = useState<AgentProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [applying, setApplying] = useState<string | null>(null);
  /** Files added with the paperclip: already in Posta's media, sent as ids. */
  const [attached, setAttached] = useState<Media[]>([]);
  const [attaching, setAttaching] = useState(false);
  /** Items of the running turn received as events, to fill in any missed. */
  const received = useRef(0);
  const scroller = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const items = useMemo(() => thread?.items ?? [], [thread]);

  // Progress of the running turn: its items appear as they come.
  useEffect(() => {
    if (!job) return;
    return onAgentProgress((jobId, p) => {
      if (jobId !== job.id) return;
      if (p.kind === "item") {
        received.current += 1;
        onUpdate(job.threadId, (th) => ({ ...th, items: [...th.items, p.item], updatedAt: new Date().toISOString() }));
      } else setStatus(p);
    });
  }, [job, onUpdate]);

  useEffect(() => {
    scroller.current?.scrollTo({ top: scroller.current.scrollHeight, behavior: "smooth" });
  }, [items.length, status]);

  useEffect(() => {
    input.current?.focus();
  }, [thread?.id]);

  const attach = async () => {
    setAttaching(true);
    setError(null);
    try {
      const added = await pickAndImportMedia();
      setAttached((xs) => [...xs, ...added.filter((m) => !xs.some((x) => x.id === m.id))]);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setAttaching(false);
      input.current?.focus();
    }
  };

  const send = async (text: string) => {
    const typed = text.trim();
    if ((!typed && !attached.length) || job || !info?.ready) return;
    const message = attached.length ? `${typed}${ATTACHED}${attached.map(mediaLine).join("\n")}` : typed;
    setError(null);
    setDraft("");
    setAttached([]);
    const threadId = thread?.id ?? onCreate(message);
    const userItem: AgentItem = { kind: "user", text: message };
    const history = [...items, userItem];
    onUpdate(threadId, (th) => ({ ...th, items: [...th.items, userItem], updatedAt: new Date().toISOString() }));
    await run(threadId, history);
  };

  /** One turn on `history`: after a message, or to carry on once media the AI asked for exists. */
  const run = async (threadId: string, history: AgentItem[]) => {
    const id = `agent-${Date.now()}`;
    received.current = 0;
    setJob({ id, threadId });
    setStatus({ kind: "thinking", step: 1 });
    const language = (LANGUAGES.find((l) => l.code === currentLanguage()) ?? LANGUAGES[0]).name;
    try {
      // Items arrive through progress events; the result repeats them, in
      // order, so anything sent before the page was listening is added here.
      const all = await agentTurn(history, language, id);
      const missed = all.slice(received.current);
      if (missed.length) onUpdate(threadId, (th) => ({ ...th, items: [...th.items, ...missed], updatedAt: new Date().toISOString() }));
    } catch (e) {
      const code = (e as { code?: string }).code;
      if (code !== "ai_cancelled") setError(errorText(e));
    } finally {
      setJob(null);
      setStatus(null);
    }
  };

  const stop = () => {
    if (job) void aiCancel(job.id);
  };

  const setProposal = (proposalId: string, change: Partial<Extract<AgentItem, { kind: "proposal" }>>) => {
    if (!thread) return;
    onUpdate(thread.id, (th) => ({
      ...th,
      items: th.items.map((it) => (it.kind === "proposal" && it.id === proposalId ? { ...it, ...change } : it)),
    }));
  };

  const apply = async (p: Extract<AgentItem, { kind: "proposal" }>) => {
    setApplying(p.id);
    try {
      const r = await agentApply(p.name, p.arguments);
      const change = { status: r.ok ? "applied" : "failed", result: r.result } as const;
      setProposal(p.id, change);
      if (r.ok) toast(t("assistant.applied"));
      // New media the AI asked for: it carries on (to use it in a post)
      // once nothing else waits for the person.
      if (r.ok && thread && MEDIA_TOOLS.includes(p.name) && !job) {
        const history = items.map((it) => (it.kind === "proposal" && it.id === p.id ? { ...it, ...change } : it));
        const waiting = history.some((it) => it.kind === "proposal" && it.status === "pending");
        if (!waiting) await run(thread.id, history);
      }
    } catch (e) {
      setProposal(p.id, { status: "failed", result: errorText(e) });
    } finally {
      setApplying(null);
    }
  };

  const busy = !!job;
  const empty = items.length === 0;

  return (
    <section className="flex min-w-0 flex-1 flex-col">
      <header className="flex h-12 shrink-0 items-center gap-3 border-b border-line px-page">
        <h2 className="min-w-0 flex-1 truncate text-[14px] font-medium">{thread?.title || t("assistant.newConversation")}</h2>
        {info?.ready && (
          <a href={routeHref({ name: "settings", tab: "ai" })} className="truncate text-[12px] text-muted hover:text-ink" title={t("assistant.changeAi")}>
            {info.model ? t("assistant.usingModel", { service: info.service ?? "", model: info.model }) : t("assistant.using", { service: info.service ?? "" })}
          </a>
        )}
      </header>

      <div ref={scroller} className="scroll-quiet min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex w-full max-w-[720px] flex-col gap-4 p-page">
          {info && !info.ready && (
            <div className="flex flex-col items-start gap-3 rounded-[12px] bg-subtle p-5 shadow-raised">
              <p className="font-medium">{t("assistant.setupTitle")}</p>
              <p className="text-muted">{t("assistant.setupBody")}</p>
              {info.problem && <p className="text-[12px] text-faint">{info.problem}</p>}
              <Button variant="primary" onClick={() => navigate({ name: "settings", tab: "ai" })}>
                {t("assistant.setupAction")}
              </Button>
            </div>
          )}

          {empty && info?.ready && (
            <div className="flex flex-col items-center gap-5 pt-16 text-center">
              <span className="flex h-12 w-12 items-center justify-center rounded-full bg-accent-tint text-accent-ink">
                <BubbleChatIcon size={22} />
              </span>
              <div>
                <p className="text-[16px] font-medium">{t("assistant.emptyTitle")}</p>
                <p className="mt-1 max-w-[440px] text-muted">{t("assistant.emptyBody")}</p>
              </div>
              <div className="grid w-full max-w-[520px] grid-cols-2 gap-2">
                {SUGGESTIONS.map((k) => (
                  <button
                    key={k}
                    type="button"
                    onClick={() => void send(t(k))}
                    className="rounded-[10px] bg-elevated px-3 py-2.5 text-start text-[13px] text-ink-soft shadow-control transition-colors hover:bg-subtle"
                  >
                    {t(k)}
                  </button>
                ))}
              </div>
            </div>
          )}

          {items.map((it, i) => (
            <ItemView
              key={i}
              item={it}
              applying={applying}
              onApply={apply}
              onDismiss={(p) => setProposal(p.id, { status: "dismissed" })}
              onCompose={onCompose}
              onOpened={(p) => setProposal(p.id, { status: "opened" })}
            />
          ))}

          {status && (
            <div className="flex items-center gap-2 text-[12px] text-muted" role="status">
              <span className="relative flex h-2 w-2">
                <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-accent opacity-50 motion-reduce:animate-none" />
                <span className="relative inline-flex h-2 w-2 rounded-full bg-accent" />
              </span>
              {status.kind === "running" ? t("assistant.running", { tool: status.title }) : t("assistant.thinking")}
            </div>
          )}

          {error && (
            <div role="alert" className="flex items-start gap-2 rounded-[10px] border border-danger-line bg-danger-bg px-3 py-2.5 text-danger-ink">
              <AlertCircleIcon size={15} className="mt-[2px] shrink-0" />
              <p className="min-w-0 flex-1 break-words">{error}</p>
            </div>
          )}
        </div>
      </div>

      <div className="shrink-0 px-page pb-page">
        {attached.length > 0 && (
          <ul aria-label={t("assistant.attached")} className="mx-auto mb-2 flex w-full max-w-[720px] flex-wrap gap-2">
            {attached.map((m) => (
              <li key={m.id} className="flex items-center gap-2 rounded-[10px] bg-elevated py-1 ps-1 pe-1.5 shadow-control">
                <MediaThumb media={m} className="h-8 w-8 rounded-[6px] object-cover" />
                <span className="max-w-[180px] truncate text-[12px]">{m.name || fileName(m.path)}</span>
                <IconButton label={t("assistant.removeAttachment", { name: m.name || fileName(m.path) })} className="h-6 w-6" onClick={() => setAttached((xs) => xs.filter((x) => x.id !== m.id))}>
                  <Cancel01Icon size={13} />
                </IconButton>
              </li>
            ))}
          </ul>
        )}
        <form
          className="mx-auto flex w-full max-w-[720px] items-end gap-2 rounded-[22px] bg-elevated p-1.5 shadow-control focus-within:shadow-[0_0_0_1px_var(--color-accent),0_0_0_4px_var(--color-accent-tint)]"
          onSubmit={(e) => {
            e.preventDefault();
            void send(draft);
          }}
        >
          <button
            type="button"
            onClick={() => void attach()}
            disabled={!info?.ready || attaching}
            aria-label={t("assistant.attach")}
            title={t("assistant.attach")}
            className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full text-muted transition-colors hover:bg-hover hover:text-ink disabled:opacity-40"
          >
            <Attachment01Icon size={16} />
          </button>
          <textarea
            ref={input}
            value={draft}
            rows={1}
            disabled={!info?.ready}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                void send(draft);
              }
            }}
            placeholder={t("assistant.placeholder")}
            aria-label={t("assistant.placeholder")}
            className="max-h-40 min-h-8 flex-1 resize-none bg-transparent py-1.5 leading-[20px] outline-none [field-sizing:content] placeholder:text-faint disabled:opacity-50"
          />
          {busy ? (
            <button type="button" onClick={stop} aria-label={t("assistant.stop")} title={t("assistant.stop")} className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-ink text-on-ink">
              <SquareIcon size={12} fill="currentColor" />
            </button>
          ) : (
            <button
              type="submit"
              disabled={(!draft.trim() && !attached.length) || !info?.ready}
              aria-label={t("assistant.send")}
              title={t("assistant.send")}
              className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-accent text-on-accent transition-colors hover:bg-accent-hover disabled:bg-ink-disabled"
            >
              <ArrowUp02Icon size={16} />
            </button>
          )}
        </form>
        <p className="mx-auto mt-2 max-w-[720px] text-center text-[11px] leading-[16px] text-faint">
          {t("assistant.footnote")}{" "}
          <a href={GUIDE_URL} target="_blank" rel="noreferrer" className="underline underline-offset-2 hover:text-ink">
            {t("assistant.guide")}
          </a>
        </p>
      </div>
    </section>
  );
}

// ---------------------------------------------------------------- items

function ItemView({
  item,
  applying,
  onApply,
  onDismiss,
  onCompose,
  onOpened,
}: {
  item: AgentItem;
  applying: string | null;
  onApply: (p: Extract<AgentItem, { kind: "proposal" }>) => void;
  onDismiss: (p: Extract<AgentItem, { kind: "proposal" }>) => void;
  onCompose: (r: ComposerRequest) => void;
  onOpened: (p: Extract<AgentItem, { kind: "proposal" }>) => void;
}) {
  switch (item.kind) {
    case "user": {
      const [said, files] = splitAttached(item.text);
      return (
        <div className="flex flex-col items-end gap-1.5">
          {said && <p className="max-w-[80%] whitespace-pre-wrap rounded-[18px] bg-accent px-3.5 py-2 text-on-accent">{said}</p>}
          {files.length > 0 && (
            <p className="inline-flex max-w-[80%] items-center gap-1.5 text-[12px] text-muted">
              <Attachment01Icon size={12} />
              <span className="truncate">{files.join(", ")}</span>
            </p>
          )}
        </div>
      );
    }
    case "assistant":
      return <div className="max-w-[92%] text-ink">{markdown(item.text)}</div>;
    case "tool":
      return <ToolLine item={item} />;
    case "proposal":
      return <ProposalCard
          item={item}
          busy={applying === item.id}
          onApply={() => onApply(item)}
          onDismiss={() => onDismiss(item)}
          onCompose={onCompose}
          onOpened={() => onOpened(item)}
        />;
  }
}

function ToolLine({ item }: { item: Extract<AgentItem, { kind: "tool" }> }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="-my-1 text-[12px] text-muted">
      <button type="button" onClick={() => setOpen((o) => !o)} aria-expanded={open} className="inline-flex items-center gap-1.5 rounded-[6px] py-0.5 pe-1 hover:text-ink">
        {item.ok ? <Tick02Icon size={13} className="text-st-published" /> : <Cancel01Icon size={13} className="text-st-failed" />}
        {item.ok ? t("assistant.looked", { tool: item.title }) : t("assistant.lookFailed", { tool: item.title })}
        <ArrowRight01Icon size={12} className={`transition-transform ${open ? "rotate-90" : ""}`} />
      </button>
      {open && <pre className="scroll-quiet mt-1 max-h-56 overflow-auto rounded-[8px] bg-subtle p-2.5 font-mono text-[11px] leading-[16px] whitespace-pre-wrap break-words text-ink-soft">{pretty(item.result)}</pre>}
    </div>
  );
}

function ProposalCard({
  item,
  busy,
  onApply,
  onDismiss,
  onCompose,
  onOpened,
}: {
  item: Extract<AgentItem, { kind: "proposal" }>;
  busy: boolean;
  onApply: () => void;
  onDismiss: () => void;
  onCompose: (r: ComposerRequest) => void;
  onOpened: () => void;
}) {
  const [details, setDetails] = useState(false);
  const args = item.arguments;
  const draft = item.name === "create_post" ? draftOf(args) : null;
  const content = typeof args.content === "string" ? args.content : typeof args.prompt === "string" ? args.prompt : null;
  const when = typeof args.publishAt === "string" ? args.publishAt : null;
  const postId = item.status === "applied" && !MEDIA_TOOLS.includes(item.name) ? firstPostId(item.result) : null;
  const mediaId = item.status === "applied" && MEDIA_TOOLS.includes(item.name) ? firstPostId(item.result) : null;
  const madeMedia = useMediaById(mediaId);

  return (
    <div className="overflow-hidden rounded-[12px] bg-elevated shadow-raised">
      <div className="flex items-start gap-3 p-4">
        <span className="mt-[1px] flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-accent-tint text-accent-ink">
          <BubbleChatIcon size={13} />
        </span>
        <div className="min-w-0 flex-1">
          <p className="text-[12px] text-muted">{item.title}</p>
          <p className="font-medium">{item.summary}</p>
          {content && <p className="mt-2 line-clamp-6 whitespace-pre-wrap border-s-2 border-line-strong ps-3 text-ink-soft">{content}</p>}
          {when && <p className="mt-2 text-[12px] text-muted">{formatDate(zoned(when), "EEE d MMM yyyy, HH:mm")}</p>}
          <button type="button" onClick={() => setDetails((d) => !d)} aria-expanded={details} className="mt-2 inline-flex items-center gap-1 text-[12px] text-muted hover:text-ink">
            {t("assistant.details")}
            <ArrowRight01Icon size={12} className={`transition-transform ${details ? "rotate-90" : ""}`} />
          </button>
          {details && <pre className="scroll-quiet mt-1 max-h-56 overflow-auto rounded-[8px] bg-subtle p-2.5 font-mono text-[11px] leading-[16px] whitespace-pre-wrap break-words text-ink-soft">{JSON.stringify(args, null, 2)}</pre>}
        </div>
      </div>
      <div className="flex min-h-12 items-center gap-2 border-t border-line bg-subtle px-4 py-2">
        {item.status === "pending" && (
          <>
            <Button variant="primary" size="sm" busy={busy} onClick={onApply}>
              {t("assistant.apply")}
            </Button>
            {draft && (
              <Button
                size="sm"
                disabled={busy}
                onClick={() => {
                  onCompose(draft);
                  onOpened();
                }}
              >
                {t("assistant.openInComposer")}
              </Button>
            )}
            <Button variant="ghost" size="sm" disabled={busy} onClick={onDismiss}>
              {t("assistant.dismiss")}
            </Button>
            <span className="ms-auto text-[12px] text-faint">{t("assistant.nothingYet")}</span>
          </>
        )}
        {item.status === "applied" && (
          <>
            {madeMedia && <MediaThumb media={madeMedia} className="h-10 w-10 rounded-[6px] object-cover" />}
            <Tick02Icon size={14} className="text-st-published" />
            <span className="text-[12px] text-ink-soft">{t("assistant.done")}</span>
            {postId && (
              <button type="button" onClick={() => onCompose({ postId })} className="ms-auto inline-flex items-center gap-1 text-[12px] text-accent-ink hover:underline">
                {t("assistant.openPost")}
                <LinkSquare02Icon size={12} />
              </button>
            )}
          </>
        )}
        {item.status === "failed" && (
          <div className="flex min-w-0 flex-1 items-start gap-2 text-[12px] text-danger-ink">
            <AlertCircleIcon size={14} className="mt-[2px] shrink-0" />
            <p className="min-w-0 flex-1 break-words">{item.result}</p>
            <Button size="sm" busy={busy} onClick={onApply}>
              {t("assistant.tryAgain")}
            </Button>
          </div>
        )}
        {item.status === "dismissed" && <span className="text-[12px] text-faint">{t("assistant.dismissed")}</span>}
        {item.status === "opened" && (
          <>
            <span className="text-[12px] text-faint">{t("assistant.openedInComposer")}</span>
            {draft && (
              <button type="button" onClick={() => onCompose(draft)} className="ms-auto inline-flex items-center gap-1 text-[12px] text-accent-ink hover:underline">
                {t("assistant.openAgain")}
                <LinkSquare02Icon size={12} />
              </button>
            )}
          </>
        )}
      </div>
    </div>
  );
}

/** Marks the files attached to a message, for the AI (ids to use) and the bubble (names to show). */
const ATTACHED = "\n\nATTACHED MEDIA (already in Posta; use these ids in mediaIds):\n";

const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

function mediaLine(m: Media) {
  const kind = m.mime.startsWith("video/") ? "video" : "image";
  const size = m.width && m.height ? `, ${m.width}x${m.height}` : "";
  return `- id: ${m.id}, file: ${m.name || fileName(m.path)}, ${kind}${size}`;
}

/** A user message's own words, and the names of the files attached to it. */
function splitAttached(text: string): [string, string[]] {
  const i = text.indexOf(ATTACHED);
  if (i < 0) return [text, []];
  const files = text
    .slice(i + ATTACHED.length)
    .split("\n")
    .map((l) => /file: (.*?), (image|video)/.exec(l)?.[1])
    .filter((x): x is string => !!x);
  return [text.slice(0, i), files];
}

/** Tools that add media: once applied, the AI carries on to use it. */
const MEDIA_TOOLS = ["generate_image", "import_media", "upload_media_from_url"];

/** A media item by id, once it exists (for the picture a card made). */
function useMediaById(id: string | null): Media | null {
  const [m, setM] = useState<Media | null>(null);
  useEffect(() => {
    if (!id) return;
    let live = true;
    listMedia()
      .then((all) => live && setM(all.find((x) => x.id === id) ?? null))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [id]);
  return m;
}

/** A create_post proposal as the post editor's starting point: channels, text, media, thread, time. */
function draftOf(args: Record<string, unknown>): ComposerRequest | null {
  const channelIds = Array.isArray(args.channelIds) ? args.channelIds.filter((x): x is string => typeof x === "string") : [];
  const content = typeof args.content === "string" ? args.content : "";
  if (!channelIds.length && !content) return null;
  const ids = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);
  const thread = Array.isArray(args.thread)
    ? args.thread
        .filter((x): x is Record<string, unknown> => !!x && typeof x === "object")
        .map((x) => ({ content: typeof x.content === "string" ? x.content : "", delayMinutes: typeof x.delayMinutes === "number" ? x.delayMinutes : 0, media: ids(x.mediaIds) }))
    : undefined;
  const perChannel =
    args.perChannel && typeof args.perChannel === "object" ? (args.perChannel as SetPost["perChannel"]) : undefined;
  const draft: SetPost = { channelIds, content, media: ids(args.mediaIds), thread, perChannel, tags: ids(args.tags) };
  const at = typeof args.publishAt === "string" ? new Date(args.publishAt) : undefined;
  return { draft, channelIds, at: at && !isNaN(at.getTime()) ? at : undefined };
}

function firstPostId(result?: string): string | null {
  if (!result) return null;
  try {
    const v = JSON.parse(result) as { posts?: { id?: string }[]; id?: string };
    return v.posts?.[0]?.id ?? v.id ?? null;
  } catch {
    return null;
  }
}

function pretty(text: string) {
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}

// ---------------------------------------------------------------- markdown

/** The little Markdown the assistant writes: paragraphs, lists, quotes, **bold**, *italic*, `code`, links. No HTML. */
function markdown(text: string): ReactNode {
  const blocks = text.replace(/\r/g, "").split(/\n{2,}/);
  return (
    <div className="flex flex-col gap-2.5 leading-[21px]">
      {blocks.map((b, i) => {
        const lines = b.split("\n");
        if (lines.every((l) => /^\s*[-*•]\s+/.test(l)))
          return (
            <ul key={i} className="flex list-disc flex-col gap-1 ps-5 marker:text-faint">
              {lines.map((l, j) => (
                <li key={j}>{inline(l.replace(/^\s*[-*•]\s+/, ""))}</li>
              ))}
            </ul>
          );
        if (lines.every((l) => /^\s*\d+[.)]\s+/.test(l)))
          return (
            <ol key={i} className="flex list-decimal flex-col gap-1 ps-5 marker:text-faint">
              {lines.map((l, j) => (
                <li key={j}>{inline(l.replace(/^\s*\d+[.)]\s+/, ""))}</li>
              ))}
            </ol>
          );
        if (lines.every((l) => /^\s*>/.test(l)))
          return (
            <blockquote key={i} className="whitespace-pre-wrap rounded-[10px] bg-subtle px-3.5 py-2.5 text-ink-soft shadow-raised">
              {inline(lines.map((l) => l.replace(/^\s*>\s?/, "")).join("\n"))}
            </blockquote>
          );
        const heading = /^#{1,4}\s+(.*)$/.exec(b);
        if (heading && lines.length === 1)
          return (
            <p key={i} className="font-medium">
              {inline(heading[1])}
            </p>
          );
        return (
          <p key={i} className="whitespace-pre-wrap">
            {inline(b)}
          </p>
        );
      })}
    </div>
  );
}

function inline(text: string): ReactNode[] {
  const out: ReactNode[] = [];
  const re = /(\*\*[^*]+\*\*|`[^`]+`|\[[^\]]+\]\(https?:\/\/[^)\s]+\)|\*[^*\s][^*]*\*)/g;
  let last = 0;
  let m: RegExpExecArray | null;
  let k = 0;
  while ((m = re.exec(text))) {
    if (m.index > last) out.push(text.slice(last, m.index));
    const s = m[0];
    if (s.startsWith("**")) out.push(<strong key={k++} className="font-semibold">{s.slice(2, -2)}</strong>);
    else if (s.startsWith("`")) out.push(<code key={k++} className="rounded-[4px] bg-hover px-1 font-mono text-[12px]">{s.slice(1, -1)}</code>);
    else if (s.startsWith("[")) {
      const l = /^\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)$/.exec(s);
      out.push(
        l ? (
          <a key={k++} href={l[2]} target="_blank" rel="noreferrer" className="text-link underline underline-offset-2">
            {l[1]}
          </a>
        ) : (
          s
        ),
      );
    } else out.push(<em key={k++}>{s.slice(1, -1)}</em>);
    last = m.index + s.length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}
