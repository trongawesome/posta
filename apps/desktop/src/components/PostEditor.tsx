// Rich post editor on TipTap. It stores restricted HTML the way Postiz does
// (paragraphs, bold, underline, headings, lists, links, mention spans, hard
// breaks) and reads plain text from older posts.
//
// Counting uses the plain text (see ../lib/text.ts). When `limit` is set, the
// part past the limit is highlighted with a ProseMirror decoration.

import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { EditorContent, useEditor, useEditorState, type Editor } from "@tiptap/react";
import { Extension, mergeAttributes } from "@tiptap/core";
import Document from "@tiptap/extension-document";
import Paragraph from "@tiptap/extension-paragraph";
import Text from "@tiptap/extension-text";
import Bold from "@tiptap/extension-bold";
import Underline from "@tiptap/extension-underline";
import Heading from "@tiptap/extension-heading";
import HardBreak from "@tiptap/extension-hard-break";
import Link from "@tiptap/extension-link";
import Mention from "@tiptap/extension-mention";
import { BulletList, ListItem, OrderedList } from "@tiptap/extension-list";
import { Placeholder, UndoRedo } from "@tiptap/extensions";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import type { Node as PMNode } from "@tiptap/pm/model";
import type { SuggestionKeyDownProps, SuggestionProps } from "@tiptap/suggestion";
import { AtIcon, Heading02Icon, LeftToRightListBulletIcon, LeftToRightListNumberIcon, Link01Icon, SmileIcon, TextBoldIcon, TextUnderlineIcon } from "./icons";
import { mentionAs, toEditorHtml, type MentionTarget } from "../lib/text";
import * as api from "../lib/api";
import type { MentionCandidate } from "../lib/types";
import { Button, escapeLayer } from "./ui";
import { errorText, t } from "../i18n";

/**
 * Store posts with no formatting as plain text; formatted posts are stored as
 * HTML. posta-core turns stored text into each platform's format before it
 * checks and sends a post (posta-text's strip_html_validation, through
 * text::for_provider), and plain text passes through it unchanged, so this
 * only keeps unformatted posts readable in the database and in exports.
 */
const STORE_PLAIN_WHEN_UNFORMATTED = true;

export interface PostEditorProps {
  id?: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  limit?: number;
  minHeight?: number;
  autoFocus?: boolean;
  readOnly?: boolean;
  /** Show the formatting toolbar. */
  toolbar?: boolean;
  /** What typing `@` offers. Absent: nothing (plain typing). */
  mentions?: MentionSetup | null;
  "aria-label"?: string;
  "aria-describedby"?: string;
  /** Gets the editor once it exists (the AI tools read the selection). */
  onEditor?: (editor: Editor | null) => void;
}

// ---------------------------------------------------------------- serialising

function isPlainDoc(doc: PMNode): boolean {
  let plain = true;
  doc.forEach((block) => {
    if (block.type.name !== "paragraph") plain = false;
    block.forEach((inline) => {
      if (inline.isText ? inline.marks.length > 0 : inline.type.name !== "hardBreak") plain = false;
    });
  });
  return plain;
}

function serialise(editor: Editor): string {
  const doc = editor.state.doc;
  if (doc.childCount === 1 && doc.firstChild!.childCount === 0 && doc.firstChild!.type.name === "paragraph") return "";
  if (STORE_PLAIN_WHEN_UNFORMATTED && isPlainDoc(doc)) {
    const lines: string[] = [];
    doc.forEach((p) => {
      let line = "";
      p.forEach((n) => (line += n.isText ? n.text : "\n"));
      lines.push(line);
    });
    return lines.join("\n");
  }
  return editor.getHTML();
}

// ---------------------------------------------------------------- over-limit highlight

