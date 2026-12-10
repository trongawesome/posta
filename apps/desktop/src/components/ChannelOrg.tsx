import { currentZone, zoned } from "../lib/zone";
// Organizing channels (posta-core 0.5), ported from Postiz's channel menu
// (apps/frontend/src/components/launches/menu/menu.tsx): rename and picture,
// time slots (launches/time.table.tsx), customer groups
// (launches/customer.modal.tsx, launches/select.customer.tsx), and "next free
// slot" (GET /posts/find-slot).

import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { format } from "date-fns";
import { Check, ChevronDown, Clock, Ellipsis, Plus, Trash2, Users } from "lucide-react";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import type { Channel } from "../lib/types";
import { DEFAULT_TIME_SLOTS } from "../lib/mock";
import { Avatar, Button, IconButton, Modal, ModalHeader, TextField, useToast } from "./ui";
import { ChannelPlugsDialog, hasLikeRules, usePlugSupport } from "./ChannelPlugs";

/** Closes a popover on an outside click or Esc. */
function useDismiss(open: boolean, close: () => void) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && close();
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && close();
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open, close]);
  return ref;
}

const MENU = "anim-pop absolute right-0 z-30 mt-1 min-w-52 rounded-[8px] border border-line bg-surface p-1 shadow-[0_12px_32px_-8px_rgba(0,0,0,0.18)]";
const ITEM = "flex min-h-8 py-1.5 w-full items-center gap-2 rounded-[5px] px-2 text-left hover:bg-hover focus:bg-hover focus:outline-none";

// ---------------------------------------------------------------- channel menu

type Dialog = "rename" | "slots" | "group" | "plugs" | null;

/** The "…" menu of a channel row: rename, picture, time slots, group. */
export function ChannelMenu({ channel }: { channel: Channel }) {
  const { reloadChannels } = useStore();
  const toast = useToast();
  const [open, setOpen] = useState(false);
  const [dialog, setDialog] = useState<Dialog>(null);
  const [error, setError] = useState<string | null>(null);
  const ref = useDismiss(open, () => setOpen(false));
  const plugSupport = usePlugSupport();

  const run = async (what: () => Promise<unknown>, done: string) => {
    setOpen(false);
    setError(null);
    try {
      const r = await what();
      if (r === null) return; // cancelled
      toast(done);
      await reloadChannels();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const items: { label: string; hint?: string; onSelect: () => void }[] = [
    { label: "Rename", onSelect: () => (setOpen(false), setDialog("rename")) },
    ...(channel.customName ? [{ label: "Reset name", hint: channel.platformName, onSelect: () => run(() => api.setChannelName(channel.id, null), "Name reset") }] : []),
    { label: "Change picture", onSelect: () => run(() => api.pickChannelPicture(channel.id), "Picture changed") },
    ...(channel.customPicture ? [{ label: "Reset picture", onSelect: () => run(() => api.resetChannelPicture(channel.id), "Picture reset") }] : []),
    { label: "Edit time slots", onSelect: () => (setOpen(false), setDialog("slots")) },
    { label: channel.customerId ? "Move to another group" : "Add to a group", onSelect: () => (setOpen(false), setDialog("group")) },
    ...(hasLikeRules(plugSupport, channel.provider) ? [{ label: "Repost or reply after likes", onSelect: () => (setOpen(false), setDialog("plugs")) }] : []),
  ];

  return (
    <div ref={ref} className="relative">
      <IconButton label={`More for ${channel.name}`} aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        <Ellipsis size={16} />
      </IconButton>
      {open && (
        <div role="menu" aria-label={`${channel.name} options`} className={MENU}>
          {items.map((it, i) => (
            <button key={it.label} type="button" role="menuitem" autoFocus={i === 0} onClick={it.onSelect} className={ITEM}>
              <span className="flex-1">{it.label}</span>
              {it.hint && <span className="max-w-32 truncate text-[12px] text-muted">{it.hint}</span>}
            </button>
          ))}
        </div>
      )}
      {error && (
        <p role="alert" className="absolute right-0 mt-1 w-64 rounded-[6px] border border-danger-line bg-danger-bg px-2.5 py-1.5 text-[12px] text-danger-ink">
          {error}
        </p>
      )}
      {dialog === "rename" && <RenameDialog channel={channel} onClose={() => setDialog(null)} />}
      {dialog === "slots" && <TimeSlotsDialog channel={channel} onClose={() => setDialog(null)} />}
      {dialog === "group" && <GroupDialog channel={channel} onClose={() => setDialog(null)} />}
      {dialog === "plugs" && <ChannelPlugsDialog channel={channel} onClose={() => setDialog(null)} />}
    </div>
  );
}

function DialogFooter({ children }: { children: ReactNode }) {
  return <div className="flex items-center justify-end gap-2 border-t border-line px-4 py-3">{children}</div>;
}

/** Postiz "Rename channel": a name shown only in Posta. */
function RenameDialog({ channel, onClose }: { channel: Channel; onClose: () => void }) {
  const { reloadChannels, provider } = useStore();
  const toast = useToast();
  const platform = provider(channel.provider)?.name ?? "the platform";
  const [name, setName] = useState(channel.name);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const trimmed = name.trim();
      await api.setChannelName(channel.id, trimmed === channel.platformName ? null : trimmed);
      toast(trimmed && trimmed !== channel.platformName ? "Channel renamed" : "Name reset");
      await reloadChannels();
      onClose();
    } catch (e) {
      setError((e as Error).message);
      setBusy(false);
    }
  };

  return (
    <Modal label="Rename channel" onClose={onClose} className="w-[420px]">
      <ModalHeader title="Rename channel" onClose={onClose} />
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <div className="flex flex-col gap-3 px-4 py-4">
          <TextField
            label="Name in Posta"
            value={name}
            onChange={setName}
            autoFocus
            invalid={!!error}
            hint={`Only Posta shows this name. On ${platform} it stays “${channel.platformName}”. Leave it empty to use that name again.`}
          />
          {error && <p className="text-[12px] text-st-failed">{error}</p>}
        </div>
        <DialogFooter>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" busy={busy}>
            Save
          </Button>
        </DialogFooter>
      </form>
    </Modal>
  );
}

