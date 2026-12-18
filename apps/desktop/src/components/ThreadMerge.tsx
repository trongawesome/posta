// Merge a thread into one post: the reverse of splitting. Shows the merged
// text first; after merging, a toast offers Undo.

import { useState } from "react";
import { GitMergeIcon } from "./icons";
import { isBlank, toEditorHtml, toPlainText } from "../lib/text";
import { Button } from "./ui";
import { t } from "../i18n";
import { formatNumber } from "../i18n/format";

/** The posts' texts as one: each post's paragraphs, a blank line between posts. */
export function mergeTexts(texts: string[]): string {
  return texts
    .filter((t) => !isBlank(t))
    .map(toEditorHtml)
    .join("<p></p>");
}

export function ThreadMerge({
  first,
  replies,
  count,
  limit,
  ownTexts,
  onMerge,
}: {
  /** The first post's shared text. */
  first: string;
  /** The other posts' texts, in order. */
  replies: string[];
  /** The merged text's count as the channels get it. */
  count: (content: string) => number;
  limit?: number;
  /** Some channels have their own text, which merging leaves alone. */
  ownTexts: boolean;
  onMerge: (merged: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const merged = mergeTexts([first, ...replies]);
  const n = count(merged);
  const over = limit != null && n > limit;
  const posts = 1 + replies.filter((r) => !isBlank(r)).length;

  if (!open)
    return (
      <button
        type="button"
        onClick={() => setOpen(true)}
        className="flex h-8 items-center gap-1.5 self-start rounded-[8px] px-2 text-muted hover:bg-hover hover:text-ink"
      >
        <GitMergeIcon size={14} aria-hidden />
        {t("thread.mergeButton")}
      </button>
    );

  return (
    <div className="anim-fade flex flex-col gap-2.5 rounded-[8px] border border-line bg-side p-3" role="region" aria-label={t("thread.mergeRegion")}>
      <div className="flex items-baseline justify-between gap-3">
        <p className="font-medium">
          {t("thread.mergeTitle", { count: posts })}
        </p>
        <span className={`text-[12px] tabular-nums ${over ? "font-medium text-st-failed" : "text-muted"}`}>
          {limit ? t("composer.countOfLimit", { n: String(n), limit: formatNumber(limit) }) : n}
        </span>
      </div>
      <div className="scroll-quiet max-h-[180px] overflow-y-auto rounded-[8px] border border-line bg-surface px-3 py-2 whitespace-pre-wrap text-ink-soft">
        {toPlainText(merged)}
      </div>
      <p className="text-[12px] text-muted">
        {over ? t("thread.mergeOverLimit", { limit: formatNumber(limit!) }) : ""}
        {t("thread.mergeMediaMoves")}
        {ownTexts ? t("thread.mergeOwnTexts") : ""}
      </p>
      <div className="flex items-center gap-2">
        <Button
          size="sm"
          variant="primary"
          onClick={() => {
            setOpen(false);
            onMerge(merged);
          }}
        >
          {t("thread.merge")}
        </Button>
        <Button size="sm" variant="ghost" onClick={() => setOpen(false)}>
          {t("common.cancel")}
        </Button>
      </div>
    </div>
  );
}
