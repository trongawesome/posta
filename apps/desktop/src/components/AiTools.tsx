// The composer's AI tools: rewrite the post (or the selected part), write a
// post per platform, split long text into a thread, make a picture. Nothing is
// sent until a button is pressed, and nothing in the post changes until the
// person picks Replace, Insert below or Use this.

import { useEffect, useRef, useState, type ReactNode } from "react";
import type { Editor } from "@tiptap/react";
import { Cancel01Icon, ImageAdd01Icon, LeftToRightListNumberIcon, MagicWand01Icon, PencilEdit01Icon, SparklesIcon } from "./icons";
import * as api from "../lib/api";
import type { AiDraft, AiSettings, AiThread, AiTone, RewriteAction } from "../lib/aiTypes";
import type { Media } from "../lib/types";
import { isBlank, plainToHtml, toPlainText } from "../lib/text";
import { aiProviderName } from "../screens/AiSettings";
import { onThisComputer, toolOf, TOOL_VENDOR } from "../lib/aiTypes";
import { Button, ErrorNote, IconButton, Segmented } from "./ui";
import { MenuButton, MenuItem } from "./Library";
import { errorText, t, tr } from "../i18n";

type Tool = "rewrite" | "write" | "thread" | "picture";

export interface AiToolsProps {
  editor: Editor | null;
  /** The stored text being edited (shared or one channel's). */
  text: string;
  /** Changes when the edited text switches (another tab); a pending suggestion is dropped. */
  textKey: string;
  /** The tightest limit on the text being edited, and the platforms it comes from. */
  limit?: number;
  platforms: string[];
  /** All selected channels. */
  channelIds: string[];
  /** The shared text is being edited (threads are made from it). */
  shared: boolean;
  canThread: boolean;
  /** Why a thread can't be made, when it can't. */
  threadNote?: string;
  hasReplies: boolean;
  /** Some channels have their own text (it is dropped by "Use for all channels" and "Use this thread"). */
  hasOwnTexts: boolean;
  /** `text` is editor HTML (the AI's plain text, escaped). */
  onUseDraft: (text: string, channelIds: string[] | null) => void;
  /** Each post is editor HTML (the AI's plain text, escaped). */
  onThread: (posts: string[]) => void;
  onPicture: (m: Media) => void;
  /** Leaves the composer for Settings → AI. */
  onOpenSettings: () => void;
}

const ACTIONS = ["improve", "shorten", "lengthen", "fix"] as const satisfies readonly RewriteAction[];
const actionLabel = (a: (typeof ACTIONS)[number]) => t(`aiTools.action.${a}`);
const TONE_VALUES: AiTone[] = ["friendly", "professional", "playful"];
const tones = (): { value: AiTone; label: string }[] => TONE_VALUES.map((v) => ({ value: v, label: t(`aiTools.tone.${v as "friendly" | "professional" | "playful"}`) }));
/** Sent to the AI as written (English names); shown in the interface language. */
// i18n-ignore: values sent to the AI, shown through languageLabel
const LANGUAGES = ["English", "Spanish", "French", "German", "Dutch", "Italian", "Portuguese", "Japanese"] as const;
const languageLabel = (l: string) => t(`aiTools.language.${l as (typeof LANGUAGES)[number]}`);

/** Plain text as TipTap inline content: text and line breaks. */
const inline = (s: string) =>
  s.split("\n").flatMap((line, i) => [...(i ? [{ type: "hardBreak" }] : []), ...(line ? [{ type: "text", text: line }] : [])]);
/** Plain text as TipTap paragraphs. */
const paragraphs = (s: string) => s.split("\n").map((line) => ({ type: "paragraph", ...(line ? { content: [{ type: "text", text: line }] } : {}) }));

interface Suggestion {
  original: string;
  text: string;
  /** The selection it was made for; absent for the whole post. */
  range?: { from: number; to: number };
  what: string;
}

/**
 * The row above the editor: `toolbarStart`, one AI menu, then `toolbarEnd` at
 * the far end. Picking an AI tool opens its panel under the row.
 */