const HOURS = Array.from({ length: 24 }, (_, i) => i);
const MINUTES = Array.from({ length: 12 }, (_, i) => i * 5);
const SELECT = "h-9 rounded-[8px] border border-line-strong bg-surface px-2 text-[13px] tabular-nums outline-none focus:border-ink";

/** Postiz "Edit Time Slots" (time.table.tsx): the channel's preferred posting times, in this computer's time zone. */
function TimeSlotsDialog({ channel, onClose }: { channel: Channel; onClose: () => void }) {
  const { reloadChannels } = useStore();
  const toast = useToast();
  const [slots, setSlots] = useState<number[]>(channel.timeSlots);
  const [hour, setHour] = useState(9);
  const [minute, setMinute] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const hourId = useId();
  const minuteId = useId();
  const zone = currentZone() ?? Intl.DateTimeFormat().resolvedOptions().timeZone;
  const isDefault = slots.length === DEFAULT_TIME_SLOTS.length && slots.every((s, i) => s === DEFAULT_TIME_SLOTS[i]);

  const add = () => {
    const m = hour * 60 + minute;
    setSlots((s) => (s.includes(m) ? s : [...s, m].sort((a, b) => a - b)));
  };

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.setTimeSlots(channel.id, slots);
      toast("Time slots saved");
      await reloadChannels();
      onClose();
    } catch (e) {
      setError((e as Error).message);
      setBusy(false);
    }
  };

  return (
    <Modal label={`Time slots for ${channel.name}`} onClose={onClose} className="w-[420px]">
      <ModalHeader title="Time slots" onClose={onClose}>
        <span className="truncate text-muted">{channel.name}</span>
      </ModalHeader>
      <div className="flex flex-col gap-4 px-4 py-4">
        <p className="text-muted">
          The times you like to post on this channel, in your time zone ({zone}). “Next free slot” in the composer picks the first one no post is at yet, and the calendar shows them.
        </p>
        <div className="flex items-end gap-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor={hourId} className="text-[13px] font-medium">
              Hour
            </label>
            <select id={hourId} className={SELECT} value={hour} onChange={(e) => setHour(Number(e.target.value))}>
              {HOURS.map((h) => (
                <option key={h} value={h}>
                  {String(h).padStart(2, "0")}
                </option>
              ))}
            </select>
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor={minuteId} className="text-[13px] font-medium">
              Minute
            </label>
            <select id={minuteId} className={SELECT} value={minute} onChange={(e) => setMinute(Number(e.target.value))}>
              {MINUTES.map((m) => (
                <option key={m} value={m}>
                  {String(m).padStart(2, "0")}
                </option>
              ))}
            </select>
          </div>
          <Button onClick={add} className="h-9">
            <Plus size={14} aria-hidden />
            Add
          </Button>
        </div>

        <div>
          <p className="mb-2 text-[12px] font-medium text-muted">
            {slots.length === 1 ? "1 slot" : `${slots.length} slots`}
            {isDefault && " · Posta’s defaults"}
          </p>
          {slots.length === 0 ? (
            <p className="rounded-[8px] border border-dashed border-line px-3 py-6 text-center text-muted">No time slots. “Next free slot” uses the defaults then.</p>
          ) : (
            <ul className="scroll-quiet flex max-h-[240px] flex-col divide-y divide-line overflow-y-auto rounded-[8px] border border-line" aria-label="Time slots">
              {slots.map((m) => (
                <li key={m} className="flex h-10 items-center gap-2.5 px-3">
                  <Clock size={14} className="text-faint" aria-hidden />
                  <span className="flex-1 font-medium tabular-nums">{api.formatSlot(m)}</span>
                  <IconButton label={`Remove ${api.formatSlot(m)}`} onClick={() => setSlots((s) => s.filter((x) => x !== m))}>
                    <Trash2 size={14} />
                  </IconButton>
                </li>
              ))}
            </ul>
          )}
        </div>
        {error && <p className="text-[12px] text-st-failed">{error}</p>}
      </div>
      <DialogFooter>
        {!isDefault && (
          <Button variant="ghost" className="mr-auto" onClick={() => setSlots([...DEFAULT_TIME_SLOTS])}>
            Use the defaults
          </Button>
        )}
        <Button variant="ghost" onClick={onClose}>
          Cancel
        </Button>
        <Button variant="primary" busy={busy} onClick={save}>
          Save
        </Button>
      </DialogFooter>
    </Modal>
  );
}

