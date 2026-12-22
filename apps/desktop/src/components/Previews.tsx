// Platform previews: close to how each platform lays out a post (avatar,
// name line, media proportions, action row), drawn with plain line icons.
// No platform artwork beyond the simple marks in ../lib/platforms.tsx.

import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { Bookmark02Icon, BubbleChatIcon, ChartColumnIcon, Comment01Icon, FavouriteIcon, Globe02Icon, MoreHorizontalIcon, MusicNote01Icon, PlayIcon, RepeatIcon, SentIcon, Share01Icon, Share08Icon, ThumbsUpIcon } from "./icons";
import type { Channel, MediaRef, ProviderInfo } from "../lib/types";
import { toPlainText, type MentionTarget } from "../lib/text";
import { PlatformMark } from "../lib/platforms";
import { listMedia } from "../lib/api";
import { linkDomain } from "../lib/pinterest";
import { useChoices } from "./useChoices";
import { useVideoKind } from "./VideoKind";
import { Avatar, MediaThumb } from "./ui";
import { LinkedInCard } from "./LinkOptions";
import { t } from "../i18n";
import { formatDate } from "../i18n/format";

export interface PreviewProps {
  channel: Channel;
  info?: ProviderInfo;
  /** Stored post text (plain or restricted HTML). */
  text: string;
  media: MediaRef[];
  /** Stored text of the thread replies, or the first comment. */
  thread: string[];
  when: Date;
  settings?: Record<string, unknown>;
}

/** The platform the previewed text goes to: mentions are shown as it gets them. */
const Target = createContext<MentionTarget | undefined>(undefined);

/** Plain text as the previewed platform gets it. */
function usePlain() {
  const target = useContext(Target);
  return (stored: string) => toPlainText(stored, target);
}

export function PlatformPreview(props: PreviewProps) {
  return (
    <Target.Provider value={{ platform: props.channel.provider, format: props.info?.mentionFormat }}>
      {/* Each platform's own light look, also on a dark page (index.css). */}
      <div className="light-scope contents">
        <PreviewFor {...props} />
      </div>
    </Target.Provider>
  );
}

function PreviewFor(props: PreviewProps) {
  switch (props.channel.provider) {
    case "x":
      return <XPreview {...props} />;
    case "linkedin":
      return <LinkedInPreview {...props} />;
    case "facebook":
      return <FacebookPreview {...props} />;
    case "instagram":
    case "instagram-facebook":
    case "instagram-unified":
      return <InstagramPreview {...props} />;
    case "tiktok":
      return <TikTokPreview {...props} />;
    case "youtube":
      return <YouTubePreview {...props} />;
    case "pinterest":
    case "pinterest-sandbox":
      return <PinterestPreview {...props} />;
    default:
      return <GenericPreview {...props} />;
  }
}

// ---------------------------------------------------------------- shared bits

/** Plain text with links, mentions and hashtags tinted the way platforms do. */
function Body({ stored, tint = "#1d9bf0", className = "", limit, placeholder = t("preview.emptyPost") }: { stored: string; tint?: string; className?: string; limit?: number; placeholder?: string }) {
  const target = useContext(Target);
  let text = usePlain()(stored);
  if (!text.trim()) return <p className={`text-faint ${className}`}>{placeholder}</p>;
  let more = false;
  if (limit && [...text].length > limit) {
    text = [...text].slice(0, limit).join("").trimEnd();
    more = true;
  }
  // LinkedIn shows an organization mention `@[Name](urn:li:organization:id)` as the name.
  const parts = text.split(/(@\[[^\]]*\]\(urn:li:organization:[^)]*\)|https?:\/\/[^\s]*[^\s.,;:!?)]|[@#][\p{L}\p{N}_]+(?:\.[\p{L}\p{N}_]+)*)/u);
  return (
    <p className={`whitespace-pre-wrap break-words ${className}`}>
      {parts.map((p, i) =>
        // On LinkedIn a typed @name stays plain text; only organization mentions link.
        i % 2 === 1 && !(target?.format === "linkedin" && p.startsWith("@") && !p.startsWith("@[")) ? (
          <span key={i} style={{ color: tint }}>
            {p.startsWith("@[") ? p.slice(2, p.indexOf("](")) : p}
          </span>
        ) : (
          p
        ),
      )}
      {more && <span className="text-muted">{t("preview.more")}</span>}
    </p>
  );
}