export function AiTools({ toolbarStart, toolbarEnd, ...props }: AiToolsProps & { toolbarStart?: ReactNode; toolbarEnd?: ReactNode }) {
  const [open, setOpen] = useState<Tool | null>(null);
  const [settings, setSettings] = useState<AiSettings | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    api
      .aiSettings()
      .then((s) => {
        setSettings(s);
        setLoadError(null);
      })
      .catch((e: Error) => setLoadError(errorText(e)));
  }, [open]);

  const tools: { id: Tool; label: string; icon: ReactNode }[] = [
    { id: "rewrite", label: t("aiTools.rewrite"), icon: <MagicWand01Icon size={13} aria-hidden /> },
    { id: "write", label: t("aiTools.writePost"), icon: <PencilEdit01Icon size={13} aria-hidden /> },
    { id: "thread", label: t("aiTools.makeThread"), icon: <LeftToRightListNumberIcon size={13} aria-hidden /> },
    { id: "picture", label: t("aiTools.makePicture"), icon: <ImageAdd01Icon size={13} aria-hidden /> },
  ];

  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-1" role="toolbar" aria-label={t("aiTools.toolbar")}>
        {toolbarStart}
        <MenuButton icon={<SparklesIcon size={13} className="text-accent" aria-hidden />} label={t("aiTools.ai")} active={!!open}>
          {(close) =>
            tools.map((tool) => (
              <MenuItem
                key={tool.id}
                icon={tool.icon}
                title={tool.label}
                onClick={() => {
                  setOpen(tool.id);
                  close();
                }}
              />
            ))
          }
        </MenuButton>
        <span className="flex-1" />
        {toolbarEnd}
      </div>
      {open && (
        <section aria-label={tools.find((tool) => tool.id === open)?.label} className="anim-pop rounded-[8px] border border-line bg-side/60 p-3">
          <div className="mb-2 flex items-start gap-2">
            <h3 className="flex items-center gap-1.5 text-[13px] font-medium">
              {tools.find((tool) => tool.id === open)?.icon}
              {tools.find((tool) => tool.id === open)?.label}
            </h3>
            <p className="flex-1 pt-px text-[12px] text-muted">
              {!settings?.ready
                ? ""
                : open === "picture"
                  ? t("aiTools.sentOnlyHere", { provider: settings.image.baseUrl ? hostOf(settings.image.baseUrl) : t("ai.theAiService") })
                  : onThisComputer(settings.provider)
                    ? t("aiTools.writtenHere", { provider: aiProviderName(settings) })
                    : toolOf(settings.provider)
                      ? t("aiTools.sentThroughTool", { tool: aiProviderName(settings), vendor: TOOL_VENDOR[toolOf(settings.provider)!] })
                    : t("aiTools.sentOnlyHere", { provider: aiProviderName(settings) })}
            </p>
            <IconButton label={t("aiTools.close")} onClick={() => setOpen(null)}>
              <Cancel01Icon size={14} />
            </IconButton>
          </div>
          {loadError ? (
            <ErrorNote message={loadError} />
          ) : !settings ? null : !settings.ready || (open === "picture" && !settings.image.ready) ? (
            <NeedsSetup picture={open === "picture" && settings.ready} postIsEmpty={isBlank(props.text)} onOpenSettings={props.onOpenSettings} />
          ) : open === "rewrite" ? (
            <Rewrite {...props} />
          ) : open === "write" ? (
            <Write {...props} />
          ) : open === "thread" ? (
            <Thread {...props} />
          ) : (
            <Picture {...props} />
          )}
        </section>
      )}
    </div>
  );
}

function NeedsSetup({ picture, postIsEmpty, onOpenSettings }: { picture: boolean; postIsEmpty: boolean; onOpenSettings: () => void }) {
  return (
    <div className="flex flex-col gap-2">
      <p>
        {picture
          ? t("aiTools.setupPictures")
          : t("aiTools.setupWriting")}
      </p>
      {!postIsEmpty && <p className="text-[12px] text-muted">{t("aiTools.settingsClosesPost")}</p>}
      <div>
        <Button size="sm" onClick={onOpenSettings}>
          {t("aiTools.openSettings")}
        </Button>
      </div>
    </div>
  );
}

const hostOf = (url: string) => {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
};

let jobCount = 0;

/**
 * Runs one request at a time. "Stop" cancels it in the core (the request is
 * dropped, so a model on this computer stops working on it) and ignores a
 * result that still arrives.
 */
function useRequest() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const seq = useRef(0);
  const job = useRef<string | null>(null);
  const run = async <T,>(f: (jobId: string) => Promise<T>, done: (v: T) => void) => {
    const n = ++seq.current;
    const id = `ai-${Date.now()}-${++jobCount}`;
    job.current = id;
    setBusy(true);
    setError(null);
    try {
      const v = await f(id);
      if (n === seq.current) done(v);
    } catch (e) {
      if (n === seq.current) setError(errorText(e));
    } finally {
      if (n === seq.current) setBusy(false);
      if (job.current === id) job.current = null;
    }
  };
  const stop = () => {
    seq.current++;
    if (job.current) void api.aiCancel(job.current).catch(() => undefined);
    job.current = null;
    setBusy(false);
  };
  return { busy, error, setError, run, stop };
}

