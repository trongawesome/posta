import { unzoned, zoned } from "../lib/zone";
// Settings tabs for additions 0.5: recurring posts, and the library
// (tags, templates, signatures, sets).

import { useEffect, useState, type ReactNode } from "react";
import { Delete02Icon, PencilEdit02Icon, RepeatIcon } from "../components/icons";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import { REPEAT_PRESETS, describeRepeat, presetLabel, weekdays, repeatProblem } from "../lib/repeat";
import { PlatformMark } from "../lib/platforms";
import { isHtml, plainToHtml, previewText, toPlainText } from "../lib/text";
import type { PostSet, Repeat, Series, Signature, Tag, Template } from "../lib/types";
import { Button, ErrorNote, IconButton, Spinner, TextField, Toggle, useToast } from "../components/ui";
import { errorText, t } from "../i18n";
import { formatDate } from "../i18n/format";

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
      .catch((e: Error) => live && setError(errorText(e)));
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
        {t("common.delete")}
      </Button>
    );
  return (
    <IconButton label={label} onClick={() => setConfirm(true)}>
      <Delete02Icon size={14} />
    </IconButton>
  );
}

// ---------------------------------------------------------------- recurring posts

export function RecurringPosts() {
  const { channel, postsChanged } = useStore();
  const toast = useToast();
  const { items, error, reload, setError } = useList(api.listSeries);
  const [editing, setEditing] = useState<string | null>(null);
  if (!items && !error) return <Spinner label={t("librarySettings.loadingRecurring")} />;
  const running = (items ?? []).filter((s) => !s.stoppedAt);
  const stopped = (items ?? []).filter((s) => s.stoppedAt);

  const stop = async (s: Series) => {
    try {
      const r = await api.stopSeries(s.id);
      const n = r.onPlatform.length;
      const deleted = t("librarySettings.upcomingDeleted", { count: r.replaced });
      toast(n ? t("librarySettings.stoppedKept", { deleted, kept: t("librarySettings.handedStay", { count: n }) }) : t("librarySettings.stopped", { deleted }));
      postsChanged();
      reload();
    } catch (e) {
      setError(errorText(e));
    }
  };

  const card = (s: Series) => (
    <Row key={s.id}>
      <RepeatIcon size={15} className="mt-0.5 shrink-0 text-muted" aria-hidden />
      <div className="min-w-0 flex-1">
        <p dir="auto" className="truncate">{previewText(s.post.content) || t("librarySettings.noText")}</p>
        <p className="mt-0.5 flex flex-wrap items-center gap-x-2 text-[12px] text-muted">
          <span>
            {t("librarySettings.ruleAt", { rule: describeRepeat(s.repeat), time: formatDate(zoned(s.startsAt), "HH:mm") })}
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
            ? t("librarySettings.stoppedOn", { date: formatDate(new Date(s.stoppedAt), "d MMM yyyy") })
            : t("librarySettings.next", {
                dates: [s.lastAt, ...s.upcoming]
                  .map((d) => zoned(d))
                  .filter((d) => unzoned(d).getTime() > Date.now() - 60_000)
                  .slice(0, 3)
                  .map((d) => formatDate(d, "EEE d MMM"))
                  .join(t("repeat.weekdaySeparator")),
              })}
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
          <IconButton label={t("librarySettings.editRecurring")} onClick={() => setEditing(s.id)}>
            <PencilEdit02Icon size={14} />
          </IconButton>
          <StopButton onStop={() => stop(s)} />
        </div>
      )}
    </Row>
  );

  return (
    <>
      <Section
        title={t("librarySettings.recurringTitle")}
        description={t("librarySettings.recurringDescription")}
      >
        {error && <ErrorNote message={error} onRetry={reload} />}
        {running.length ? (
          <ul>{running.map(card)}</ul>
        ) : (
          <p className="text-muted">{t("librarySettings.noRecurring")}</p>
        )}
      </Section>
      {stopped.length > 0 && (
        <Section title={t("librarySettings.stoppedTitle")} description={t("librarySettings.stoppedDescription")}>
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
      {confirm ? t("librarySettings.clickAgainToStop") : t("librarySettings.stop")}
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
        r.keptEdited.length ? t("librarySettings.keptEdited", { count: r.keptEdited.length }) : "",
        r.onPlatform.length ? t("librarySettings.onPlatformUnchanged", { count: r.onPlatform.length }) : "",
      ].filter(Boolean);
      toast(notes.length ? t("librarySettings.savedWithNotes", { notes: notes.join(t("librarySettings.noteSeparator")) }) : t("librarySettings.saved"));
      postsChanged();
      onDone();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="mt-3 flex flex-col gap-3 rounded-[8px] border border-line p-3">
      <TextArea label={t("librarySettings.text")} value={text} onChange={setText} />
      <label className="flex items-center gap-2">
        <span className="text-[13px] font-medium">{t("librarySettings.repeats")}</span>
        <select
          value={repeat.kind === "weekly" ? "weekly" : String(presetIndex)}
          onChange={(e) => setRepeat(e.target.value === "weekly" ? { kind: "weekly", weekdays: repeat.kind === "weekly" ? repeat.weekdays : [0] } : REPEAT_PRESETS[Number(e.target.value)].repeat)}
          className="h-8 rounded-[8px] border border-line-strong bg-surface px-1.5 outline-none focus:border-ink"
        >
          {presetIndex < 0 && repeat.kind !== "weekly" && <option value="-1">{describeRepeat(repeat)}</option>}
          {REPEAT_PRESETS.map((p, i) => (
            <option key={p.key} value={String(i)}>
              {presetLabel(p.repeat)}
            </option>
          ))}
          <option value="weekly">{t("library.onWeekdays")}</option>
        </select>
      </label>
      {repeat.kind === "weekly" && (
        <div className="flex gap-1" role="group" aria-label={t("library.daysOfWeek")}>
          {weekdays("short").map((d, i) => {
            const on = repeat.weekdays.includes(i);
            return (
              <button
                key={d}
                type="button"
                aria-pressed={on}
                aria-label={weekdays()[i]}
                onClick={() => setRepeat({ kind: "weekly", weekdays: on ? repeat.weekdays.filter((x) => x !== i) : [...repeat.weekdays, i].sort() })}
                className={`h-7 w-10 rounded-[8px] border text-[12px] ${on ? "border-accent bg-accent text-on-accent" : "border-line-strong bg-surface hover:bg-hover"}`}
              >
                {d}
              </button>
            );
          })}
        </div>
      )}
      <p className="text-[12px] text-muted">{t("librarySettings.seriesNote")}</p>
      {(error || problem) && <ErrorNote message={error ?? problem!} />}
      <div className="flex justify-end gap-2">
        <Button size="sm" variant="ghost" onClick={onDone}>
          {t("common.cancel")}
        </Button>
        <Button size="sm" variant="primary" onClick={() => void save()} busy={busy} disabled={!!problem}>
          {t("librarySettings.saveChanges")}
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
      setError(errorText(e));
    }
  };
  return (
    <Section title={t("librarySettings.tagsTitle")} description={t("librarySettings.tagsDescription")}>
      {error && <ErrorNote message={error} />}
      <ul>
        {(items ?? []).map((tag: Tag) => (
          <Row key={tag.id}>
            <div className="mt-0.5 flex shrink-0 gap-0.5" role="radiogroup" aria-label={t("librarySettings.colourOf", { name: tag.name })}>
              {COLORS.map((c) => (
                <button
                  key={c}
                  type="button"
                  role="radio"
                  aria-checked={tag.color === c}
                  aria-label={c}
                  onClick={() => void run(() => api.saveTag({ id: tag.id, name: tag.name, color: c }))}
                  className={`h-4 w-4 rounded-full ${tag.color === c ? "ring-2 ring-ink ring-offset-1" : ""}`}
                  style={{ background: c }}
                />
              ))}
            </div>
            <div className="min-w-0 flex-1">
              {renaming?.id === tag.id ? (
                <form
                  className="flex gap-1"
                  onSubmit={(e) => {
                    e.preventDefault();
                    void run(() => api.saveTag({ id: tag.id, name: renaming.name, color: tag.color })).then(() => setRenaming(null));
                  }}
                >
                  <input
                    autoFocus
                    aria-label={t("librarySettings.newName")}
                    value={renaming.name}
                    onChange={(e) => setRenaming({ id: tag.id, name: e.target.value })}
                    className="h-7 flex-1 rounded-[8px] border border-line-strong px-2 outline-none focus:border-ink"
                  />
                  <Button size="sm" type="submit">
                    {t("librarySettings.rename")}
                  </Button>
                </form>
              ) : (
                <>
                  <span className="font-medium">{tag.name}</span>
                  <span className="ms-2 text-[12px] text-muted">
                    {t("librarySettings.tagPosts", { count: tag.posts })}
                  </span>
                </>
              )}
            </div>
            <IconButton label={t("librarySettings.renameItem", { name: tag.name })} onClick={() => setRenaming({ id: tag.id, name: tag.name })}>
              <PencilEdit02Icon size={14} />
            </IconButton>
            <DeleteButton label={t("librarySettings.deleteItem", { name: tag.name })} onDelete={() => run(() => api.deleteTag(tag.id))} />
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
          aria-label={t("librarySettings.newTag")}
          placeholder={t("librarySettings.newTag")}
          value={name}
          onChange={(e) => setName(e.target.value)}
          className="h-8 flex-1 rounded-[8px] border border-line-strong bg-surface px-2.5 outline-none focus:border-ink"
        />
        <Button size="sm" type="submit" disabled={!name.trim()}>
          {t("librarySettings.addTag")}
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
      <TextField label={t("librarySettings.name")} value={v.name} onChange={(name) => setV((x) => ({ ...x, name }))} autoFocus />
      <TextArea label={t("librarySettings.text")} value={v.content} onChange={(content) => setV((x) => ({ ...x, content }))} />
      {extra}
      {error && <ErrorNote message={error} />}
      <div className="flex justify-end gap-2">
        <Button size="sm" variant="ghost" onClick={onCancel}>
          {t("common.cancel")}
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
              setError(errorText(e));
            } finally {
              setBusy(false);
            }
          }}
        >
          {t("common.save")}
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
      title={t("librarySettings.templatesTitle")}
      description={t("librarySettings.templatesDescription")}
      action={
        <Button size="sm" onClick={() => setOpen("new")}>
          {t("librarySettings.newTemplate")}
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
        {(items ?? []).map((tpl) =>
          open !== "new" && open?.id === tpl.id ? (
            <li key={tpl.id} className="py-3">
              <NamedTextForm
                initial={tpl}
                onCancel={() => setOpen(null)}
                onSave={async (v) => {
                  await api.saveTemplate({ id: tpl.id, ...v });
                  setOpen(null);
                  reload();
                }}
              />
            </li>
          ) : (
            <Row key={tpl.id}>
              <div className="min-w-0 flex-1">
                <p className="font-medium">{tpl.name}</p>
                <p dir="auto" className="truncate text-[12px] text-muted">{tpl.content}</p>
              </div>
              <IconButton label={t("librarySettings.editItem", { name: tpl.name })} onClick={() => setOpen(tpl)}>
                <PencilEdit02Icon size={14} />
              </IconButton>
              <DeleteButton
                label={t("librarySettings.deleteItem", { name: tpl.name })}
                onDelete={async () => {
                  await api.deleteTemplate(tpl.id);
                  reload();
                }}
              />
            </Row>
          ),
        )}
      </ul>
      {items?.length === 0 && open !== "new" && <p className="text-muted">{t("librarySettings.noTemplates")}</p>}
    </Section>
  );
}