function MediaGrid({ media, rounded = "rounded-[14px]", single = "aspect-[16/9]", border = true }: { media: MediaRef[]; rounded?: string; single?: string; border?: boolean }) {
  if (!media.length) return null;
  const shown = media.slice(0, 4);
  return (
    <div className={`grid gap-0.5 overflow-hidden ${rounded} ${border ? "border border-line" : ""} ${shown.length > 1 ? "grid-cols-2" : ""}`}>
      {shown.map((m, i) => (
        <MediaThumb
          key={m.id}
          media={m}
          alt={m.alt ?? ""}
          className={`h-full w-full object-cover ${shown.length === 1 ? single : shown.length === 3 && i === 0 ? "row-span-2 aspect-auto" : "aspect-square"}`}
        />
      ))}
    </div>
  );
}

function Action({ icon, label }: { icon: ReactNode; label?: string }) {
  return (
    <span className="flex items-center gap-1.5 text-muted">
      {icon}
      {label && <span className="text-[12px] font-medium">{label}</span>}
    </span>
  );
}

function Frame({ children, className = "" }: { children: ReactNode; className?: string }) {
  return <article className={`overflow-hidden rounded-[10px] border border-line bg-white ${className}`}>{children}</article>;
}

const handleFor = (c: Channel) => (c.username ? `@${c.username.replace(/^@/, "")}` : "");

// ---------------------------------------------------------------- X

function XPost({ channel, text, media, when, line, first }: { channel: Channel; text: string; media: MediaRef[]; when: Date; line: boolean; first: boolean }) {
  return (
    <div className="flex gap-3">
      <div className="flex flex-col items-center">
        <Avatar channel={channel} size={40} badge={false} />
        {line && <span className="mt-1 w-0.5 flex-1 rounded-full bg-line-strong" aria-hidden />}
      </div>
      <div className={`min-w-0 flex-1 ${line ? "pb-4" : ""}`}>
        <div className="flex items-center gap-1 text-[14px]">
          <span className="truncate font-bold">{channel.name}</span>
          <span className="truncate text-muted">{handleFor(channel)}</span>
          <span className="shrink-0 text-muted">· {formatDate(when, "d MMM")}</span>
          <span className="flex-1" />
          <MoreHorizontalIcon size={16} className="text-muted" aria-hidden />
        </div>
        <Body stored={text} className="mt-0.5 text-[14.5px] leading-[1.4]" placeholder={first ? t("preview.emptyPost") : t("preview.emptyReply")} />
        {media.length > 0 && (
          <div className="mt-3">
            <MediaGrid media={media} />
          </div>
        )}
        <div className="mt-3 flex items-center justify-between pe-4" aria-hidden>
          <Action icon={<BubbleChatIcon size={16} strokeWidth={1.5} />} />
          <Action icon={<RepeatIcon size={17} strokeWidth={1.5} />} />
          <Action icon={<FavouriteIcon size={16} strokeWidth={1.5} />} />
          <Action icon={<ChartColumnIcon size={16} strokeWidth={1.5} />} />
          <span className="flex gap-3">
            <Action icon={<Bookmark02Icon size={16} strokeWidth={1.5} />} />
            <Action icon={<Share08Icon size={16} strokeWidth={1.5} />} />
          </span>
        </div>
      </div>
    </div>
  );
}

function XPreview({ channel, text, media, thread, when }: PreviewProps) {
  return (
    <Frame className="px-4 pt-3 pb-3">
      <XPost channel={channel} text={text} media={media} when={when} line={thread.length > 0} first />
      {thread.map((reply, i) => (
        <XPost key={i} channel={channel} text={reply} media={[]} when={when} line={i < thread.length - 1} first={false} />
      ))}
    </Frame>
  );
}

// ---------------------------------------------------------------- LinkedIn

function Comment({ channel, text, size = 32 }: { channel: Channel; text: string; size?: number }) {
  return (
    <div className="flex gap-2 px-3 pb-3">
      <Avatar channel={channel} size={size} badge={false} />
      <div className="min-w-0 flex-1 rounded-[8px] bg-[#f2f2f0] px-3 py-2">
        <p className="text-[12px] font-semibold">{channel.name}</p>
        <Body stored={text} className="text-[13px]" tint="#0a66c2" placeholder={t("preview.emptyComment")} />
      </div>
    </div>
  );
}