/** Seconds since it started, shown after a few: a model on this computer can take a minute. */
function Waiting({ onStop, what }: { onStop: () => void; what: string }) {
  const [seconds, setSeconds] = useState(0);
  useEffect(() => {
    const started = Date.now();
    const id = window.setInterval(() => setSeconds(Math.floor((Date.now() - started) / 1000)), 1000);
    return () => window.clearInterval(id);
  }, []);
  return (
    <div className="flex items-center gap-2 text-[12px] text-muted" role="status">
      <span className="inline-block h-3 w-3 animate-spin rounded-full border-2 border-line-strong border-t-ink" aria-hidden />
      {what}
      {seconds >= 5 && <span className="tabular-nums">{t("aiTools.elapsed", { seconds })}</span>}
      <button type="button" className="text-ink underline underline-offset-2" onClick={onStop}>
        {t("aiTools.stop")}
      </button>
    </div>
  );
}

// ---------------------------------------------------------------- rewrite

function Rewrite({ editor, text, textKey, limit, platforms }: AiToolsProps) {
  const req = useRequest();
  const [tone, setTone] = useState<AiTone>("friendly");
  const [language, setLanguage] = useState("Spanish");
  const [suggestion, setSuggestion] = useState<Suggestion | null>(null);
  // Follow the editor's selection, so the panel says what will be sent.
  const [, force] = useState(0);
  useEffect(() => {
    if (!editor) return;
    const f = () => force((n) => n + 1);
    editor.on("selectionUpdate", f);
    editor.on("update", f);
    return () => {
      editor.off("selectionUpdate", f);
      editor.off("update", f);
    };
  }, [editor]);
  useEffect(() => setSuggestion(null), [textKey]);

  const sel = editor?.state.selection;
  const selected = editor && sel && !sel.empty ? editor.state.doc.textBetween(sel.from, sel.to, "\n") : "";
  const partial = !!selected.trim();
  const source = partial ? selected : toPlainText(text);
  const empty = !source.trim();

  const ask = (action: RewriteAction, what: string) => {
    const range = partial && sel ? { from: sel.from, to: sel.to } : undefined;
    const original = source;
    void req.run(
      (jobId) =>
        api.aiRewrite({
          text: original,
          action,
          tone: action === "tone" ? tone : null,
          language: action === "translate" ? language : null,
          maxLength: limit ?? null,
          platforms,
          partial,
        }, jobId),
      (out) => setSuggestion({ original, text: out, range, what }),
    );
  };

  const apply = (how: "replace" | "below") => {
    if (!editor || !suggestion) return;
    const { range } = suggestion;
    if (range) {
      // The selection must still hold the text the suggestion was made from.
      const now = range.to <= editor.state.doc.content.size ? editor.state.doc.textBetween(range.from, range.to, "\n") : null;
      if (now !== suggestion.original) {
        req.setError(t("aiTools.textChanged"));
        return;
      }
      if (how === "replace") editor.chain().focus().insertContentAt(range, inline(suggestion.text)).run();
      else editor.chain().focus().insertContentAt(editor.state.doc.resolve(range.to).after(1), paragraphs(suggestion.text)).run();
    } else if (how === "replace") {
      editor.chain().focus().setContent(paragraphs(suggestion.text), { emitUpdate: true }).run();
    } else {
      editor.chain().focus().insertContentAt(editor.state.doc.content.size, paragraphs(suggestion.text)).run();
    }
    setSuggestion(null);
  };

  const count = suggestion ? [...suggestion.text].length : 0;
  return (
    <div className="flex flex-col gap-3">
      <p className="text-[13px]">
        {empty ? (
          t("aiTools.writeFirst")
        ) : partial ? (
          tr("aiTools.worksOnSelection", { selection: <strong className="font-medium">{t("aiTools.selectedTextStrong")}</strong>, count: [...selected].length })
        ) : (
          tr("aiTools.worksOnWholePost", { post: <strong className="font-medium">{t("aiTools.wholePostStrong")}</strong> })
        )}
        {limit && !partial ? " " + (platforms.length ? t("aiTools.keepsWithinPlatforms", { count: limit, platforms: platforms.join(", ") }) : t("aiTools.keepsWithin", { count: limit })) : ""}
      </p>
      <div className="flex flex-wrap items-center gap-1.5">
        {ACTIONS.map((a) => (
          <Button key={a} size="sm" disabled={empty || req.busy} onClick={() => ask(a, actionLabel(a))}>
            {actionLabel(a)}
          </Button>
        ))}
      </div>
      <div className="flex flex-wrap items-center gap-1.5">
        <Segmented label={t("aiTools.tone")} value={tone} onChange={setTone} options={tones()} />
        <Button size="sm" disabled={empty || req.busy} onClick={() => ask("tone", t("aiTools.toneWhat", { tone: tones().find((o) => o.value === tone)?.label ?? "" }))}>
          {t("aiTools.changeTone")}
        </Button>
        <label className="sr-only" htmlFor="ai-language">
          {t("aiTools.language")}
        </label>
        <select
          id="ai-language"
          value={language}
          onChange={(e) => setLanguage(e.target.value)}
          className="h-7 rounded-[8px] border border-line-strong bg-surface px-2 text-[12px] outline-none focus:border-ink"
        >
          {LANGUAGES.map((l) => (
            <option key={l} value={l}>
              {languageLabel(l)}
            </option>
          ))}
        </select>
        <Button size="sm" disabled={empty || req.busy} onClick={() => ask("translate", t("aiTools.translatedInto", { language: languageLabel(language) }))}>
          {t("aiTools.translate")}
        </Button>
      </div>
      {req.busy && <Waiting onStop={req.stop} what={t("aiTools.asking")} />}
      {req.error && <ErrorNote message={req.error} />}
      {suggestion && (
        <div className="flex flex-col gap-2">
          <div className="grid gap-2 sm:grid-cols-2">
            <Column title={suggestion.range ? t("aiTools.selectedText") : t("aiTools.yourPost")}>{suggestion.original}</Column>
            <Column title={t("aiTools.suggestion", { what: suggestion.what })} highlight footer={limit && !suggestion.range ? t("aiTools.countOfMax", { count, max: limit }) : undefined} over={!!limit && !suggestion.range && count > limit}>
              {suggestion.text}
            </Column>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            <Button size="sm" variant="primary" onClick={() => apply("replace")}>
              {t("aiTools.replace")}
            </Button>
            <Button size="sm" onClick={() => apply("below")}>
              {t("aiTools.insertBelow")}
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setSuggestion(null)}>
              {t("aiTools.discard")}
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}

function Column({ title, children, highlight, footer, over }: { title: string; children: ReactNode; highlight?: boolean; footer?: string; over?: boolean }) {
  return (
    <div className={`flex min-w-0 flex-col rounded-[8px] border bg-surface ${highlight ? "border-ink/25" : "border-line"}`}>
      <p className="border-b border-line px-3 py-1.5 text-[12px] font-medium text-muted">{title}</p>
      <p className="max-h-56 flex-1 overflow-y-auto px-3 py-2 text-[13px] leading-[1.55] break-words whitespace-pre-wrap">{children}</p>
      {footer && <p className={`border-t border-line px-3 py-1 text-[11px] ${over ? "text-st-failed" : "text-muted"}`}>{footer}</p>}
    </div>
  );
}

// ---------------------------------------------------------------- write a post

function Write({ channelIds, text, hasOwnTexts, onUseDraft }: AiToolsProps) {
  const req = useRequest();
  const [topic, setTopic] = useState("");
  const [tone, setTone] = useState<AiTone | "any">("any");
  const [audience, setAudience] = useState("");
  const [drafts, setDrafts] = useState<AiDraft[] | null>(null);
  const [used, setUsed] = useState<string[]>([]);

  const go = () =>
    void req.run(
      (jobId) => api.aiGenerate({ topic: topic.trim(), tone: tone === "any" ? null : tone, audience: audience.trim() || null, channelIds }, jobId),
      (d) => {
        setDrafts(d);
        setUsed([]);
      },
    );
  const several = (drafts?.length ?? 0) > 1;
  const use = (d: AiDraft, ids: string[] | null, key: string) => {
    // The AI writes plain text: stored as escaped paragraphs, never as markup.
    onUseDraft(plainToHtml(d.text), ids);
    setUsed((u) => [...u, key]);
  };

  return (
    <form
      className="flex flex-col gap-3"
      onSubmit={(e) => {
        e.preventDefault();
        if (topic.trim() && !req.busy) go();
      }}
    >
      <div className="flex flex-col gap-1.5">
        <label htmlFor="ai-topic" className="text-[13px] font-medium">
          {t("aiTools.writeAbout")}
        </label>
        <textarea
          id="ai-topic"
          value={topic}
          onChange={(e) => setTopic(e.target.value)}
          rows={2}
          placeholder={t("aiTools.topicPlaceholder")}
          className="resize-y rounded-[8px] border border-line-strong bg-surface px-3 py-2 outline-none placeholder:text-faint focus:border-ink"
        />
      </div>
      <div className="flex flex-wrap items-end gap-3">
        <div className="flex flex-col gap-1.5">
          <span className="text-[12px] font-medium">{t("aiTools.tone")}</span>
          <Segmented label={t("aiTools.tone")} value={tone} onChange={setTone} options={[{ value: "any", label: t("aiTools.tone.any") }, ...tones()]} />
        </div>
        <div className="flex min-w-[200px] flex-1 flex-col gap-1.5">
          <label htmlFor="ai-audience" className="text-[12px] font-medium">
            {tr("aiTools.forWhom", { optional: <span className="font-normal text-muted">{t("aiTools.optionalParen")}</span> })}
          </label>
          <input
            id="ai-audience"
            value={audience}
            onChange={(e) => setAudience(e.target.value)}
            placeholder={t("aiTools.audiencePlaceholder")}
            className="h-8 rounded-[8px] border border-line-strong bg-surface px-2.5 outline-none placeholder:text-faint focus:border-ink"
          />
        </div>
        <Button type="submit" size="sm" variant="primary" disabled={!topic.trim() || req.busy}>
          {drafts ? t("aiTools.writeAgain") : t("aiTools.write")}
        </Button>
      </div>
      <p className="text-[12px] text-muted">
        {channelIds.length ? t("aiTools.draftPerPlatform") : t("aiTools.pickChannelsFirst")}
      </p>
      {req.busy && <Waiting onStop={req.stop} what={t("aiTools.writing")} />}
      {req.error && <ErrorNote message={req.error} />}
      {drafts && (
        <div className="flex flex-col gap-2">
          {(!isBlank(text) || hasOwnTexts) && (
            <p className="text-[12px] text-muted">
              {several ? t("aiTools.draftReplacesAll") : t("aiTools.draftReplaces")}
            </p>
          )}
          {drafts.map((d) => (
            <div key={d.platform} className="flex flex-col rounded-[8px] border border-line bg-surface">
              <p className="flex items-center justify-between gap-2 border-b border-line px-3 py-1.5 text-[12px] font-medium text-muted">
                <span>{d.platform}</span>
                {d.maxLength && <span className="font-normal">{t("aiTools.countOfMax", { count: d.count, max: d.maxLength })}</span>}
              </p>
              <p className="max-h-48 overflow-y-auto px-3 py-2 text-[13px] leading-[1.55] break-words whitespace-pre-wrap">{d.text}</p>
              <div className="flex flex-wrap items-center gap-1.5 border-t border-line px-3 py-2">
                <Button size="sm" variant={several ? "secondary" : "primary"} onClick={() => use(d, null, `${d.platform}:all`)}>
                  {used.includes(`${d.platform}:all`) ? t("aiTools.used") : several ? t("aiTools.useForAll") : t("aiTools.useThis")}
                </Button>
                {several && d.channelIds.length > 0 && (
                  <Button size="sm" variant="primary" onClick={() => use(d, d.channelIds, `${d.platform}:own`)}>
                    {used.includes(`${d.platform}:own`) ? t("aiTools.used") : t("aiTools.useForPlatform", { platform: d.platform })}
                  </Button>
                )}
              </div>
            </div>
          ))}
        </div>
      )}
    </form>
  );
}

// ---------------------------------------------------------------- thread

function Thread({ text, shared, canThread, threadNote, hasReplies, hasOwnTexts, channelIds, limit, onThread }: AiToolsProps) {
  const req = useRequest();
  const [thread, setThread] = useState<AiThread | null>(null);
  const plain = toPlainText(text);
  const fits = !!limit && [...plain.trim()].length <= limit;

  let blocker: string | null = null;
  if (!shared) blocker = t("aiTools.threadNeedsAll");
  else if (!canThread) blocker = threadNote ?? t("aiTools.threadPickChannels");
  else if (!plain.trim()) blocker = t("aiTools.threadWriteFirst");
  else if (fits) blocker = t("aiTools.alreadyFits", { count: limit! });

  useEffect(() => setThread(null), [text]);

  return (
    <div className="flex flex-col gap-3">
      <p className="text-[13px]">
        {limit ? t("aiTools.splitIntroLimit", { count: limit }) : t("aiTools.splitIntro")}
      </p>
      {blocker ? (
        <p className="text-[12px] text-muted">{blocker}</p>
      ) : (
        <div className="flex items-center gap-2">
          <Button size="sm" variant="primary" disabled={req.busy} onClick={() => void req.run((jobId) => api.aiSplit({ text: plain, channelIds }, jobId), setThread)}>
            {thread ? t("aiTools.splitAgain") : t("aiTools.split")}
          </Button>
          {(hasReplies || hasOwnTexts) && (
            <span className="text-[12px] text-muted">
              {hasReplies && hasOwnTexts ? t("aiTools.replacesBoth") : hasReplies ? t("aiTools.replacesReplies") : t("aiTools.replacesOwnTexts")}
            </span>
          )}
        </div>
      )}
      {req.busy && <Waiting onStop={req.stop} what={t("aiTools.splitting")} />}
      {req.error && <ErrorNote message={req.error} />}
      {thread && (
        <div className="flex flex-col gap-2">
          <ol className="flex flex-col gap-1.5">
            {thread.posts.map((p, i) => (
              <li key={i} className="rounded-[8px] border border-line bg-surface px-3 py-2">
                <p className="mb-1 flex justify-between text-[11px] text-muted">
                  <span>{t("aiTools.postOfTotal", { n: i + 1, total: thread.posts.length })}</span>
                  <span>
                    {[...p].length} / {thread.maxLength}
                  </span>
                </p>
                <p className="text-[13px] leading-[1.55] break-words whitespace-pre-wrap">{p}</p>
              </li>
            ))}
          </ol>
          {thread.adjusted && <p className="text-[12px] text-muted">{t("aiTools.adjusted")}</p>}
          <div className="flex items-center gap-1.5">
            <Button
              size="sm"
              variant="primary"
              onClick={() => {
                onThread(thread.posts.map(plainToHtml));
                setThread(null);
              }}
            >
              {t("aiTools.useThread")}
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setThread(null)}>
              {t("aiTools.discard")}
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- picture

const SIZES = [
  { value: "1024x1024", name: "square" },
  { value: "1536x1024", name: "wide" },
  { value: "1024x1536", name: "tall" },
] as const;

function Picture({ onPicture }: AiToolsProps) {
  const req = useRequest();
  const [prompt, setPrompt] = useState("");
  const [size, setSize] = useState<(typeof SIZES)[number]["value"]>("1024x1024");
  const [made, setMade] = useState<Media | null>(null);
  return (
    <form
      className="flex flex-col gap-3"
      onSubmit={(e) => {
        e.preventDefault();
        if (prompt.trim() && !req.busy)
          void req.run(
            () => api.aiImage({ prompt: prompt.trim(), size }),
            (m) => {
              setMade(m);
              onPicture(m);
            },
          );
      }}
    >
      <div className="flex flex-col gap-1.5">
        <label htmlFor="ai-picture" className="text-[13px] font-medium">
          {t("aiTools.describePicture")}
        </label>
        <textarea
          id="ai-picture"
          value={prompt}
          onChange={(e) => setPrompt(e.target.value)}
          rows={2}
          placeholder={t("aiTools.picturePlaceholder")}
          className="resize-y rounded-[8px] border border-line-strong bg-surface px-3 py-2 outline-none placeholder:text-faint focus:border-ink"
        />
      </div>
      <div className="flex items-center gap-2">
        <Segmented label={t("aiTools.shape")} value={size} onChange={setSize} options={SIZES.map((s) => ({ value: s.value, label: t(`aiTools.size.${s.name}`) }))} />
        <Button type="submit" size="sm" variant="primary" disabled={!prompt.trim() || req.busy}>
          {t("aiTools.makePictureButton")}
        </Button>
      </div>
      <p className="text-[12px] text-muted">{t("aiTools.pictureNote")}</p>
      {req.busy && <Waiting onStop={req.stop} what={t("aiTools.makingPicture")} />}
      {req.error && <ErrorNote message={req.error} />}
      {made && !req.busy && <p className="text-[12px] text-ink">{t("aiTools.pictureAdded")}</p>}
    </form>
  );
}
