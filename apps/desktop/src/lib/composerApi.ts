// The 0.13 commands (media details and links), in src-tauri/src/composer_commands.rs.
// Inside Tauri they go through `invoke`; in a plain browser to ./composerMock.ts.

import { invoke } from "@tauri-apps/api/core";
import { inTauri, PostaError } from "./api";
import { composerMock } from "./composerMock";
import type { Media } from "./types";
import type { LinkPreview, MediaDetailsInput, MediaSupport, PostLinkClicks, ShortenerInput, ShortenerSettings } from "./composerTypes";

type ComposerMock = typeof composerMock;

async function call<K extends keyof ComposerMock>(name: K, args: Parameters<ComposerMock[K]>[0] | Record<string, never> = {}): Promise<Awaited<ReturnType<ComposerMock[K]>>> {
  if (inTauri) {
    try {
      return (await invoke(name, { args })) as Awaited<ReturnType<ComposerMock[K]>>;
    } catch (e) {
      if (e instanceof Error) throw e;
      if (e && typeof e === "object" && "message" in e) {
        const o = e as { code?: unknown; message?: unknown };
        throw new PostaError(typeof o.code === "string" ? o.code : "unknown", String(o.message));
      }
      throw new PostaError("unknown", String(e));
    }
  }
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  return (composerMock[name] as (a: any) => any)(args);
}

/** Which platform takes alt text and video covers, and the alt text limit where one is known. */
export const mediaSupport = (): Promise<MediaSupport[]> => call("media_support");
/** Sets a media item's alt text and video cover (kept on the library item; posts take a copy when saved). */
export const setMediaDetails = (id: string, details: MediaDetailsInput): Promise<Media> => call("set_media_details", { id, details });
/** The saved link shortener (never the key); null when none is set up. */
export const linkShortener = (): Promise<ShortenerSettings | null> => call("link_shortener");
export const setLinkShortener = (settings: ShortenerInput): Promise<ShortenerSettings> => call("set_link_shortener", { settings });
export const clearLinkShortener = (): Promise<void> => call("clear_link_shortener");
/** Checks the key with one request that makes no link. */
export const testLinkShortener = (settings: ShortenerInput | null): Promise<string> => call("test_link_shortener", { settings });
/** The short links of a post's thread with their clicks. */
export const linkClicks = (postId: string): Promise<PostLinkClicks> => call("link_clicks", { postId });
/** The card a link gets on LinkedIn (public pages only). */
export const linkPreview = (url: string): Promise<LinkPreview> => call("link_preview", { url });
