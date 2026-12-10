// The details of one attached media item: alt text (with each chosen
// platform's limit) and, for a video, its cover: a frame or a picture.
// Saved on the library item, so the next post that uses it has them too.

import { useEffect, useId, useMemo, useRef, useState } from "react";
import { ImageIcon } from "lucide-react";
import * as api from "../lib/api";
import { mediaSupport, setMediaDetails } from "../lib/composerApi";
import type { MediaSupport } from "../lib/composerTypes";
import type { Media, MediaRef } from "../lib/types";
import { Button, ErrorNote, MediaThumb, Modal, ModalHeader, Segmented, Spinner } from "./ui";

let supportCache: Promise<MediaSupport[]> | null = null;
const support = () => (supportCache ??= mediaSupport().catch((e) => ((supportCache = null), Promise.reject(e))));

const timeLabel = (ms: number) => {
  const s = Math.floor(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}.${Math.floor((ms % 1000) / 100)}`;
};

type Cover = "none" | "frame" | "picture";

export function MediaDetails({
  media,
  platforms,
  onSaved,
  onClose,
}: {
  media: MediaRef;
  /** The chosen channels' platforms: id and display name. */
  platforms: { id: string; name: string }[];
  onSaved: (m: Media) => void;
  onClose: () => void;
}) {
  const altId = useId();
  const isVideo = media.mime.startsWith("video/");
  const [table, setTable] = useState<MediaSupport[] | null>(null);
  const [alt, setAlt] = useState(media.alt ?? "");
  const [cover, setCover] = useState<Cover>(media.thumbnailId ? "picture" : media.thumbnailMs != null ? "frame" : "none");
  const [frameMs, setFrameMs] = useState(media.thumbnailMs ?? 0);
  const [pictureId, setPictureId] = useState<string | null>(media.thumbnailId ?? null);
  const [pictures, setPictures] = useState<Media[] | null>(null);
  const [duration, setDuration] = useState<number | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const video = useRef<HTMLVideoElement>(null);

  useEffect(() => {
    support()
      .then(setTable)
      .catch((e: Error) => setError(e.message));
    if (isVideo) api.listMedia().then((all) => setPictures(all.filter((m) => m.mime === "image/jpeg" || m.mime === "image/png")));
  }, [isVideo]);

  useEffect(() => {
    if (video.current) video.current.currentTime = frameMs / 1000;
  }, [frameMs, cover]);

  const rows = useMemo(() => {
    const seen = new Set<string>();
    return platforms
      .filter((p) => !seen.has(p.id) && seen.add(p.id))
      .map((p) => ({ ...p, s: table?.find((t) => t.provider === p.id) }))
      .filter((r) => r.s);
  }, [platforms, table]);
  const altPlatforms = rows.filter((r) => r.s!.altText);
  const noAlt = rows.filter((r) => !r.s!.altText);
  const tightest = Math.min(...altPlatforms.map((r) => r.s!.altMax ?? Infinity));
  const n = [...alt.trim()].length;
  const over = Number.isFinite(tightest) && n > tightest;
  const coverPlatforms = rows.filter((r) => r.s!.coverFrame || r.s!.coverImage);
  // With a picture as the cover, a frame is still needed for platforms that only take a frame.
  const frameOnly = coverPlatforms.filter((r) => !r.s!.coverImage);
  const showFrame = cover === "frame" || (cover === "picture" && frameOnly.length > 0);

  const save = async () => {
    setSaving(true);
    setError(null);
    try {
      const m = await setMediaDetails(media.id, {
        alt,
        ...(isVideo
          ? {
              thumbnailMs: showFrame ? Math.round(frameMs) : null,
              thumbnailId: cover === "picture" ? pictureId : null,
            }
          : {}),
      });
      onSaved(m);
      onClose();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setSaving(false);
    }
  };

  return (
    <Modal label="Media details" onClose={onClose} className="w-[560px]">
      <ModalHeader title={isVideo ? "Video details" : "Picture details"} onClose={onClose} />
      <div className="scroll-quiet flex min-h-0 flex-col gap-5 overflow-y-auto px-5 py-5">
        <div className="flex gap-4">
          <MediaThumb media={media} className="h-[96px] w-[96px] shrink-0 rounded-[8px] border border-line object-cover" alt={media.alt ?? ""} />
          <div className="flex min-w-0 flex-1 flex-col gap-1.5">
            <label htmlFor={altId} className="text-[13px] font-medium">
              Alt text
            </label>
            <textarea
              id={altId}
              value={alt}
              onChange={(e) => setAlt(e.target.value)}
              rows={3}
              data-autofocus=""
              placeholder={isVideo ? "Describe the video for people who can’t see it" : "Describe the picture for people who can’t see it"}
              className={`resize-none rounded-[8px] border bg-surface px-3 py-2 outline-none placeholder:text-faint focus:border-ink ${over ? "border-st-failed" : "border-line-strong"}`}
              aria-describedby={`${altId}-limits`}
            />
            <div id={`${altId}-limits`} className="flex flex-col gap-1 text-[12px]">
              {!table ? null : rows.length === 0 ? (
                <p className="text-muted">Choose a channel to see where the alt text goes.</p>
              ) : (
                <>
                  {altPlatforms.length > 0 && (
                    <p className="flex flex-wrap gap-x-3 gap-y-1">
                      {altPlatforms.map((r) => {
                        const max = r.s!.altMax;
                        const bad = max != null && n > max;
                        return (
                          <span key={r.id} className={`tabular-nums ${bad ? "font-medium text-st-failed" : "text-muted"}`}>
                            {r.name} {max != null ? `${n} / ${max.toLocaleString()}` : n}
                          </span>
                        );
                      })}
                    </p>
                  )}
                  {noAlt.length > 0 && <p className="text-faint">{noAlt.map((r) => r.name).join(" and ")} won’t get the alt text.</p>}
                </>
              )}
            </div>
          </div>
        </div>
        {isVideo && (
          <section aria-label="Cover" className="flex flex-col gap-3 border-t border-line pt-5">
            <div className="flex items-center justify-between gap-3">
              <h3 className="text-[13px] font-medium">Cover</h3>
              <Segmented
                label="Cover"
                value={cover}
                onChange={setCover}
                options={[
                  { value: "none", label: "Platform’s choice" },
                  { value: "frame", label: "A frame" },
                  { value: "picture", label: "A picture" },
                ]}
              />
            </div>
            {table && (
              <p className="text-[12px] text-muted">
                {coverPlatforms.length
                  ? `Used by ${coverPlatforms.map((r) => r.name).join(" and ")}.${frameOnly.length && cover === "picture" ? ` ${frameOnly.map((r) => r.name).join(" and ")} take${frameOnly.length === 1 ? "s" : ""} the frame below instead of a picture.` : ""}`
                  : rows.length
                    ? "None of the chosen platforms takes a cover from Posta yet. It’s kept for platforms that do."
                    : "Instagram uses the cover for Reels; TikTok takes a frame."}
              </p>
            )}
            {showFrame && (
              <div className="flex flex-col gap-2">
                {cover === "picture" && <p className="text-[12px] text-muted">The frame, for platforms that only take a frame:</p>}
                <video
                  ref={video}
                  src={api.mediaUrl(media)}
                  muted
                  playsInline
                  preload="auto"
                  className="max-h-[220px] w-full rounded-[8px] bg-[#2b2b2b] object-contain"
                  onLoadedMetadata={(e) => {
                    const d = e.currentTarget.duration;
                    if (Number.isFinite(d)) setDuration(d * 1000);
                    e.currentTarget.currentTime = frameMs / 1000;
                  }}
                  aria-label="Video frame"
                />
                <div className="flex items-center gap-3">
                  <input
                    type="range"
                    min={0}
                    max={Math.max(0, Math.floor(duration ?? 0))}
                    step={100}
                    value={Math.min(frameMs, duration ?? frameMs)}
                    onChange={(e) => setFrameMs(Number(e.target.value))}
                    disabled={!duration}
                    aria-label="Frame time"
                    className="flex-1 accent-[var(--color-ink)]"
                  />
                  <span className="w-14 text-right text-[12px] text-muted tabular-nums">{timeLabel(frameMs)}</span>
                </div>
              </div>
            )}
            {cover === "picture" &&
              (!pictures ? (
                <Spinner />
              ) : pictures.length === 0 ? (
                <p className="flex items-center gap-2 text-muted">
                  <ImageIcon size={14} aria-hidden /> Add a JPEG or PNG picture to your library to use it as the cover.
                </p>
              ) : (
                <div className="grid grid-cols-[repeat(auto-fill,minmax(64px,1fr))] gap-1.5" role="radiogroup" aria-label="Cover picture">
                  {pictures.map((p) => (
                    <button
                      key={p.id}
                      type="button"
                      role="radio"
                      aria-checked={pictureId === p.id}
                      aria-label={p.alt ?? p.name ?? "Picture"}
                      onClick={() => setPictureId(p.id)}
                      className={`aspect-square overflow-hidden rounded-[6px] ${pictureId === p.id ? "ring-2 ring-ink ring-offset-1 ring-offset-surface" : "hover:opacity-80"}`}
                    >
                      <MediaThumb media={p} className="h-full w-full object-cover" />
                    </button>
                  ))}
                </div>
              ))}
          </section>
        )}
        {error && <ErrorNote message={error} />}
      </div>
      <div className="flex shrink-0 items-center gap-2 border-t border-line px-5 py-3">
        <p className="flex-1 text-[12px] text-faint">Saved with the file in your library, for every post that uses it.</p>
        <Button onClick={onClose}>Cancel</Button>
        <Button variant="primary" onClick={() => void save()} busy={saving} disabled={over || (cover === "picture" && !pictureId)}>
          Save
        </Button>
      </div>
    </Modal>
  );
}

/** The small button on an attached item that opens its details; marks alt text and a cover once set. */
export function MediaDetailsButton({ media, onClick }: { media: MediaRef; onClick: () => void }) {
  const hasAlt = !!media.alt?.trim();
  const hasCover = media.mime.startsWith("video/") && (media.thumbnailId != null || media.thumbnailMs != null);
  const label = [hasAlt ? "ALT" : null, hasCover ? "Cover" : null].filter(Boolean).join(" · ") || "ALT";
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={`Alt text${media.mime.startsWith("video/") ? " and cover" : ""}${hasAlt ? " (set)" : ""}`}
      title={hasAlt ? media.alt! : "Add alt text"}
      className={`absolute bottom-1 left-1 rounded-[4px] px-1 py-px text-[10px] leading-[14px] font-semibold tracking-wide ${
        hasAlt || hasCover ? "bg-ink text-on-ink" : "bg-surface/90 text-ink-soft opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
      }`}
    >
      {label}
    </button>
  );
}