/** Document position where the plain text passes `limit`, or null. Mirrors toPlainText. */
function overLimitStart(doc: PMNode, limit: number, target?: MentionTarget): number | null {
  let count = 0;
  let first = true;
  let result: number | null = null;

  const textblock = (node: PMNode, pos: number, prefix: string) => {
    if (result !== null) return;
    if (!first) count += 1; // the new line between blocks
    first = false;
    count += [...prefix].length;
    if (count > limit) {
      result = pos + 1;
      return;
    }
    node.forEach((child, offset) => {
      if (result !== null) return;
      const at = pos + 1 + offset;
      if (child.isText) {
        let u = 0;
        for (const ch of child.text ?? "") {
          if (count >= limit) {
            result = at + u;
            return;
          }
          count += 1;
          u += ch.length;
        }
      } else {
        const len =
          child.type.name === "mention"
            ? [...mentionAs(target, String(child.attrs.id ?? ""), `@${child.attrs.label ?? child.attrs.id ?? ""}`, child.attrs.platform)].length
            : 1;
        if (count + len > limit) {
          result = at;
          return;
        }
        count += len;
      }
    });
  };

  const container = (node: PMNode, pos: number) => {
    node.forEach((child, offset) => {
      const at = pos + offset;
      if (child.isTextblock) textblock(child, at, "");
      else if (child.type.name === "bulletList" || child.type.name === "orderedList") list(child, at);
    });
  };

  const list = (node: PMNode, pos: number) => {
    let i = 0;
    node.forEach((item, offset) => {
      i += 1;
      const prefix = node.type.name === "orderedList" ? `${i}. ` : "- ";
      const itemPos = pos + 1 + offset;
      let firstChild = true;
      item.forEach((child, o2) => {
        const at = itemPos + 1 + o2;
        if (child.isTextblock) textblock(child, at, firstChild ? prefix : "");
        else if (child.type.name === "bulletList" || child.type.name === "orderedList") list(child, at);
        firstChild = false;
      });
    });
  };

  container(doc, 0);
  return result;
}

interface OverLimitStorage {
  limit: number | undefined;
  target: MentionTarget | undefined;
}

const overLimitKey = new PluginKey("overLimit");

const OverLimit = Extension.create<object, OverLimitStorage>({
  name: "overLimit",
  addStorage() {
    return { limit: undefined, target: undefined };
  },
  addProseMirrorPlugins() {
    const storage = this.storage;
    return [
      new Plugin({
        key: overLimitKey,
        props: {
          decorations(state) {
            if (storage.limit === undefined) return null;
            const start = overLimitStart(state.doc, storage.limit, storage.target);
            if (start === null || start >= state.doc.content.size) return null;
            return DecorationSet.create(state.doc, [Decoration.inline(start, state.doc.content.size, { class: "over-limit" })]);
          },
        },
      }),
    ];
  },
});

// ---------------------------------------------------------------- mentions

/**
 * What typing `@` does in this editor. The composer decides it from where
 * the text goes (see Composer's `mentionSetup`), following Postiz: accounts
 * are searched for one platform at a time.
 */
export interface MentionSetup {
  /** Channel whose platform is searched; null when there is no list (no search, or several platforms). */
  channelId: string | null;
  /** Provider id stored on a picked mention (data-mention-platform). */
  platform: string | null;
  /** Platform name, for "Search X accounts". */
  platformName: string;
  /** One sentence shown instead of a list. */
  hint: string | null;
  /** How the text's platform writes mentions, for the over-limit highlight. */
  target?: MentionTarget;
}

/** Wait after the last key before asking the platform (Postiz waits 500 ms). */
const SEARCH_DEBOUNCE_MS = 350;
/** Fewest characters searched (the core and Postiz say 2). */
const MIN_QUERY = 2;

type MentionRef = { current: MentionSetup | null | undefined };
type MentionAttrs = { id: string; label: string; platform: string | null };

// Postiz writes mentions as <span data-mention-id="…" data-mention-label="…">@name</span>.
// Posta adds data-mention-platform: the platform the account was found on, so
// other platforms get the mention's text instead (posta-core text.rs).
function mentionExtension(setup: MentionRef) {
  return Mention.extend({
    addAttributes() {
      return {
        ...this.parent?.(),
        platform: { default: null },
      };
    },
    parseHTML() {
      return [
        {
          tag: "span[data-mention-id]",
          getAttrs: (el: HTMLElement) => ({
            id: el.getAttribute("data-mention-id"),
            label: el.getAttribute("data-mention-label") ?? (el.textContent ?? "").replace(/^@/, ""),
            platform: el.getAttribute("data-mention-platform"),
          }),
        },
      ];
    },
    renderHTML({ node }) {
      const label = node.attrs.label ?? node.attrs.id;
      return [
        "span",
        mergeAttributes({
          class: "mention",
          "data-mention-id": node.attrs.id,
          "data-mention-label": label,
          ...(node.attrs.platform ? { "data-mention-platform": node.attrs.platform } : {}),
        }),
        `@${label}`,
      ];
    },
    renderText({ node }) {
      return `@${node.attrs.label ?? node.attrs.id}`;
    },
  }).configure({
    suggestion: {
      char: "@",
      // A list only where there is something to say: a search, or a hint.
      allow: () => !!setup.current && (!!setup.current.channelId || !!setup.current.hint),
      items: () => [],
      render: () => mentionPopup(setup),
    },
  });
}

