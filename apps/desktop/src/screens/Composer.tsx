import { ThreadStatusList } from "../components/ThreadStatus";
import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { coreMessage, coreText, errorText, t, tr } from "../i18n";
import { formatDate, formatNumber } from "../i18n/format";
import { defaultPostTime, isTodayZoned, isTomorrowZoned, nowZoned, unzoned, zoned } from "../lib/zone";
import { Add01Icon, Alert02Icon, ArrowDown01Icon, ArrowDown02Icon, ArrowUp02Icon, Cancel01Icon, ChartLineData01Icon, Copy01Icon, Delete02Icon, LaptopIcon, LinkSquare02Icon, RepeatIcon, SentIcon, Tick02Icon, Upload04Icon, Video01Icon } from "../components/icons";
import * as api from "../lib/api";
import { navigate, useStore } from "../lib/store";
import type { Attempt, Channel, ChannelProblem, CopyKind, Held, Media, MediaRef, NewPost, Post, PostMode, PostSet, ProviderInfo, Repeat, SendFrom, Series, SettingField, ThreadEdit } from "../lib/types";
import { LibraryInsert, SaveAsSet, useMenu, useMenuSide, RepeatDetails, RepeatPicker, TagsField, autoSignature } from "../components/Library";
import { repeatPhrase, repeatProblem } from "../lib/repeat";
import { PlatformMark } from "../lib/platforms";
import { isTestArea, noBoards, platformLabel } from "../lib/pinterest";
import { useChoices } from "../components/useChoices";
import { countStored, isBlank, toEditorHtml, type MentionTarget } from "../lib/text";
import { PostEditor, type MentionSetup } from "../components/PostEditor";
import { PlatformPreview } from "../components/Previews";
import { Avatar, Button, ErrorNote, IconButton, MediaThumb, Modal, ModalHeader, statusLabel, Segmented, Spinner, StatusDot, useToast, TestAreaTag } from "../components/ui";
import type { ComposerRequest } from "./Calendar";
import { NextFreeSlotButton } from "../components/ChannelOrg";
import { DateTimePicker } from "../components/DateTimePicker";
import { PostStatistics } from "../components/PostStatistics";
import { AiTools } from "../components/AiTools";
import { MediaDetails, MediaDetailsButton } from "../components/MediaDetails";
import { ThreadMerge } from "../components/ThreadMerge";
import { ShortenLinksOption, linksIn } from "../components/LinkOptions";
import { SHORTEN_SETTING } from "../lib/composerTypes";
import { PostPlugs, PostPlugsStatus } from "../components/PostPlugs";
import { EditLivePost, PlatformPostsPanel } from "../components/PlatformPosts";
import { shortWhen } from "../components/MovePost";
import { UploadStatus, uploadLabel } from "../components/Upload";
import { VideoKindLine } from "../components/VideoKind";
import { isLocked } from "../lib/uploads";
import { MAX_TAGS, tagsLength, uploadNote } from "../lib/youtube";
import type { Editor } from "@tiptap/react";

const SHARED = "__shared__";

type Settings = Record<string, unknown>;

/** A thread reply as the composer edits it. `key` is only for React. */
interface Reply extends ThreadEdit {
  key: string;
}

let replyKey = 0;
const newReply = (content = "", delayMinutes = 0, id: string | null = null, media: string[] = []): Reply => ({
  key: `r${++replyKey}`,
  id,
  content,
  media,
  delayMinutes,
});
const replySignature = (rs: Reply[]) => JSON.stringify(rs.map(({ id, content, media, delayMinutes }) => [id, content, media, delayMinutes]));

/** The parts of a post that closing could lose, as one comparable string. */
const snapshotOf = (content: string, overrides: Record<string, string>, media: string[], replies: Reply[], tags: string[]) =>
  JSON.stringify([isBlank(content) ? "" : content, Object.entries(overrides).filter(([, v]) => !isBlank(v)), media, replySignature(replies.filter((r) => !isBlank(r.content) || r.media.length)), tags]);

function defaultTime(at?: Date) {
  return at ?? defaultPostTime();
}

function whenLabel(d: Date) {
  if (isTodayZoned(d)) return t("composer.whenToday", { time: formatDate(d, "HH:mm") });
  if (isTomorrowZoned(d)) return t("composer.whenTomorrow", { time: formatDate(d, "HH:mm") });
  return formatDate(d, "EEE d MMM 'at' HH:mm");
}

/** Initial values of a provider's setting fields: only the defaults it gives. */
function initialSettings(fields: SettingField[]): Settings {
  const out: Settings = {};
  for (const f of fields) if (f.defaultValue !== undefined && f.defaultValue !== null) out[f.key] = f.defaultValue;
  return out;
}

