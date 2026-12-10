import { useEffect, useId, useMemo, useState, type ReactNode } from "react";
import { addHours, format, isToday, isTomorrow, startOfHour } from "date-fns";
import { Cloud, ExternalLink, Laptop, Plus, Server, Trash2, Upload, X } from "lucide-react";
import * as api from "../lib/api";
import { useStore } from "../lib/store";
import type { Channel, Media, MediaRef, Post, PostMode, ProviderInfo, SendFrom } from "../lib/types";
import { PlatformMark } from "../lib/platforms";
import { countChars, PostEditor } from "../components/PostEditor";
import { Avatar, Button, ErrorNote, IconButton, Modal, ModalHeader, STATUS_LABEL, Segmented, Spinner, StatusDot, useToast } from "../components/ui";
import type { ComposerRequest } from "./Calendar";

const SHARED = "__shared__";

function defaultTime(at?: Date) {
  return at ?? addHours(startOfHour(new Date()), 1);
}

function whenLabel(d: Date) {
  if (isToday(d)) return `today at ${format(d, "HH:mm")}`;
  if (isTomorrow(d)) return `tomorrow at ${format(d, "HH:mm")}`;
  return format(d, "EEE d MMM 'at' HH:mm");
}

export function Composer({ request, onClose }: { request: ComposerRequest; onClose: () => void }) {
  const { channels, providers, provider, postsChanged } = useStore();
  const toast = useToast();
  const editing = !!request.postId;

  const [existing, setExisting] = useState<Post | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  const [selected, setSelected] = useState<string[]>(() => (channels ?? []).filter((c) => !c.disabled).map((c) => c.id).slice(0, 2));
  const [content, setContent] = useState("");
  const [overrides, setOverrides] = useState<Record<string, string>>({});
  const [tab, setTab] = useState<string>(SHARED);
  const [media, setMedia] = useState<MediaRef[]>([]);
  const [thread, setThread] = useState<string[]>([]);
  const [mode, setMode] = useState<PostMode>("schedule");
  const [when, setWhen] = useState<Date>(() => defaultTime(request.at));
  const [previewChannel, setPreviewChannel] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState(false);

  // Load an existing post for editing.
  useEffect(() => {
    if (!request.postId) return;
    api
      .getPost(request.postId)
      .then((p) => {
        setExisting(p);
        setSelected([p.channelId]);
        setContent(p.content);
        setMedia(p.media);
        setMode(p.status === "draft" ? "draft" : "schedule");
        // A failed or missed post keeps its old time only if that is still ahead.
        if (p.publishAt && new Date(p.publishAt).getTime() > Date.now()) setWhen(new Date(p.publishAt));
        else setWhen(defaultTime());
      })
      .catch((e: Error) => setLoadError(e.message));
  }, [request.postId]);

  const selectedChannels = useMemo(
    () => selected.map((id) => channels?.find((c) => c.id === id)).filter((c): c is Channel => !!c),
    [selected, channels],
  );
  const infoFor = (c: Channel): ProviderInfo | undefined => provider(c.provider);

  const textFor = (channelId: string) => overrides[channelId] ?? content;
  const activeText = tab === SHARED ? content : textFor(tab);
  const setActiveText = (v: string) => {
    if (tab === SHARED) setContent(v);
    else setOverrides((o) => ({ ...o, [tab]: v }));
  };

  // The tightest limit that applies to the text in the current tab.
  const activeLimit = useMemo(() => {
    const relevant = tab === SHARED ? selectedChannels.filter((c) => overrides[c.id] === undefined) : selectedChannels.filter((c) => c.id === tab);
    const limits = relevant.map((c) => infoFor(c)?.maxLength).filter((n): n is number => !!n);
    return limits.length ? Math.min(...limits) : undefined;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tab, selectedChannels, overrides, providers]);

  const counts = selectedChannels.map((c) => {
    const max = infoFor(c)?.maxLength ?? Infinity;
    const n = countChars(textFor(c.id));
    return { channel: c, n, max, over: n - max };
  });
  const overflowing = counts.filter((c) => c.over > 0);

  const supportsThreads = selectedChannels.some((c) => infoFor(c)?.supportsThreads);
  const threadLabel = supportsThreads ? "Thread" : "First comment";

  const previewId = previewChannel && selected.includes(previewChannel) ? previewChannel : tab !== SHARED ? tab : selected[0];
  const preview = selectedChannels.find((c) => c.id === previewId);

  const readOnly = existing?.status === "published" || existing?.status === "publishing";
  const past = mode === "schedule" && when.getTime() < Date.now() - 60_000;
  const empty = !content.trim() && !media.length && Object.values(overrides).every((v) => !v.trim());

  let blocker: string | null = null;
  if (!selected.length) blocker = "Choose at least one channel.";
  else if (empty) blocker = "Write something or add media.";
  else if (overflowing.length)
    blocker = overflowing.map((o) => `${o.channel.name} on ${infoFor(o.channel)?.name ?? o.channel.provider} is ${o.over} over`).join(", ") + ".";
  else if (past) blocker = "That time has passed. Pick a later time or post now.";

  const toggleChannel = (id: string) => {
    if (editing) return;
    setSelected((s) => (s.includes(id) ? s.filter((x) => x !== id) : [...s, id]));
    if (tab === id) setTab(SHARED);
  };

  const submit = async () => {
    if (blocker) return;
    setSaving(true);
    setError(null);
    try {
      if (existing) {
        // "Now" is a scheduled post due now; the scheduler sends it.
        await api.updatePost(existing.id, {
          content: textFor(existing.channelId),
          media: media.map((m) => m.id),
          publishAt: mode === "now" ? new Date().toISOString() : when.toISOString(),
          status: mode === "draft" ? "draft" : "scheduled",
        });
      } else {
        const perChannel: Record<string, { content?: string }> = {};
        for (const [id, text] of Object.entries(overrides)) if (selected.includes(id)) perChannel[id] = { content: text };
        await api.createPost({
          channelIds: selected,
          content,
          perChannel,
          thread: thread.filter((t) => t.trim()).map((t) => ({ content: t, media: [] })),
          media: media.map((m) => m.id),
          publishAt: mode === "schedule" ? when.toISOString() : null,
          mode,
        });
      }
      toast(mode === "draft" ? "Saved as draft" : mode === "now" ? "Sending now" : `Scheduled for ${whenLabel(when)}`);
      postsChanged();
      onClose();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setSaving(false);
    }
  };

  const remove = async () => {
    if (!existing) return;
    if (!confirmDelete) {
      setConfirmDelete(true);
      return;
    }
    setSaving(true);
    try {
      await api.deletePost(existing.id);
      toast("Post deleted");
      postsChanged();
      onClose();
    } catch (e) {
      setError((e as Error).message);
      setSaving(false);
    }
  };

  const title = editing ? (readOnly ? "Published post" : "Edit post") : "New post";
  const loading = editing && !existing && !loadError;

  return (
    <Modal label={title} onClose={onClose} className="h-[min(760px,100%)] w-[min(1120px,100%)]">
      <ModalHeader title={title} onClose={onClose}>
        {existing && (
          <span className="flex items-center gap-1.5 text-muted">
            <StatusDot status={existing.status} />
            {STATUS_LABEL[existing.status]}
          </span>
        )}
      </ModalHeader>

      {loading ? (
        <div className="flex flex-1 items-center justify-center">
          <Spinner label="Opening post" />
        </div>
      ) : loadError ? (
        <div className="p-6">
          <ErrorNote message={`Couldn’t open this post. ${loadError}`} />
        </div>
      ) : (
        <>
          <div className="flex min-h-0 flex-1">
            {/* ------------------------------------------------ editor */}
            <div className="scroll-quiet flex min-w-0 flex-1 flex-col gap-5 overflow-y-auto px-6 py-5">
              {existing?.status === "failed" && existing.error && <ErrorNote message={existing.error} />}
              {readOnly && (
                <p className="rounded-[8px] border border-line px-3 py-2.5 text-muted">
                  This post is already live. Changes here won’t update it on the platform.
                  {existing?.releaseUrl && (
                    <a href={existing.releaseUrl} target="_blank" rel="noreferrer" className="ml-2 inline-flex items-center gap-1 text-ink underline underline-offset-2">
                      View post <ExternalLink size={12} aria-hidden />
                    </a>
                  )}
                </p>
              )}

              <ChannelPicker channels={channels ?? []} selected={selected} onToggle={toggleChannel} locked={editing} />

              <div className="rounded-[8px] border border-line focus-within:border-line-strong">
                {selectedChannels.length > 1 && (
                  <div role="tablist" aria-label="Edit text for" className="scroll-quiet flex items-center gap-1 overflow-x-auto border-b border-line px-2 pt-1.5">
                    <TabButton active={tab === SHARED} onClick={() => setTab(SHARED)}>
                      All channels
                    </TabButton>
                    {selectedChannels.map((c) => (
                      <TabButton key={c.id} active={tab === c.id} onClick={() => setTab(c.id)}>
                        <PlatformMark provider={c.provider} size={13} />
                        {c.name}
                        {overrides[c.id] !== undefined && <span className="h-1.5 w-1.5 rounded-full bg-st-scheduled" title="Has its own text" />}
                      </TabButton>
                    ))}
                  </div>
                )}
                <PostEditor
                  value={activeText}
                  onChange={setActiveText}
                  limit={activeLimit}
                  autoFocus={!editing}
                  readOnly={readOnly}
                  aria-label={tab === SHARED ? "Post text" : `Text for ${selectedChannels.find((c) => c.id === tab)?.name}`}
                  aria-describedby="composer-counts"
                  placeholder={tab === SHARED ? "What do you want to share?" : "Write a version just for this channel"}
                />
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-line px-3.5 py-2" id="composer-counts">
                  {tab !== SHARED && (
                    <span className="mr-auto text-[12px] text-muted">
                      {overrides[tab] !== undefined ? (
                        <>
                          Own text for this channel.{" "}
                          <button
                            type="button"
                            className="text-ink underline underline-offset-2"
                            onClick={() =>
                              setOverrides((o) => {
                                const n = { ...o };
                                delete n[tab];
                                return n;
                              })
                            }
                          >
                            Use shared text
                          </button>
                        </>
                      ) : (
                        "Uses the shared text. Edit here to change it for this channel only."
                      )}
                    </span>
                  )}
                  <span className="flex-1" />
                  {counts
                    .filter((c) => tab === SHARED || c.channel.id === tab)
                    .map((c) => (
                      <span
                        key={c.channel.id}
                        className={`flex items-center gap-1.5 text-[12px] tabular-nums ${c.over > 0 ? "font-medium text-st-failed" : "text-muted"}`}
                        title={`${c.channel.name}: ${c.n} of ${c.max} characters`}
                      >
                        <PlatformMark provider={c.channel.provider} size={12} />
                        {c.over > 0 ? `${c.over} over` : c.max === Infinity ? c.n : `${c.n} / ${c.max.toLocaleString()}`}
                      </span>
                    ))}
                </div>
              </div>

              <MediaSection media={media} onChange={setMedia} disabled={readOnly} />

              {!editing && (
                <section aria-label={threadLabel} className="flex flex-col gap-2">
                  <h3 className="text-[12px] font-medium text-muted">{threadLabel}</h3>
                  {thread.map((t, i) => (
                    <div key={i} className="flex items-start gap-2">
                      <div className="flex-1 rounded-[8px] border border-line focus-within:border-line-strong">
                        <PostEditor
                          value={t}
                          onChange={(v) => setThread((th) => th.map((x, j) => (j === i ? v : x)))}
                          minHeight={64}
                          aria-label={supportsThreads ? `Thread post ${i + 2}` : "First comment"}
                          placeholder={supportsThreads ? "Continue the thread" : "Add a first comment"}
                        />
                      </div>
                      <IconButton label="Remove" onClick={() => setThread((th) => th.filter((_, j) => j !== i))} className="mt-1.5">
                        <X size={15} />
                      </IconButton>
                    </div>
                  ))}
                  {(supportsThreads || thread.length === 0) && (
                    <button
                      type="button"
                      onClick={() => setThread((th) => [...th, ""])}
                      className="flex h-8 items-center gap-1.5 self-start rounded-[6px] px-2 text-muted hover:bg-hover hover:text-ink"
                    >
                      <Plus size={14} aria-hidden />
                      {supportsThreads ? (thread.length ? "Add another post" : "Add a second post to make a thread") : "Add a first comment"}
                    </button>
                  )}
                </section>
              )}

              {error && <ErrorNote message={error} />}
            </div>

            {/* ------------------------------------------------ preview */}
            <aside aria-label="Preview" className="scroll-quiet flex w-[400px] shrink-0 flex-col gap-3 overflow-y-auto border-l border-line bg-side px-5 py-5">
              <div className="flex items-center justify-between">
                <h3 className="text-[12px] font-medium text-muted">Preview</h3>
                {selectedChannels.length > 1 && (
                  <div className="flex items-center gap-1" role="radiogroup" aria-label="Preview channel">
                    {selectedChannels.map((c) => (
                      <button
                        key={c.id}
                        type="button"
                        role="radio"
                        aria-checked={previewId === c.id}
                        aria-label={`Preview for ${c.name}`}
                        onClick={() => setPreviewChannel(c.id)}
                        className={`rounded-full p-0.5 ${previewId === c.id ? "ring-1 ring-ink" : "opacity-50 hover:opacity-100"}`}
                      >
                        <Avatar channel={c} size={20} />
                      </button>
                    ))}
                  </div>
                )}
              </div>
              {preview ? (
                <Preview
                  channel={preview}
                  info={infoFor(preview)}
                  text={textFor(preview.id)}
                  media={media}
                  thread={thread.filter((t) => t.trim())}
                  when={mode === "schedule" ? when : new Date()}
                />
              ) : (
                <p className="py-10 text-center text-muted">Choose a channel to see how the post will look.</p>
              )}
            </aside>
          </div>

          {/* ------------------------------------------------ footer */}
          <footer className="flex min-h-14 shrink-0 flex-wrap items-center gap-3 border-t border-line px-4 py-2.5">
            {existing && !readOnly && (
              <Button variant={confirmDelete ? "danger" : "ghost"} onClick={remove} disabled={saving} onBlur={() => setConfirmDelete(false)}>
                <Trash2 size={14} aria-hidden />
                {confirmDelete ? "Click again to delete" : "Delete"}
              </Button>
            )}
            <SendFromLine channels={selectedChannels} existing={existing} mode={mode} when={when} />
            <div className="flex-1" />
            {!readOnly && (
              <>
                <Segmented
                  label="When to post"
                  value={mode}
                  onChange={setMode}
                  options={[
                    { value: "schedule", label: "Schedule" },
                    { value: "now", label: "Post now" },
                    { value: "draft", label: "Draft" },
                  ]}
                />
                {mode === "schedule" && <DateTimeInput value={when} onChange={setWhen} invalid={past} />}
                <Button variant="primary" onClick={submit} busy={saving} disabled={!!blocker} title={blocker ?? undefined}>
                  {mode === "draft" ? "Save draft" : mode === "now" ? "Post now" : editing ? "Save" : "Schedule"}
                </Button>
              </>
            )}
            {readOnly && <Button onClick={onClose}>Close</Button>}
          </footer>
          {blocker && !readOnly && (selected.length > 0 || editing) && !empty && (
            <p className="-mt-1 px-4 pb-2.5 text-right text-[12px] text-st-failed" role="status">
              {blocker}
            </p>
          )}
        </>
      )}
    </Modal>
  );
}