let popupSeq = 0;

/** The suggestion list: plain DOM, positioned at the caret, above the modal. */
function mentionPopup(setup: MentionRef) {
  const listId = `mention-list-${++popupSeq}`;
  let el: HTMLDivElement | null = null;
  let props: SuggestionProps<MentionAttrs> | null = null;
  let items: MentionCandidate[] = [];
  let selected = 0;
  let status: string | null = null;
  let searched = "";
  let timer: ReturnType<typeof setTimeout> | undefined;
  let seq = 0;

  const dom = () => props?.editor.view.dom as HTMLElement | undefined;
  const optionId = (i: number) => `${listId}-${i}`;

  const pick = (i: number) => {
    const cfg = setup.current;
    const item = items[i];
    if (!props || !cfg || !item) return;
    props.command({ id: item.id, label: item.label, platform: cfg.platform });
  };

  const place = () => {
    if (!el || !props) return;
    const rect = props.clientRect?.();
    if (!rect) return;
    const h = el.offsetHeight;
    const below = rect.bottom + 6;
    const top = below + h > window.innerHeight - 8 && rect.top - h - 6 > 8 ? rect.top - h - 6 : below;
    el.style.left = `${Math.max(8, Math.min(rect.left, window.innerWidth - el.offsetWidth - 8))}px`;
    el.style.top = `${top}px`;
  };

  const draw = () => {
    if (!el || !props) return;
    const cfg = setup.current;
    el.replaceChildren();
    const ed = dom();
    if (items.length) {
      const list = document.createElement("div");
      list.id = listId;
      list.setAttribute("role", "listbox");
      list.setAttribute("aria-label", t("editor.mention.listLabel", { platform: cfg?.platformName ?? "" }));
      items.forEach((it, i) => {
        const row = document.createElement("div");
        row.id = optionId(i);
        row.setAttribute("role", "option");
        row.setAttribute("aria-selected", String(i === selected));
        row.className = `mention-item${i === selected ? " is-selected" : ""}`;
        const pic = it.avatarUrl ? document.createElement("img") : document.createElement("span");
        pic.className = "mention-avatar";
        pic.setAttribute("aria-hidden", "true");
        if (pic instanceof HTMLImageElement) {
          pic.src = it.avatarUrl!;
          pic.alt = "";
          pic.referrerPolicy = "no-referrer";
        } else pic.textContent = (it.label.trim()[0] ?? "@").toUpperCase();
        const text = document.createElement("span");
        text.className = "mention-text";
        const name = document.createElement("span");
        name.className = "mention-name";
        name.textContent = it.label;
        text.append(name);
        if (it.handle && it.handle !== `@${it.label}`) {
          const handle = document.createElement("span");
          handle.className = "mention-handle";
          handle.textContent = it.handle;
          text.append(handle);
        }
        row.append(pic, text);
        row.onmousedown = (e) => {
          e.preventDefault();
          pick(i);
        };
        row.onmousemove = () => {
          if (selected !== i) {
            selected = i;
            draw();
          }
        };
        list.append(row);
      });
      el.append(list);
      ed?.setAttribute("aria-controls", listId);
      ed?.setAttribute("aria-activedescendant", optionId(selected));
    } else {
      ed?.removeAttribute("aria-controls");
      ed?.removeAttribute("aria-activedescendant");
    }
    if (status) {
      const p = document.createElement("p");
      p.className = "mention-hint";
      p.setAttribute("role", "status");
      p.textContent = status;
      el.append(p);
    }
    ed?.setAttribute("aria-expanded", String(items.length > 0));
    place();
  };

  const refresh = () => {
    const cfg = setup.current;
    if (!props || !cfg) return;
    const q = props.query.trim().replace(/^@/, "");
    if (!cfg.channelId) {
      items = [];
      status = cfg.hint;
      draw();
      return;
    }
    if (q === searched) return draw();
    searched = q;
    clearTimeout(timer);
    const mine = ++seq;
    if ([...q].length < MIN_QUERY) {
      items = [];
      status = t("editor.mention.typeToSearch", { platform: cfg.platformName });
      draw();
      return;
    }
    status = items.length ? status : t("editor.mention.searching");
    draw();
    const channelId = cfg.channelId;
    timer = setTimeout(() => {
      api
        .searchMentions(channelId, q)
        .then((r) => {
          if (mine !== seq) return;
          items = r.items;
          selected = 0;
          status = r.message ?? (r.items.length ? null : `${t("editor.mention.noneFound", { platform: cfg.platformName, query: q })}${cfg.hint ? ` ${cfg.hint}` : ""}`);
          draw();
        })
        .catch((e: Error) => {
          if (mine !== seq) return;
          items = [];
          status = errorText(e);
          draw();
        });
    }, SEARCH_DEBOUNCE_MS);
  };

  const close = () => {
    clearTimeout(timer);
    seq++;
    const ed = dom();
    ed?.removeAttribute("aria-controls");
    ed?.removeAttribute("aria-activedescendant");
    ed?.setAttribute("aria-expanded", "false");
    if (el) {
      el.remove();
      el = null;
      escapeLayer.close();
    }
  };

  return {
    onStart(p: SuggestionProps<MentionAttrs>) {
      props = p;
      el = document.createElement("div");
      el.className = "mention-popup anim-pop";
      document.body.append(el);
      escapeLayer.open();
      dom()?.setAttribute("aria-autocomplete", "list");
      refresh();
    },
    onUpdate(p: SuggestionProps<MentionAttrs>) {
      props = p;
      refresh();
    },
    onKeyDown({ event }: SuggestionKeyDownProps) {
      if (event.key === "Escape") return true; // the plugin then ends the suggestion
      if (!items.length) return false;
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        selected = (selected + (event.key === "ArrowDown" ? 1 : items.length - 1)) % items.length;
        draw();
        return true;
      }
      if (event.key === "Enter" || event.key === "Tab") {
        pick(selected);
        return true;
      }
      return false;
    },
    onExit() {
      close();
      props = null;
    },
  };
}