/** Postiz "Move / add to group" (customer.modal.tsx): type a group's name; a new name makes a new group. */
function GroupDialog({ channel, onClose }: { channel: Channel; onClose: () => void }) {
  const { customers, reloadChannels } = useStore();
  const toast = useToast();
  const current = customers?.find((g) => g.id === channel.customerId);
  const [name, setName] = useState(current?.name ?? "");
  const [busy, setBusy] = useState<"save" | "remove" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const listId = useId();
  const inputId = useId();
  const exists = customers?.some((g) => g.name.toLowerCase() === name.trim().toLowerCase());

  const save = async () => {
    if (!name.trim()) return;
    setBusy("save");
    setError(null);
    try {
      const g = await api.createCustomer(name);
      await api.setChannelCustomer(channel.id, g.id);
      toast(`${channel.name} is in ${g.name}`);
      await reloadChannels();
      onClose();
    } catch (e) {
      setError((e as Error).message);
      setBusy(null);
    }
  };

  const remove = async () => {
    setBusy("remove");
    setError(null);
    try {
      await api.setChannelCustomer(channel.id, null);
      toast(`${channel.name} removed from ${current?.name ?? "its group"}`);
      await reloadChannels();
      onClose();
    } catch (e) {
      setError((e as Error).message);
      setBusy(null);
    }
  };

  return (
    <Modal label="Group" onClose={onClose} className="w-[420px]">
      <ModalHeader title={current ? "Move to another group" : "Add to a group"} onClose={onClose}>
        <span className="truncate text-muted">{channel.name}</span>
      </ModalHeader>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <div className="flex flex-col gap-1.5 px-4 py-4">
          <label htmlFor={inputId} className="text-[13px] font-medium">
            Group
          </label>
          <div className="flex h-9 items-center rounded-[8px] border border-line-strong bg-surface transition-colors focus-within:border-ink">
            <input
              id={inputId}
              list={listId}
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="A client or brand, for example"
              autoComplete="off"
              data-autofocus=""
              className="h-full min-w-0 flex-1 bg-transparent px-3 outline-none placeholder:text-faint"
            />
          </div>
          <datalist id={listId}>
            {customers?.map((g) => (
              <option key={g.id} value={g.name} />
            ))}
          </datalist>
          <p className="text-[12px] text-muted">
            {name.trim() && !exists ? `Creates the group “${name.trim()}”.` : "Groups narrow the sidebar, calendar and channel picker to one client or brand."}
          </p>
          {error && <p className="text-[12px] text-st-failed">{error}</p>}
        </div>
        <DialogFooter>
          {current && (
            <Button variant="ghost" className="mr-auto" busy={busy === "remove"} onClick={remove}>
              Remove from {current.name}
            </Button>
          )}
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" busy={busy === "save"} disabled={!name.trim()}>
            Save
          </Button>
        </DialogFooter>
      </form>
    </Modal>
  );
}