function SignatureExtra({ channelId, autoAdd, onChange }: { channelId: string | null; autoAdd: boolean; onChange: (v: { channelId: string | null; autoAdd: boolean }) => void }) {
  const { channels } = useStore();
  return (
    <>
      <label className="flex flex-col gap-1.5">
        <span className="text-[13px] font-medium">{t("librarySettings.for")}</span>
        <select
          value={channelId ?? ""}
          onChange={(e) => onChange({ channelId: e.target.value || null, autoAdd })}
          className="h-8 rounded-[8px] border border-line-strong bg-surface px-1.5 outline-none focus:border-ink"
        >
          <option value="">{t("librarySettings.everyChannelOption")}</option>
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
        label={t("librarySettings.autoAdd")}
        description={t("librarySettings.autoAddDescription")}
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
      title={t("librarySettings.signaturesTitle")}
      description={t("librarySettings.signaturesDescription")}
      action={
        <Button size="sm" onClick={() => start("new")}>
          {t("librarySettings.newSignature")}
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
                  {s.autoAdd && <span className="ms-2 rounded-full bg-hover px-1.5 py-0.5 text-[11px] font-normal text-muted">{t("librarySettings.addedOnItsOwn")}</span>}
                </p>
                <p className="truncate text-[12px] text-muted">
                  {t("library.signatureFor", { channel: s.channelId ? (channel(s.channelId)?.name ?? t("library.removedChannel")) : t("library.everyChannel"), content: s.content })}
                </p>
              </div>
              <IconButton label={t("librarySettings.editItem", { name: s.name })} onClick={() => start(s)}>
                <PencilEdit02Icon size={14} />
              </IconButton>
              <DeleteButton
                label={t("librarySettings.deleteItem", { name: s.name })}
                onDelete={async () => {
                  await api.deleteSignature(s.id);
                  reload();
                }}
              />
            </Row>
          ),
        )}
      </ul>
      {items?.length === 0 && open !== "new" && <p className="text-muted">{t("librarySettings.noSignatures")}</p>}
    </Section>
  );
}

function Sets() {
  const { channel } = useStore();
  const { items, error, reload } = useList(api.listSets);
  return (
    <Section title={t("librarySettings.setsTitle")} description={t("librarySettings.setsDescription")}>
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
                <span dir="auto" className="truncate">{previewText(s.post.content)}</span>
              </p>
            </div>
            <DeleteButton
              label={t("librarySettings.deleteItem", { name: s.name })}
              onDelete={async () => {
                await api.deleteSet(s.id);
                reload();
              }}
            />
          </Row>
        ))}
      </ul>
      {items?.length === 0 && <p className="text-muted">{t("librarySettings.noSets")}</p>}
    </Section>
  );
}
