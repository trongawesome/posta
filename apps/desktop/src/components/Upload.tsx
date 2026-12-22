// How far a post's upload is (Post.upload), wherever the post is shown.

import type { UploadView } from "../lib/types";
import { uploadPercent } from "../lib/uploads";
import { t } from "../i18n";

/** "Uploading 40%" */
export const uploadLabel = (u: UploadView): string => t("upload.progress", { percent: uploadPercent(u) });

/** The bar on its own; its label is read out with it. */
export function UploadBar({ upload, className = "" }: { upload: UploadView; className?: string }) {
  const percent = uploadPercent(upload);
  return (
    <span
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={percent}
      aria-label={uploadLabel(upload)}
      className={`block h-1 overflow-hidden rounded-full bg-track ${className}`}
    >
      <span className="block h-full rounded-full bg-accent transition-[width] duration-500 ease-snap motion-reduce:transition-none" style={{ width: `${percent}%` }} />
    </span>
  );
}

/** The bar with what it means for the person. */
export function UploadStatus({ upload }: { upload: UploadView }) {
  return (
    <div className="flex flex-col gap-1.5">
      <p className="text-[12px] leading-[17px] text-muted">
        <span className="font-medium text-ink tabular-nums">{uploadLabel(upload)}</span>
        {" · "}
        {t("upload.keepOn")}
      </p>
      <UploadBar upload={upload} />
    </div>
  );
}