// ---------------------------------------------------------------- parts

function TabButton({ active, onClick, children }: { active: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      role="tab"
      aria-selected={active}
      onClick={onClick}
      className={`-mb-px flex h-8 shrink-0 items-center gap-1.5 border-b-2 px-2 text-[12px] font-medium whitespace-nowrap ${active ? "border-ink text-ink" : "border-transparent text-muted hover:text-ink"}`}
    >
      {children}
    </button>
  );
}

function ChannelPicker({ channels, selected, onToggle, locked }: { channels: Channel[]; selected: string[]; onToggle: (id: string) => void; locked: boolean }) {
  const shown = locked ? channels.filter((c) => selected.includes(c.id)) : channels;
  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-2 text-[12px] font-medium text-muted">{locked ? "Channel" : "Post to"}</legend>
      <div className="flex flex-wrap gap-2">
        {shown.map((c) => {
          const on = selected.includes(c.id);
          return (
            <button
              key={c.id}
              type="button"
              aria-pressed={on}
              disabled={locked || c.disabled}
              onClick={() => onToggle(c.id)}
              className={`flex h-9 items-center gap-2 rounded-full border py-1 pr-3 pl-1 transition-colors ${on ? "border-ink bg-white" : "border-line text-muted hover:border-line-strong"} ${locked ? "cursor-default" : ""}`}
            >
              <span className={on ? "" : "opacity-45 grayscale"}>
                <Avatar channel={c} size={26} />
              </span>
              <span className={on ? "text-ink" : ""}>{c.name}</span>
            </button>
          );
        })}
      </div>
    </fieldset>
  );
}