export function Composer({ request, onClose, onOpen }: { request: ComposerRequest; onClose: () => void; onOpen?: (r: ComposerRequest) => void }) {
  const { channels, providers, provider, postsChanged, postsVersion, inGroup, land } = useStore();
  const toast = useToast();
  const editing = !!request.postId;

  const [existing, setExisting] = useState<Post | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  const [selected, setSelected] = useState<string[]>(() =>
    request.channelIds ??
    (channels ?? [])
      .filter((c) => !c.disabled && !c.needsReconnect && inGroup(c))
      .map((c) => c.id)
      .slice(0, 2),
  );
  const [content, setContent] = useState("");
  const [overrides, setOverrides] = useState<Record<string, string>>({});
  const [tab, setTab] = useState<string>(SHARED);
  const [media, setMedia] = useState<MediaRef[]>([]);
  const [replies, setReplies] = useState<Reply[]>([]);
  const loadedReplies = useRef<string>(replySignature([]));
  const [settings, setSettings] = useState<Record<string, Settings>>({});
  const [mode, setMode] = useState<PostMode>("schedule");
  const [when, setWhen] = useState<Date>(() => defaultTime(request.at));
  const [previewChannel, setPreviewChannel] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** The last save failed because a storage bucket is needed. */
  const [hostingRefused, setHostingRefused] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  /** The saved thread as it is now, for each post's own status. Read again on every change. */
  const [chain, setChain] = useState<Post[]>([]);
  const [tags, setTags] = useState<string[]>([]);
  const [editor, setEditor] = useState<Editor | null>(null);
  const loadedTags = useRef("[]");
  /** How a new scheduled post repeats; null: it doesn't. */
  const [repeat, setRepeat] = useState<Repeat | null>(null);
  /** The recurring post an existing post belongs to. */
  const [series, setSeries] = useState<Series | null>(null);
  const [confirmStop, setConfirmStop] = useState(false);
  const autoSigned = useRef(false);
  /** What the post was when it opened (or got its signature), to tell whether closing would lose work. */
  const baseline = useRef<string | null>(null);
  /** Closing was asked for with unsaved changes that can't be kept as a draft; runs `after` on Discard. */
  const [confirmClose, setConfirmClose] = useState<{ after?: () => void } | null>(null);

  // Load an existing post, with the rest of its thread.
  useEffect(() => {
    if (!request.postId) return;
    api
      .threadOf(request.postId)
      .then((chain) => {
        const p = chain[0];
        setExisting(p);
        setSelected([p.channelId]);
        setContent(p.content);
        setMedia(p.media);
        const rs = chain.slice(1).map((r) =>
          newReply(
            r.content,
            r.delayMinutes ?? 0,
            r.id,
            r.media.map((m) => m.id),
          ),
        );
        setReplies(rs);
        loadedReplies.current = replySignature(rs);
        baseline.current = snapshotOf(p.content, {}, p.media.map((m) => m.id), rs, p.tags ?? []);
        if (p.settings && typeof p.settings === "object" && Object.keys(p.settings).length) setSettings({ [p.channelId]: p.settings as Settings });
        const ahead = !!p.publishAt && new Date(p.publishAt).getTime() > Date.now();
        // Sent now and still uploading: a saved change goes out now too.
        setMode(p.status === "draft" ? "draft" : p.status === "publishing" && !ahead ? "now" : "schedule");
        setTags(p.tags ?? []);
        loadedTags.current = JSON.stringify(p.tags ?? []);
        if (p.seriesId) api.getSeries(p.seriesId).then(setSeries).catch(() => setSeries(null));
        // A failed or missed post keeps its old time only if that is still ahead.
        if (p.publishAt && ahead) setWhen(zoned(p.publishAt));
        else setWhen(defaultTime());
      })
      .catch((e: Error) => setLoadError(errorText(e)));
  }, [request.postId]);

  // Statuses move while the window is open (a reply goes out after the post before it).
  useEffect(() => {
    if (!request.postId) return;
    let live = true;
    api
      .threadOf(request.postId)
      .then((c) => live && setChain(c))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [request.postId, postsVersion]);

  const selectedChannels = useMemo(
    () => selected.map((id) => channels?.find((c) => c.id === id)).filter((c): c is Channel => !!c),
    [selected, channels],
  );
  const infoFor = (c: Channel): ProviderInfo | undefined => provider(c.provider);
  const platformOf = (c: Channel): string => infoFor(c)?.name ?? c.provider;
  /** A channel's short name among the chosen ones: its platform, with its name only when two share a platform. */
  const shortName = (c: Channel): string => (selectedChannels.filter((o) => o.provider === c.provider).length > 1 ? `${platformOf(c)} · ${c.name}` : platformOf(c));

  // A new post starts with the signature set to be added on its own (Postiz's auto-add).
  useEffect(() => {
    if (editing || autoSigned.current || request.setId || request.draft) return;
    autoSigned.current = true;
    api
      .listSignatures()
      .then((sigs) => {
        const sig = autoSignature(sigs, selected);
        if (sig)
          setContent((c) => {
            if (!isBlank(c)) return c;
            const signed = "<p></p>" + toEditorHtml(sig.content);
            baseline.current = snapshotOf(signed, {}, [], [], []);
            return signed;
          });
      })
      .catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /** Adds library text to the text in the current tab: a template fills an empty text, a signature goes at the end. */
  const insertText = (text: string) => {
    const add = toEditorHtml(text);
    const join = (cur: string) => (isBlank(cur) ? add : toEditorHtml(cur) + add);
    if (tab === SHARED) setContent(join);
    else setOverrides((o) => ({ ...o, [tab]: join(o[tab] ?? content) }));
  };

  /** Starts the post from a saved set (channels that no longer exist are left out). */
  const loadSet = (set: PostSet) => {
    const known = new Set((channels ?? []).map((c) => c.id));
    const ids = set.post.channelIds.filter((id) => known.has(id));
    setSelected(ids);
    setTab(SHARED);
    setContent(set.post.content);
    const ov: Record<string, string> = {};
    const st: Record<string, Settings> = {};
    for (const [id, o] of Object.entries(set.post.perChannel ?? {})) {
      if (!known.has(id)) continue;
      if (o.content != null) ov[id] = o.content;
      if (o.settings && typeof o.settings === "object") st[id] = o.settings as Settings;
    }
    setOverrides(ov);
    setSettings(st);
    setReplies((set.post.thread ?? []).map((t) => newReply(t.content, t.delayMinutes ?? 0, null, t.media ?? [])));
    api
      .listMedia()
      .then((all) =>
        setMedia(
          (set.post.media ?? [])
            .map((id) => all.find((m) => m.id === id))
            .filter((m): m is Media => !!m)
            .map(toRef),
        ),
      )
      .catch(() => {});
    setTags(set.post.tags ?? []);
    if (ids.length < set.post.channelIds.length) toast(t("composer.setChannelsRemoved"));
  };

  useEffect(() => {
    if (!request.setId) return;
    api
      .listSets()
      .then((all) => {
        const s = all.find((x) => x.id === request.setId);
        if (s) loadSet(s);
      })
      .catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [request.setId]);

  // A draft from the assistant: filled in like a saved set.
  useEffect(() => {
    const d = request.draft;
    if (!d) return;
    const now = new Date().toISOString();
    loadSet({ id: "", name: "", createdAt: now, updatedAt: now, post: { ...d, content: toEditorHtml(d.content) } });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Setting fields per provider, as each provider supplies them.
  const fields = useProviderSettings(selectedChannels.map((c) => c.provider));
  // Fill in defaults the first time a channel's fields arrive.
  useEffect(() => {
    setSettings((s) => {
      let next = s;
      for (const c of selectedChannels) {
        const f = fields[c.provider];
        // A channel with only the shorten option set still gets its defaults.
        if (f && (!next[c.id] || Object.keys(next[c.id]).every((k) => k === SHORTEN_SETTING))) next = { ...next, [c.id]: { ...initialSettings(f), ...next[c.id] } };
      }
      return next;
    });
  }, [fields, selectedChannels]);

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

  // Mentions count as each platform gets them (an X handle, LinkedIn's markup, or @Name).
  const targetFor = (c: Channel): MentionTarget => ({ platform: c.provider, format: infoFor(c)?.mentionFormat });
  const counts = selectedChannels.map((c) => {
    const max = infoFor(c)?.maxLength ?? Infinity;
    const n = countStored(textFor(c.id), targetFor(c));
    return { channel: c, n, max, over: n - max };
  });
  // What `@` offers in the text being edited, and in the thread replies (which go to every channel).
  const activeTargets = tab === SHARED ? selectedChannels.filter((c) => overrides[c.id] === undefined) : selectedChannels.filter((c) => c.id === tab);
  const activeMentions = mentionSetup(activeTargets, infoFor);
  const replyMentions = mentionSetup(selectedChannels, infoFor);
  /** A reply's longest count over the channels it goes to. */
  const replyCount = (content: string) => Math.max(0, ...selectedChannels.map((c) => countStored(content, targetFor(c))));
  const overflowing = counts.filter((c) => c.over > 0);

  const threadless = selectedChannels.filter((c) => !infoFor(c)?.supportsThreads);
  const canThread = selectedChannels.length > 0 && threadless.length === 0;
  const replyLimit = useMemo(() => {
    const limits = selectedChannels.map((c) => infoFor(c)?.maxLength).filter((n): n is number => !!n);
    return limits.length ? Math.min(...limits) : undefined;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedChannels, providers]);
  const overReplies = replyLimit ? replies.filter((r) => replyCount(r.content) > replyLimit) : [];

  const previewId = previewChannel && selected.includes(previewChannel) ? previewChannel : tab !== SHARED ? tab : selected[0];
  const preview = selectedChannels.find((c) => c.id === previewId);

  // The post as it is now: an upload moves on, and ends, while the window is open.
  const current = chain.find((p) => p.id === existing?.id) ?? existing;
  const readOnly = !!existing && isLocked(existing, current ?? existing);
  const upload = current?.status === "publishing" ? current.upload : null;
  // Whether the platform already has the post, and what deleting it does there.
  const [held, setHeld] = useState<Held | null>(null);
  const waitingId = current?.status === "scheduled" ? current.id : null;
  useEffect(() => {
    if (!waitingId) {
      setHeld(null);
      return;
    }
    let live = true;
    api
      .heldBy(waitingId)
      .then((h) => live && setHeld(h))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [waitingId, postsVersion]);
  // Statistics: a published first post on a platform that has post statistics.
  const [showStats, setShowStats] = useState(false);
  const statsChannel = existing ? channels?.find((c) => c.id === existing.channelId) : undefined;
  const statsInfo = statsChannel ? provider(statsChannel.provider) : undefined;
  const canShowStats =
    existing?.status === "published" &&
    !existing.parentId &&
    !!statsChannel &&
    (!!statsInfo?.analytics?.posts || (existing.settings as Settings | null)?.[SHORTEN_SETTING] === true);
  const past = mode === "schedule" && unzoned(when).getTime() < Date.now() - 60_000;
  const empty = isBlank(content) && !media.length && Object.values(overrides).every((v) => isBlank(v));

  // "Shorten links when sending" (0.13): a setting on every chosen channel's post.
  const shorten = selected.length > 0 && selected.every((id) => settings[id]?.[SHORTEN_SETTING] === true);
  const setShorten = (on: boolean) =>
    setSettings((s) => {
      const next = { ...s };
      for (const id of selected) {
        const v = { ...(next[id] ?? {}) };
        if (on) v[SHORTEN_SETTING] = true;
        else delete v[SHORTEN_SETTING];
        next[id] = v;
      }
      return next;
    });

  // Merge the thread into the first post (0.13), with Undo.
  const mergeThread = async (merged: string) => {
    const before = { content, replies, media };
    const ids = replies.flatMap((r) => r.media).filter((id, i, all) => all.indexOf(id) === i && !media.some((m) => m.id === id));
    let moved: MediaRef[] = [];
    if (ids.length) {
      const library = await api.listMedia().catch(() => [] as Media[]);
      moved = ids.map((id) => library.find((m) => m.id === id)).filter((m): m is Media => !!m).map(toRef);
    }
    setContent(merged);
    setReplies([]);
    if (moved.length) setMedia((ms) => [...ms, ...moved]);
    setTab(SHARED);
    toast(t("composer.merged", { count: before.replies.length + 1 }), {
      label: t("common.undo"),
      onClick: () => {
        setContent(before.content);
        setReplies(before.replies);
        setMedia(before.media);
      },
    });
  };

  // The post as the core would get it. Used to check it and to say where it sends from.
  const asNewPost = (m: PostMode): NewPost => {
    const perChannel: Record<string, { content?: string; settings?: unknown }> = {};
    for (const id of selected) {
      const entry: { content?: string; settings?: unknown } = {};
      if (overrides[id] !== undefined) entry.content = overrides[id];
      if (settings[id] && Object.keys(settings[id]).length) entry.settings = settings[id];
      if (Object.keys(entry).length) perChannel[id] = entry;
    }
    return {
      channelIds: selected,
      content,
      perChannel,
      thread: replies.filter((r) => !isBlank(r.content) || r.media.length).map((r) => ({ content: r.content, media: r.media, delayMinutes: r.delayMinutes })),
      media: media.map((x) => x.id),
      publishAt: m === "schedule" ? unzoned(when).toISOString() : null,
      mode: m,
    };
  };
  const postKey = JSON.stringify(asNewPost(mode));

  // The core's checks (validate_post), one channel at a time so each problem
  // shows next to its channel. Drafts aren't checked: they can be saved as they are.
  const checking = !readOnly && mode !== "draft" && selected.length > 0 && !empty && !past;
  const problems = useDebounced(checking ? postKey : null, (key) => api.problemsByChannel(JSON.parse(key) as NewPost));
  // Where each channel's post would be sent from (predict_send_from).
  const predicted = useDebounced(!readOnly && mode !== "draft" && selected.length > 0 ? postKey : null, (key) => api.predictSendFrom(JSON.parse(key) as NewPost));
  // Too soon for a platform that holds scheduled posts (Facebook: 10 minutes):
  // ask again for just past its notice, to say a later time frees the computer.
  const holdLead = Math.max(0, ...selectedChannels.map((c) => infoFor(c)?.platformScheduling?.minLeadMinutes ?? 0));
  const minuteNow = Math.floor(Date.now() / 60_000) * 60_000;
  const lead = unzoned(when).getTime() - minuteNow;
  const laterKey =
    !readOnly && mode === "schedule" && holdLead > 0 && lead > 0 && lead < holdLead * 60_000
      ? JSON.stringify({ ...asNewPost(mode), publishAt: new Date(minuteNow + (holdLead + 2) * 60_000).toISOString() })
      : null;
  const predictedLater = useDebounced(laterKey, (key) => api.predictSendFrom(JSON.parse(key) as NewPost));
  const tooSoon = laterKey && predicted && predictedLater ? selectedChannels.filter((c) => predicted[c.id] === "this_computer" && predictedLater[c.id] === "platform") : [];

  // Media hosting: providers whose media must be at a public address (ProviderInfo.needsMediaHost).
  const hosting = useStorageConfigured();
  const hasMedia = media.length > 0 || replies.some((r) => r.media.length > 0);
  const channelProblem = (c: Channel): ChannelProblem | null => (checking ? (problems?.[c.id] ?? null) : null);
  const needsHosting = selectedChannels.filter(
    (c) => channelProblem(c)?.code === "media_host_required" || (hasMedia && hosting === false && (infoFor(c)?.needsMediaHost || hostingRefused)),
  );
  const shownProblems = selectedChannels
    .map((c) => ({ channel: c, problem: channelProblem(c) }))
    .filter((x): x is { channel: Channel; problem: ChannelProblem } => !!x.problem && x.problem.code !== "media_host_required");

  // YouTube refuses the same video twice, so a post that goes there can't repeat.
  const noRepeat = selectedChannels.filter((c) => infoFor(c)?.repeats === false);
  const repeating = !editing && mode === "schedule" && !!repeat && !noRepeat.length;
  let blocker: string | null = null;
  if (!selected.length) blocker = t("composer.blocker.noChannel");
  else if (empty) blocker = t("composer.blocker.empty");
  else if (overflowing.length)
    blocker =
      overflowing.map((o) => t("composer.blocker.overItem", { channel: o.channel.name, platform: infoFor(o.channel)?.name ?? o.channel.provider, over: String(o.over) })).join(", ") +
      t("composer.blocker.overListEnd");
  else if (overReplies.length) blocker = t("composer.blocker.replyOver", { limit: replyLimit != null ? formatNumber(replyLimit) : "" });
  else if (replies.length && !canThread) blocker = t("composer.blocker.noThread", { platforms: [...new Set(threadless.map((c) => infoFor(c)?.name ?? c.provider))].join(", ") });
  else if (past) blocker = t("composer.blocker.past");
  else if (repeating && repeatProblem(repeat!)) blocker = repeatProblem(repeat!);
  else if (mode !== "draft" && needsHosting.length) blocker = t("composer.blocker.needsHosting");
  else if (shownProblems.length) blocker = coreText(shownProblems[0].problem.code, shownProblems[0].problem.message, shownProblems[0].problem.coded).replace(/\.?$/, ".");

  const toggleChannel = (id: string) => {
    if (editing) return;
    setSelected((s) => (s.includes(id) ? s.filter((x) => x !== id) : [...s, id]));
    if (tab === id) setTab(SHARED);
  };

  const submit = async () => {
    if (blocker) return;
    setSaving(true);
    setError(null);
    setHostingRefused(false);
    try {
      /** The new or saved first posts, to show them landing on the calendar. */
      let landedIds: string[] = [];
      let undo: (() => void) | null = null;
      if (existing) {
        landedIds = [existing.id];
        // The thread first: if a change can't be saved yet, nothing is written.
        if (replySignature(replies) !== loadedReplies.current) {
          await api.saveThread(
            existing.id,
            replies.filter((r) => !isBlank(r.content) || r.media.length).map(({ id, content, media, delayMinutes }) => ({ id, content, media, delayMinutes })),
          );
        }
        // "Now" is a scheduled post due now; the scheduler sends it.
        await api.updatePost(existing.id, {
          content: textFor(existing.channelId),
          media: media.map((m) => m.id),
          ...(fields[selectedChannels[0]?.provider ?? ""] || settings[existing.channelId] ? { settings: settings[existing.channelId] ?? {} } : {}),
          publishAt: mode === "now" ? new Date().toISOString() : unzoned(when).toISOString(),
          status: mode === "draft" ? "draft" : "scheduled",
        });
        if (JSON.stringify(tags) !== loadedTags.current) await api.setPostTags(existing.id, tags);
      } else if (repeating) {
        await api.createSeries(asNewPost(mode), repeat!, tags);
      } else {
        const made = await api.createPost(asNewPost(mode));
        if (tags.length && made[0]) await api.setPostTags(made[0].id, tags);
        const roots = made.filter((p) => !p.parentId);
        landedIds = roots.map((p) => p.id);
        if (mode === "schedule")
          undo = () => {
            void Promise.all(roots.map((p) => api.deletePost(p.id)))
              .then(() => {
                postsChanged();
                toast(t("composer.toast.undone"));
              })
              .catch((e) => toast(errorText(e)));
          };
      }
      toast(
        mode === "draft"
          ? t("composer.toast.draft")
          : mode === "now"
            ? t("composer.toast.sendingNow")
            : repeating
              ? t("composer.toast.repeats", { rule: repeatPhrase(repeat!), when: whenLabel(when) })
              : t("composer.toast.scheduled", { when: whenLabel(when) }),
        undo ? { label: t("common.undo"), onClick: undo } : undefined,
      );
      postsChanged();
      if (mode !== "draft") land({ ids: landedIds, at: mode === "now" ? nowZoned() : when, seq: Date.now() });
      onClose();
    } catch (e) {
      if (api.errorCode(e) === "media_host_required") setHostingRefused(true);
      else setError(errorText(e));
    } finally {
      setSaving(false);
    }
  };

  /** Duplicate or publish again: a new linked draft, opened for editing. */
  const copy = async (kind: CopyKind) => {
    if (!existing) return;
    setSaving(true);
    setError(null);
    try {
      const made = await api.copyPost(existing.id, { kind });
      toast(kind === "republish" ? t("composer.toast.republish") : t("composer.toast.duplicated"));
      postsChanged();
      if (made[0] && onOpen) onOpen({ postId: made[0].id });
      else onClose();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setSaving(false);
    }
  };

  /** After linking, "did not go out" or a live edit: the post changed elsewhere. */
  const platformChanged = (p: Post) => {
    toast(
      p.status === "published"
        ? existing?.status === "published"
          ? t("platformPosts.toast.edited")
          : t("platformPosts.toast.linked")
        : p.status === "scheduled" && p.publishAt
          ? t("platformPosts.toast.scheduledAgain", { when: shortWhen(new Date(p.publishAt)) })
          : t("platformPosts.toast.notSent"),
    );
    postsChanged();
    onClose();
  };

  const stopRepeating = async () => {
    if (!series) return;
    if (!confirmStop) {
      setConfirmStop(true);
      return;
    }
    setSaving(true);
    try {
      const r = await api.stopSeries(series.id);
      const n = r.onPlatform.length;
      toast(n ? t("composer.toast.stoppedHeld", { count: n }) : t("composer.toast.stopped"));
      postsChanged();
      onClose();
    } catch (e) {
      setError(errorText(e));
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
      toast(replies.length ? t("composer.toast.threadDeleted") : t("composer.toast.postDeleted"));
      postsChanged();
      onClose();
    } catch (e) {
      setError(errorText(e));
      setSaving(false);
    }
  };

  const title = editing ? (readOnly ? t("composer.title.published") : t("composer.title.edit")) : t("composer.title.new");
  const loading = editing && !existing && !loadError;

  // Closing never throws work away: a new post with channels is kept as a
  // draft, anything else asks first. `after` runs once the composer is closed.
  const snapshot = snapshotOf(content, overrides, media.map((m) => m.id), replies, tags);
  const dirty = !readOnly && !loading && snapshot !== (baseline.current ?? snapshotOf("", {}, [], [], []));
  const keepsDraft = !editing && selected.length > 0;
  const requestClose = (after?: () => void) => {
    if (saving) return;
    if (!dirty) {
      onClose();
      after?.();
      return;
    }
    if (confirmClose) {
      setConfirmClose(null);
      return;
    }
    if (!keepsDraft) {
      setConfirmClose({ after });
      return;
    }
    setSaving(true);
    api
      .createPost(asNewPost("draft"))
      .then(async (made) => {
        if (tags.length && made[0]) await api.setPostTags(made[0].id, tags).catch(() => {});
        postsChanged();
        onClose();
        after?.();
        toast(t("composer.toast.keptDraft"), made[0] && onOpen ? { label: t("composer.toast.openDraft"), onClick: () => onOpen({ postId: made[0].id }) } : undefined);
      })
      .catch(() => {
        setSaving(false);
        setConfirmClose({ after });
      });
  };
  const discard = () => {
    const after = confirmClose?.after;
    setConfirmClose(null);
    onClose();
    after?.();
  };

  // ⌘↵ (Ctrl+Enter) schedules, posts or saves, whichever the button says.
  const submitRef = useRef(submit);
  submitRef.current = submit;
  const canSubmit = !readOnly && !blocker && !saving && !loading;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Enter" || !(e.metaKey || e.ctrlKey) || !canSubmit) return;
      e.preventDefault();
      void submitRef.current();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [canSubmit]);

  return (
    <>
      <Modal label={title} onClose={() => requestClose()} className="h-[min(800px,100%)] w-[min(1160px,100%)]">
        <ModalHeader title={title} onClose={() => requestClose()}>
          {existing && (
            <span className="flex items-center gap-1.5 text-muted">
              <StatusDot status={(current ?? existing).status} />
              {upload ? <span className="tabular-nums">{uploadLabel(upload)}</span> : statusLabel((current ?? existing).status)}
            </span>
          )}
          {!existing && keepsDraft && dirty && <span className="ms-auto text-[12px] text-muted">{t("composer.escKeepsDraft")}</span>}
        </ModalHeader>

        {loading ? (
          <div className="flex flex-1 items-center justify-center">
            <Spinner label={t("composer.opening")} />
          </div>
        ) : loadError ? (
          <div className="p-6">
            <ErrorNote message={t("composer.openFailed", { error: loadError })} />
          </div>
        ) : (
          <>
            <div className="flex min-h-0 flex-1">
              {/* ------------------------------------------------ editor */}
              {/* A change to a post the platform has can take a while: nothing is typed into it meanwhile. */}
              <div inert={saving && (!!upload || !!held?.deletedThere)} className="scroll-quiet flex min-w-0 flex-1 flex-col gap-5 overflow-y-auto px-6 py-5 transition-opacity inert:opacity-60">
                {upload && (
                  <div className="rounded-btn border border-line px-3 py-2.5">
                    <UploadStatus upload={upload} />
                    <p className="mt-1.5 text-[12px] text-muted">{t("upload.changing")}</p>
                  </div>
                )}
                {current?.note && (
                  <p role="note" className="rounded-btn border border-line bg-side px-3 py-2.5 text-ink-soft">
                    {coreMessage(current.note, current.noteCoded)}
                  </p>
                )}
                {existing && (existing.status === "failed" || existing.status === "needs_review") && <ProblemPanel post={existing} />}
                {existing && ["needs_review", "failed", "draft", "scheduled"].includes(existing.status) && <PlatformPostsPanel post={existing} onChanged={platformChanged} />}
                {readOnly && (
                  <p className="rounded-btn border border-line px-3 py-2.5 text-muted">
                    {t("composer.liveNote")}
                    {existing?.releaseUrl && (
                      <a href={existing.releaseUrl} target="_blank" rel="noreferrer" className="ms-2 inline-flex items-center gap-1 text-ink underline underline-offset-2">
                        {t("composer.viewPost")} <LinkSquare02Icon size={12} aria-hidden />
                      </a>
                    )}
                    {canShowStats && (
                      <button type="button" onClick={() => setShowStats(true)} className="ms-3 inline-flex items-center gap-1 text-ink underline underline-offset-2">
                        <ChartLineData01Icon size={12} aria-hidden /> {t("composer.statistics")}
                      </button>
                    )}
                    {existing && <EditLivePost post={existing} onChanged={platformChanged} />}
                  </p>
                )}

                <ChannelPicker channels={(channels ?? []).filter((c) => inGroup(c) || selected.includes(c.id))} selected={selected} onToggle={toggleChannel} locked={editing} platformOf={(c) => platformLabel(c.provider, platformOf(c))} />
                {shownProblems.length > 0 && (
                  <ul className="-mt-2 flex flex-col gap-1" aria-label={t("composer.problemsLabel")}>
                    {shownProblems.map(({ channel: c, problem }) => (
                      <li key={c.id} className="flex items-start gap-2 text-[12px] text-st-failed" role="alert">
                        <PlatformMark provider={c.provider} size={12} className="mt-[3px]" />
                        <span>
                          <span className="font-medium">{c.name}</span> · {coreText(problem.code, problem.message, problem.coded)}
                          {problem.fields?.[0] && (
                            <button type="button" onClick={() => goToSetting(c.id, problem.fields![0])} className="ms-1.5 font-medium text-ink underline underline-offset-2">
                              {t("composer.goToSetting")}
                            </button>
                          )}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}

                {series && (
                  <div className="flex items-center gap-2.5 rounded-btn border border-line bg-side px-3 py-2.5" role="note">
                    <RepeatIcon size={14} className="shrink-0" aria-hidden />
                    <p className="flex-1 text-ink-soft">
                      {series.stoppedAt ? t("composer.series.stopped") : t("composer.series.partOf", { rule: repeatPhrase(series.repeat) })}{" "}
                      {!series.stoppedAt && !readOnly && t("composer.series.thisOnly")}
                    </p>
                    {!series.stoppedAt && (
                      <Button size="sm" variant={confirmStop ? "danger" : "secondary"} onClick={() => void stopRepeating()} onBlur={() => setConfirmStop(false)} disabled={saving}>
                        {confirmStop ? t("composer.series.confirmStop") : t("composer.series.stop")}
                      </Button>
                    )}
                  </div>
                )}

                {!readOnly && (
                  <AiTools
                    toolbarStart={<LibraryInsert channels={channels ?? []} onInsert={insertText} onLoadSet={loadSet} />}
                    toolbarEnd={
                      <SaveAsSet
                        canSave={selected.length > 0 && !editing}
                        onSaveSet={async (name) => {
                          const { channelIds, content, perChannel, thread, media } = asNewPost("draft");
                          await api.saveSet({ name, post: { channelIds, content, perChannel, thread, media, tags } });
                          toast(t("composer.toast.setSaved", { name }));
                        }}
                      />
                    }
                    editor={editor}
                    text={activeText}
                    textKey={tab}
                    limit={activeLimit}
                    platforms={[...new Set(activeTargets.map((c) => infoFor(c)?.name ?? c.provider))]}
                    channelIds={selected}
                    shared={tab === SHARED}
                    canThread={canThread}
                    threadNote={selectedChannels.length ? t("composer.threadNote.cantThread", { platforms: [...new Set(threadless.map((c) => infoFor(c)?.name ?? c.provider))].join(", ") }) : t("composer.threadNote.pickChannels")}
                    hasReplies={replies.some((r) => !isBlank(r.content))}
                    hasOwnTexts={selected.some((id) => overrides[id] !== undefined)}
                    onUseDraft={(text, ids) => {
                      if (!ids) {
                        setContent(text);
                        setOverrides({});
                        setTab(SHARED);
                      } else setOverrides((o) => ({ ...o, ...Object.fromEntries(ids.map((id) => [id, text])) }));
                    }}
                    onThread={(posts) => {
                      setContent(posts[0] ?? "");
                      setOverrides({});
                      setReplies(posts.slice(1).map((p) => newReply(p)));
                    }}
                    onPicture={(m) => setMedia((ms) => [...ms, toRef(m)])}
                    onOpenSettings={() => requestClose(() => navigate({ name: "settings", tab: "ai" }))}
                  />
                )}

                <div className="rounded-btn border border-line focus-within:border-line-strong">
                  {selectedChannels.length > 1 && (
                    <div role="tablist" aria-label={t("composer.editTextFor")} className="scroll-quiet flex items-center gap-1 overflow-x-auto border-b border-line px-2 pt-1.5">
                      <TabButton active={tab === SHARED} onClick={() => setTab(SHARED)}>
                        {t("composer.allChannels")}
                      </TabButton>
                      {selectedChannels.map((c) => (
                        <TabButton key={c.id} active={tab === c.id} onClick={() => setTab(c.id)}>
                          <PlatformMark provider={c.provider} size={13} />
                          {shortName(c)}
                          {overrides[c.id] !== undefined && <span className="h-1.5 w-1.5 rounded-full bg-st-scheduled" title={t("composer.hasOwnText")} />}
                        </TabButton>
                      ))}
                    </div>
                  )}
                  <PostEditor
                    value={activeText}
                    onChange={setActiveText}
                    onEditor={setEditor}
                    limit={activeLimit}
                    autoFocus={!editing}
                    readOnly={readOnly}
                    toolbar
                    mentions={activeMentions}
                    aria-label={tab === SHARED ? t("composer.postText") : t("composer.textFor", { channel: selectedChannels.find((c) => c.id === tab)?.name ?? "" })}
                    aria-describedby="composer-counts"
                    placeholder={tab === SHARED ? t("composer.placeholder.shared") : t("composer.placeholder.own")}
                  />
                  <div className="flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-line px-3.5 py-2" id="composer-counts">
                    {tab !== SHARED && (
                      <span className="me-auto text-[12px] text-muted">
                        {overrides[tab] !== undefined ? (
                          <>
                            {t("composer.ownText")}{" "}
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
                              {t("composer.useShared")}
                            </button>
                          </>
                        ) : (
                          t("composer.usesShared")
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
                          title={t("composer.countTitle", { channel: c.channel.name, n: String(c.n), max: String(c.max) })}
                        >
                          <PlatformMark provider={c.channel.provider} size={12} />
                          {c.over > 0 ? t("composer.countOver", { over: String(c.over) }) : c.max === Infinity ? c.n : t("composer.countOfLimit", { n: String(c.n), limit: formatNumber(c.max) })}
                        </span>
                      ))}
                  </div>
                </div>

                <MediaSection media={media} onChange={setMedia} disabled={readOnly} platforms={selectedChannels.map((c) => ({ id: c.provider, name: infoFor(c)?.name ?? c.provider }))} />

                {!readOnly && (
                  <ShortenLinksOption
                    checked={shorten}
                    onChange={setShorten}
                    hasLinks={[content, ...Object.values(overrides), ...replies.map((r) => r.content)].some((text) => linksIn(text).length > 0)}
                    onLeave={requestClose}
                  />
                )}

                {repeating && <RepeatDetails value={repeat!} onChange={setRepeat} first={when} />}

                <TagsField value={tags} onChange={setTags} />

                {needsHosting.length > 0 && (
                  <div className="flex items-start gap-2.5 rounded-btn border border-line bg-side px-3 py-2.5" role="note">
                    <Alert02Icon size={14} className="mt-0.5 shrink-0 text-st-review" aria-hidden />
                    <p className="flex-1 text-ink-soft">
                      {t("composer.needsHosting", { count: needsHosting.length, platforms: [...new Set(needsHosting.map((c) => infoFor(c)?.name ?? c.provider))].join(t("composer.listAnd")) })}{" "}
                      <a
                        href="#/settings/media-hosting"
                        className="font-medium text-ink underline underline-offset-2"
                        onClick={(e) => {
                          e.preventDefault();
                          requestClose(() => navigate({ name: "settings", tab: "media-hosting" }));
                        }}
                      >
                        {t("composer.setUpHosting")}
                      </a>
                    </p>
                  </div>
                )}

                {!readOnly && (
                  <ThreadSection
                    replies={replies}
                    onChange={setReplies}
                    canThread={canThread}
                    threadless={[...new Set(threadless.map((c) => infoFor(c)?.name ?? c.provider))]}
                    limit={replyLimit}
                    hasChannels={selectedChannels.length > 0}
                    mentions={replyMentions}
                    measure={replyCount}
                  />
                )}
                {!readOnly && replies.some((r) => !isBlank(r.content) || r.media.length) && (
                  <ThreadMerge
                    first={content}
                    replies={replies.map((r) => r.content)}
                    count={replyCount}
                    limit={replyLimit}
                    ownTexts={selected.some((id) => overrides[id] !== undefined)}
                    onMerge={(merged) => void mergeThread(merged)}
                  />
                )}
                {readOnly && replies.length > 0 && (
                  <p className="text-[12px] text-muted">
                    {t("composer.threadHasPosts", { count: replies.length + 1 })}
                  </p>
                )}
                {chain.length > 1 && chain.some((p) => p.status !== "draft") && <ThreadStatusList chain={chain} />}

                {/* Every channel's settings in one box, a row each. */}
                {selectedChannels.some((c) => fields[c.provider]?.length) && (
                <div className="shrink-0 divide-y divide-line overflow-hidden rounded-btn border border-line">
                {selectedChannels.map((c) =>
                  fields[c.provider]?.length ? (
                    <ChannelSettings
                      key={c.id}
                      channel={c}
                      problem={channelProblem(c)}
                      info={infoFor(c)}
                      fields={fields[c.provider]!}
                      value={settings[c.id] ?? {}}
                      onChange={(v) => setSettings((s) => ({ ...s, [c.id]: v }))}
                      disabled={readOnly}
                      video={media[0]}
                    />
                  ) : null,
                )}
                </div>
                )}
                {!readOnly && selectedChannels.map((c) => <PostPlugs key={`plugs-${c.id}`} channel={c} settings={settings[c.id] ?? {}} onChange={(v) => setSettings((s) => ({ ...s, [c.id]: v }))} />)}
                {existing && existing.status !== "draft" && !existing.parentId && <PostPlugsStatus postId={existing.id} />}

                {error && <ErrorNote message={error} />}
              </div>

              {/* ------------------------------------------------ preview */}
              <aside aria-label={t("composer.preview")} className="scroll-quiet flex w-[392px] shrink-0 flex-col gap-3 overflow-y-auto border-s border-line bg-side px-5 py-5">
                <div className="flex min-h-[34px] items-center justify-between gap-3">
                  <h3 className="shrink-0 text-[12px] font-medium text-muted">{t("composer.preview")}</h3>
                  {selectedChannels.length > 1 && <PreviewPicker channels={selectedChannels} current={previewId} platformOf={platformOf} onPick={setPreviewChannel} />}
                </div>
                {preview ? (
                  <>
                    <PlatformPreview
                      channel={preview}
                      info={infoFor(preview)}
                      text={textFor(preview.id)}
                      media={media}
                      thread={replies.filter((r) => !isBlank(r.content)).map((r) => r.content)}
                      when={mode === "schedule" ? when : nowZoned()}
                      settings={settings[preview.id]}
                    />
                    {infoFor(preview) && (
                      <p className="text-[12px] text-muted">
                        {t(infoFor(preview)!.supportsThreads ? "composer.previewAllowsPerPost" : "composer.previewAllows", {
                          platform: infoFor(preview)!.name,
                          max: formatNumber(infoFor(preview)!.maxLength),
                        })}
                      </p>
                    )}
                  </>
                ) : (
                  <p className="py-10 text-center text-muted">{t("composer.previewEmpty")}</p>
                )}
              </aside>
            </div>

            {/* ------------------------------------------------ footer */}
            {confirmClose ? (
              <footer role="alertdialog" aria-label={t("composer.discard.title")} className="anim-pop flex min-h-14 shrink-0 items-center gap-3 border-t border-line px-4 py-2.5">
                <Alert02Icon size={15} className="shrink-0 text-st-review" aria-hidden />
                <p className="min-w-0 flex-1">
                  <span className="font-medium">{editing ? t("composer.discard.changes") : t("composer.discard.title")}</span>{" "}
                  <span className="text-muted">{editing ? t("composer.discard.changesNote") : t("composer.discard.note")}</span>
                </p>
                <Button variant="ghost" onClick={() => setConfirmClose(null)} autoFocus>
                  {t("composer.discard.keep")}
                </Button>
                <Button variant="danger" onClick={discard}>
                  {t("composer.discard.confirm")}
                </Button>
              </footer>
            ) : (
            <footer className="flex min-h-14 shrink-0 flex-wrap items-center gap-x-3 gap-y-2 border-t border-line px-4 py-2.5">
              {existing && !readOnly && (
                <Button variant={confirmDelete ? "danger" : "ghost"} onClick={remove} disabled={saving} onBlur={() => setConfirmDelete(false)}>
                  <Delete02Icon size={14} aria-hidden />
                  {confirmDelete ? (replies.length ? t("composer.confirmDeleteThread") : t("composer.confirmDelete")) : t("common.delete")}
                </Button>
              )}
              {existing && (
                <>
                  <Button variant="ghost" onClick={() => void copy("duplicate")} disabled={saving} title={t("composer.duplicateTitle")}>
                    <Copy01Icon size={14} aria-hidden />
                    {t("composer.duplicate")}
                  </Button>
                  {["published", "failed", "needs_review"].includes(existing.status) && (
                    <Button variant="ghost" onClick={() => void copy("republish")} disabled={saving} title={t("composer.republishTitle")}>
                      <SentIcon size={14} aria-hidden />
                      {t("composer.republish")}
                    </Button>
                  )}
                </>
              )}
              {confirmDelete && held && (
                <p role="alert" className="anim-fade order-first basis-full text-[12px] leading-[17px] text-danger-ink">
                  {t(held.deletedThere ? "composer.deleteThere" : "composer.deleteStays", { platform: held.platform })}
                </p>
              )}
              {/* Where the post is sent from, on its own line above the buttons so it can be read whole. */}
              {mode !== "draft" && selectedChannels.length > 0 && (
                <div className="anim-fade order-first min-w-0 basis-full">
                  <SendFromLine channels={selectedChannels} settings={settings} existing={current} held={!!held && media[0]?.id === existing?.media[0]?.id} predicted={predicted} mode={mode} when={when} repeating={!!repeat || !!series} tooSoon={tooSoon} empty={empty} />
                </div>
              )}
              {!readOnly && (
                // In a narrow window these wrap together, kept to the end.
                <div className="ms-auto flex min-w-0 flex-wrap items-center justify-end gap-x-3 gap-y-2">
                  {/* The when-controls come before the switch, so the switch and the
                      button stay where they are as these come and go. */}
                  {mode === "schedule" && (
                    <div className="anim-reveal flex flex-wrap items-center justify-end gap-x-3 gap-y-2">
                      {!editing && <NextFreeSlotButton channelIds={selected} onPick={setWhen} />}
                      <DateTimePicker value={when} onChange={setWhen} invalid={past} />
                      {!editing &&
                        (noRepeat.length ? (
                          <span className="text-[12px] text-muted">{t("composer.repeatNotFor", { platforms: [...new Set(noRepeat.map(platformOf))].join(", ") })}</span>
                        ) : (
                          <RepeatPicker value={repeat} onChange={setRepeat} first={when} />
                        ))}
                    </div>
                  )}
                  <Segmented
                    label={t("composer.whenToPost")}
                    value={mode}
                    onChange={setMode}
                    options={[
                      { value: "schedule", label: t("composer.mode.schedule") },
                      { value: "now", label: t("composer.mode.now") },
                      { value: "draft", label: t("composer.mode.draft") },
                    ]}
                  />
                  <Button variant="primary" onClick={submit} busy={saving} disabled={!!blocker} title={blocker ?? undefined}>
                    {/* Every label in one cell: the button keeps the widest one's width, and the shown one fades in. */}
                    <span className="grid">
                      {(["draft", "now", "schedule"] as const).map((m, i) => (
                        <span key={m === mode ? `${m}-on` : m} aria-hidden={m !== mode} className={`col-start-1 row-start-1 text-center ${m === mode ? "anim-swap" : "invisible"}`}>
                          {[t("composer.submit.draft"), t("composer.mode.now"), editing ? t("common.save") : repeating ? t("composer.submit.repeats") : t("composer.mode.schedule")][i]}
                        </span>
                      ))}
                    </span>
                  </Button>
                </div>
              )}
              {readOnly && (
                <Button onClick={onClose} className="ms-auto">
                  {t("common.close")}
                </Button>
              )}
            </footer>
            )}
            {blocker && !confirmClose && !readOnly && (selected.length > 0 || editing) && !empty && (
              <p className="-mt-1 px-4 pb-2.5 text-end text-[12px] text-st-failed" role="status">
                {blocker}
              </p>
            )}
          </>
        )}
      </Modal>
      {showStats && existing && statsChannel && (
        <PostStatistics post={existing} channel={statsChannel} platform={statsInfo?.name ?? statsChannel.provider} onClose={() => setShowStats(false)} />
      )}
    </>
  );
}

// ---------------------------------------------------------------- data hooks

/** Setting fields per provider id. Providers whose fields can't be loaded get none. */
function useProviderSettings(providerIds: string[]): Record<string, SettingField[] | undefined> {
  const [fields, setFields] = useState<Record<string, SettingField[] | undefined>>({});
  const key = [...new Set(providerIds)].sort().join(",");
  useEffect(() => {
    let live = true;
    for (const id of key.split(",").filter(Boolean)) {
      if (id in fields) continue;
      api
        .postSettingsFields(id)
        .then((f) => live && setFields((x) => ({ ...x, [id]: f })))
        // Not available yet (inside Tauri) or failed: the platform just has no options here.
        .catch(() => live && setFields((x) => ({ ...x, [id]: [] })));
    }
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
  return fields;
}

/**
 * Runs `load(key)` a moment after `key` stops changing and returns its latest
 * result, or null while there is none. A null key clears the result. Results
 * of keys that have since changed are dropped; failures count as no result.
 */
function useDebounced<T>(key: string | null, load: (key: string) => Promise<T>, wait = 350): T | null {
  const [state, setState] = useState<{ key: string; value: T } | null>(null);
  const loadRef = useRef(load);
  loadRef.current = load;
  useEffect(() => {
    if (key === null) return;
    let live = true;
    const t = setTimeout(() => {
      loadRef
        .current(key)
        .then((value) => live && setState({ key, value }))
        .catch(() => live && setState(null));
    }, wait);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [key, wait]);
  return key !== null && state?.key === key ? state.value : null;
}

/** Whether a storage bucket is set up: true, false, or null while checking. */
/** Whether a bucket is set up, read again on every change (a bucket saved with the CLI shows up without a restart). */
function useStorageConfigured(): boolean | null {
  const { postsVersion } = useStore();
  const [ok, setOk] = useState<boolean | null>(null);
  useEffect(() => {
    let live = true;
    api
      .storageSettings()
      .then((s) => live && setOk(!!s))
      .catch(() => live && setOk(false));
    return () => {
      live = false;
    };
  }, [postsVersion]);
  return ok;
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

/** One channel as a chip: its picture, its name and, in grey, its platform, so two accounts with one name differ. */
function ChannelChip({ channel: c, on, platform, locked, onToggle }: { channel: Channel; on: boolean; platform: string; locked: boolean; onToggle: () => void }) {
  const note = c.disabled ? t("composer.picker.turnedOff") : c.needsReconnect ? t("composer.picker.needsReconnect") : null;
  return (
    <button
      type="button"
      aria-pressed={on}
      disabled={locked || (c.disabled && !on)}
      onClick={onToggle}
      title={note ?? undefined}
      className={`flex h-8 items-center gap-2 rounded-full border py-1 pe-3 ps-1 transition-colors duration-150 ${on ? "border-ink bg-field" : "border-line text-muted hover:border-line-strong"} ${locked ? "cursor-default" : ""} disabled:opacity-60`}
    >
      <span className={on ? "" : "opacity-45 grayscale"}>
        <Avatar channel={c} size={22} />
      </span>
      <span className={on ? "text-ink" : ""}>{c.name}</span>
      <span className="text-muted">{platform}</span>
      <TestAreaTag provider={c.provider} />
      {note && (
        <span className={`text-[11px] ${c.needsReconnect ? "text-st-review" : "text-muted"}`}>
          {c.needsReconnect ? <Alert02Icon size={12} aria-label={note} /> : t("common.off")}
        </span>
      )}
    </button>
  );
}

/**
 * The chosen channels as chips, and a "+ n" menu with every channel to add
 * or remove one. With none chosen yet, every channel shows as a chip.
 */
function ChannelPicker({
  channels,
  selected,
  onToggle,
  locked,
  platformOf,
}: {
  channels: Channel[];
  selected: string[];
  onToggle: (id: string) => void;
  locked: boolean;
  platformOf: (c: Channel) => string;
}) {
  const chosen = channels.filter((c) => selected.includes(c.id));
  const showAll = !locked && chosen.length === 0;
  const others = channels.length - chosen.length;
  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-2 text-[12px] font-medium text-muted">{locked ? t("composer.picker.channel") : t("composer.picker.postTo")}</legend>
      <div className="flex flex-wrap gap-2">
        {(showAll ? channels : chosen).map((c) => (
          <ChannelChip key={c.id} channel={c} on={selected.includes(c.id)} platform={platformOf(c)} locked={locked} onToggle={() => onToggle(c.id)} />
        ))}
        {!locked && !showAll && others > 0 && <MoreChannels channels={channels} selected={selected} onToggle={onToggle} platformOf={platformOf} count={others} />}
      </div>
    </fieldset>
  );
}

function MoreChannels({ channels, selected, onToggle, platformOf, count }: { channels: Channel[]; selected: string[]; onToggle: (id: string) => void; platformOf: (c: Channel) => string; count: number }) {
  const { open, setOpen, ref } = useMenu();
  const { panel, side } = useMenuSide(open);
  return (
    <div ref={ref} className="relative">
      <button
        type="button"
        aria-haspopup="true"
        aria-expanded={open}
        aria-label={t("composer.picker.more", { count })}
        onClick={() => setOpen((o) => !o)}
        className={`flex h-8 items-center gap-1 rounded-full border border-dashed px-3 text-ink-soft transition-colors duration-150 hover:border-line-strong hover:text-ink ${open ? "border-line-strong bg-hover" : "border-line-strong/70"}`}
      >
        <Add01Icon size={14} aria-hidden />
        <span className="tabular-nums">{count}</span>
      </button>
      {open && (
        <div ref={panel} role="group" aria-label={t("composer.picker.postTo")} className={`anim-pop absolute ${side} z-30 mt-1 max-h-80 w-80 overflow-y-auto rounded-popover bg-elevated p-1 shadow-menu`}>
          {channels.map((c) => {
            const on = selected.includes(c.id);
            const off = c.disabled && !on;
            return (
              <button
                key={c.id}
                type="button"
                role="menuitemcheckbox"
                aria-checked={on}
                disabled={off}
                onClick={() => onToggle(c.id)}
                className="flex h-9 w-full items-center gap-2.5 rounded-inner px-2 text-start hover:bg-hover focus:bg-hover focus:outline-none disabled:opacity-50"
              >
                <Avatar channel={c} size={22} />
                <span className="min-w-0 truncate">{c.name}</span>
                <span className="shrink-0 text-muted">{platformOf(c)}</span>
                <TestAreaTag provider={c.provider} />
                <span className="flex-1" />
                {c.needsReconnect && <Alert02Icon size={12} className="shrink-0 text-st-review" aria-label={t("composer.picker.needsReconnect")} />}
                {off && <span className="text-[12px] text-muted">{t("common.off")}</span>}
                <Tick02Icon size={15} className={`shrink-0 text-accent transition-opacity duration-150 ${on ? "opacity-100" : "opacity-0"}`} aria-hidden />
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

/**
 * What typing `@` offers for text that goes to `targets`. Postiz searches
 * accounts for one channel at a time (its global editor has no mention
 * list), so: one platform with search gives the list (two accounts on the
 * same platform share handles, so the first one searches); one platform
 * without search gives its hint; several platforms give a pointer to the
 * channel tabs, and a typed @name stays plain text.
 */
function mentionSetup(targets: Channel[], infoFor: (c: Channel) => ProviderInfo | undefined): MentionSetup | null {
  if (!targets.length) return null;
  const platforms = [...new Set(targets.map((c) => c.provider))];
  if (platforms.length > 1) {
    const searchable = targets.filter((c) => infoFor(c)?.mentionSearch);
    if (!searchable.length) return null;
    const names = [...new Set(searchable.map((c) => infoFor(c)?.name ?? c.provider))].join(t("composer.listAnd"));
    return {
      channelId: null,
      platform: null,
      platformName: "",
      hint: t("composer.mention.severalPlatforms", { platforms: names }),
    };
  }
  const info = infoFor(targets[0]);
  const target: MentionTarget = { platform: platforms[0], format: info?.mentionFormat };
  if (!info?.mentionSearch) return { channelId: null, platform: platforms[0], platformName: info?.name ?? platforms[0], hint: info?.mentionHint ?? null, target };
  const usable = targets.find((c) => !c.disabled && !c.needsReconnect) ?? targets[0];
  return { channelId: usable.id, platform: platforms[0], platformName: info.name, hint: info.mentionHint ?? null, target };
}

/** Thread replies (or the first comment): edit, reorder, add, remove, and the wait between posts. */
function ThreadSection({
  replies,
  onChange,
  canThread,
  threadless,
  limit,
  hasChannels,
  mentions,
  measure,
}: {
  replies: Reply[];
  onChange: (r: Reply[]) => void;
  canThread: boolean;
  threadless: string[];
  limit?: number;
  hasChannels: boolean;
  mentions?: MentionSetup | null;
  /** A reply's count as the channels get it. */
  measure: (content: string) => number;
}) {
  const update = (i: number, patch: Partial<Reply>) => onChange(replies.map((r, j) => (j === i ? { ...r, ...patch } : r)));
  const move = (i: number, by: number) => {
    const next = [...replies];
    const [r] = next.splice(i, 1);
    next.splice(i + by, 0, r);
    onChange(next);
  };
  return (
    <section aria-labelledby="thread-h" className="flex flex-col gap-2">
      <h3 id="thread-h" className="text-[12px] font-medium text-muted">
        {t("composer.thread.title")}
      </h3>
      {replies.map((r, i) => (
        <ReplyEditor
          key={r.key}
          reply={r}
          index={i}
          count={replies.length}
          limit={limit}
          mentions={mentions}
          measure={measure}
          onChange={(p) => update(i, p)}
          onMove={(by) => move(i, by)}
          onRemove={() => onChange(replies.filter((_, j) => j !== i))}
        />
      ))}
      {!hasChannels ? (
        // Shown before any channel is chosen, so people know threads exist.
        <p className="text-[12px] text-muted">{t("composer.thread.chooseChannel")}</p>
      ) : canThread ? (
        <button
          type="button"
          onClick={() => onChange([...replies, newReply("", replies.length ? replies[replies.length - 1].delayMinutes : 0)])}
          className="flex h-8 items-center gap-1.5 self-start rounded-btn px-2 text-muted hover:bg-hover hover:text-ink"
        >
          <Add01Icon size={14} aria-hidden />
          {replies.length ? t("composer.thread.addAnother") : t("composer.thread.addSecond")}
        </button>
      ) : (
        <p className="text-[12px] text-muted">{t("composer.thread.noThreads", { platforms: threadless.join(", ") })}</p>
      )}
    </section>
  );
}

function ReplyEditor({
  reply,
  index,
  count,
  limit,
  mentions,
  measure,
  onChange,
  onMove,
  onRemove,
}: {
  reply: Reply;
  index: number;
  count: number;
  limit?: number;
  mentions?: MentionSetup | null;
  measure: (content: string) => number;
  onChange: (p: Partial<Reply>) => void;
  onMove: (by: number) => void;
  onRemove: () => void;
}) {
  const delayId = useId();
  const n = measure(reply.content);
  const label = t("composer.reply.label", { n: index + 2 });
  return (
    <div className="rounded-btn border border-line focus-within:border-line-strong">
      <div className="flex items-center gap-2 border-b border-line py-1 pe-1 ps-3.5">
        <span className="text-[12px] font-medium">{label}</span>
        <label htmlFor={delayId} className="ms-2 text-[12px] text-muted">
          {t("composer.reply.wait")}
        </label>
        <input
          id={delayId}
          type="number"
          min={0}
          max={1440}
          value={reply.delayMinutes}
          onChange={(e) => onChange({ delayMinutes: Math.max(0, Math.min(1440, Math.round(Number(e.target.value) || 0))) })}
          className="h-6 w-14 rounded-inner border border-line-strong px-1.5 text-[12px] tabular-nums outline-none focus:border-ink"
          // i18n-ignore: an element id, not text
          aria-describedby={`${delayId}-after`}
        />
        <span id={`${delayId}-after`} className="text-[12px] text-muted">
          {t("composer.reply.minutesAfter")}
        </span>
        <span className="flex-1" />
        <span className={`text-[12px] tabular-nums ${limit && n > limit ? "font-medium text-st-failed" : "text-faint"}`}>{limit ? t("composer.countOfLimit", { n: String(n), limit: formatNumber(limit) }) : n}</span>
        <IconButton label={t("composer.reply.moveUp", { n: index + 2 })} disabled={index === 0} onClick={() => onMove(-1)}>
          <ArrowUp02Icon size={14} />
        </IconButton>
        <IconButton label={t("composer.reply.moveDown", { n: index + 2 })} disabled={index === count - 1} onClick={() => onMove(1)}>
          <ArrowDown02Icon size={14} />
        </IconButton>
        <IconButton label={t("composer.reply.remove", { n: index + 2 })} onClick={onRemove}>
          <Cancel01Icon size={14} />
        </IconButton>
      </div>
      <PostEditor
        value={reply.content}
        onChange={(v) => onChange({ content: v })}
        minHeight={60}
        limit={limit}
        mentions={mentions}
        aria-label={label}
        placeholder={t("composer.reply.placeholder")}
      />
      {reply.media.length > 0 && <p className="px-3.5 pb-2 text-[12px] text-muted">{t("composer.reply.keepsAttachments", { count: reply.media.length })}</p>}
    </div>
  );
}

/** Scrolls to a channel's post setting and puts the cursor in it. */
function goToSetting(channelId: string, key: string) {
  const el = document.getElementById(api.settingDomId(channelId, key));
  if (!el) return;
  el.scrollIntoView({ behavior: "smooth", block: "center" });
  el.focus({ preventScroll: true });
}

/** Per-channel post settings, rendered from the fields the provider supplies. */
function ChannelSettings({
  channel,
  info,
  fields,
  value,
  onChange,
  disabled,
  problem,
  video,
}: {
  channel: Channel;
  info?: ProviderInfo;
  fields: SettingField[];
  value: Settings;
  onChange: (v: Settings) => void;
  disabled?: boolean;
  /** What the core said is wrong with this channel's post, shown in the box too. */
  problem?: ChannelProblem | null;
  /** The post's first file: YouTube says what it will become. */
  video?: MediaRef;
}) {
  // Closed to one line until it matters: a problem opens it, and so does a
  // platform whose rules ask for the account facts to be on the screen (TikTok).
  const mustShow = !!info?.tools.some((t) => t.name === "creator_info");
  const [open, setOpen] = useState(!!problem || mustShow);
  useEffect(() => {
    if (problem) setOpen(true);
  }, [problem]);
  const bodyId = useId();
  const summary =
    fields
      .map((f) => {
        const v = value[f.key];
        if (f.kind === "checkbox") return v === true ? f.label : null;
        if (f.kind === "select") return f.options.find((o) => o.value === v)?.label ?? null;
        return v != null && v !== "" ? `${f.label}: ${String(v)}` : null;
      })
      .filter((x): x is string => !!x)
      .join(" · ") || t("composer.settings.defaults");
  const set = (k: string, v: unknown) => {
    const next = { ...value };
    if (v === undefined) delete next[k];
    else next[k] = v;
    onChange(next);
  };
  const tiktok = channel.provider === "tiktok";
  // Platforms whose options depend on the account (TikTok) describe it with a creator_info tool.
  const creator = useCreatorInfo(channel.id, !!info?.tools.some((t) => t.name === "creator_info"));
  const lockedOff = (key: string) =>
    !!creator.info && ((key === "comment" && creator.info.commentDisabled) || (key === "duet" && creator.info.duetDisabled) || (key === "stitch" && creator.info.stitchDisabled));
  // Interactions the account turned off can't be switched on for the post.
  useEffect(() => {
    if (!creator.info) return;
    const off = ["comment", "duet", "stitch"].filter((k) => lockedOff(k) && value[k]);
    if (!off.length) return;
    const next = { ...value };
    for (const k of off) next[k] = false;
    onChange(next);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [creator.info]);
  return (
    <section>
      <button
        type="button"
        aria-expanded={open}
        aria-controls={bodyId}
        onClick={() => setOpen((o) => !o)}
        className="flex h-10 w-full items-center gap-2 px-3.5 text-start hover:bg-subtle"
      >
        <PlatformMark provider={channel.provider} size={14} />
        <span className="font-medium">
          {t("composer.settings.title", { platform: info?.name ?? channel.provider })}
        </span>
        <span className="min-w-0 truncate text-muted">
          {t("composer.settings.forChannel", { channel: channel.name })}
          {!open && ` · ${summary}`}
        </span>
        <span className="flex-1" />
        <ArrowDown01Icon size={15} className={`text-muted transition-transform ${open ? "rotate-180" : ""}`} aria-hidden />
      </button>
      {isTestArea(channel.provider) && <p className="ps-9 pe-3.5 pb-2.5 text-[12px] text-muted">{t("testArea.note")}</p>}
      {open && (
        <div id={bodyId} className="flex flex-col gap-3.5 ps-9 pe-3.5 pt-0.5 pb-4">
          {creator.enabled && <CreatorFacts state={creator} platform={info?.name ?? channel.provider} />}
          {fields.map((f) => (
            <SettingInput
              key={f.key}
              field={f}
              channelId={channel.id}
              provider={channel.provider}
              value={lockedOff(f.key) ? false : value[f.key]}
              onChange={(v) => set(f.key, v)}
              disabled={disabled || lockedOff(f.key)}
              lockedNote={lockedOff(f.key) ? t("composer.settings.lockedNote", { platform: info?.name ?? t("composer.settings.platformFallback") }) : undefined}
              invalid={!!problem?.fields?.includes(f.key)}
              counted={channel.provider === "youtube" && f.key === "tags" ? { n: tagsLength(String(value.tags ?? "")), max: MAX_TAGS } : undefined}
            />
          ))}
          {channel.provider === "youtube" && <VideoKindLine media={video} />}
          {problem && problem.code !== "media_host_required" && (
            <p className="text-[12px] text-st-failed" role="alert">
              {coreText(problem.code, problem.message, problem.coded)}
            </p>
          )}
          {tiktok && (
            <p className="text-[12px] text-muted">
              {tr(value.brand_content_toggle ? "composer.tiktok.agreeBranded" : "composer.tiktok.agree", {
                music: (
                  <a href="https://www.tiktok.com/legal/page/global/music-usage-confirmation/en" target="_blank" rel="noreferrer" className="underline underline-offset-2">
                    {t("composer.tiktok.music")}
                  </a>
                ),
                branded: (
                  <a href="https://www.tiktok.com/legal/page/global/bc-policy/en" target="_blank" rel="noreferrer" className="underline underline-offset-2">
                    {t("composer.tiktok.branded")}
                  </a>
                ),
              })}
              {value.disclose && (value.brand_organic_toggle || value.brand_content_toggle) ? (
                <> {t("composer.tiktok.labelled", { label: value.brand_content_toggle ? t("composer.tiktok.paidPartnership") : t("composer.tiktok.promotional") })}</>
              ) : null}
            </p>
          )}
        </div>
      )}
    </section>
  );
}

interface CreatorState {
  enabled: boolean;
  info: api.CreatorInfo | null;
  error: string | null;
  loading: boolean;
  retry: () => void;
}

/** The account facts a platform's posting screen must show (the provider's creator_info tool). */
function useCreatorInfo(channelId: string, enabled: boolean): CreatorState {
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<{ info: api.CreatorInfo | null; error: string | null; loading: boolean }>({ info: null, error: null, loading: enabled });
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    setState({ info: null, error: null, loading: true });
    api
      .creatorInfo(channelId)
      .then((info) => live && setState({ info, error: null, loading: false }))
      .catch((e: Error) => live && setState({ info: null, error: errorText(e), loading: false }));
    return () => {
      live = false;
    };
  }, [channelId, enabled, attempt]);
  return { enabled, ...state, retry: () => setAttempt((n) => n + 1) };
}

/** Who the post goes out as, and what the account allows, as the platform reports it. */
function CreatorFacts({ state, platform }: { state: CreatorState; platform: string }) {
  if (state.loading)
    return (
      <p className="text-[12px] text-muted" role="status">
        {t("composer.creator.checking", { platform })}
      </p>
    );
  if (state.error || !state.info)
    return (
      <div className="flex items-start justify-between gap-3 rounded-btn bg-danger-bg px-3 py-2 text-[12px]" role="alert">
        <p className="text-st-failed">
          {t("composer.creator.loadFailed", { platform })} {state.error}
        </p>
        <button type="button" onClick={state.retry} className="shrink-0 font-medium underline underline-offset-2">
          {t("common.tryAgain")}
        </button>
      </div>
    );
  const c = state.info;
  // i18n-ignore: Duet and Stitch are TikTok feature names
  const off = [c.commentDisabled && t("composer.creator.comments"), c.duetDisabled && "Duet", c.stitchDisabled && "Stitch"].filter(Boolean) as string[];
  const minutes = c.maxVideoPostDurationSec ? Math.floor(c.maxVideoPostDurationSec / 60) : null;
  return (
    <div className="rounded-btn bg-hover px-3 py-2 text-[12px]">
      <p>
        {tr("composer.creator.postingAs", { name: <span className="font-medium">{c.nickname ?? c.username ?? t("composer.creator.thisAccount")}</span> })}
        {c.username && c.nickname ? <span className="text-muted"> @{c.username}</span> : null}
      </p>
      <p className="mt-0.5 text-muted">
        {c.privacyLevelOptions.length ? t("composer.creator.whoCanSee", { options: c.privacyLevelOptions.map((o) => o.label).join(", ") }) : t("composer.creator.noPrivacy", { platform })}
        {off.length ? ` ${t("composer.creator.turnedOff", { features: off.join(", ") })}` : ""}
        {minutes
          ? ` ${
              c.maxVideoPostDurationSec! % 60
                ? t("composer.creator.videoMaxSeconds", { count: minutes, seconds: c.maxVideoPostDurationSec! % 60 })
                : t("composer.creator.videoMax", { count: minutes })
            }`
          : ""}
      </p>
    </div>
  );
}

function SettingInput({
  field,
  channelId,
  provider,
  value,
  onChange,
  disabled,
  lockedNote,
  invalid,
  counted,
}: {
  field: SettingField;
  channelId: string;
  provider: string;
  value: unknown;
  onChange: (v: unknown) => void;
  disabled?: boolean;
  /** Why the field can't be changed for this account. */
  lockedNote?: string;
  /** The post's problem is about this field: outline it in red. */
  invalid?: boolean;
  /** How much of the platform's room the text takes, where it isn't its length (YouTube tags). */
  counted?: { n: number; max: number };
}) {
  const id = api.settingDomId(channelId, field.key);
  const tool = useChoices(channelId, field.kind === "select" ? field.optionsTool : null);
  const boardless = field.optionsTool === "boards" && !tool.error && tool.options?.length === 0;
  const hintText = tool.error ? t("composer.field.choicesFailed", { error: errorText(tool.error) }) : boardless ? t(noBoards(provider)) : (lockedNote ?? field.hint);
  const hint = hintText ? (
    <p id={`${id}-hint`} className={`mt-0.5 text-[12px] ${tool.error ? "text-st-failed" : "text-muted"}`}>
      {hintText}
      {(!!tool.error || boardless) && (
        <button type="button" onClick={tool.again} disabled={disabled} className="ms-1.5 text-ink underline underline-offset-2">
          {t("common.tryAgain")}
        </button>
      )}
    </p>
  ) : null;
  const describedBy = hintText ? `${id}-hint` : undefined;

  if (field.kind === "checkbox") {
    const on = !!value;
    return (
      <div className="flex items-start justify-between gap-6">
        <div>
          <label htmlFor={id} className="font-medium">
            {field.label}
          </label>
          {hint}
        </div>
        <button
          id={id}
          type="button"
          role="switch"
          aria-checked={on}
          aria-describedby={describedBy}
          disabled={disabled}
          onClick={() => onChange(!on)}
          className={`relative mt-0.5 h-5 w-9 shrink-0 rounded-full transition-colors ${on ? "bg-switch-on" : "bg-track"}`}
        >
          <span className={`absolute top-0.5 start-0.5 h-4 w-4 rounded-full bg-white shadow-sm transition-transform ${on ? "translate-x-4 rtl:-translate-x-4" : ""}`} />
        </button>
      </div>
    );
  }
  const text = value === undefined || value === null ? "" : String(value);
  const inputCls = `w-full max-w-[320px] rounded-btn border ${invalid ? "border-st-failed" : "border-line-strong"} bg-field px-2 outline-none focus:border-ink`;
  let control: ReactNode;
  if (field.kind === "select") {
    const options = field.optionsTool ? (tool.options ?? []) : field.options;
    const loading = !!field.optionsTool && tool.options === null;
    control = (
      <select
        id={id}
        value={loading ? "" : text}
        disabled={disabled || loading}
        aria-describedby={describedBy}
        aria-required={field.required || undefined}
        aria-invalid={invalid || undefined}
        onChange={(e) => onChange(e.target.value || undefined)}
        className={`h-8 ${inputCls} ${field.required && !text ? "text-muted" : ""}`}
      >
        {(field.defaultValue === undefined || field.defaultValue === null || !text) && (
          <option value="" disabled={field.required}>
            {loading ? t("composer.field.loading") : field.required ? t("composer.field.choose") : t("composer.field.none")}
          </option>
        )}
        {/* The saved choice stays chosen when the account's list no longer has it, or couldn't be read. */}
        {!!field.optionsTool && !loading && text && !options.some((o) => o.value === text) && <option value={text}>{text}</option>}
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
    );
  } else if (field.kind === "textarea") {
    control = (
      <textarea
        id={id}
        value={text}
        disabled={disabled}
        maxLength={field.maxLength ?? undefined}
        aria-describedby={describedBy}
        aria-invalid={invalid || undefined}
        onChange={(e) => onChange(e.target.value || undefined)}
        rows={3}
        className={`${inputCls} py-1.5`}
      />
    );
  } else {
    control = (
      <input
        id={id}
        type={field.kind === "number" ? "number" : "text"}
        value={text}
        disabled={disabled}
        maxLength={field.maxLength ?? undefined}
        aria-describedby={describedBy}
        aria-invalid={invalid || undefined}
        onChange={(e) => {
          const v = e.target.value;
          if (field.kind === "number") onChange(v === "" || Number.isNaN(Number(v)) ? undefined : Number(v));
          else onChange(v || undefined);
        }}
        className={`h-8 ${inputCls}`}
      />
    );
  }
  return (
    <div>
      <div className="mb-1 flex items-baseline justify-between gap-3">
        <label htmlFor={id} className="block font-medium">
          {field.label}
          {field.required && <span className="text-muted">{t("composer.field.required")}</span>}
        </label>
        {counted && counted.n > 0 && (
          <span dir="ltr" className={`text-[12px] tabular-nums ${counted.n > counted.max ? "font-medium text-st-failed" : "text-muted"}`}>
            {formatNumber(counted.n)}/{formatNumber(counted.max)}
          </span>
        )}
      </div>
      {control}
      {hint}
    </div>
  );
}

/** Why a failed or needs-review post stopped, with its attempt log. */
function ProblemPanel({ post }: { post: Post }) {
  const [log, setLog] = useState<Attempt[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    api
      .attempts(post.id)
      .then(setLog)
      .catch((e: Error) => setError(errorText(e)));
  }, [post.id]);
  const review = post.status === "needs_review";
  const message =
    coreMessage(post.error, post.errorCoded) ?? (review ? t("composer.problem.review") : t("composer.problem.failed"));
  return (
    <div className="rounded-btn border border-danger-line bg-danger-bg" role="alert">
      <div className="flex items-start gap-3 px-3 py-2.5">
        <span className={`mt-[5px] h-[7px] w-[7px] shrink-0 rounded-full ${review ? "bg-st-review" : "bg-st-failed"}`} aria-hidden />
        <div className="flex-1">
          <p className="text-danger-ink">{message}</p>
          <p className="mt-1 text-[12px] text-danger-ink/80">
            {review ? t("composer.problem.reviewHint") : t("composer.problem.failedHint")}
          </p>
        </div>
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen((o) => !o)}
          className="flex h-6 shrink-0 items-center gap-1 rounded-inner px-1.5 text-[12px] font-medium text-danger-ink hover:bg-danger-hover"
        >
          {log ? t("composer.problem.attemptCount", { count: log.length }) : t("composer.problem.attempts")}
          <ArrowDown01Icon size={13} className={`transition-transform ${open ? "rotate-180" : ""}`} aria-hidden />
        </button>
      </div>
      {open && (
        <div className="border-t border-danger-line px-3 py-2.5">
          {error ? (
            <p className="text-[12px] text-st-failed">{t("composer.problem.logFailed", { error })}</p>
          ) : !log ? (
            <Spinner />
          ) : log.length === 0 ? (
            <p className="text-[12px] text-muted">{t("composer.problem.noAttempts")}</p>
          ) : (
            <ol className="flex flex-col gap-1.5">
              {log.map((a, i) => (
                <li key={i} className="flex gap-3 text-[12px]">
                  <span className="w-[72px] shrink-0 text-muted tabular-nums">{t("composer.problem.attemptN", { n: String(a.attempt) })}</span>
                  <span className={`w-[58px] shrink-0 font-medium ${a.outcome === "ok" ? "text-st-published" : a.outcome === "failed" ? "text-st-failed" : "text-st-review"}`}>
                    {outcomeLabel(a.outcome)}
                  </span>
                  <span className="min-w-0 flex-1 text-ink-soft">{coreMessage(a.message, a.messageCoded) ?? ""}</span>
                </li>
              ))}
            </ol>
          )}
        </div>
      )}
    </div>
  );
}

function outcomeLabel(o: string) {
  if (o === "ok" || o === "failed" || o === "retry" || o === "running" || o === "unknown") return t(`composer.outcome.${o}`);
  if (o === "linked" || o === "not_sent" || o === "edited" || o === "edit_unknown" || o === "resolved") return t(`platformPosts.outcome.${o}`);
  // An outcome this version doesn't know: the core's own word.
  return o.charAt(0).toUpperCase() + o.slice(1).replace(/_/g, " ");
}

const toRef = (m: Media): MediaRef => ({ id: m.id, path: m.path, mime: m.mime, alt: m.alt ?? null, thumbnailId: m.thumbnailId ?? null, thumbnailMs: m.thumbnailMs ?? null });

function MediaSection({
  media,
  onChange,
  disabled,
  platforms = [],
}: {
  media: MediaRef[];
  onChange: (m: MediaRef[]) => void;
  disabled?: boolean;
  platforms?: { id: string; name: string }[];
}) {
  const [open, setOpen] = useState(false);
  const [details, setDetails] = useState<MediaRef | null>(null);
  const [library, setLibrary] = useState<Media[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open && !library) api.listMedia().then(setLibrary).catch((e: Error) => setError(errorText(e)));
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
      setError(errorText(e));
    }
  };

  return (
    <section aria-label={t("composer.media.title")} className="flex flex-col gap-2">
      <h3 className="text-[12px] font-medium text-muted">{t("composer.media.title")}</h3>
      <div className="flex flex-wrap gap-2">
        {media.map((m) => (
          <div key={m.id} className="group relative h-[72px] w-[72px]">
            <MediaThumb media={m} className="h-full w-full rounded-btn border border-line object-cover" />
            {/* Bottom-end: the ALT/Cover button holds the start corner. */}
            {m.mime.startsWith("video/") && <VideoBadge className="bottom-1 end-1" />}
            {!disabled && <MediaDetailsButton media={m} onClick={() => setDetails(m)} />}
            {!disabled && (
              <button
                type="button"
                aria-label={t("composer.media.removeFromPost")}
                onClick={() => onChange(media.filter((x) => x.id !== m.id))}
                className="absolute -top-1.5 -end-1.5 flex h-5 w-5 items-center justify-center rounded-full bg-ink text-on-ink opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
              >
                <Cancel01Icon size={11} />
              </button>
            )}
          </div>
        ))}
        {!disabled && (
          <button
            type="button"
            onClick={() => setOpen((o) => !o)}
            aria-expanded={open}
            aria-label={t("composer.media.add")}
            className="flex h-[72px] w-[72px] flex-col items-center justify-center gap-1 rounded-btn border border-dashed border-line-strong text-[11px] text-muted hover:border-ink hover:text-ink"
          >
            <Add01Icon size={16} aria-hidden />
            {t("common.add")}
          </button>
        )}
      </div>
      {open && (
        <div className="anim-fade rounded-btn border border-line p-3">
          <div className="mb-2 flex items-center justify-between">
            <p className="text-[12px] text-muted">{t("composer.media.fromLibrary")}</p>
            <Button size="sm" variant="ghost" onClick={() => void upload()}>
              <Upload04Icon size={13} aria-hidden />
              {t("composer.media.upload")}
            </Button>
          </div>
          {error && <p className="mb-2 text-[12px] text-st-failed">{error}</p>}
          {!library ? (
            <Spinner />
          ) : library.length === 0 ? (
            <p className="text-muted">{t("composer.media.libraryEmpty")}</p>
          ) : (
            <div className="grid grid-cols-[repeat(auto-fill,minmax(56px,1fr))] gap-1.5">
              {library.map((m) => {
                const on = media.some((x) => x.id === m.id);
                return (
                  <button
                    key={m.id}
                    type="button"
                    aria-pressed={on}
                    aria-label={m.alt ?? t(m.mime.startsWith("video/") ? "composer.media.videoFrom" : "composer.media.photoFrom", { date: formatDate(new Date(m.createdAt), "d MMM") })}
                    onClick={() => (on ? onChange(media.filter((x) => x.id !== m.id)) : add(m))}
                    className={`relative aspect-square overflow-hidden rounded-btn ${on ? "ring-2 ring-ink ring-offset-1" : "hover:opacity-80"}`}
                  >
                    <MediaThumb media={m} className="h-full w-full object-cover" />
                    {m.mime.startsWith("video/") && <VideoBadge className="bottom-1 start-1" />}
                  </button>
                );
              })}
            </div>
          )}
        </div>
      )}
      {details && (
        <MediaDetails
          media={details}
          platforms={platforms}
          onClose={() => setDetails(null)}
          onSaved={(m) => {
            onChange(media.map((x) => (x.id === m.id ? toRef(m) : x)));
            setLibrary(null);
          }}
        />
      )}
    </section>
  );
}

function SendFromLine({
  channels,
  settings,
  existing,
  predicted,
  mode,
  when,
  repeating,
  tooSoon = [],
  empty,
  held = false,
}: {
  channels: Channel[];
  /** Each channel's settings, as they are in the editor. */
  settings: Record<string, Record<string, unknown>>;
  /** Nothing written or attached yet. The relay can't plan an empty post, so the
   * prediction would say "this computer" for channels it will take once there is
   * something to send: say nothing until then. */
  empty?: boolean;
  /** Channels whose platform would hold the post if it were a few minutes later. */
  tooSoon?: Channel[];
  existing: Post | null;
  /** The platform has the post, with this video. */
  held?: boolean;
  /** A recurring post: its occurrences are sent from this computer, never the relay. */
  repeating?: boolean;
  /** From the core's predict_send_from; null while it is being asked. */
  predicted: Record<string, SendFrom> | null;
  mode: PostMode;
  when: Date;
}) {
  const { provider } = useStore();
  if (mode === "draft" || !channels.length || empty) return null;
  // A post already sent (or being sent, or waiting to be checked) needs nothing more from this computer.
  if (existing && (existing.status === "published" || (existing.status === "publishing" && !existing.upload) || existing.status === "needs_review")) return null;
  const groups = new Map<SendFrom, Channel[]>();
  for (const c of channels) {
    // A post the relay holds stays the relay's whatever the prediction says.
    const guess = predicted?.[c.id] ?? existing?.sendFrom ?? "this_computer";
    const from = existing?.relayState ? "relay" : repeating && guess === "relay" ? "this_computer" : guess;
    groups.set(from, [...(groups.get(from) ?? []), c]);
  }
  // Where a post goes from (platform, relay, cloud) is ours to know. The one thing
  // the person must act on is whether this computer has to be on, so that is all we say.
  // A platform that takes a whole video first (YouTube) needs it on until the upload is done.
  const uploads = mode === "schedule" ? (groups.get("platform") ?? []).filter((c) => provider(c.provider)?.managesHeld) : [];
  const heldAs = held ? String((existing?.settings as Record<string, unknown> | undefined)?.privacy || "public") : null;
  const notes = new Map<ReturnType<typeof uploadNote>, Channel[]>();
  for (const c of uploads) {
    const note = uploadNote(settings[c.id]?.privacy, heldAs);
    notes.set(note, [...(notes.get(note) ?? []), c]);
  }
  const local = mode === "schedule" ? groups.get("this_computer") ?? [] : [];
  if (!local.length && !uploads.length) return null;
  const names = [...new Set(local.map((c) => provider(c.provider)?.name ?? c.provider))].join(", ");
  return (
    <div className="flex flex-col gap-1">
      {[...notes].map(([note, of]) => (
        <p key={note} className="flex min-w-0 items-center gap-2 text-[12px] text-muted">
          <PlatformMark provider={of[0].provider} size={14} className="shrink-0" />
          <span className="leading-[1.35]">
            {t(note, { platform: [...new Set(of.map((c) => provider(c.provider)?.name ?? c.provider))].join(", "), when: whenLabel(when) })}
          </span>
        </p>
      ))}
      {local.length > 0 && (
        <p className="flex min-w-0 items-center gap-2 text-[12px] text-muted">
          <LaptopIcon size={14} aria-hidden className="shrink-0" />
          <span className="line-clamp-2 leading-[1.35]">
            {t("composer.sendFrom.needsComputer", { platforms: names, when: whenLabel(when) })}
            {tooSoon.length > 0 && t("composer.sendFrom.tooSoon", {
              minutes: Math.max(...tooSoon.map((c) => provider(c.provider)?.platformScheduling?.minLeadMinutes ?? 0)),
              platforms: [...new Set(tooSoon.map((c) => provider(c.provider)?.name ?? c.provider))].join(", "),
            })}
            {existing && <RelayReason post={existing} />}
          </span>
        </p>
      )}
    </div>
  );
}

/** Why a saved post is not with the relay, when a relay is set up (0.19). */
function RelayReason({ post }: { post: Post }) {
  const { postsVersion } = useStore();
  const [reason, setReason] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    Promise.all([api.relayStatus(), api.relayRoute(post.id)])
      .then(([s, r]) => live && setReason(s.setUp && r.sendFrom === "this_computer" && r.reason ? r.reason : null))
      .catch(() => live && setReason(null));
    return () => {
      live = false;
    };
  }, [post.id, postsVersion]);
  if (!reason) return null;
  return <> {t("composer.sendFrom.relayReason", { reason: coreMessage(reason) ?? reason })}</>;
}

/** One avatar per picked channel, its platform on the badge; the one being previewed is ringed. */
function PreviewPicker({ channels, current, platformOf, onPick }: { channels: Channel[]; current: string | null | undefined; platformOf: (c: Channel) => string; onPick: (id: string) => void }) {
  // Arrow keys move along the row, as in any radio group.
  const onKey = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const rtl = getComputedStyle(e.currentTarget).direction === "rtl";
    const step = { ArrowDown: 1, ArrowUp: -1, ArrowRight: rtl ? -1 : 1, ArrowLeft: rtl ? 1 : -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    const i = Math.max(0, channels.findIndex((c) => c.id === current));
    const next = channels[(i + step + channels.length) % channels.length];
    onPick(next.id);
    (e.currentTarget.querySelector(`[data-id="${next.id}"]`) as HTMLElement | null)?.focus();
  };
  return (
    <div role="radiogroup" aria-label={t("composer.previewChannel")} onKeyDown={onKey} className="flex min-w-0 flex-wrap justify-end gap-1">
      {channels.map((c) => {
        const on = c.id === current;
        return (
          <button
            key={c.id}
            type="button"
            role="radio"
            data-id={c.id}
            aria-checked={on}
            tabIndex={on ? 0 : -1}
            onClick={() => onPick(c.id)}
            aria-label={`${c.name} · ${platformOf(c)}`}
            title={`${c.name} · ${platformOf(c)}`}
            className={`rounded-full p-[3px] transition-[box-shadow,opacity] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ink ${on ? "shadow-[0_0_0_1.5px_var(--color-ink)]" : "opacity-70 hover:opacity-100 hover:shadow-[0_0_0_1px_var(--color-line-strong)]"}`}
          >
            <Avatar channel={c} size={28} />
          </button>
        );
      })}
    </div>
  );
}

/** The Media library's video badge, icon only at thumbnail size. */
function VideoBadge({ className }: { className: string }) {
  return (
    <span className={`absolute grid h-[18px] w-[18px] place-items-center rounded-[4px] bg-black/60 text-white ${className}`} aria-hidden>
      <Video01Icon size={11} />
    </span>
  );
}
