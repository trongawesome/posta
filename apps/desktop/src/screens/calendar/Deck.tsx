// A day's covers as a deck: the front one on top, the edges of the others
// peeking out above it. Weeks and Month use it; a time line under the deck
// chooses which cover is in front.

import { PostMenu, useCantMove } from "../../components/MovePost";
import { Cover } from "../../components/Cover";
import { previewText } from "../../lib/text";
import { groupMoveReason, type CoverGroup } from "../../lib/coverGroups";
import type { ComposerRequest } from "../Calendar";
import { useDraggable, useDrag } from "./shared";
import { t } from "../../i18n";

/** A day's covers stacked; `front` is on top, the edges of the others peek out above it. */
export function Deck({ groups, front, ratio = "9/16", onCompose }: { groups: CoverGroup[]; front: number; ratio?: "9/16" | "3/4"; onCompose: (r: ComposerRequest) => void }) {
  return (
    // Height from padding, not aspect-ratio: WebKit sizes a month grid's rows
    // before it resolves aspect-ratio heights, and the time lines overlapped the next week.
    <div className="relative w-full" style={{ paddingTop: ratio === "9/16" ? "177.78%" : "133.33%" }}>
      {groups.length > 2 && <span className="absolute inset-x-4 -top-[9px] h-5 rounded-t-[10px] bg-line" aria-hidden />}
      {groups.length > 1 && <span className="absolute inset-x-2 -top-[5px] h-5 rounded-t-[10px] bg-line-strong" aria-hidden />}
      {groups.map((g, i) => (
        <DeckCover key={g.key} group={g} visible={i === front} caption={ratio === "9/16"} onCompose={onCompose} />
      ))}
    </div>
  );
}

function DeckCover({ group, visible, caption, onCompose }: { group: CoverGroup; visible: boolean; caption: boolean; onCompose: (r: ComposerRequest) => void }) {
  const drag = useDrag();
  const draggable = useDraggable(group);
  const cantMove = useCantMove();
  return (
    <div
      {...(visible ? draggable.props : {})}
      aria-hidden={!visible}
      className={`group/card absolute inset-0 transition-opacity duration-200 ease-snap motion-reduce:transition-none ${visible ? "" : "pointer-events-none opacity-0"} ${draggable.dragging ? "opacity-40" : ""} ${visible && draggable.movable ? "cursor-grab active:cursor-grabbing" : ""}`}
    >
      <button
        type="button"
        tabIndex={visible ? 0 : -1}
        onClick={() => onCompose({ postId: group.lead.id })}
        aria-label={t("calendar.openPost", { text: previewText(group.lead.content).slice(0, 80) })}
        className="block h-full w-full rounded-item focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
      >
        <Cover group={group} ratio="fill" caption={caption} textSize={caption ? "md" : "sm"} />
      </button>
      {visible && (
        <PostMenu
          post={group.lead}
          reason={groupMoveReason(group, cantMove)}
          onOpen={() => onCompose({ postId: group.lead.id })}
          onMove={() => drag.moveTo(group)}
          className="absolute end-2 bottom-2 z-10 opacity-0 transition-opacity group-focus-within/card:opacity-100 group-hover/card:opacity-100"
        />
      )}
    </div>
  );
}