const toRef = (m: Media): MediaRef => ({ id: m.id, path: m.path, mime: m.mime, alt: m.alt ?? null });

function MediaSection({ media, onChange, disabled }: { media: MediaRef[]; onChange: (m: MediaRef[]) => void; disabled?: boolean }) {
  const [open, setOpen] = useState(false);
  const [library, setLibrary] = useState<Media[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open && !library) api.listMedia().then(setLibrary).catch((e: Error) => setError(e.message));
  }, [open, library]);

  const add = (m: Media) => {
    if (!media.some((x) => x.id === m.id)) onChange([...media, toRef(m)]);
  };

  const upload = async () => {
    setError(null);
    try {
      const added = await api.pickAndImportMedia();
      if (!added.length) return;
      onChange([...media, ...added.map(toRef)]);
      setLibrary(null);
    } catch (e) {
      setError((e as Error).message);
    }
  };

  return (
    <section aria-label="Media" className="flex flex-col gap-2">
      <h3 className="text-[12px] font-medium text-muted">Media</h3>
      <div className="flex flex-wrap gap-2">
        {media.map((m) => (
          <div key={m.id} className="group relative h-[72px] w-[72px]">
            <img src={api.mediaUrl(m)} alt="" className="h-full w-full rounded-[8px] border border-line object-cover" />
            {!disabled && (
              <button
                type="button"
                aria-label="Remove from post"
                onClick={() => onChange(media.filter((x) => x.id !== m.id))}
                className="absolute -top-1.5 -right-1.5 flex h-5 w-5 items-center justify-center rounded-full bg-ink text-white opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
              >
                <X size={11} />
              </button>
            )}
          </div>
        ))}
        {!disabled && (
          <button
            type="button"
            onClick={() => setOpen((o) => !o)}
            aria-expanded={open}
            aria-label="Add media"
            className="flex h-[72px] w-[72px] flex-col items-center justify-center gap-1 rounded-[8px] border border-dashed border-line-strong text-[11px] text-muted hover:border-ink hover:text-ink"
          >
            <Plus size={16} aria-hidden />
            Add
          </button>
        )}
      </div>
      {open && (
        <div className="anim-fade rounded-[8px] border border-line p-3">
          <div className="mb-2 flex items-center justify-between">
            <p className="text-[12px] text-muted">From your library</p>
            <Button size="sm" variant="ghost" onClick={() => void upload()}>
              <Upload size={13} aria-hidden />
              Upload from computer
            </Button>
          </div>
          {error && <p className="mb-2 text-[12px] text-st-failed">{error}</p>}
          {!library ? (
            <Spinner />
          ) : library.length === 0 ? (
            <p className="text-muted">Your library is empty. Upload a photo or video to use it here.</p>
          ) : (
            <div className="grid grid-cols-[repeat(auto-fill,minmax(56px,1fr))] gap-1.5">
              {library.map((m) => {
                const on = media.some((x) => x.id === m.id);
                return (
                  <button
                    key={m.id}
                    type="button"
                    aria-pressed={on}
                    aria-label={m.alt ?? `Media from ${format(new Date(m.createdAt), "d MMM")}`}
                    onClick={() => (on ? onChange(media.filter((x) => x.id !== m.id)) : add(m))}
                    className={`aspect-square overflow-hidden rounded-[6px] ${on ? "ring-2 ring-ink ring-offset-1" : "hover:opacity-80"}`}
                  >
                    <img src={api.mediaUrl(m)} alt="" className="h-full w-full object-cover" />
                  </button>
                );
              })}
            </div>
          )}
        </div>
      )}
    </section>
  );
}