function LinkedInPreview({ channel, text, media, thread }: PreviewProps) {
  return (
    <Frame>
      <div className="flex gap-2 px-3 pt-3">
        <Avatar channel={channel} size={44} badge={false} />
        <div className="min-w-0 flex-1 leading-tight">
          <p className="truncate text-[14px] font-semibold">{channel.name}</p>
          <p className="truncate text-[12px] text-muted">{channel.username ? `linkedin.com/in/${channel.username}` : t("preview.linkedin.member")}</p>
          <p className="flex items-center gap-1 text-[12px] text-muted">
            {t("preview.linkedin.now")} <Globe02Icon size={11} aria-label={t("preview.linkedin.anyone")} />
          </p>
        </div>
        <MoreHorizontalIcon size={18} className="text-muted" aria-hidden />
      </div>
      <Body stored={text} className="px-3 pt-2 pb-2 text-[14px] leading-[1.45]" tint="#0a66c2" limit={210} />
      {media.length > 0 && <MediaGrid media={media} rounded="" border={false} single="aspect-[1.2/1]" />}
      {media.length === 0 && <LinkedInCard text={text} />}
      <div className="mx-3 flex items-center justify-between border-b border-line py-1.5 text-[12px] text-muted" aria-hidden>
        <span className="flex items-center gap-1">
          <span className="flex h-4 w-4 items-center justify-center rounded-full bg-[#378fe9] text-white">
            <ThumbsUpIcon size={9} />
          </span>
          0
        </span>
        <span>{thread[0] ? t("preview.oneComment") : ""}</span>
      </div>
      <div className="flex items-center justify-around px-2 py-1.5" aria-hidden>
        <Action icon={<ThumbsUpIcon size={16} strokeWidth={1.5} />} label={t("preview.linkedin.like")} />
        <Action icon={<Comment01Icon size={16} strokeWidth={1.5} />} label={t("preview.linkedin.comment")} />
        <Action icon={<RepeatIcon size={17} strokeWidth={1.5} />} label={t("preview.linkedin.repost")} />
        <Action icon={<SentIcon size={16} strokeWidth={1.5} />} label={t("preview.linkedin.send")} />
      </div>
      {thread[0] !== undefined && <Comment channel={channel} text={thread[0]} />}
    </Frame>
  );
}

// ---------------------------------------------------------------- Facebook

function FacebookPreview({ channel, text, media, thread }: PreviewProps) {
  return (
    <Frame>
      <div className="flex items-center gap-2 px-3 pt-3">
        <Avatar channel={channel} size={40} badge={false} />
        <div className="min-w-0 flex-1 leading-tight">
          <p className="truncate text-[14px] font-semibold">{channel.name}</p>
          <p className="flex items-center gap-1 text-[12px] text-muted">
            {t("preview.facebook.justNow")} <Globe02Icon size={11} aria-label={t("preview.facebook.public")} />
          </p>
        </div>
        <MoreHorizontalIcon size={18} className="text-muted" aria-hidden />
      </div>
      <Body stored={text} className="px-3 pt-2 pb-2.5 text-[14.5px] leading-[1.4]" tint="#1877f2" limit={480} />
      {media.length > 0 && <MediaGrid media={media} rounded="" border={false} single="aspect-[4/5]" />}
      <div className="mx-3 flex items-center justify-between border-b border-line py-1.5 text-[12px] text-muted" aria-hidden>
        <span className="flex items-center gap-1">
          <span className="flex h-4 w-4 items-center justify-center rounded-full bg-[#1877f2] text-white">
            <ThumbsUpIcon size={9} />
          </span>
          0
        </span>
        <span>{thread[0] ? t("preview.oneComment") : ""}</span>
      </div>
      <div className="flex items-center justify-around px-2 py-1.5" aria-hidden>
        <Action icon={<ThumbsUpIcon size={16} strokeWidth={1.5} />} label={t("preview.facebook.like")} />
        <Action icon={<BubbleChatIcon size={16} strokeWidth={1.5} />} label={t("preview.facebook.comment")} />
        <Action icon={<Share01Icon size={16} strokeWidth={1.5} />} label={t("preview.facebook.share")} />
      </div>
      {thread[0] !== undefined && <Comment channel={channel} text={thread[0]} />}
    </Frame>
  );
}

// ---------------------------------------------------------------- Instagram