// ---------------------------------------------------------------- editor

export function PostEditor({ id, value, onChange, placeholder, limit, minHeight = 160, autoFocus, readOnly, toolbar = false, mentions, onEditor, ...aria }: PostEditorProps) {
  const lastEmitted = useRef(value);
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  // Read by the suggestion when `@` is typed, so it follows the channels chosen.
  const mentionRef = useRef(mentions);
  mentionRef.current = mentions;
  const [mentionExt] = useState(() => mentionExtension(mentionRef));

  const editor = useEditor({
    extensions: [
      Document,
      Paragraph,
      Text,
      Bold,
      Underline,
      Heading.configure({ levels: [1, 2, 3] }),
      BulletList,
      OrderedList,
      ListItem,
      Link.configure({ openOnClick: false, autolink: true, defaultProtocol: "https", HTMLAttributes: { target: null, rel: null } }),
      mentionExt,
      HardBreak,
      UndoRedo,
      Placeholder.configure({ placeholder: placeholder ?? "" }),
      OverLimit,
    ],
    content: toEditorHtml(value),
    editable: !readOnly,
    editorProps: {
      attributes: {
        ...(id ? { id } : {}),
        role: "textbox",
        "aria-multiline": "true",
        // A post reads in its own direction, whatever the interface language.
        dir: "auto",
        ...(aria["aria-label"] ? { "aria-label": aria["aria-label"] } : {}),
        ...(aria["aria-describedby"] ? { "aria-describedby": aria["aria-describedby"] } : {}),
        ...(autoFocus ? { "data-autofocus": "" } : {}),
        class: "post-editor px-3.5 py-3 text-[14px] leading-[1.55] outline-none break-words",
        style: `min-height:${minHeight}px`,
      },
    },
    onUpdate: ({ editor }) => {
      const v = serialise(editor);
      lastEmitted.current = v;
      onChangeRef.current(v);
    },
  });

  // A new value from outside (another tab, a loaded post): load it.
  useEffect(() => {
    if (!editor || value === lastEmitted.current) return;
    lastEmitted.current = value;
    editor.commands.setContent(toEditorHtml(value), { emitUpdate: false });
  }, [editor, value]);

  useEffect(() => {
    editor?.setEditable(!readOnly);
  }, [editor, readOnly]);

  useEffect(() => {
    if (!onEditor) return;
    onEditor(editor);
    return () => onEditor(null);
  }, [editor, onEditor]);

  const target = mentions?.target;
  useEffect(() => {
    if (!editor) return;
    const storage = (editor.storage as unknown as { overLimit: OverLimitStorage }).overLimit;
    storage.limit = limit;
    storage.target = target;
    editor.view.dispatch(editor.state.tr.setMeta(overLimitKey, limit ?? null));
  }, [editor, limit, target?.platform, target?.format]); // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <div className="relative">
      {toolbar && editor && !readOnly && <Toolbar editor={editor} />}
      <EditorContent editor={editor} />
    </div>
  );
}