function DateTimeInput({ value, onChange, invalid }: { value: Date; onChange: (d: Date) => void; invalid?: boolean }) {
  const dateId = useId();
  const timeId = useId();
  const cls = `h-8 rounded-[6px] border bg-white px-2 text-[13px] outline-none focus:border-ink ${invalid ? "border-st-failed" : "border-line-strong"}`;
  return (
    <div className="flex items-center gap-1.5">
      <label htmlFor={dateId} className="sr-only">
        Date
      </label>
      <input
        id={dateId}
        type="date"
        className={cls}
        value={format(value, "yyyy-MM-dd")}
        onChange={(e) => {
          if (!e.target.value) return;
          const [y, m, d] = e.target.value.split("-").map(Number);
          const n = new Date(value);
          n.setFullYear(y, m - 1, d);
          onChange(n);
        }}
      />
      <label htmlFor={timeId} className="sr-only">
        Time
      </label>
      <input
        id={timeId}
        type="time"
        className={cls}
        value={format(value, "HH:mm")}
        onChange={(e) => {
          if (!e.target.value) return;
          const [h, mi] = e.target.value.split(":").map(Number);
          const n = new Date(value);
          n.setHours(h, mi, 0, 0);
          onChange(n);
        }}
      />
    </div>
  );
}

