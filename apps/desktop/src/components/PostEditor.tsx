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
import { AtSign, Bold as BoldIcon, Heading2, Link2, List, ListOrdered, Smile, Underline as UnderlineIcon } from "lucide-react";
import { toEditorHtml } from "../lib/text";
import { Button, escapeLayer } from "./ui";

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
  "aria-label"?: string;
  "aria-describedby"?: string;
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
function overLimitStart(doc: PMNode, limit: number): number | null {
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
        const len = child.type.name === "mention" ? [...`@${child.attrs.label ?? child.attrs.id ?? ""}`].length : 1;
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
}

const overLimitKey = new PluginKey("overLimit");

const OverLimit = Extension.create<object, OverLimitStorage>({
  name: "overLimit",
  addStorage() {
    return { limit: undefined };
  },
  addProseMirrorPlugins() {
    const storage = this.storage;
    return [
      new Plugin({
        key: overLimitKey,
        props: {
          decorations(state) {
            if (storage.limit === undefined) return null;
            const start = overLimitStart(state.doc, storage.limit);
            if (start === null || start >= state.doc.content.size) return null;
            return DecorationSet.create(state.doc, [Decoration.inline(start, state.doc.content.size, { class: "over-limit" })]);
          },
        },
      }),
    ];
  },
});

// ---------------------------------------------------------------- mention (placeholder)

// Postiz writes mentions as <span data-mention-id="…" data-mention-label="…">@name</span>.
// Account search needs each platform's API, so for now the suggestion offers
// exactly what was typed.
const PostaMention = Mention.extend({
  parseHTML() {
    return [
      {
        tag: "span[data-mention-id]",
        getAttrs: (el: HTMLElement) => ({
          id: el.getAttribute("data-mention-id"),
          label: el.getAttribute("data-mention-label") ?? (el.textContent ?? "").replace(/^@/, ""),
        }),
      },
    ];
  },
  renderHTML({ node }) {
    const label = node.attrs.label ?? node.attrs.id;
    return ["span", mergeAttributes({ class: "mention", "data-mention-id": node.attrs.id, "data-mention-label": label }), `@${label}`];
  },
  renderText({ node }) {
    return `@${node.attrs.label ?? node.attrs.id}`;
  },
}).configure({
  suggestion: {
    char: "@",
    items: ({ query }: { query: string }) => (query.trim() ? [query.trim()] : []),
    render: mentionPopup,
  },
});

function mentionPopup() {
  let el: HTMLDivElement | null = null;
  let props: SuggestionProps<string> | null = null;
  let registered = false;

  const draw = () => {
    if (!el || !props) return;
    const rect = props.clientRect?.();
    if (rect) {
      el.style.left = `${rect.left}px`;
      el.style.top = `${rect.bottom + 6}px`;
    }
    const q = props.query.trim();
    el.replaceChildren();
    const row = document.createElement("div");
    if (q) {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "mention-item";
      b.textContent = `Mention @${q}`;
      b.onmousedown = (e) => {
        e.preventDefault();
        props?.command({ id: q, label: q });
      };
      row.append(b);
    }
    const hint = document.createElement("p");
    hint.className = "mention-hint";
    hint.textContent = q ? "Press Enter to add. Account search comes later." : "Type a name after @";
    el.append(row, hint);
  };

  return {
    onStart(p: SuggestionProps<string>) {
      props = p;
      el = document.createElement("div");
      el.className = "mention-popup";
      el.setAttribute("role", "listbox");
      el.setAttribute("aria-label", "Mention");
      document.body.append(el);
      escapeLayer.open();
      registered = true;
      draw();
    },
    onUpdate(p: SuggestionProps<string>) {
      props = p;
      draw();
    },
    onKeyDown({ event }: SuggestionKeyDownProps) {
      if (event.key === "Escape") {
        el?.remove();
        el = null;
        return true;
      }
      if (event.key === "Enter" && props?.query.trim()) {
        props.command({ id: props.query.trim(), label: props.query.trim() });
        return true;
      }
      return false;
    },
    onExit() {
      el?.remove();
      el = null;
      props = null;
      if (registered) escapeLayer.close();
      registered = false;
    },
  };
}

