// Types of the 0.13 additions (media details and links). Same JSON shapes as
// posta-core's media_details.rs and links/ (camelCase).

/** What one platform takes per media item. */
export interface MediaSupport {
  provider: string;
  /** Alt text reaches the platform. */
  altText: boolean;
  /** The platform's stated limit, when one is known. */
  altMax?: number | null;
  /** A video frame can be chosen as the cover. */
  coverFrame: boolean;
  /** A picture can be chosen as the cover. */
  coverImage: boolean;
  note: string;
}

/** What to change on a media item; a missing field stays as it is, `null` removes it. */
export interface MediaDetailsInput {
  alt?: string;
  thumbnailId?: string | null;
  thumbnailMs?: number | null;
}

export type ShortenerService = "dub" | "shortio" | "kutt";

export interface ShortenerSettings {
  service: ShortenerService;
  name: string;
  domain: string;
  apiUrl?: string | null;
  hasKey: boolean;
}

export interface ShortenerInput {
  service: ShortenerService;
  domain?: string | null;
  apiUrl?: string | null;
  /** Empty keeps the saved key. */
  apiKey?: string | null;
}

export interface LinkClicks {
  original: string;
  short: string;
  clicks?: number | null;
  error?: string | null;
}

export interface PostLinkClicks {
  service?: string | null;
  period?: string | null;
  links: LinkClicks[];
}

export interface LinkPreview {
  url: string;
  title: string;
  description?: string | null;
  imageUrl?: string | null;
  site: string;
}

/** The post setting (on the first post) that turns shortening on. */
export const SHORTEN_SETTING = "shortenLinks";
