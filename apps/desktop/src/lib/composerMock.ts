// Browser-preview versions of the 0.13 commands (composer_commands.rs).
// Nothing is sent anywhere: link cards and click counts are made up.

import { PostaError } from "./errors";
import { mockStore } from "./mock";
import type { Media } from "./types";
import type { LinkPreview, MediaDetailsInput, MediaSupport, PostLinkClicks, ShortenerInput, ShortenerSettings } from "./composerTypes";

const delay = (ms = 200) => new Promise((r) => setTimeout(r, ms));

const SUPPORT: MediaSupport[] = [
  { provider: "bluesky", altText: true, altMax: null, coverFrame: false, coverImage: false, note: "Alt text goes with pictures." },
  { provider: "mastodon", altText: true, altMax: null, coverFrame: false, coverImage: false, note: "Alt text goes with pictures and videos." },
  { provider: "instagram", altText: true, altMax: 1000, coverFrame: true, coverImage: true, note: "Alt text goes with pictures, not stories. A video cover is used for Reels and carousel videos." },
  { provider: "instagram-facebook", altText: true, altMax: 1000, coverFrame: true, coverImage: true, note: "Alt text goes with pictures, not stories. A video cover is used for Reels and carousel videos." },
  { provider: "threads", altText: true, altMax: 1000, coverFrame: false, coverImage: false, note: "Alt text goes with pictures and videos." },
  { provider: "linkedin", altText: true, altMax: null, coverFrame: false, coverImage: false, note: "Alt text goes with pictures." },
  { provider: "tiktok", altText: false, altMax: null, coverFrame: true, coverImage: false, note: "TikTok takes a video frame as the cover when posting directly." },
  { provider: "youtube", altText: false, altMax: null, coverFrame: false, coverImage: true, note: "YouTube uses a picture as the video's thumbnail. It takes JPEG and PNG." },
  { provider: "pinterest", altText: true, altMax: 500, coverFrame: true, coverImage: true, note: "The pin takes the alt text of its first picture, or of its video." },
  { provider: "pinterest-sandbox", altText: true, altMax: 500, coverFrame: false, coverImage: false, note: "The pin takes the alt text of its first picture." },
  { provider: "x", altText: false, altMax: null, coverFrame: false, coverImage: false, note: "Posta doesn't send alt text or covers to X yet." },
  { provider: "facebook", altText: false, altMax: null, coverFrame: false, coverImage: false, note: "Posta doesn't send alt text or covers to Facebook yet." },
];

const NAMES = { dub: "Dub", shortio: "Short.io", kutt: "Kutt" } as const;
const DOMAINS = { dub: "dub.sh", shortio: "", kutt: "kutt.it" } as const;

let shortener: ShortenerSettings | null = null;

function cardPicture(title: string) {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="627" viewBox="0 0 1200 627"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#C9D8F0"/><stop offset="1" stop-color="#7C97C8"/></linearGradient></defs><rect width="1200" height="627" fill="url(#g)"/><text x="72" y="340" font-family="system-ui,sans-serif" font-size="64" fill="#fff">${title.replace(/[<&]/g, "")}</text></svg>`;
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

function checkShortener(s: ShortenerInput): ShortenerSettings {
  const domain = (s.domain ?? "").trim().replace(/^https?:\/\//, "").replace(/\/$/, "").toLowerCase() || DOMAINS[s.service];
  if (!domain) throw new PostaError("invalid", `Enter the short link domain you set up at ${NAMES[s.service]} (for example go.example.com).`);
  if (!domain.includes(".") || /[\s/]/.test(domain)) throw new PostaError("invalid", `“${domain}” is not a domain name.`);
  const key = (s.apiKey ?? "").trim();
  const hasKey = !!key || (!!shortener?.hasKey && shortener.service === s.service);
  if (!hasKey) throw new PostaError("invalid", `Paste your ${NAMES[s.service]} API key.`);
  if (key.includes("wrong")) throw new PostaError("invalid", `${NAMES[s.service]} refused the key. Check it in Settings, Links.`);
  return { service: s.service, name: NAMES[s.service], domain, apiUrl: s.apiUrl?.trim() || null, hasKey: true };
}

const URL_RE = /https?:\/\/[^\s<>"]+[^\s<>".,;:!?)]/g;

export const composerMock = {
  async media_support(): Promise<MediaSupport[]> {
    return structuredClone(SUPPORT);
  },
  async set_media_details(args: { id: string; details: MediaDetailsInput }): Promise<Media> {
    await delay(120);
    const m = mockStore.media(args.id);
    if (!m) throw new PostaError("not_found", `Could not find media ${args.id}. It may have been deleted.`);
    const d = args.details;
    const video = m.mime.startsWith("video/");
    if ((d.thumbnailId || d.thumbnailMs != null) && !video) throw new PostaError("invalid", "Only a video can have a cover.");
    const next: Media = { ...m };
    if (d.alt !== undefined) next.alt = d.alt.trim() || null;
    if (d.thumbnailId !== undefined) next.thumbnailId = d.thumbnailId;
    if (d.thumbnailMs !== undefined) next.thumbnailMs = d.thumbnailMs;
    mockStore.setMedia(next);
    return structuredClone(next);
  },
  async link_shortener(): Promise<ShortenerSettings | null> {
    return shortener ? { ...shortener } : null;
  },
  async set_link_shortener(args: { settings: ShortenerInput }): Promise<ShortenerSettings> {
    await delay();
    shortener = checkShortener(args.settings);
    return { ...shortener };
  },
  async clear_link_shortener(): Promise<void> {
    shortener = null;
  },
  async test_link_shortener(args: { settings?: ShortenerInput | null }): Promise<string> {
    await delay(400);
    const s = args.settings ? checkShortener(args.settings) : shortener;
    if (!s) throw new PostaError("invalid", "No link shortener is set up. Choose one in Settings, Links.");
    return `${s.name} accepted the key`;
  },
  async link_clicks(args: { postId: string }): Promise<PostLinkClicks> {
    await delay(300);
    const thread = mockStore.thread(args.postId);
    const root = thread[0];
    const on = !!root && (root.settings as Record<string, unknown> | null)?.shortenLinks === true;
    if (!shortener || !on) return { service: shortener?.name ?? null, period: shortener ? "all time" : null, links: [] };
    const urls = [...new Set(thread.flatMap((p) => p.content.replace(/<[^>]+>/g, " ").replace(/&amp;/g, "&").match(URL_RE) ?? []))];
    return {
      service: shortener.name,
      period: shortener.service === "shortio" ? "last 30 days" : "all time",
      links: urls.map((u, i) => ({ original: u, short: `https://${shortener!.domain}/p${i + 1}x`, clicks: 37 - i * 11 > 0 ? 37 - i * 11 : 3, error: null })),
    };
  },
  async link_preview(args: { url: string }): Promise<LinkPreview> {
    await delay(500);
    let host = "";
    try {
      host = new URL(args.url).hostname.replace(/^www\./, "");
    } catch {
      throw new PostaError("invalid", `“${args.url}” is not a web address.`);
    }
    if (args.url.includes("fail")) throw new PostaError("invalid", "The page answered 404.");
    const title = host === "example.com" ? "Example Domain" : `What’s new at ${host}`;
    return {
      url: args.url,
      title,
      description: "A short summary from the page, as its Open Graph tags describe it.",
      imageUrl: args.url.includes("noimage") ? null : cardPicture(title),
      site: host,
    };
  },
};
