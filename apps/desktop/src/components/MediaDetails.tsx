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
import { errorText, t } from "../i18n";
import { formatList, formatNumber } from "../i18n/format";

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
      .catch((e: Error) => setError(errorText(e)));
    if (isVideo) api.listMedia().then((all) => setPictures(all.filter((m) => m.mime === "image/jpeg" || m.mime === "image/png")));
  }, [isVideo]);

  useEffect(() => {
    if (video.current) video.current.currentTime = frameMs / 1000;
  }, [frameMs, cover]);

  const rows = useMemo(() => {
    const seen = new Set<string>();
    return platforms
      .filter((p) => !seen.has(p.id) && seen.add(p.id))
      .map((p) => ({ ...p, s: table?.find((x) => x.provider === p.id) }))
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
      setError(errorText(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Modal label={t("mediaDetails.label")} onClose={onClose} className="w-[560px]">
      <ModalHeader title={isVideo ? t("mediaDetails.videoTitle") : t("mediaDetails.pictureTitle")} onClose={onClose} />
      <div className="scroll-quiet flex min-h-0 flex-col gap-5 overflow-y-auto px-5 py-5">
        <div className="flex gap-4">
          <MediaThumb media={media} className="h-[96px] w-[96px] shrink-0 rounded-[8px] border border-line object-cover" alt={media.alt ?? ""} />
          <div className="flex min-w-0 flex-1 flex-col gap-1.5">
            <label htmlFor={altId} className="text-[13px] font-medium">
              {t("mediaDetails.altText")}
            </label>
            <textarea
              id={altId}
              value={alt}
              onChange={(e) => setAlt(e.target.value)}
              rows={3}
              data-autofocus=""
              placeholder={isVideo ? t("mediaDetails.altPlaceholderVideo") : t("mediaDetails.altPlaceholderPicture")}
              className={`resize-none rounded-[8px] border bg-surface px-3 py-2 outline-none placeholder:text-faint focus:border-ink ${over ? "border-st-failed" : "border-line-strong"}`}
              aria-describedby={`${altId}-limits`}
            />
            <div id={`${altId}-limits`} className="flex flex-col gap-1 text-[12px]">
              {!table ? null : rows.length === 0 ? (
                <p className="text-muted">{t("mediaDetails.chooseChannel")}</p>
              ) : (
                <>
                  {altPlatforms.length > 0 && (
                    <p className="flex flex-wrap gap-x-3 gap-y-1">
                      {altPlatforms.map((r) => {
                        const max = r.s!.altMax;
                        const bad = max != null && n > max;
                        return (
                          <span key={r.id} className={`tabular-nums ${bad ? "font-medium text-st-failed" : "text-muted"}`}>
                            {r.name} {max != null ? `${n} / ${formatNumber(max)}` : n}
                          </span>
                        );
                      })}
                    </p>
                  )}
                  {noAlt.length > 0 && <p className="text-faint">{t("mediaDetails.noAlt", { platforms: formatList(noAlt.map((r) => r.name)) })}</p>}
                </>
              )}
            </div>
          </div>
        </div>
        {isVideo && (
          <section aria-label={t("mediaDetails.cover")} className="flex flex-col gap-3 border-t border-line pt-5">
            <div className="flex items-center justify-between gap-3">
              <h3 className="text-[13px] font-medium">{t("mediaDetails.cover")}</h3>
              <Segmented
                label={t("mediaDetails.cover")}
                value={cover}
                onChange={setCover}
                options={[
                  { value: "none", label: t("mediaDetails.coverNone") },
                  { value: "frame", label: t("mediaDetails.coverFrame") },
                  { value: "picture", label: t("mediaDetails.coverPicture") },
                ]}
              />
            </div>
            {table && (
              <p className="text-[12px] text-muted">
                {coverPlatforms.length
                  ? `${t("mediaDetails.usedBy", { platforms: formatList(coverPlatforms.map((r) => r.name)) })}${frameOnly.length && cover === "picture" ? ` ${t("mediaDetails.frameInstead", { count: frameOnly.length, platforms: formatList(frameOnly.map((r) => r.name)) })}` : ""}`
                  : rows.length
                    ? t("mediaDetails.noCoverPlatforms")
                    : t("mediaDetails.coverExplain")}
              </p>
            )}
            {showFrame && (
              <div className="flex flex-col gap-2">
                {cover === "picture" && <p className="text-[12px] text-muted">{t("mediaDetails.frameForPlatforms")}</p>}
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
                  aria-label={t("mediaDetails.videoFrame")}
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
                    aria-label={t("mediaDetails.frameTime")}
                    className="flex-1 accent-[var(--color-ink)]"
                  />
                  <span className="w-14 text-end text-[12px] text-muted tabular-nums">{timeLabel(frameMs)}</span>
                </div>
              </div>
            )}
            {cover === "picture" &&
              (!pictures ? (
                <Spinner />
              ) : pictures.length === 0 ? (
                <p className="flex items-center gap-2 text-muted">
                  <ImageIcon size={14} aria-hidden /> {t("mediaDetails.addPicture")}
                </p>
              ) : (
                <div className="grid grid-cols-[repeat(auto-fill,minmax(64px,1fr))] gap-1.5" role="radiogroup" aria-label={t("mediaDetails.coverPictureLabel")}>
                  {pictures.map((p) => (
                    <button
                      key={p.id}
                      type="button"
                      role="radio"
                      aria-checked={pictureId === p.id}
                      aria-label={p.alt ?? p.name ?? t("mediaDetails.picture")}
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
        <p className="flex-1 text-[12px] text-faint">{t("mediaDetails.savedWithFile")}</p>
        <Button onClick={onClose}>{t("common.cancel")}</Button>
        <Button variant="primary" onClick={() => void save()} busy={saving} disabled={over || (cover === "picture" && !pictureId)}>
          {t("common.save")}
        </Button>
      </div>
    </Modal>
  );
}

/** The small button on an attached item that opens its details; marks alt text and a cover once set. */
export function MediaDetailsButton({ media, onClick }: { media: MediaRef; onClick: () => void }) {
  const hasAlt = !!media.alt?.trim();
  const hasCover = media.mime.startsWith("video/") && (media.thumbnailId != null || media.thumbnailMs != null);
  const label = [hasAlt ? "ALT" : null, hasCover ? t("mediaDetails.cover") : null].filter(Boolean).join(" · ") || "ALT";
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={media.mime.startsWith("video/") ? (hasAlt ? t("mediaDetails.buttonAltCoverSet") : t("mediaDetails.buttonAltCover")) : hasAlt ? t("mediaDetails.buttonAltSet") : t("mediaDetails.buttonAlt")}
      title={hasAlt ? media.alt! : t("mediaDetails.addAlt")}
      className={`absolute bottom-1 start-1 rounded-[4px] px-1 py-px text-[10px] leading-[14px] font-semibold tracking-wide ${
        hasAlt || hasCover ? "bg-ink text-on-ink" : "bg-surface/90 text-ink-soft opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
      }`}
    >
      {label}
    </button>
  );
}