// ---------------------------------------------------------------- toolbar

function ToolButton({ label, active, onClick, children }: { label: string; active?: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      aria-pressed={active}
      onMouseDown={(e) => e.preventDefault()}
      onClick={onClick}
      className={`inline-flex h-7 w-7 items-center justify-center rounded-[8px] transition-colors ${active ? "bg-hover text-ink" : "text-muted hover:bg-hover hover:text-ink"}`}
    >
      {children}
    </button>
  );
}

function Toolbar({ editor }: { editor: Editor }) {
  const state = useEditorState({
    editor,
    selector: ({ editor: e }) => ({
      bold: e.isActive("bold"),
      underline: e.isActive("underline"),
      heading: e.isActive("heading"),
      bullet: e.isActive("bulletList"),
      ordered: e.isActive("orderedList"),
      link: e.isActive("link"),
    }),
  });
  const [panel, setPanel] = useState<"link" | "emoji" | null>(null);

  return (
    <div className="relative border-b border-line">
      <div role="toolbar" aria-label={t("editor.toolbar")} className="flex items-center gap-0.5 px-1.5 py-1">
        <ToolButton label={t("editor.bold")} active={state.bold} onClick={() => editor.chain().focus().toggleBold().run()}>
          <TextBoldIcon size={15} />
        </ToolButton>
        <ToolButton label={t("editor.underline")} active={state.underline} onClick={() => editor.chain().focus().toggleUnderline().run()}>
          <TextUnderlineIcon size={15} />
        </ToolButton>
        <ToolButton label={t("editor.heading")} active={state.heading} onClick={() => editor.chain().focus().toggleHeading({ level: 2 }).run()}>
          <Heading02Icon size={15} />
        </ToolButton>
        <span className="mx-1 h-4 w-px bg-line" aria-hidden />
        <ToolButton label={t("editor.bulletedList")} active={state.bullet} onClick={() => editor.chain().focus().toggleBulletList().run()}>
          <LeftToRightListBulletIcon size={15} />
        </ToolButton>
        <ToolButton label={t("editor.numberedList")} active={state.ordered} onClick={() => editor.chain().focus().toggleOrderedList().run()}>
          <LeftToRightListNumberIcon size={15} />
        </ToolButton>
        <span className="mx-1 h-4 w-px bg-line" aria-hidden />
        <ToolButton label={t("editor.link")} active={state.link || panel === "link"} onClick={() => setPanel((p) => (p === "link" ? null : "link"))}>
          <Link01Icon size={15} />
        </ToolButton>
        <ToolButton label={t("editor.mention")} onClick={() => editor.chain().focus().insertContent(" @").run()}>
          <AtIcon size={15} />
        </ToolButton>
        <ToolButton label={t("editor.emoji")} active={panel === "emoji"} onClick={() => setPanel((p) => (p === "emoji" ? null : "emoji"))}>
          <SmileIcon size={15} />
        </ToolButton>
      </div>
      {panel === "link" && <LinkPanel editor={editor} onClose={() => setPanel(null)} />}
      {panel === "emoji" && (
        <EmojiPicker
          onPick={(e) => {
            editor.chain().focus().insertContent(e).run();
            setPanel(null);
          }}
          onClose={() => setPanel(null)}
        />
      )}
    </div>
  );
}