const SEND_FROM: Record<SendFrom, { icon: ReactNode; label: string }> = {
  this_computer: { icon: <Laptop size={14} aria-hidden />, label: "this computer" },
  platform: { icon: <Server size={14} aria-hidden />, label: "the platform" },
  cloud: { icon: <Cloud size={14} aria-hidden />, label: "Posta cloud" },
};

function SendFromLine({ channels, existing, mode, when }: { channels: Channel[]; existing: Post | null; mode: PostMode; when: Date }) {
  const { provider } = useStore();
  if (mode === "draft" || !channels.length) return null;
  const groups = new Map<SendFrom, Channel[]>();
  for (const c of channels) {
    const from = existing ? existing.sendFrom : api.expectedSendFrom(c.provider);
    groups.set(from, [...(groups.get(from) ?? []), c]);
  }
  const needsComputer = groups.has("this_computer") && mode === "schedule";
  const parts = [...groups.entries()].map(([from, list]) => {
    const names = list.map((c) => provider(c.provider)?.name ?? c.provider);
    const unique = [...new Set(names)].join(", ");
    return { from, text: groups.size > 1 ? `${unique} from ${SEND_FROM[from].label}` : `Sends from ${SEND_FROM[from].label}` };
  });
  return (
    <p className="flex min-w-0 items-center gap-2 text-[12px] text-muted">
      {SEND_FROM[parts[0].from].icon}
      <span className="truncate">
        {groups.size > 1 ? `Sends: ${parts.map((p) => p.text).join("; ")}` : parts[0].text}
        {needsComputer && `. Keep it on and awake ${whenLabel(when)}.`}
      </span>
    </p>
  );
}