// ---------------------------------------------------------------- group filter

/** Postiz "Select Customer": narrows the sidebar, calendar and channel picker to one group. Hidden when there are no groups. */
export function GroupFilter() {
  const { customers, groupFilter, setGroupFilter } = useStore();
  const [open, setOpen] = useState(false);
  const ref = useDismiss(open, () => setOpen(false));
  if (!customers?.length) return null;
  const current = customers.find((g) => g.id === groupFilter);
  const options: { id: string | null; name: string }[] = [{ id: null, name: "All channels" }, ...customers];

  return (
    <div ref={ref} className="relative px-2 pb-1">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={`Group: ${current?.name ?? "all channels"}`}
        className="flex h-8 w-full items-center gap-2 rounded-[6px] border border-line bg-surface px-2 text-left hover:border-line-strong"
      >
        <Users size={14} className="text-muted" aria-hidden />
        <span className="min-w-0 flex-1 truncate">{current?.name ?? "All channels"}</span>
        <ChevronDown size={14} className="text-muted" aria-hidden />
      </button>
      {open && (
        <div role="menu" aria-label="Show channels of" className={`${MENU} left-2 right-2 min-w-0`}>
          {options.map((o) => (
            <button
              key={o.id ?? "all"}
              type="button"
              role="menuitemradio"
              aria-checked={groupFilter === o.id}
              autoFocus={groupFilter === o.id}
              onClick={() => {
                setGroupFilter(o.id);
                setOpen(false);
              }}
              className={ITEM}
            >
              <span className="min-w-0 flex-1 truncate">{o.name}</span>
              {groupFilter === o.id && <Check size={14} aria-hidden />}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/** Channels split by group, groups by name, ungrouped last (Postiz's channel list, launches.component.tsx). */
export function byGroup<T extends Channel>(channels: T[], customers: { id: string; name: string }[] | null): { id: string | null; name: string | null; channels: T[] }[] {
  const out: { id: string | null; name: string | null; channels: T[] }[] = [];
  for (const g of customers ?? []) {
    const list = channels.filter((c) => c.customerId === g.id);
    if (list.length) out.push({ id: g.id, name: g.name, channels: list });
  }
  const rest = channels.filter((c) => !c.customerId || !customers?.some((g) => g.id === c.customerId));
  if (rest.length) out.push({ id: null, name: out.length ? "No group" : null, channels: rest });
  return out;
}

// ---------------------------------------------------------------- groups on the Channels screen

/** Rename or delete groups. */
export function GroupsSection() {
  const { customers, reloadChannels } = useStore();
  const toast = useToast();
  const [editing, setEditing] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [confirm, setConfirm] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  if (!customers?.length) return null;

  const rename = async (id: string) => {
    setError(null);
    try {
      await api.renameCustomer(id, name);
      toast("Group renamed");
      setEditing(null);
      await reloadChannels();
    } catch (e) {
      setError((e as Error).message);
    }
  };
  const remove = async (id: string, label: string) => {
    if (confirm !== id) return setConfirm(id);
    setError(null);
    try {
      await api.deleteCustomer(id);
      toast(`${label} deleted. Its channels stay.`);
      setConfirm(null);
      await reloadChannels();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  return (
    <section aria-labelledby="groups-h">
      <h2 id="groups-h" className="mb-1 font-medium">
        Groups
      </h2>
      <p className="mb-3 text-muted">Put a client’s or brand’s channels in a group, then pick the group at the top of the sidebar to see only them.</p>
      {error && <p className="mb-2 text-[12px] text-st-failed">{error}</p>}
      <ul className="divide-y divide-line rounded-[8px] border border-line">
        {customers.map((g) => (
          <li key={g.id} className="flex h-12 items-center gap-3 px-4">
            {editing === g.id ? (
              <form
                className="flex flex-1 items-center gap-2"
                onSubmit={(e) => {
                  e.preventDefault();
                  void rename(g.id);
                }}
              >
                <input
                  aria-label={`New name for ${g.name}`}
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  autoFocus
                  className="h-8 min-w-0 flex-1 rounded-[6px] border border-line-strong bg-surface px-2.5 outline-none focus:border-ink"
                />
                <Button size="sm" variant="primary" type="submit">
                  Save
                </Button>
                <Button size="sm" variant="ghost" onClick={() => setEditing(null)}>
                  Cancel
                </Button>
              </form>
            ) : (
              <>
                <Users size={15} className="text-muted" aria-hidden />
                <span className="min-w-0 flex-1 truncate font-medium">{g.name}</span>
                <span className="text-[12px] text-muted">{g.channelCount === 1 ? "1 channel" : `${g.channelCount} channels`}</span>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => {
                    setEditing(g.id);
                    setName(g.name);
                    setConfirm(null);
                  }}
                >
                  Rename
                </Button>
                <Button size="sm" variant={confirm === g.id ? "danger" : "ghost"} onClick={() => remove(g.id, g.name)} onBlur={() => setConfirm(null)}>
                  {confirm === g.id ? "Delete group, keep channels" : "Delete"}
                </Button>
              </>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

// ---------------------------------------------------------------- composer

/** Postiz "Add to next free slot": the first time slot of the chosen channels that no post is at yet. */
export function NextFreeSlotButton({ channelIds, onPick }: { channelIds: string[]; onPick: (d: Date) => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pick = async () => {
    setBusy(true);
    setError(null);
    try {
      onPick(zoned(await api.nextFreeSlot(channelIds)));
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Button size="sm" variant="ghost" busy={busy} onClick={pick} title={error ?? "The first time slot of these channels that no post is at yet"} aria-label={error ? `Next free slot: ${error}` : "Next free slot"}>
      {!busy && <Clock size={14} aria-hidden />}
      Next free slot
    </Button>
  );
}

// ---------------------------------------------------------------- calendar

export interface FreeSlot {
  at: Date;
  channels: Channel[];
}

/** A time slot in the week view (Postiz shows slots in its day view, with the channels' pictures). */
export function SlotChip({ slot, onCompose }: { slot: FreeSlot; onCompose: (s: FreeSlot) => void }) {
  const names = slot.channels.map((c) => c.name).join(", ");
  return (
    <button
      type="button"
      onClick={(e) => {
        e.stopPropagation();
        onCompose(slot);
      }}
      tabIndex={-1}
      aria-label={`Free time slot ${format(slot.at, "EEEE d MMMM 'at' HH:mm")} for ${names}: new post`}
      title={`Time slot for ${names}`}
      className="flex h-6 w-full items-center gap-1.5 rounded-[5px] border border-dashed border-line-strong px-1.5 text-left text-[11px] text-muted transition-colors hover:border-ink hover:text-ink"
    >
      <span className="tabular-nums">{format(slot.at, "HH:mm")}</span>
      <span className="flex min-w-0 flex-1 items-center -space-x-1 overflow-hidden">
        {slot.channels.slice(0, 4).map((c) => (
          <span key={c.id} className="rounded-full ring-1 ring-surface">
            <Avatar channel={c} size={14} badge={false} />
          </span>
        ))}
      </span>
      {slot.channels.length > 4 && <span>+{slot.channels.length - 4}</span>}
    </button>
  );
}
