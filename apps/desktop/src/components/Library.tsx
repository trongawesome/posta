// Composer pieces for additions 0.5: tags, repeat, and the library menu
// (templates, signatures, saved sets).

import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Add01Icon, ArrowDown01Icon, Bookmark02Icon, Cancel01Icon, RepeatIcon } from "./icons";
import * as api from "../lib/api";
import { REPEAT_PRESETS, describeRepeat, presetLabel, weekdays, upcomingSlots, weekdayOf } from "../lib/repeat";
import type { Channel, PostSet, Repeat, Signature, Tag, Template } from "../lib/types";
import { Button, escapeLayer } from "./ui";
import { t } from "../i18n";
import { formatDate } from "../i18n/format";

// ---------------------------------------------------------------- tags

/** Tag chips with an input that suggests saved tags. Enter or comma adds one. */
export function TagsField({ value, onChange, disabled }: { value: string[]; onChange: (v: string[]) => void; disabled?: boolean }) {
  const id = useId();
  const [draft, setDraft] = useState("");
  const [known, setKnown] = useState<Tag[]>([]);
  useEffect(() => {
    api
      .listTags()
      .then(setKnown)
      .catch(() => {});
  }, []);
  const color = (name: string) => known.find((t) => t.name.toLowerCase() === name.toLowerCase())?.color ?? "#a1a1aa";
  const add = (raw: string) => {
    const names = raw
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    let next = value;
    for (const n of names) {
      const saved = known.find((t) => t.name.toLowerCase() === n.toLowerCase())?.name ?? n;
      if (!next.some((x) => x.toLowerCase() === saved.toLowerCase())) next = [...next, saved];
    }
    if (next !== value) onChange(next);
    setDraft("");
  };
  return (
    <div className="flex flex-wrap items-center gap-1.5">
      <label htmlFor={id} className="me-1 text-[12px] font-medium text-muted">
        {t("library.tags")}
      </label>
      {value.map((tag) => (
        <span key={tag} className="flex h-6 items-center gap-1.5 rounded-full border border-line bg-surface pe-1 ps-2 text-[12px]">
          <span className="h-1.5 w-1.5 rounded-full" style={{ background: color(tag) }} aria-hidden />
          {tag}
          {!disabled && (
            <button type="button" aria-label={t("library.removeTag", { tag })} onClick={() => onChange(value.filter((x) => x !== tag))} className="rounded-full p-0.5 text-muted hover:bg-hover hover:text-ink">
              <Cancel01Icon size={11} aria-hidden />
            </button>
          )}
        </span>
      ))}
      {!disabled && (
        <>
          <input
            id={id}
            list={`${id}-known`}
            value={draft}
            onChange={(e) => {
              const v = e.target.value;
              if (v.includes(",")) add(v);
              else setDraft(v);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && draft.trim()) {
                e.preventDefault();
                add(draft);
              } else if (e.key === "Backspace" && !draft && value.length) {
                onChange(value.slice(0, -1));
              }
            }}
            onBlur={() => draft.trim() && add(draft)}
            placeholder={value.length ? t("library.addAnotherTag") : t("library.addTag")}
            className="h-6 min-w-[110px] flex-1 bg-transparent text-[12px] outline-none placeholder:text-faint"
          />
          <datalist id={`${id}-known`}>
            {known
              .filter((t) => !value.some((v) => v.toLowerCase() === t.name.toLowerCase()))
              .map((t) => (
                <option key={t.id} value={t.name} />
              ))}
          </datalist>
        </>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- repeat

/** "Doesn't repeat" or a rule. Shown next to the time when scheduling a new post. */
export function RepeatPicker({ value, onChange, first }: { value: Repeat | null; onChange: (r: Repeat | null) => void; first: Date }) {
  const id = useId();
  const presetIndex = value ? REPEAT_PRESETS.findIndex((p) => JSON.stringify(p.repeat) === JSON.stringify(value)) : -1;
  const selectValue = !value ? "none" : value.kind === "weekly" ? "weekly" : presetIndex >= 0 ? String(presetIndex) : "none";
  return (
    <div className="flex items-center gap-1.5">
      <label htmlFor={id} className="sr-only">
        {t("library.repeat")}
      </label>
      <RepeatIcon size={14} className={value ? "text-ink" : "text-faint"} aria-hidden />
      <select
        id={id}
        value={selectValue}
        onChange={(e) => {
          const v = e.target.value;
          if (v === "none") onChange(null);
          else if (v === "weekly") onChange({ kind: "weekly", weekdays: [weekdayOf(first)] });
          else onChange(REPEAT_PRESETS[Number(v)].repeat);
        }}
        className="h-8 rounded-[8px] border border-line-strong bg-surface px-1.5 text-[13px] outline-none focus:border-ink"
      >
        <option value="none">{t("library.doesntRepeat")}</option>
        {REPEAT_PRESETS.map((p, i) => (
          <option key={p.key} value={String(i)}>
            {presetLabel(p.repeat)}
          </option>
        ))}
        <option value="weekly">{t("library.onWeekdays")}</option>
      </select>
    </div>
  );
}

/** Day toggles for a weekly rule, and the next times. Shown under the editor while a rule is picked. */
export function RepeatDetails({ value, onChange, first }: { value: Repeat; onChange: (r: Repeat) => void; first: Date }) {
  const next = upcomingSlots(value, first, new Date(first.getTime() - 1), 4);
  return (
    <div className="flex flex-col gap-2 rounded-[8px] border border-line px-3.5 py-3" role="group" aria-label={t("library.repeat")}>
      <div className="flex items-center gap-2">
        <RepeatIcon size={14} aria-hidden />
        <span className="font-medium">{describeRepeat(value)}</span>
        <span className="text-muted">{t("library.atTime", { time: formatDate(first, "HH:mm") })}</span>
      </div>
      {value.kind === "weekly" && (
        <div className="flex gap-1" role="group" aria-label={t("library.daysOfWeek")}>
          {weekdays("short").map((d, i) => {
            const on = value.weekdays.includes(i);
            return (
              <button
                key={d}
                type="button"
                aria-pressed={on}
                aria-label={weekdays()[i]}
                onClick={() => onChange({ kind: "weekly", weekdays: on ? value.weekdays.filter((x) => x !== i) : [...value.weekdays, i].sort() })}
                className={`h-7 w-10 rounded-[8px] border text-[12px] ${on ? "border-accent bg-accent text-on-accent" : "border-line-strong bg-surface hover:bg-hover"}`}
              >
                {d}
              </button>
            );
          })}
        </div>
      )}
      {next.length > 0 ? (
        <p className="text-[12px] text-muted">
          {t("library.repeatNext", { dates: next.map((d) => formatDate(d, "EEE d MMM")).join(t("repeat.weekdaySeparator")) })}
        </p>
      ) : (
        <p className="text-[12px] text-st-failed">{t("repeat.problem.noWeekday")}</p>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- library menu

export function useMenu() {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    // Inside a dialog, Esc closes the menu first and leaves the dialog open.
    escapeLayer.open();
    const onDown = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey, true);
    return () => {
      escapeLayer.close();
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [open]);
  return { open, setOpen, ref };
}

/**
 * Which side a dropdown opens toward. It starts at the button's start edge;
 * when that would run past the box that clips it (a scrolling pane, a dialog,
 * the window), it lines up with the button's end edge instead.
 */
export function useMenuSide(open: boolean) {
  const panel = useRef<HTMLDivElement>(null);
  const [atEnd, setAtEnd] = useState(false);
  useLayoutEffect(() => {
    if (!open) return setAtEnd(false);
    const el = panel.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    let left = 0;
    let right = window.innerWidth;
    for (let p = el.parentElement; p; p = p.parentElement) {
      const s = getComputedStyle(p);
      if (s.overflowX !== "visible" || s.overflowY !== "visible") {
        const b = p.getBoundingClientRect();
        left = Math.max(left, b.left);
        right = Math.min(right, b.right);
      }
    }
    const rtl = getComputedStyle(el).direction === "rtl";
    setAtEnd(rtl ? r.left < left : r.right > right);
  }, [open]);
  return { panel, side: atEnd ? "end-0" : "start-0" };
}

export function MenuButton({
  icon,
  label,
  children,
  disabled,
  onOpen,
  active,
}: {
  icon: ReactNode;
  label: string;
  children: (close: () => void) => ReactNode;
  disabled?: boolean;
  /** Called each time the menu opens, to load what it lists. */
  onOpen?: () => void;
  /** Shows the button as pressed (its panel is open). */
  active?: boolean;
}) {
  const { open, setOpen, ref } = useMenu();
  const { panel, side } = useMenuSide(open);
  return (
    <div ref={ref} className="relative">
      <Button
        size="sm"
        variant="ghost"
        onClick={() => {
          if (!open) onOpen?.();
          setOpen((o) => !o);
        }}
        aria-haspopup="menu"
        aria-expanded={open}
        disabled={disabled}
        className={open || active ? "bg-hover" : ""}
      >
        {icon}
        {label}
        <ArrowDown01Icon size={12} className={`text-muted transition-transform duration-150 ${open ? "rotate-180" : ""}`} aria-hidden />
      </Button>
      {open && (
        <div ref={panel} role="menu" aria-label={label} className={`anim-pop absolute ${side} z-30 mt-1 max-h-96 w-72 overflow-y-auto rounded-[10px] bg-elevated p-1 shadow-menu`}>
          {children(() => setOpen(false))}
        </div>
      )}
    </div>
  );
}

export function MenuItem({ title, detail, onClick, icon }: { title: string; detail?: string; onClick: () => void; icon?: ReactNode }) {
  return (
    <button type="button" role="menuitem" onClick={onClick} className="flex w-full items-start gap-2 rounded-[6px] px-2 py-1.5 text-start hover:bg-hover focus:bg-hover focus:outline-none">
      {icon && <span className="mt-[3px] shrink-0 text-muted">{icon}</span>}
      <span className="flex min-w-0 flex-col items-start">
        <span className="font-medium">{title}</span>
        {detail && <span className="line-clamp-1 text-[12px] text-muted">{detail}</span>}
      </span>
    </button>
  );
}

const Empty = ({ children }: { children: ReactNode }) => <p className="px-2 pb-2 text-[12px] text-muted">{children}</p>;
const MenuHeading = ({ children }: { children: ReactNode }) => <p className="px-2 pt-2 pb-1 text-[12px] font-medium text-muted">{children}</p>;

/**
 * One Insert menu for templates, signatures and saved sets, in the editor's
 * toolbar. Inserting a template or signature adds to the text; loading a set
 * replaces the post. The lists are read again each time the menu opens.
 */
export function LibraryInsert({
  channels,
  onInsert,
  onLoadSet,
}: {
  channels: Channel[];
  onInsert: (text: string, where: "replace-empty" | "end") => void;
  onLoadSet: (set: PostSet) => void;
}) {
  const [templates, setTemplates] = useState<Template[] | null>(null);
  const [signatures, setSignatures] = useState<Signature[] | null>(null);
  const [sets, setSets] = useState<PostSet[] | null>(null);
  const load = () => {
    api.listTemplates().then(setTemplates).catch(() => setTemplates([]));
    api.listSignatures().then(setSignatures).catch(() => setSignatures([]));
    api.listSets().then(setSets).catch(() => setSets([]));
  };
  const channelName = (id?: string | null) => (id ? (channels.find((c) => c.id === id)?.name ?? t("library.removedChannel")) : t("library.everyChannel"));
  return (
    <MenuButton icon={<Add01Icon size={13} aria-hidden />} label={t("library.insert")} onOpen={load}>
      {(close) => (
        <>
          <MenuHeading>{t("library.templates")}</MenuHeading>
          {templates && !templates.length && <Empty>{t("library.noTemplates")}</Empty>}
          {templates?.map((tpl) => (
            <MenuItem
              key={tpl.id}
              title={tpl.name}
              detail={tpl.content}
              onClick={() => {
                onInsert(tpl.content, "replace-empty");
                close();
              }}
            />
          ))}
          <MenuHeading>{t("library.signatures")}</MenuHeading>
          {signatures && !signatures.length && <Empty>{t("library.noSignatures")}</Empty>}
          {signatures?.map((s) => (
            <MenuItem
              key={s.id}
              title={s.autoAdd ? t("library.signatureAuto", { name: s.name }) : s.name}
              detail={t("library.signatureFor", { channel: channelName(s.channelId), content: s.content })}
              onClick={() => {
                onInsert(s.content, "end");
                close();
              }}
            />
          ))}
          <MenuHeading>{t("library.sets")}</MenuHeading>
          {sets && !sets.length && <Empty>{t("library.noSets")}</Empty>}
          {sets?.map((s) => (
            <MenuItem
              key={s.id}
              title={s.name}
              detail={`${t("library.setChannels", { count: s.post.channelIds.length })}${s.post.content ? ` · ${s.post.content}` : ""}`}
              onClick={() => {
                onLoadSet(s);
                close();
              }}
            />
          ))}
        </>
      )}
    </MenuButton>
  );
}

/** "Save as set", with the set's name asked for in place. */
export function SaveAsSet({ onSaveSet, canSave }: { onSaveSet: (name: string) => Promise<void>; canSave: boolean }) {
  const [naming, setNaming] = useState(false);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const save = async () => {
    if (!name.trim()) return;
    setBusy(true);
    try {
      await onSaveSet(name.trim());
      setNaming(false);
      setName("");
    } finally {
      setBusy(false);
    }
  };
  return naming ? (
    <form
      className="flex items-center gap-1"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <input
        autoFocus
        value={name}
        onChange={(e) => setName(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            setNaming(false);
          }
        }}
        aria-label={t("library.setName")}
        placeholder={t("library.setName")}
        className="h-7 w-44 rounded-[8px] border border-line-strong bg-surface px-2 text-[12px] outline-none focus:border-ink"
      />
      <Button size="sm" type="submit" busy={busy} disabled={!name.trim()}>
        {t("library.saveSet")}
      </Button>
      <Button size="sm" variant="ghost" type="button" onClick={() => setNaming(false)}>
        {t("common.cancel")}
      </Button>
    </form>
  ) : (
    <Button size="sm" variant="ghost" onClick={() => setNaming(true)} disabled={!canSave} title={canSave ? t("library.saveAsSetTitle") : t("library.chooseChannelsFirst")}>
      <Bookmark02Icon size={13} aria-hidden />
      {t("library.saveAsSet")}
    </Button>
  );
}

/** The signature added on its own to a new post: the one for its only channel, or else the one for every channel. */
export function autoSignature(signatures: Signature[], channelIds: string[]): Signature | null {
  const auto = signatures.filter((s) => s.autoAdd);
  if (channelIds.length === 1) {
    const own = auto.find((s) => s.channelId === channelIds[0]);
    if (own) return own;
  }
  return auto.find((s) => !s.channelId) ?? null;
}
