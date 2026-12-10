import { unzoned, zoned } from "../lib/zone";
// Settings tabs for additions 0.5: recurring posts, and the library
// (tags, templates, signatures, sets).

import { useEffect, useState, type ReactNode } from "react";
import { format } from "date-fns";
import { Pencil, Repeat2, Trash2 } from "lucide-react";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import { REPEAT_PRESETS, WEEKDAYS, WEEKDAYS_SHORT, describeRepeat, repeatProblem } from "../lib/repeat";
import { PlatformMark } from "../lib/platforms";
import { isHtml, plainToHtml, previewText, toPlainText } from "../lib/text";
import type { PostSet, Repeat, Series, Signature, Tag, Template } from "../lib/types";
import { Button, ErrorNote, IconButton, Spinner, TextField, Toggle, useToast } from "../components/ui";

function Section({ title, description, action, children }: { title: string; description?: ReactNode; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="border-b border-line pb-8 not-first:pt-8 last:border-b-0">
      <div className="flex items-start gap-4">
        <div className="flex-1">
          <h2 className="font-medium">{title}</h2>
          {description && <p className="mt-1 text-muted">{description}</p>}
        </div>
        {action}
      </div>
      <div className="mt-4">{children}</div>
    </section>
  );
}

/** Loads a list and reloads it after changes. */
function useList<T>(load: () => Promise<T[]>) {
  const { postsVersion } = useStore();
  const [items, setItems] = useState<T[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [n, setN] = useState(0);
  useEffect(() => {
    let live = true;
    load()
      .then((x) => live && setItems(x))
      .catch((e: Error) => live && setError(e.message));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [n, postsVersion]);
  return { items, error, reload: () => setN((x) => x + 1), setError };
}

const Row = ({ children }: { children: ReactNode }) => <li className="flex items-start gap-3 border-b border-line py-3 last:border-b-0">{children}</li>;

function TextArea({ label, value, onChange, rows = 3 }: { label: string; value: string; onChange: (v: string) => void; rows?: number }) {
  return (
    <label className="flex flex-col gap-1.5">
      <span className="text-[13px] font-medium">{label}</span>
      <textarea
        value={value}
        onChange={(e) => onChange(e.target.value)}
        rows={rows}
        className="rounded-[8px] border border-line-strong bg-surface px-3 py-2 outline-none focus:border-ink"
      />
    </label>
  );
}

function DeleteButton({ label, onDelete }: { label: string; onDelete: () => Promise<void> }) {
  const [confirm, setConfirm] = useState(false);
  if (confirm)
    return (
      <Button size="sm" variant="danger" onClick={() => void onDelete()} onBlur={() => setConfirm(false)} autoFocus>
        Delete
      </Button>
    );
  return (
    <IconButton label={label} onClick={() => setConfirm(true)}>
      <Trash2 size={14} />
    </IconButton>
  );
}

// ---------------------------------------------------------------- recurring posts

export function RecurringPosts() {
  const { channel, postsChanged } = useStore();
  const toast = useToast();
  const { items, error, reload, setError } = useList(api.listSeries);
  const [editing, setEditing] = useState<string | null>(null);
  if (!items && !error) return <Spinner label="Loading recurring posts" />;
  const running = (items ?? []).filter((s) => !s.stoppedAt);
  const stopped = (items ?? []).filter((s) => s.stoppedAt);

  const stop = async (s: Series) => {
    try {
      const r = await api.stopSeries(s.id);
      const n = r.onPlatform.length;
      toast(`Stopped. ${r.replaced} upcoming post${r.replaced === 1 ? "" : "s"} deleted${n ? `; ${n} already handed to the platform ${n === 1 ? "stays" : "stay"}` : ""}.`);
      postsChanged();
      reload();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const card = (s: Series) => (
    <Row key={s.id}>
      <Repeat2 size={15} className="mt-0.5 shrink-0 text-muted" aria-hidden />
      <div className="min-w-0 flex-1">
        <p className="truncate">{previewText(s.post.content) || "(no text)"}</p>
        <p className="mt-0.5 flex flex-wrap items-center gap-x-2 text-[12px] text-muted">
          <span>
            {describeRepeat(s.repeat)} at {format(zoned(s.startsAt), "HH:mm")}
          </span>
          <span className="flex items-center gap-1">
            {s.post.channelIds.map((id) => {
              const c = channel(id);
              return c ? <PlatformMark key={id} provider={c.provider} size={12} /> : null;
            })}
          </span>
          {s.tags.length > 0 && <span>· {s.tags.join(", ")}</span>}
        </p>
        <p className="mt-0.5 text-[12px] text-muted">
          {s.stoppedAt
            ? `Stopped ${format(new Date(s.stoppedAt), "d MMM yyyy")}`
            : `Next: ${[s.lastAt, ...s.upcoming]
                .map((d) => zoned(d))
                .filter((d) => unzoned(d).getTime() > Date.now() - 60_000)
                .slice(0, 3)
                .map((d) => format(d, "EEE d MMM"))
                .join(", ")}`}
        </p>
        {editing === s.id && (
          <SeriesEditor
            series={s}
            onDone={() => {
              setEditing(null);
              reload();
            }}
          />
        )}
      </div>
      {!s.stoppedAt && editing !== s.id && (
        <div className="flex shrink-0 items-center gap-1">
          <IconButton label="Edit recurring post" onClick={() => setEditing(s.id)}>
            <Pencil size={14} />
          </IconButton>
          <StopButton onStop={() => stop(s)} />
        </div>
      )}
    </Row>
  );

  return (
    <>
      <Section
        title="Recurring posts"
        description="Each time comes as a real post in the calendar. Only the next one is made ahead of time; times missed while this computer was off wait for you, like other late posts."
      >
        {error && <ErrorNote message={error} onRetry={reload} />}
        {running.length ? (
          <ul>{running.map(card)}</ul>
        ) : (
          <p className="text-muted">No recurring posts. In a new post, pick a time and choose how it repeats next to it.</p>
        )}
      </Section>
      {stopped.length > 0 && (
        <Section title="Stopped" description="Posts already sent stay in the calendar.">
          <ul>{stopped.map(card)}</ul>
        </Section>
      )}
    </>
  );
}

function StopButton({ onStop }: { onStop: () => Promise<void> }) {
  const [confirm, setConfirm] = useState(false);
  return (
    <Button size="sm" variant={confirm ? "danger" : "secondary"} onClick={() => (confirm ? void onStop() : setConfirm(true))} onBlur={() => setConfirm(false)}>
      {confirm ? "Click again to stop" : "Stop"}
    </Button>
  );
}

/** Edits the text and rule of a whole series. Upcoming posts not edited on their own are replaced. */
function SeriesEditor({ series, onDone }: { series: Series; onDone: () => void }) {
  const toast = useToast();
  const { postsChanged } = useStore();
  // Posts written in the composer are stored as HTML: edit them as plain text.
  const wasHtml = isHtml(series.post.content);
  const original = wasHtml ? toPlainText(series.post.content) : series.post.content;
  const [text, setText] = useState(original);
  const [repeat, setRepeat] = useState<Repeat>(series.repeat);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const problem = repeatProblem(repeat);
  const presetIndex = REPEAT_PRESETS.findIndex((p) => JSON.stringify(p.repeat) === JSON.stringify(repeat));
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const r = await api.updateSeries(series.id, {
        post: text !== original ? { ...series.post, content: wasHtml ? plainToHtml(text) : text, publishAt: null } : undefined,
        repeat: JSON.stringify(repeat) !== JSON.stringify(series.repeat) ? repeat : undefined,
      });
      const notes = [
        r.keptEdited.length ? `${r.keptEdited.length} edited on its own kept as it is` : "",
        r.onPlatform.length ? `${r.onPlatform.length} already on the platform not changed; change it there` : "",
      ].filter(Boolean);
      toast(`Saved${notes.length ? `. ${notes.join(". ")}.` : ""}`);
      postsChanged();
      onDone();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="mt-3 flex flex-col gap-3 rounded-[8px] border border-line p-3">
      <TextArea label="Text" value={text} onChange={setText} />
      <label className="flex items-center gap-2">
        <span className="text-[13px] font-medium">Repeats</span>
        <select
          value={repeat.kind === "weekly" ? "weekly" : String(presetIndex)}
          onChange={(e) => setRepeat(e.target.value === "weekly" ? { kind: "weekly", weekdays: repeat.kind === "weekly" ? repeat.weekdays : [0] } : REPEAT_PRESETS[Number(e.target.value)].repeat)}
          className="h-8 rounded-[6px] border border-line-strong bg-surface px-1.5 outline-none focus:border-ink"
        >
          {presetIndex < 0 && repeat.kind !== "weekly" && <option value="-1">{describeRepeat(repeat)}</option>}
          {REPEAT_PRESETS.map((p, i) => (
            <option key={p.label} value={String(i)}>
              {p.label}
            </option>
          ))}
          <option value="weekly">On days of the week…</option>
        </select>
      </label>
      {repeat.kind === "weekly" && (
        <div className="flex gap-1" role="group" aria-label="Days of the week">
          {WEEKDAYS_SHORT.map((d, i) => {
            const on = repeat.weekdays.includes(i);
            return (
              <button
                key={d}
                type="button"
                aria-pressed={on}
                aria-label={WEEKDAYS[i]}
                onClick={() => setRepeat({ kind: "weekly", weekdays: on ? repeat.weekdays.filter((x) => x !== i) : [...repeat.weekdays, i].sort() })}
                className={`h-7 w-10 rounded-[6px] border text-[12px] ${on ? "border-ink bg-ink text-on-ink" : "border-line-strong bg-surface hover:bg-hover"}`}
              >
                {d}
              </button>
            );
          })}
        </div>
      )}
      <p className="text-[12px] text-muted">Upcoming posts are replaced. Posts you edited on their own, and posts already handed to the platform, stay as they are.</p>
      {(error || problem) && <ErrorNote message={error ?? problem!} />}
      <div className="flex justify-end gap-2">
        <Button size="sm" variant="ghost" onClick={onDone}>
          Cancel
        </Button>
        <Button size="sm" variant="primary" onClick={() => void save()} busy={busy} disabled={!!problem}>
          Save changes
        </Button>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- library

export function Library() {
  return (
    <>
      <Tags />
      <Templates />
      <Signatures />
      <Sets />
    </>
  );
}

const COLORS = ["#2563eb", "#16a34a", "#d97706", "#db2777", "#7c3aed", "#0891b2", "#52525b"];

function Tags() {
  const { postsChanged } = useStore();
  const { items, error, reload, setError } = useList(api.listTags);
  const [name, setName] = useState("");
  const [renaming, setRenaming] = useState<{ id: string; name: string } | null>(null);
  const run = async (f: () => Promise<unknown>) => {
    setError(null);
    try {
      await f();
      postsChanged();
      reload();
    } catch (e) {
      setError((e as Error).message);
    }
  };
  return (
    <Section title="Tags" description="Group posts by campaign or topic. Filter the calendar by a tag.">
      {error && <ErrorNote message={error} />}
      <ul>
        {(items ?? []).map((t: Tag) => (
          <Row key={t.id}>
            <div className="mt-0.5 flex shrink-0 gap-0.5" role="radiogroup" aria-label={`Colour of ${t.name}`}>
              {COLORS.map((c) => (
                <button
                  key={c}
                  type="button"
                  role="radio"
                  aria-checked={t.color === c}
                  aria-label={c}
                  onClick={() => void run(() => api.saveTag({ id: t.id, name: t.name, color: c }))}
                  className={`h-4 w-4 rounded-full ${t.color === c ? "ring-2 ring-ink ring-offset-1" : ""}`}
                  style={{ background: c }}
                />
              ))}
            </div>
            <div className="min-w-0 flex-1">
              {renaming?.id === t.id ? (
                <form
                  className="flex gap-1"
                  onSubmit={(e) => {
                    e.preventDefault();
                    void run(() => api.saveTag({ id: t.id, name: renaming.name, color: t.color })).then(() => setRenaming(null));
                  }}
                >
                  <input
                    autoFocus
                    aria-label="New name"
                    value={renaming.name}
                    onChange={(e) => setRenaming({ id: t.id, name: e.target.value })}
                    className="h-7 flex-1 rounded-[6px] border border-line-strong px-2 outline-none focus:border-ink"
                  />
                  <Button size="sm" type="submit">
                    Rename
                  </Button>
                </form>
              ) : (
                <>
                  <span className="font-medium">{t.name}</span>
                  <span className="ml-2 text-[12px] text-muted">
                    {t.posts} post{t.posts === 1 ? "" : "s"}
                  </span>
                </>
              )}
            </div>
            <IconButton label={`Rename ${t.name}`} onClick={() => setRenaming({ id: t.id, name: t.name })}>
              <Pencil size={14} />
            </IconButton>
            <DeleteButton label={`Delete ${t.name}`} onDelete={() => run(() => api.deleteTag(t.id))} />
          </Row>
        ))}
      </ul>
      <form
        className="mt-3 flex gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          if (name.trim()) void run(() => api.saveTag({ name })).then(() => setName(""));
        }}
      >
        <input
          aria-label="New tag"
          placeholder="New tag"
          value={name}
          onChange={(e) => setName(e.target.value)}
          className="h-8 flex-1 rounded-[6px] border border-line-strong bg-surface px-2.5 outline-none focus:border-ink"
        />
        <Button size="sm" type="submit" disabled={!name.trim()}>
          Add tag
        </Button>
      </form>
    </Section>
  );
}

/** A name and text, added or edited in place. Shared by templates and signatures. */
function NamedTextForm({
  initial,
  onSave,
  onCancel,
  extra,
}: {
  initial: { name: string; content: string };
  onSave: (v: { name: string; content: string }) => Promise<void>;
  onCancel: () => void;
  extra?: ReactNode;
}) {
  const [v, setV] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <div className="flex flex-col gap-3 rounded-[8px] border border-line p-3">
      <TextField label="Name" value={v.name} onChange={(name) => setV((x) => ({ ...x, name }))} autoFocus />
      <TextArea label="Text" value={v.content} onChange={(content) => setV((x) => ({ ...x, content }))} />
      {extra}
      {error && <ErrorNote message={error} />}
      <div className="flex justify-end gap-2">
        <Button size="sm" variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
        <Button
          size="sm"
          variant="primary"
          busy={busy}
          disabled={!v.name.trim()}
          onClick={async () => {
            setBusy(true);
            setError(null);
            try {
              await onSave(v);
            } catch (e) {
              setError((e as Error).message);
            } finally {
              setBusy(false);
            }
          }}
        >
          Save
        </Button>
      </div>
    </div>
  );
}

function Templates() {
  const { items, error, reload } = useList(api.listTemplates);
  const [open, setOpen] = useState<Template | "new" | null>(null);
  return (
    <Section
      title="Templates"
      description="Text to start a post from. Insert one from Templates above the post text."
      action={
        <Button size="sm" onClick={() => setOpen("new")}>
          New template
        </Button>
      }
    >
      {error && <ErrorNote message={error} />}
      {open === "new" && (
        <NamedTextForm
          initial={{ name: "", content: "" }}
          onCancel={() => setOpen(null)}
          onSave={async (v) => {
            await api.saveTemplate(v);
            setOpen(null);
            reload();
          }}
        />
      )}
      <ul>
        {(items ?? []).map((t) =>
          open !== "new" && open?.id === t.id ? (
            <li key={t.id} className="py-3">
              <NamedTextForm
                initial={t}
                onCancel={() => setOpen(null)}
                onSave={async (v) => {
                  await api.saveTemplate({ id: t.id, ...v });
                  setOpen(null);
                  reload();
                }}
              />
            </li>
          ) : (
            <Row key={t.id}>
              <div className="min-w-0 flex-1">
                <p className="font-medium">{t.name}</p>
                <p className="truncate text-[12px] text-muted">{t.content}</p>
              </div>
              <IconButton label={`Edit ${t.name}`} onClick={() => setOpen(t)}>
                <Pencil size={14} />
              </IconButton>
              <DeleteButton
                label={`Delete ${t.name}`}
                onDelete={async () => {
                  await api.deleteTemplate(t.id);
                  reload();
                }}
              />
            </Row>
          ),
        )}
      </ul>
      {items?.length === 0 && open !== "new" && <p className="text-muted">No templates yet.</p>}
    </Section>
  );
}

function SignatureExtra({ channelId, autoAdd, onChange }: { channelId: string | null; autoAdd: boolean; onChange: (v: { channelId: string | null; autoAdd: boolean }) => void }) {
  const { channels } = useStore();
  return (
    <>
      <label className="flex flex-col gap-1.5">
        <span className="text-[13px] font-medium">For</span>
        <select
          value={channelId ?? ""}
          onChange={(e) => onChange({ channelId: e.target.value || null, autoAdd })}
          className="h-8 rounded-[6px] border border-line-strong bg-surface px-1.5 outline-none focus:border-ink"
        >
          <option value="">Every channel</option>
          {(channels ?? []).map((c) => (
            <option key={c.id} value={c.id}>
              {c.name}
            </option>
          ))}
        </select>
      </label>
      <Toggle
        checked={autoAdd}
        onChange={(v) => onChange({ channelId, autoAdd: v })}
        label="Add to new posts on its own"
        description="Only one signature per channel (or for every channel) does this; turning it on here turns it off on the other."
      />
    </>
  );
}

function Signatures() {
  const { channel } = useStore();
  const { items, error, reload } = useList(api.listSignatures);
  const [open, setOpen] = useState<Signature | "new" | null>(null);
  const [extra, setExtra] = useState<{ channelId: string | null; autoAdd: boolean }>({ channelId: null, autoAdd: false });
  const start = (s: Signature | "new") => {
    setOpen(s);
    setExtra(s === "new" ? { channelId: null, autoAdd: false } : { channelId: s.channelId ?? null, autoAdd: s.autoAdd });
  };
  const form = (s: Signature | null) => (
    <NamedTextForm
      initial={s ?? { name: "", content: "" }}
      extra={<SignatureExtra {...extra} onChange={setExtra} />}
      onCancel={() => setOpen(null)}
      onSave={async (v) => {
        await api.saveSignature({ id: s?.id, ...v, ...extra });
        setOpen(null);
        reload();
      }}
    />
  );
  return (
    <Section
      title="Signatures"
      description="A line to add at the end of a post. Add one from Signatures above the post text, or let one be added on its own."
      action={
        <Button size="sm" onClick={() => start("new")}>
          New signature
        </Button>
      }
    >
      {error && <ErrorNote message={error} />}
      {open === "new" && form(null)}
      <ul>
        {(items ?? []).map((s) =>
          open !== "new" && open?.id === s.id ? (
            <li key={s.id} className="py-3">
              {form(s)}
            </li>
          ) : (
            <Row key={s.id}>
              <div className="min-w-0 flex-1">
                <p className="font-medium">
                  {s.name}
                  {s.autoAdd && <span className="ml-2 rounded-full bg-hover px-1.5 py-0.5 text-[11px] font-normal text-muted">Added on its own</span>}
                </p>
                <p className="truncate text-[12px] text-muted">
                  For {s.channelId ? (channel(s.channelId)?.name ?? "a removed channel") : "every channel"}: {s.content}
                </p>
              </div>
              <IconButton label={`Edit ${s.name}`} onClick={() => start(s)}>
                <Pencil size={14} />
              </IconButton>
              <DeleteButton
                label={`Delete ${s.name}`}
                onDelete={async () => {
                  await api.deleteSignature(s.id);
                  reload();
                }}
              />
            </Row>
          ),
        )}
      </ul>
      {items?.length === 0 && open !== "new" && <p className="text-muted">No signatures yet.</p>}
    </Section>
  );
}

function Sets() {
  const { channel } = useStore();
  const { items, error, reload } = useList(api.listSets);
  return (
    <Section title="Sets" description="Channels, text, settings and tags saved together. Save one with “Save as set” in a new post, and start a post from it with Sets.">
      {error && <ErrorNote message={error} />}
      <ul>
        {(items ?? []).map((s: PostSet) => (
          <Row key={s.id}>
            <div className="min-w-0 flex-1">
              <p className="font-medium">{s.name}</p>
              <p className="mt-0.5 flex flex-wrap items-center gap-1.5 text-[12px] text-muted">
                {s.post.channelIds.map((id) => {
                  const c = channel(id);
                  return c ? <PlatformMark key={id} provider={c.provider} size={12} /> : null;
                })}
                <span className="truncate">{previewText(s.post.content)}</span>
              </p>
            </div>
            <DeleteButton
              label={`Delete ${s.name}`}
              onDelete={async () => {
                await api.deleteSet(s.id);
                reload();
              }}
            />
          </Row>
        ))}
      </ul>
      {items?.length === 0 && <p className="text-muted">No sets yet.</p>}
    </Section>
  );
}
