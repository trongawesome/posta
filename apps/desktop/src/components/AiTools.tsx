// The composer's AI tools: rewrite the post (or the selected part), write a
// post per platform, split long text into a thread, make a picture. Nothing is
// sent until a button is pressed, and nothing in the post changes until the
// person picks Replace, Insert below or Use this.

import { useEffect, useRef, useState, type ReactNode } from "react";
import type { Editor } from "@tiptap/react";
import { ImagePlus, ListOrdered, PenLine, Sparkles, Wand2, X } from "lucide-react";
import * as api from "../lib/api";
import type { AiDraft, AiSettings, AiThread, AiTone, RewriteAction } from "../lib/aiTypes";
import type { Media } from "../lib/types";
import { isBlank, plainToHtml, toPlainText } from "../lib/text";
import { aiProviderName } from "../screens/AiSettings";
import { Button, ErrorNote, IconButton, Segmented } from "./ui";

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

const ACTIONS: { id: RewriteAction; label: string }[] = [
  { id: "improve", label: "Improve" },
  { id: "shorten", label: "Shorten" },
  { id: "lengthen", label: "Make longer" },
  { id: "fix", label: "Fix spelling and grammar" },
];
const TONES: { value: AiTone; label: string }[] = [
  { value: "friendly", label: "Friendly" },
  { value: "professional", label: "Professional" },
  { value: "playful", label: "Playful" },
];
const LANGUAGES = ["English", "Spanish", "French", "German", "Dutch", "Italian", "Portuguese", "Japanese"];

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

export function AiTools(props: AiToolsProps) {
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
      .catch((e: Error) => setLoadError(e.message));
  }, [open]);

  const tools: { id: Tool; label: string; icon: ReactNode }[] = [
    { id: "rewrite", label: "Rewrite", icon: <Wand2 size={13} aria-hidden /> },
    { id: "write", label: "Write a post", icon: <PenLine size={13} aria-hidden /> },
    { id: "thread", label: "Make a thread", icon: <ListOrdered size={13} aria-hidden /> },
    { id: "picture", label: "Make a picture", icon: <ImagePlus size={13} aria-hidden /> },
  ];

  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-1" role="toolbar" aria-label="AI tools">
        <span className="mr-1 inline-flex items-center gap-1 text-[12px] font-medium text-muted">
          <Sparkles size={13} aria-hidden />
          AI
        </span>
        {tools.map((t) => (
          <Button key={t.id} size="sm" variant="ghost" aria-pressed={open === t.id} className={open === t.id ? "bg-hover text-ink" : ""} onClick={() => setOpen((o) => (o === t.id ? null : t.id))}>
            {t.icon}
            {t.label}
          </Button>
        ))}
      </div>
      {open && (
        <section aria-label={tools.find((t) => t.id === open)?.label} className="anim-pop rounded-[8px] border border-line bg-side/60 p-3">
          <div className="mb-2 flex items-start gap-2">
            <p className="flex-1 text-[12px] text-muted">
              {settings?.ready ? `Your text is sent to ${aiProviderName(settings)} only when you press a button here. Nothing is sent otherwise.` : ""}
            </p>
            <IconButton label="Close AI tools" onClick={() => setOpen(null)}>
              <X size={14} />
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
          ? "To make pictures, set up a picture service in Settings → AI. Anthropic doesn’t make pictures; OpenAI and similar services do."
          : "To use AI writing, add your own AI key in Settings → AI. You pay the AI company directly for what you use, usually a fraction of a cent per post."}
      </p>
      {!postIsEmpty && <p className="text-[12px] text-muted">Going to Settings closes this post. Save it as a draft first if you want to keep it.</p>}
      <div>
        <Button size="sm" onClick={onOpenSettings}>
          Open Settings → AI
        </Button>
      </div>
    </div>
  );
}

/** Runs one request at a time; a result that arrives after "Stop waiting" is ignored. */
function useRequest() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const seq = useRef(0);
  const run = async <T,>(f: () => Promise<T>, done: (v: T) => void) => {
    const n = ++seq.current;
    setBusy(true);
    setError(null);
    try {
      const v = await f();
      if (n === seq.current) done(v);
    } catch (e) {
      if (n === seq.current) setError((e as Error).message);
    } finally {
      if (n === seq.current) setBusy(false);
    }
  };
  const stop = () => {
    seq.current++;
    setBusy(false);
  };
  return { busy, error, setError, run, stop };
}

