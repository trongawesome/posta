// Short or regular video: YouTube decides from the file, so the composer reads
// the file's own size and length and says what will come of it.

import { useEffect, useState } from "react";
import { mediaUrl } from "../lib/api";
import type { MediaRef } from "../lib/types";
import { videoKind } from "../lib/youtube";
import { t } from "../i18n";

/** What a post's video will be on YouTube; null until the file is read (or when it can't be). */
export function useVideoKind(media: MediaRef | undefined): ReturnType<typeof videoKind> | null {
  const src = media?.mime.startsWith("video/") ? mediaUrl(media) : null;
  const [read, setRead] = useState<{ src: string; kind: ReturnType<typeof videoKind> } | null>(null);
  useEffect(() => {
    if (!src) return;
    const video = document.createElement("video");
    video.preload = "metadata";
    video.muted = true;
    video.onloadedmetadata = () => {
      if (video.videoWidth && Number.isFinite(video.duration))
        setRead({ src, kind: videoKind({ width: video.videoWidth, height: video.videoHeight, seconds: video.duration }) });
    };
    video.src = src;
    return () => {
      video.onloadedmetadata = null;
      video.removeAttribute("src");
      video.load();
    };
  }, [src]);
  return read && read.src === src ? read.kind : null;
}

export function VideoKindLine({ media }: { media: MediaRef | undefined }) {
  const kind = useVideoKind(media);
  if (!kind) return null;
  return (
    <p className="text-[12px] text-muted">
      {kind.short ? t("composer.youtube.short") : t("composer.youtube.regular")}
      {kind.needsPhoneCheck && <> {t("composer.youtube.phone")}</>}
    </p>
  );
}
