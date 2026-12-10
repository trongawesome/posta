// Composer pieces for additions 0.5: tags, repeat, and the library menu
// (templates, signatures, saved sets).

import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { format } from "date-fns";
import { BookmarkPlus, ChevronDown, FileText, Layers, PenLine, Repeat2, X } from "lucide-react";
import * as api from "../lib/api";
import { REPEAT_PRESETS, WEEKDAYS, WEEKDAYS_SHORT, describeRepeat, upcomingSlots, weekdayOf } from "../lib/repeat";
import type { Channel, PostSet, Repeat, Signature, Tag, Template } from "../lib/types";
import { Button } from "./ui";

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
      <label htmlFor={id} className="mr-1 text-[12px] font-medium text-muted">
        Tags
      </label>
      {value.map((t) => (
        <span key={t} className="flex h-6 items-center gap-1.5 rounded-full border border-line bg-surface pr-1 pl-2 text-[12px]">
          <span className="h-1.5 w-1.5 rounded-full" style={{ background: color(t) }} aria-hidden />
          {t}
          {!disabled && (
            <button type="button" aria-label={`Remove tag ${t}`} onClick={() => onChange(value.filter((x) => x !== t))} className="rounded-full p-0.5 text-muted hover:bg-hover hover:text-ink">
              <X size={11} aria-hidden />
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
            placeholder={value.length ? "Add another" : "Add a tag"}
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
        Repeat
      </label>
      <Repeat2 size={14} className={value ? "text-ink" : "text-faint"} aria-hidden />
      <select
        id={id}
        value={selectValue}
        onChange={(e) => {
          const v = e.target.value;
          if (v === "none") onChange(null);
          else if (v === "weekly") onChange({ kind: "weekly", weekdays: [weekdayOf(first)] });
          else onChange(REPEAT_PRESETS[Number(v)].repeat);
        }}
        className="h-8 rounded-[6px] border border-line-strong bg-surface px-1.5 text-[13px] outline-none focus:border-ink"
      >
        <option value="none">Doesn’t repeat</option>
        {REPEAT_PRESETS.map((p, i) => (
          <option key={p.label} value={String(i)}>
            {p.label}
          </option>
        ))}
        <option value="weekly">On days of the week…</option>
      </select>
    </div>
  );
}

/** Day toggles for a weekly rule, and the next times. Shown under the editor while a rule is picked. */
export function RepeatDetails({ value, onChange, first }: { value: Repeat; onChange: (r: Repeat) => void; first: Date }) {
  const next = upcomingSlots(value, first, new Date(first.getTime() - 1), 4);
  return (
    <div className="flex flex-col gap-2 rounded-[8px] border border-line px-3.5 py-3" role="group" aria-label="Repeat">
      <div className="flex items-center gap-2">
        <Repeat2 size={14} aria-hidden />
        <span className="font-medium">{describeRepeat(value)}</span>
        <span className="text-muted">at {format(first, "HH:mm")}</span>
      </div>
      {value.kind === "weekly" && (
        <div className="flex gap-1" role="group" aria-label="Days of the week">
          {WEEKDAYS_SHORT.map((d, i) => {
            const on = value.weekdays.includes(i);
            return (
              <button
                key={d}
                type="button"
                aria-pressed={on}
                aria-label={WEEKDAYS[i]}
                onClick={() => onChange({ kind: "weekly", weekdays: on ? value.weekdays.filter((x) => x !== i) : [...value.weekdays, i].sort() })}
                className={`h-7 w-10 rounded-[6px] border text-[12px] ${on ? "border-ink bg-ink text-on-ink" : "border-line-strong bg-surface hover:bg-hover"}`}
              >
                {d}
              </button>
            );
          })}
        </div>
      )}
      {next.length > 0 ? (
        <p className="text-[12px] text-muted">
          Next: {next.map((d) => format(d, "EEE d MMM")).join(", ")}. Posta makes each post when its time comes; if this computer is off then, the post waits for you.
        </p>
      ) : (
        <p className="text-[12px] text-st-failed">Pick at least one day of the week.</p>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- library menu

function useMenu() {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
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
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [open]);
  return { open, setOpen, ref };
}

function MenuButton({ icon, label, children, disabled }: { icon: ReactNode; label: string; children: (close: () => void) => ReactNode; disabled?: boolean }) {
  const { open, setOpen, ref } = useMenu();
  return (
    <div ref={ref} className="relative">
      <Button size="sm" variant="ghost" onClick={() => setOpen((o) => !o)} aria-haspopup="menu" aria-expanded={open} disabled={disabled}>
        {icon}
        {label}
        <ChevronDown size={12} className="text-muted" aria-hidden />
      </Button>
      {open && (
        <div role="menu" aria-label={label} className="anim-pop absolute left-0 z-30 mt-1 max-h-72 w-72 overflow-y-auto rounded-[8px] border border-line bg-surface p-1 shadow-[0_12px_32px_-8px_rgba(0,0,0,0.18)]">
          {children(() => setOpen(false))}
        </div>
      )}
    </div>
  );
}

function MenuItem({ title, detail, onClick }: { title: string; detail?: string; onClick: () => void }) {
  return (
    <button type="button" role="menuitem" onClick={onClick} className="flex w-full flex-col items-start rounded-[5px] px-2 py-1.5 text-left hover:bg-hover focus:bg-hover focus:outline-none">
      <span className="font-medium">{title}</span>
      {detail && <span className="line-clamp-1 text-[12px] text-muted">{detail}</span>}
    </button>
  );
}

const Empty = ({ children }: { children: ReactNode }) => <p className="px-2 py-2 text-[12px] text-muted">{children}</p>;

/**
 * Templates, signatures and saved sets, above the editor. Inserting a
 * template or signature adds to the text; loading a set replaces the post.
 */
export function LibraryBar({
  channels,
  onInsert,
  onLoadSet,
  onSaveSet,
  canSave,
}: {
  channels: Channel[];
  onInsert: (text: string, where: "replace-empty" | "end") => void;
  onLoadSet: (set: PostSet) => void;
  onSaveSet: (name: string) => Promise<void>;
  canSave: boolean;
}) {
  const [templates, setTemplates] = useState<Template[] | null>(null);
  const [signatures, setSignatures] = useState<Signature[] | null>(null);
  const [sets, setSets] = useState<PostSet[] | null>(null);
  const [naming, setNaming] = useState(false);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    api.listTemplates().then(setTemplates).catch(() => setTemplates([]));
    api.listSignatures().then(setSignatures).catch(() => setSignatures([]));
    api.listSets().then(setSets).catch(() => setSets([]));
  }, []);
  const channelName = (id?: string | null) => (id ? (channels.find((c) => c.id === id)?.name ?? "a removed channel") : "every channel");
  const save = async () => {
    if (!name.trim()) return;
    setBusy(true);
    try {
      await onSaveSet(name.trim());
      setNaming(false);
      setName("");
      setSets(await api.listSets());
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="-mb-2 flex flex-wrap items-center gap-1">
      <MenuButton icon={<FileText size={13} aria-hidden />} label="Templates">
        {(close) =>
          !templates?.length ? (
            <Empty>No templates yet. Add them in Settings → Library.</Empty>
          ) : (
            templates.map((t) => (
              <MenuItem
                key={t.id}
                title={t.name}
                detail={t.content}
                onClick={() => {
                  onInsert(t.content, "replace-empty");
                  close();
                }}
              />
            ))
          )
        }
      </MenuButton>
      <MenuButton icon={<PenLine size={13} aria-hidden />} label="Signatures">
        {(close) =>
          !signatures?.length ? (
            <Empty>No signatures yet. Add them in Settings → Library.</Empty>
          ) : (
            signatures.map((s) => (
              <MenuItem
                key={s.id}
                title={`${s.name}${s.autoAdd ? " · added on its own" : ""}`}
                detail={`For ${channelName(s.channelId)}: ${s.content}`}
                onClick={() => {
                  onInsert(s.content, "end");
                  close();
                }}
              />
            ))
          )
        }
      </MenuButton>
      <MenuButton icon={<Layers size={13} aria-hidden />} label="Sets">
        {(close) =>
          !sets?.length ? (
            <Empty>No sets yet. A set keeps channels, text, settings and tags to start a post from.</Empty>
          ) : (
            sets.map((s) => (
              <MenuItem
                key={s.id}
                title={s.name}
                detail={`${s.post.channelIds.length} channel${s.post.channelIds.length === 1 ? "" : "s"}${s.post.content ? ` · ${s.post.content}` : ""}`}
                onClick={() => {
                  onLoadSet(s);
                  close();
                }}
              />
            ))
          )
        }
      </MenuButton>
      <span className="flex-1" />
      {naming ? (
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
            aria-label="Name of the set"
            placeholder="Name of the set"
            className="h-7 w-44 rounded-[6px] border border-line-strong bg-surface px-2 text-[12px] outline-none focus:border-ink"
          />
          <Button size="sm" type="submit" busy={busy} disabled={!name.trim()}>
            Save set
          </Button>
          <Button size="sm" variant="ghost" type="button" onClick={() => setNaming(false)}>
            Cancel
          </Button>
        </form>
      ) : (
        <Button size="sm" variant="ghost" onClick={() => setNaming(true)} disabled={!canSave} title={canSave ? "Save channels, text, settings and tags as a set" : "Choose channels first"}>
          <BookmarkPlus size={13} aria-hidden />
          Save as set
        </Button>
      )}
    </div>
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
