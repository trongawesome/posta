// Posts that are uploaded in pieces and then held by the platform until their
// time (YouTube). Posta can still change them, unlike posts being sent.

import type { Post, UploadView } from "./types";

/** Whole percents; 100 only when every byte is there. */
export function uploadPercent(u: UploadView): number {
  return u.total > 0 ? Math.floor((u.sent / u.total) * 100) : 0;
}

/**
 * Whether the editor shows a post without letting it be changed. `now` is the
 * post as it is at the moment, `opened` as it was when the editor opened.
 */
export function isLocked(opened: Pick<Post, "status" | "upload">, now: Pick<Post, "status" | "upload"> = opened): boolean {
  if (opened.status === "published") return true;
  if (opened.status !== "publishing") return false;
  return now.status === "published" || (now.status === "publishing" && !now.upload);
}

export type MoveBlock = "reply" | "held" | "sending" | "published" | "resend";

/** Why a post can't move to another time. `managesHeld`: its platform lets Posta change what it holds (ProviderInfo). */
export function moveBlock(p: Pick<Post, "status" | "upload" | "parentId" | "releaseUrl">, managesHeld: boolean): MoveBlock | null {
  if (p.parentId) return "reply";
  switch (p.status) {
    case "draft":
      return null;
    case "scheduled":
      return p.releaseUrl && !managesHeld ? "held" : null;
    case "publishing":
      return p.upload ? null : "sending";
    case "published":
      return "published";
    default:
      return "resend";
  }
}