/** Registers with the modal so Esc closes this panel first, not the dialog. */
function useEscape(onClose: () => void) {
  const ref = useRef(onClose);
  ref.current = onClose;
  useEffect(() => {
    escapeLayer.open();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        ref.current();
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("keydown", onKey, true);
      escapeLayer.close();
    };
  }, []);
}

function LinkPanel({ editor, onClose }: { editor: Editor; onClose: () => void }) {
  const inputId = useId();
  const [url, setUrl] = useState(() => (editor.getAttributes("link").href as string | undefined) ?? "");
  useEscape(() => {
    onClose();
    editor.commands.focus();
  });

  const apply = () => {
    const href = url.trim();
    if (!href) {
      editor.chain().focus().extendMarkRange("link").unsetLink().run();
    } else {
      const full = /^[a-z]+:/i.test(href) ? href : `https://${href}`;
      const { empty } = editor.state.selection;
      if (empty && !editor.isActive("link")) {
        editor
          .chain()
          .focus()
          .insertContent({ type: "text", text: href, marks: [{ type: "link", attrs: { href: full } }] })
          .run();
      } else {
        editor.chain().focus().extendMarkRange("link").setLink({ href: full }).run();
      }
    }
    onClose();
  };

  return (
    <form
      className="anim-fade flex items-center gap-2 border-t border-line px-3 py-2"
      onSubmit={(e) => {
        e.preventDefault();
        apply();
      }}
    >
      <label htmlFor={inputId} className="shrink-0 text-[12px] text-muted">
        {t("editor.linkAddress")}
      </label>
      <input
        id={inputId}
        autoFocus
        value={url}
        onChange={(e) => setUrl(e.target.value)}
        // i18n-ignore: the start of a web address
        placeholder="https://"
        spellCheck={false}
        className="h-7 min-w-0 flex-1 rounded-[8px] border border-line-strong px-2 text-[13px] outline-none focus:border-ink"
      />
      <Button size="sm" type="submit" variant="primary">
        {t("editor.applyLink")}
      </Button>
      {editor.isActive("link") && (
        <Button size="sm" variant="ghost" onClick={() => {
          editor.chain().focus().extendMarkRange("link").unsetLink().run();
          onClose();
        }}>
          {t("common.remove")}
        </Button>
      )}
    </form>
  );
}

// A small built-in set. No emoji library: the system font draws them.
const EMOJI = [
  "😀", "😂", "🙂", "😉", "😍", "🥳", "😎", "🤔",
  "😅", "🙌", "👏", "👍", "🙏", "💪", "👀", "🤝",
  "❤️", "🔥", "✨", "🎉", "⭐", "✅", "❗", "💡",
  "🚀", "📣", "📅", "📌", "📈", "🎯", "🧵", "👇",
  "☕", "🌱", "🌍", "📸", "🎨", "🛠️", "💬", "🔗",
];

function EmojiPicker({ onPick, onClose }: { onPick: (e: string) => void; onClose: () => void }) {
  useEscape(onClose);
  const first = useRef<HTMLButtonElement>(null);
  useEffect(() => first.current?.focus(), []);
  return (
    <div
      role="dialog"
      aria-label={t("editor.emoji")}
      className="anim-pop absolute top-full start-1.5 z-20 mt-1 w-[284px] rounded-[10px] bg-elevated p-2 shadow-menu"
      onKeyDown={(e) => {
        // Arrow keys move through the grid.
        const keys: Record<string, number> = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: 8, ArrowUp: -8 };
        if (!(e.key in keys)) return;
        const buttons = [...e.currentTarget.querySelectorAll<HTMLButtonElement>("button")];
        const i = buttons.indexOf(document.activeElement as HTMLButtonElement);
        const next = buttons[i + keys[e.key]];
        if (next) {
          e.preventDefault();
          next.focus();
        }
      }}
    >
      <div className="grid grid-cols-8 gap-0.5">
        {EMOJI.map((e, i) => (
          <button
            key={e}
            ref={i === 0 ? first : undefined}
            type="button"
            aria-label={t("editor.insertEmoji", { emoji: e })}
            onMouseDown={(ev) => ev.preventDefault()}
            onClick={() => onPick(e)}
            className="flex h-8 w-8 items-center justify-center rounded-[8px] text-[18px] hover:bg-hover"
          >
            {e}
          </button>
        ))}
      </div>
    </div>
  );
}

