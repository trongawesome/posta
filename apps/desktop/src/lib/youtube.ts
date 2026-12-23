// What the composer works out about a YouTube video before it is sent.

/** YouTube counts at most this many characters of tags. */
export const MAX_TAGS = 500;

const SHORT_SECONDS = 180;
const UNVERIFIED_SECONDS = 15 * 60;

/**
 * YouTube decides what a video becomes from its shape and length: up to three
 * minutes, and as tall as it is wide or taller, is a Short. Longer than 15
 * minutes needs a channel verified by phone.
 */
export function videoKind(v: { width: number; height: number; seconds: number }): { short: boolean; needsPhoneCheck: boolean } {
  return { short: v.height >= v.width && v.seconds <= SHORT_SECONDS, needsPhoneCheck: v.seconds > UNVERIFIED_SECONDS };
}

/** As YouTube counts tags (the core's tags_len): commas count, and so do the quotes around a tag with a space. */
export function tagsLength(text: string): number {
  const tags = text
    .split(",")
    .map((x) => x.trim())
    .filter(Boolean);
  return tags.reduce((n, tag) => n + [...tag].length + (tag.includes(" ") ? 2 : 0), 0) + Math.max(0, tags.length - 1);
}

/**
 * What to say of a scheduled video that Posta uploads ahead of its time.
 * YouTube can only time public ones, so the others go up as they stay.
 * `heldAs` is who can watch the video YouTube has already, or null. One that
 * was unlisted is uploaded again for another audience (the core's
 * can_change_held).
 */
export function uploadNote(privacy: unknown, heldAs: string | null) {
  const there = heldAs !== null && (heldAs !== "unlisted" || privacy === "unlisted");
  if (privacy === "private") return there ? "composer.sendFrom.holdsPrivate" : "composer.sendFrom.uploadsPrivate";
  if (privacy === "unlisted") return there ? "composer.sendFrom.holdsUnlisted" : "composer.sendFrom.uploadsUnlisted";
  return there ? "composer.sendFrom.platformHolds" : "composer.sendFrom.platformUploads";
}