// ---------------------------------------------------------------- editor

export function PostEditor({ id, value, onChange, placeholder, limit, minHeight = 160, autoFocus, readOnly, toolbar = false, ...aria }: PostEditorProps) {
  const lastEmitted = useRef(value);
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;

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
      PostaMention,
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
    if (!editor) return;
    (editor.storage as unknown as { overLimit: OverLimitStorage }).overLimit.limit = limit;
    editor.view.dispatch(editor.state.tr.setMeta(overLimitKey, limit ?? null));
  }, [editor, limit]);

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
      className={`inline-flex h-7 w-7 items-center justify-center rounded-[6px] transition-colors ${active ? "bg-hover text-ink" : "text-muted hover:bg-hover hover:text-ink"}`}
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
      <div role="toolbar" aria-label="Formatting" className="flex items-center gap-0.5 px-1.5 py-1">
        <ToolButton label="Bold" active={state.bold} onClick={() => editor.chain().focus().toggleBold().run()}>
          <BoldIcon size={15} />
        </ToolButton>
        <ToolButton label="Underline" active={state.underline} onClick={() => editor.chain().focus().toggleUnderline().run()}>
          <UnderlineIcon size={15} />
        </ToolButton>
        <ToolButton label="Heading" active={state.heading} onClick={() => editor.chain().focus().toggleHeading({ level: 2 }).run()}>
          <Heading2 size={15} />
        </ToolButton>
        <span className="mx-1 h-4 w-px bg-line" aria-hidden />
        <ToolButton label="Bulleted list" active={state.bullet} onClick={() => editor.chain().focus().toggleBulletList().run()}>
          <List size={15} />
        </ToolButton>
        <ToolButton label="Numbered list" active={state.ordered} onClick={() => editor.chain().focus().toggleOrderedList().run()}>
          <ListOrdered size={15} />
        </ToolButton>
        <span className="mx-1 h-4 w-px bg-line" aria-hidden />
        <ToolButton label="Link" active={state.link || panel === "link"} onClick={() => setPanel((p) => (p === "link" ? null : "link"))}>
          <Link2 size={15} />
        </ToolButton>
        <ToolButton label="Mention" onClick={() => editor.chain().focus().insertContent(" @").run()}>
          <AtSign size={15} />
        </ToolButton>
        <ToolButton label="Emoji" active={panel === "emoji"} onClick={() => setPanel((p) => (p === "emoji" ? null : "emoji"))}>
          <Smile size={15} />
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
        Link address
      </label>
      <input
        id={inputId}
        autoFocus
        value={url}
        onChange={(e) => setUrl(e.target.value)}
        placeholder="https://"
        spellCheck={false}
        className="h-7 min-w-0 flex-1 rounded-[6px] border border-line-strong px-2 text-[13px] outline-none focus:border-ink"
      />
      <Button size="sm" type="submit" variant="primary">
        Apply
      </Button>
      {editor.isActive("link") && (
        <Button size="sm" variant="ghost" onClick={() => {
          editor.chain().focus().extendMarkRange("link").unsetLink().run();
          onClose();
        }}>
          Remove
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
      aria-label="Emoji"
      className="anim-pop absolute top-full left-1.5 z-20 mt-1 w-[284px] rounded-[8px] border border-line bg-white p-2 shadow-[0_12px_32px_-8px_rgba(0,0,0,0.18)]"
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
            aria-label={`Insert ${e}`}
            onMouseDown={(ev) => ev.preventDefault()}
            onClick={() => onPick(e)}
            className="flex h-8 w-8 items-center justify-center rounded-[6px] text-[18px] hover:bg-hover"
          >
            {e}
          </button>
        ))}
      </div>
    </div>
  );
}