// ---------------------------------------------------------------- preview

function Preview({ channel, info, text, media, thread, when }: { channel: Channel; info?: ProviderInfo; text: string; media: MediaRef[]; thread: string[]; when: Date }) {
  const handle = channel.username ? (channel.provider === "x" || channel.provider === "bluesky" ? `@${channel.username}` : channel.username) : info?.name;
  const isComment = !info?.supportsThreads;
  const body = (t: string) =>
    t ? <p className="text-[14px] leading-[1.5] whitespace-pre-wrap break-words">{t}</p> : <p className="text-[14px] text-faint">Your post will appear here.</p>;

  return (
    <div className="flex flex-col gap-0">
      <article className="rounded-[10px] border border-line bg-white p-4">
        <div className="flex gap-3">
          <div className="flex flex-col items-center">
            <Avatar channel={channel} size={36} badge={false} />
            {!isComment && thread.length > 0 && <span className="mt-1.5 w-px flex-1 bg-line-strong" />}
          </div>
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-1.5 text-[13px]">
              <span className="truncate font-semibold">{channel.name}</span>
              <span className="truncate text-muted">{handle}</span>
              <span className="text-muted">· {format(when, "d MMM")}</span>
              <span className="flex-1" />
              <PlatformMark provider={channel.provider} size={14} />
            </div>
            <div className="mt-1">{body(text)}</div>
            {media.length > 0 && (
              <div className={`mt-3 grid gap-1 overflow-hidden rounded-[10px] border border-line ${media.length > 1 ? "grid-cols-2" : ""}`}>
                {media.slice(0, 4).map((m) => (
                  <img key={m.id} src={api.mediaUrl(m)} alt="" className={`w-full object-cover ${media.length > 1 ? "aspect-square" : "aspect-[4/3]"}`} />
                ))}
              </div>
            )}
            {!isComment &&
              thread.map((t, i) => (
                <div key={i} className="mt-4 border-t border-line pt-3">
                  {body(t)}
                </div>
              ))}
          </div>
        </div>
      </article>
      {isComment && thread[0] && (
        <div className="mt-2 ml-6 flex gap-2.5 rounded-[10px] border border-line bg-white p-3">
          <Avatar channel={channel} size={24} badge={false} />
          <div className="min-w-0">
            <p className="text-[12px] font-semibold">{channel.name}</p>
            <p className="text-[13px] whitespace-pre-wrap break-words">{thread[0]}</p>
          </div>
        </div>
      )}
      {info && (
        <p className="mt-3 text-[12px] text-faint">
          {info.name} allows {info.maxLength.toLocaleString()} characters{info.supportsThreads ? " per post" : ""}.
        </p>
      )}
    </div>
  );
}