function InstagramPreview({ channel, text, media, thread, settings }: PreviewProps) {
  const type = (settings?.postType as string | undefined) ?? "post";
  const tall = type === "reel" || type === "story";
  const username = channel.username ?? channel.name;
  const plain = usePlain();
  const caption = plain(text);
  return (
    <Frame>
      <div className="flex items-center gap-2.5 px-3 py-2.5">
        <span className="rounded-full p-[1.5px]" style={{ background: "linear-gradient(45deg,#f9b233,#e1306c,#8a3ab9)" }}>
          <span className="block rounded-full bg-white p-[1.5px]">
            <Avatar channel={channel} size={28} badge={false} />
          </span>
        </span>
        <p className="min-w-0 flex-1 truncate text-[13px] font-semibold">{username}</p>
        <MoreHorizontalIcon size={18} aria-hidden />
      </div>
      {media.length > 0 ? (
        <div className="relative">
          <MediaThumb media={media[0]} alt={media[0].alt ?? ""} className={`block w-full object-cover ${tall ? "aspect-[9/16]" : "aspect-[4/5]"}`} />
          {media.length > 1 && (
            <span className="absolute top-2.5 end-2.5 rounded-full bg-black/60 px-2 py-0.5 text-[11px] text-white">1/{media.length}</span>
          )}
        </div>
      ) : (
        <div className={`flex items-center justify-center bg-[#f2f2f0] px-8 text-center text-[13px] text-muted ${tall ? "aspect-[9/16]" : "aspect-[4/5]"}`}>
          {t("preview.instagram.needsMedia")}
        </div>
      )}
      <div className="relative flex items-center gap-3.5 px-3 pt-2.5" aria-hidden>
        <FavouriteIcon size={22} strokeWidth={1.5} />
        <BubbleChatIcon size={22} strokeWidth={1.5} className="-scale-x-100" />
        <SentIcon size={21} strokeWidth={1.5} />
        <span className="flex-1" />
        {media.length > 1 && (
          <span className="absolute left-1/2 flex -translate-x-1/2 gap-1">
            {media.slice(0, 5).map((m, i) => (
              <span key={m.id} className={`h-1.5 w-1.5 rounded-full ${i === 0 ? "bg-[#0095f6]" : "bg-line-strong"}`} />
            ))}
          </span>
        )}
        <Bookmark02Icon size={21} strokeWidth={1.5} />
      </div>
      <p className="px-3 pt-2 pb-3 text-[13px] leading-[1.4] break-words whitespace-pre-wrap">
        <span className="font-semibold">{username}</span>{" "}
        {caption.trim() ? ([...caption].length > 125 ? <>{[...caption].slice(0, 125).join("")}<span className="text-muted">{t("preview.more")}</span></> : caption) : <span className="text-faint">{t("preview.emptyCaption")}</span>}
        {thread[0] && (
          <span className="mt-1.5 block">
            <span className="font-semibold">{username}</span> {plain(thread[0])}
          </span>
        )}
      </p>
    </Frame>
  );
}

// ---------------------------------------------------------------- TikTok

function TikTokPreview({ channel, text, media }: PreviewProps) {
  const username = channel.username ?? channel.name;
  const v = media[0];
  return (
    <article className="relative mx-auto aspect-[9/16] w-[300px] overflow-hidden rounded-[14px] bg-[#161616] text-white">
      {v ? (
        <MediaThumb media={v} alt={v.alt ?? ""} className="absolute inset-0 h-full w-full object-cover" />
      ) : (
        <div className="absolute inset-0 flex items-center justify-center px-10 text-center text-[13px] text-white/60">{t("preview.tiktok.needsVideo")}</div>
      )}
      <div className="absolute inset-x-0 bottom-0 h-1/2 bg-gradient-to-t from-black/70 to-transparent" aria-hidden />
      <div className="absolute top-3 inset-x-0 flex justify-center gap-4 text-[13px] font-semibold" aria-hidden>
        <span className="text-white/60">{t("preview.tiktok.following")}</span>
        <span className="border-b-2 border-white pb-0.5">{t("preview.tiktok.forYou")}</span>
      </div>
      <div className="absolute end-2 bottom-20 flex flex-col items-center gap-4 text-[11px] font-semibold" aria-hidden>
        <span className="rounded-full ring-2 ring-white">
          <Avatar channel={channel} size={36} badge={false} />
        </span>
        <span className="flex flex-col items-center gap-0.5">
          <FavouriteIcon size={26} strokeWidth={1.5} />0
        </span>
        <span className="flex flex-col items-center gap-0.5">
          <BubbleChatIcon size={25} strokeWidth={1.5} />0
        </span>
        <span className="flex flex-col items-center gap-0.5">
          <Bookmark02Icon size={24} strokeWidth={1.5} />0
        </span>
        <span className="flex flex-col items-center gap-0.5">
          <Share08Icon size={24} strokeWidth={1.5} />
          {t("preview.tiktok.share")}
        </span>
      </div>
      <div className="absolute end-16 bottom-4 start-3">
        <p className="text-[14px] font-semibold">{username}</p>
        <Body stored={text} className="mt-1 text-[13px] leading-[1.35] text-white" tint="#ffffff" limit={90} placeholder={t("preview.emptyCaption")} />
        <p className="mt-2 flex items-center gap-1.5 text-[12px] text-white/90">
          <MusicNote01Icon size={12} aria-hidden /> {t("preview.tiktok.originalSound", { username })}
        </p>
      </div>
    </article>
  );
}