function Waiting({ onStop, what }: { onStop: () => void; what: string }) {
  return (
    <div className="flex items-center gap-2 text-[12px] text-muted" role="status">
      <span className="inline-block h-3 w-3 animate-spin rounded-full border-2 border-line-strong border-t-ink" aria-hidden />
      {what}
      <button type="button" className="text-ink underline underline-offset-2" onClick={onStop}>
        Stop waiting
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
      () =>
        api.aiRewrite({
          text: original,
          action,
          tone: action === "tone" ? tone : null,
          language: action === "translate" ? language : null,
          maxLength: limit ?? null,
          platforms,
          partial,
        }),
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
        req.setError("The text changed since you asked. Ask again to get a new suggestion.");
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
          "Write something first, or select part of the text, then choose what to do with it."
        ) : partial ? (
          <>
            Works on the <strong className="font-medium">selected text</strong> ({[...selected].length} characters).
          </>
        ) : (
          <>
            Works on the <strong className="font-medium">whole post</strong>. Select part of the text to change only that.
          </>
        )}
        {limit && !partial ? ` Keeps it within ${limit.toLocaleString()} characters${platforms.length ? ` (${platforms.join(", ")})` : ""}.` : ""}
      </p>
      <div className="flex flex-wrap items-center gap-1.5">
        {ACTIONS.map((a) => (
          <Button key={a.id} size="sm" disabled={empty || req.busy} onClick={() => ask(a.id, a.label)}>
            {a.label}
          </Button>
        ))}
      </div>
      <div className="flex flex-wrap items-center gap-1.5">
        <Segmented label="Tone" value={tone} onChange={setTone} options={TONES} />
        <Button size="sm" disabled={empty || req.busy} onClick={() => ask("tone", `${TONES.find((t) => t.value === tone)?.label} tone`)}>
          Change tone
        </Button>
        <label className="sr-only" htmlFor="ai-language">
          Language
        </label>
        <select
          id="ai-language"
          value={language}
          onChange={(e) => setLanguage(e.target.value)}
          className="h-7 rounded-[6px] border border-line-strong bg-surface px-2 text-[12px] outline-none focus:border-ink"
        >
          {LANGUAGES.map((l) => (
            <option key={l}>{l}</option>
          ))}
        </select>
        <Button size="sm" disabled={empty || req.busy} onClick={() => ask("translate", `Translated into ${language}`)}>
          Translate
        </Button>
      </div>
      {req.busy && <Waiting onStop={req.stop} what="Asking the AI…" />}
      {req.error && <ErrorNote message={req.error} />}
      {suggestion && (
        <div className="flex flex-col gap-2">
          <div className="grid gap-2 sm:grid-cols-2">
            <Column title={suggestion.range ? "Selected text" : "Your post"}>{suggestion.original}</Column>
            <Column title={`Suggestion: ${suggestion.what}`} highlight footer={limit && !suggestion.range ? `${count.toLocaleString()} of ${limit.toLocaleString()} characters` : undefined} over={!!limit && !suggestion.range && count > limit}>
              {suggestion.text}
            </Column>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            <Button size="sm" variant="primary" onClick={() => apply("replace")}>
              Replace
            </Button>
            <Button size="sm" onClick={() => apply("below")}>
              Insert below
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setSuggestion(null)}>
              Discard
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
      () => api.aiGenerate({ topic: topic.trim(), tone: tone === "any" ? null : tone, audience: audience.trim() || null, channelIds }),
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
          Write a post about…
        </label>
        <textarea
          id="ai-topic"
          value={topic}
          onChange={(e) => setTopic(e.target.value)}
          rows={2}
          placeholder="Our spring sale starts Monday: 20% off all plants"
          className="resize-y rounded-[8px] border border-line-strong bg-surface px-3 py-2 outline-none placeholder:text-faint focus:border-ink"
        />
      </div>
      <div className="flex flex-wrap items-end gap-3">
        <div className="flex flex-col gap-1.5">
          <span className="text-[12px] font-medium">Tone</span>
          <Segmented label="Tone" value={tone} onChange={setTone} options={[{ value: "any", label: "Any" }, ...TONES]} />
        </div>
        <div className="flex min-w-[200px] flex-1 flex-col gap-1.5">
          <label htmlFor="ai-audience" className="text-[12px] font-medium">
            For whom <span className="font-normal text-muted">(optional)</span>
          </label>
          <input
            id="ai-audience"
            value={audience}
            onChange={(e) => setAudience(e.target.value)}
            placeholder="Local customers, gardeners…"
            className="h-8 rounded-[6px] border border-line-strong bg-surface px-2.5 outline-none placeholder:text-faint focus:border-ink"
          />
        </div>
        <Button type="submit" size="sm" variant="primary" disabled={!topic.trim() || req.busy}>
          {drafts ? "Write again" : "Write"}
        </Button>
      </div>
      <p className="text-[12px] text-muted">
        {channelIds.length ? "You get a draft for each platform you picked, sized to its limit." : "Pick channels first to get a draft sized for each platform."}
      </p>
      {req.busy && <Waiting onStop={req.stop} what="Writing…" />}
      {req.error && <ErrorNote message={req.error} />}
      {drafts && (
        <div className="flex flex-col gap-2">
          {(!isBlank(text) || hasOwnTexts) && (
            <p className="text-[12px] text-muted">
              Using a draft replaces the text that’s there now{several ? "; “Use for all channels” also replaces the channels’ own texts" : ""}.
            </p>
          )}
          {drafts.map((d) => (
            <div key={d.platform} className="flex flex-col rounded-[8px] border border-line bg-surface">
              <p className="flex items-center justify-between gap-2 border-b border-line px-3 py-1.5 text-[12px] font-medium text-muted">
                <span>{d.platform}</span>
                {d.maxLength && <span className="font-normal">{`${d.count.toLocaleString()} of ${d.maxLength.toLocaleString()} characters`}</span>}
              </p>
              <p className="max-h-48 overflow-y-auto px-3 py-2 text-[13px] leading-[1.55] break-words whitespace-pre-wrap">{d.text}</p>
              <div className="flex flex-wrap items-center gap-1.5 border-t border-line px-3 py-2">
                <Button size="sm" variant={several ? "secondary" : "primary"} onClick={() => use(d, null, `${d.platform}:all`)}>
                  {used.includes(`${d.platform}:all`) ? "Used" : several ? "Use for all channels" : "Use this"}
                </Button>
                {several && d.channelIds.length > 0 && (
                  <Button size="sm" variant="primary" onClick={() => use(d, d.channelIds, `${d.platform}:own`)}>
                    {used.includes(`${d.platform}:own`) ? "Used" : `Use for ${d.platform} only`}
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
  if (!shared) blocker = "Switch to “All channels” to make a thread: a thread goes to every channel.";
  else if (!canThread) blocker = threadNote ?? "Pick channels that take threads first.";
  else if (!plain.trim()) blocker = "Write or paste the long text first.";
  else if (fits) blocker = `The text already fits in one post (${limit!.toLocaleString()} characters).`;

  useEffect(() => setThread(null), [text]);

  return (
    <div className="flex flex-col gap-3">
      <p className="text-[13px]">
        Splits the post into a thread of posts that each fit{limit ? ` ${limit.toLocaleString()} characters` : " the limit"}. Your wording is kept; the AI only chooses where to break.
      </p>
      {blocker ? (
        <p className="text-[12px] text-muted">{blocker}</p>
      ) : (
        <div className="flex items-center gap-2">
          <Button size="sm" variant="primary" disabled={req.busy} onClick={() => void req.run(() => api.aiSplit({ text: plain, channelIds }), setThread)}>
            {thread ? "Split again" : "Split into a thread"}
          </Button>
          {(hasReplies || hasOwnTexts) && (
            <span className="text-[12px] text-muted">
              Using the result replaces {hasReplies && hasOwnTexts ? "the thread posts and the channels’ own texts" : hasReplies ? "the thread posts you have now" : "the channels’ own texts"}.
            </span>
          )}
        </div>
      )}
      {req.busy && <Waiting onStop={req.stop} what="Splitting…" />}
      {req.error && <ErrorNote message={req.error} />}
      {thread && (
        <div className="flex flex-col gap-2">
          <ol className="flex flex-col gap-1.5">
            {thread.posts.map((p, i) => (
              <li key={i} className="rounded-[8px] border border-line bg-surface px-3 py-2">
                <p className="mb-1 flex justify-between text-[11px] text-muted">
                  <span>
                    {i + 1} of {thread.posts.length}
                  </span>
                  <span>
                    {[...p].length} / {thread.maxLength}
                  </span>
                </p>
                <p className="text-[13px] leading-[1.55] break-words whitespace-pre-wrap">{p}</p>
              </li>
            ))}
          </ol>
          {thread.adjusted && <p className="text-[12px] text-muted">Posta moved some breaks itself so every post fits and no words changed.</p>}
          <div className="flex items-center gap-1.5">
            <Button
              size="sm"
              variant="primary"
              onClick={() => {
                onThread(thread.posts.map(plainToHtml));
                setThread(null);
              }}
            >
              Use this thread
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setThread(null)}>
              Discard
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- picture

const SIZES = [
  { value: "1024x1024", label: "Square" },
  { value: "1536x1024", label: "Wide" },
  { value: "1024x1536", label: "Tall" },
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
          Describe the picture
        </label>
        <textarea
          id="ai-picture"
          value={prompt}
          onChange={(e) => setPrompt(e.target.value)}
          rows={2}
          placeholder="A sunny shop window full of plants, watercolor style"
          className="resize-y rounded-[8px] border border-line-strong bg-surface px-3 py-2 outline-none placeholder:text-faint focus:border-ink"
        />
      </div>
      <div className="flex items-center gap-2">
        <Segmented label="Shape" value={size} onChange={setSize} options={SIZES.map((s) => ({ value: s.value, label: s.label }))} />
        <Button type="submit" size="sm" variant="primary" disabled={!prompt.trim() || req.busy}>
          Make picture
        </Button>
      </div>
      <p className="text-[12px] text-muted">The picture is added to your media library and to this post. Each picture is charged by the picture service.</p>
      {req.busy && <Waiting onStop={req.stop} what="Making the picture, this can take a minute…" />}
      {req.error && <ErrorNote message={req.error} />}
      {made && !req.busy && <p className="text-[12px] text-ink">Added the picture to this post and to the media library.</p>}
    </form>
  );
}