// ---------------------------------------------------------------- YouTube

/** The library picture chosen as a video's cover. */
function useCover(video: MediaRef | undefined): MediaRef | null {
  const id = video?.thumbnailId ?? null;
  const [cover, setCover] = useState<MediaRef | null>(null);
  useEffect(() => {
    if (!id) return;
    let live = true;
    listMedia()
      .then((all) => live && setCover(all.find((m) => m.id === id) ?? null))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [id]);
  return cover && cover.id === id ? cover : null;
}

function YouTubePreview({ channel, text, media, settings }: PreviewProps) {
  const video = media[0];
  const cover = useCover(video);
  const short = useVideoKind(video)?.short ?? false;
  const title = typeof settings?.title === "string" ? settings.title.trim() : "";
  return (
    <Frame className={short ? "mx-auto w-[260px]" : ""}>
      <div className={`relative bg-[#161616] ${short ? "aspect-[9/16]" : "aspect-video"}`}>
        {video ? (
          <>
            <MediaThumb media={cover ?? video} alt={video.alt ?? ""} className={`absolute inset-0 h-full w-full ${short || cover ? "object-cover" : "object-contain"}`} />
            <span className="absolute inset-0 grid place-items-center" aria-hidden>
              <span className="grid h-10 w-14 place-items-center rounded-[12px] bg-black/60 text-white">
                <PlayIcon size={20} fill="currentColor" />
              </span>
            </span>
          </>
        ) : (
          <div className="absolute inset-0 flex items-center justify-center px-10 text-center text-[13px] text-white/60">{t("preview.youtube.needsVideo")}</div>
        )}
      </div>
      <div className="p-3">
        <p dir="auto" className={`line-clamp-2 text-[15px] leading-[21px] font-semibold wrap-anywhere ${title ? "" : "text-faint"}`}>
          {title || t("preview.youtube.noTitle")}
        </p>
        <div className="mt-2 flex items-center gap-2">
          <Avatar channel={channel} size={26} badge={false} />
          <span className="truncate text-[13px] font-medium">{channel.name}</span>
        </div>
        <div className="mt-2.5 rounded-[10px] bg-subtle px-3 py-2">
          <Body stored={text} className="line-clamp-4 text-[13px] leading-[1.45]" tint="#065fd4" limit={160} placeholder={t("preview.youtube.noDescription")} />
        </div>
      </div>
    </Frame>
  );
}

// ---------------------------------------------------------------- Pinterest

function PinterestPreview({ channel, text, media, settings }: PreviewProps) {
  const first = media[0];
  const isVideo = !!first?.mime.startsWith("video/");
  const cover = useCover(isVideo ? first : undefined);
  const boards = useChoices(channel.id, "boards");
  const board = boards.options?.find((b) => b.value === settings?.board)?.label;
  const title = typeof settings?.title === "string" ? settings.title.trim() : "";
  const site = linkDomain(settings?.link);
  const plain = usePlain();
  const hasText = !!plain(text).trim();
  return (
    <Frame className="mx-auto w-[260px] rounded-[16px]">
      {first ? (
        // A pin keeps its picture's own shape.
        <div className="relative">
          <MediaThumb media={cover ?? first} alt={first.alt ?? ""} className="block h-auto max-h-[520px] w-full object-cover" />
          {isVideo && (
            <span className="absolute inset-0 grid place-items-center" aria-hidden>
              <span className="grid h-10 w-10 place-items-center rounded-full bg-black/60 text-white">
                <PlayIcon size={18} fill="currentColor" />
              </span>
            </span>
          )}
          {media.length > 1 && (
            <span role="img" aria-label={t("cover.photos", { count: media.length })} className="absolute inset-x-0 bottom-2.5 flex justify-center gap-1">
              {media.map((m, i) => (
                <span key={m.id} className={`h-1.5 w-1.5 rounded-full shadow-[0_0_2px_rgba(0,0,0,0.5)] ${i ? "bg-white/60" : "bg-white"}`} />
              ))}
            </span>
          )}
        </div>
      ) : (
        <div className="flex aspect-[2/3] items-center justify-center bg-subtle px-8 text-center text-[13px] text-muted">{t("preview.pinterest.needsMedia")}</div>
      )}
      <div className="flex flex-col gap-1.5 p-3">
        {site && (
          <p dir="ltr" className="flex min-w-0 items-center gap-1 text-[12px] text-muted">
            <Globe02Icon size={12} className="shrink-0" aria-hidden />
            <span className="truncate">{site}</span>
          </p>
        )}
        {(title || !hasText) && (
          <p dir="auto" className={`line-clamp-2 text-[15px] leading-[20px] font-semibold wrap-anywhere ${title ? "" : "text-faint"}`}>
            {title || t("preview.youtube.noTitle")}
          </p>
        )}
        {hasText && <Body stored={text} className="line-clamp-3 text-[13px] leading-[1.45]" tint="#111111" limit={140} />}
        <div className="mt-1 flex items-center gap-2">
          <Avatar channel={channel} size={24} badge={false} />
          <span className="min-w-0">
            <span className="block truncate text-[12px] leading-[16px] font-medium">{channel.name}</span>
            {board && (
              <span dir="auto" className="block truncate text-[12px] leading-[16px] text-muted">
                {t("preview.pinterest.board", { board })}
              </span>
            )}
          </span>
        </div>
      </div>
    </Frame>
  );
}

// ---------------------------------------------------------------- everything else

function GenericPreview({ channel, info, text, media, thread, when }: PreviewProps) {
  const isComment = !info?.supportsThreads;
  const handle = channel.username ? (channel.provider === "bluesky" || channel.provider === "mastodon" ? `@${channel.username}` : channel.username) : info?.name;
  const tint = channel.provider === "mastodon" ? "#6364ff" : "#1185fe";
  return (
    <div className="flex flex-col">
      <Frame className="p-4">
        <div className="flex gap-3">
          <div className="flex flex-col items-center">
            <Avatar channel={channel} size={38} badge={false} />
            {!isComment && thread.length > 0 && <span className="mt-1.5 w-px flex-1 bg-line-strong" />}
          </div>
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-1.5 text-[13px]">
              <span className="truncate font-semibold">{channel.name}</span>
              <span className="truncate text-muted">{handle}</span>
              <span className="shrink-0 text-muted">· {formatDate(when, "d MMM")}</span>
              <span className="flex-1" />
              <PlatformMark provider={channel.provider} size={14} />
            </div>
            <Body stored={text} className="mt-1 text-[14px] leading-[1.5]" tint={tint} />
            {media.length > 0 && (
              <div className="mt-3">
                <MediaGrid media={media} rounded="rounded-[10px]" single="aspect-[4/3]" />
              </div>
            )}
            <div className="mt-3 flex items-center gap-8" aria-hidden>
              <Action icon={<BubbleChatIcon size={15} strokeWidth={1.5} />} />
              <Action icon={<RepeatIcon size={16} strokeWidth={1.5} />} />
              <Action icon={<FavouriteIcon size={15} strokeWidth={1.5} />} />
              <Action icon={<MoreHorizontalIcon size={15} strokeWidth={1.5} />} />
            </div>
            {!isComment &&
              thread.map((reply, i) => (
                <div key={i} className="mt-4 border-t border-line pt-3">
                  <Body stored={reply} className="text-[14px] leading-[1.5]" tint={tint} placeholder={t("preview.emptyReply")} />
                </div>
              ))}
          </div>
        </div>
      </Frame>
      {isComment && thread[0] && (
        <div className="mt-2 ms-6 flex gap-2.5 rounded-[10px] border border-line bg-white p-3">
          <Avatar channel={channel} size={24} badge={false} />
          <div className="min-w-0">
            <p className="text-[12px] font-semibold">{channel.name}</p>
            <Body stored={thread[0]} className="text-[13px]" tint={tint} />
          </div>
        </div>
      )}
    </div>
  );
}
