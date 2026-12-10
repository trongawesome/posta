// Links in the composer (0.13): the "shorten links when sending" option,
// the LinkedIn link card in the preview, and click counts for the post
// statistics dialog.

import { useEffect, useState } from "react";
import { Link2, MousePointerClick } from "lucide-react";
import { linkClicks, linkPreview, linkShortener } from "../lib/composerApi";
import type { LinkPreview, PostLinkClicks, ShortenerSettings } from "../lib/composerTypes";
import { navigate, useStore } from "../lib/store";
import { toPlainText } from "../lib/text";
import { Spinner } from "./ui";

const LINK = /https?:\/\/[^\s<>"'()]+[^\s<>"'().,;:!?]/g;

/** The `http(s)://` links in a post's text, as a person reads them, without repeats. */
export function linksIn(stored: string): string[] {
  return [...new Set(toPlainText(stored).match(LINK) ?? [])];
}

// ---------------------------------------------------------------- shorten option

export function ShortenLinksOption({ checked, onChange, hasLinks, onLeave }: { checked: boolean; onChange: (v: boolean) => void; hasLinks: boolean; onLeave: () => void }) {
  const { postsVersion } = useStore();
  const [service, setService] = useState<ShortenerSettings | null | undefined>(undefined);
  useEffect(() => {
    linkShortener()
      .then(setService)
      .catch(() => setService(null));
  }, [postsVersion]);

  if (!hasLinks && !checked) return null;
  if (service === undefined) return null;
  if (!service)
    return (
      <p className="flex items-center gap-2 text-[12px] text-muted">
        <Link2 size={13} aria-hidden />
        <span>
          To shorten links and count their clicks,{" "}
          <a
            href="#/settings/links"
            className="text-ink underline underline-offset-2"
            onClick={(e) => {
              e.preventDefault();
              onLeave();
              navigate({ name: "settings", tab: "links" });
            }}
          >
            set up a link shortener
          </a>
          .
        </span>
      </p>
    );
  return (
    <label className="flex cursor-pointer items-start gap-2.5">
      <input type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} className="mt-[3px] accent-[var(--color-ink)]" />
      <span>
        <span className="font-medium">Shorten links when sending</span>
        <span className="block text-[12px] text-muted">
          With {service.name} ({service.domain}). Your text keeps the full links; the short ones are made when you schedule and reused if a send is retried.
        </span>
      </span>
    </label>
  );
}

// ---------------------------------------------------------------- LinkedIn card

const cards = new Map<string, Promise<LinkPreview>>();
const card = (url: string) => {
  let p = cards.get(url);
  if (!p) {
    p = linkPreview(url);
    cards.set(url, p);
    p.catch(() => setTimeout(() => cards.delete(url), 30_000));
  }
  return p;
};

/** The article card LinkedIn gets for a post with a link and no media. */
export function LinkedInCard({ text }: { text: string }) {
  const url = linksIn(text)[0] ?? null;
  const [shown, setShown] = useState<{ url: string; card: LinkPreview | null; error?: string } | null>(null);
  useEffect(() => {
    if (!url) return;
    let live = true;
    const t = setTimeout(() => {
      card(url)
        .then((c) => live && setShown({ url, card: c }))
        .catch((e: Error) => live && setShown({ url, card: null, error: e.message }));
    }, 600);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [url]);

  if (!url) return null;
  if (!shown || shown.url !== url)
    return (
      <div className="mx-3 mb-2 rounded-[6px] border border-line px-3 py-2.5">
        <Spinner label="Reading the link" />
      </div>
    );
  if (!shown.card)
    return (
      <p className="mx-3 mb-2 text-[11px] text-faint" title={shown.error}>
        No link card: the page couldn’t be read, so the post goes out as text.
      </p>
    );
  const c = shown.card;
  return (
    <div className="border-y border-line bg-side" aria-label="Link card">
      {c.imageUrl && <img src={c.imageUrl} alt="" className="aspect-[1.91/1] w-full object-cover" referrerPolicy="no-referrer" />}
      <div className="px-3 py-2">
        <p className="line-clamp-2 text-[14px] leading-snug font-semibold">{c.title}</p>
        <p className="truncate text-[12px] text-muted">{c.site}</p>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- clicks

/** Click counts for the post's short links, in the post statistics dialog. */
export function LinkClicksSection({ postId }: { postId: string }) {
  const [data, setData] = useState<PostLinkClicks | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    linkClicks(postId)
      .then(setData)
      .catch((e: Error) => setError(e.message));
  }, [postId]);

  if (error) return <p className="text-[12px] text-st-failed">{error}</p>;
  if (!data) return <Spinner label="Counting link clicks" />;
  if (!data.links.length) return null;
  return (
    <section aria-labelledby="link-clicks-h" className="flex flex-col gap-2">
      <h3 id="link-clicks-h" className="flex items-center gap-1.5 text-[12px] font-medium text-muted">
        <MousePointerClick size={13} aria-hidden />
        Link clicks{data.service ? ` from ${data.service}` : ""}
        {data.period ? `, ${data.period}` : ""}
      </h3>
      <ul className="flex flex-col divide-y divide-line rounded-[8px] border border-line">
        {data.links.map((l) => (
          <li key={l.short} className="flex items-center gap-3 px-3 py-2">
            <div className="min-w-0 flex-1">
              <p className="truncate font-medium">{l.short.replace(/^https?:\/\//, "")}</p>
              <p className="truncate text-[12px] text-muted" title={l.original}>
                {l.original}
              </p>
            </div>
            {l.clicks != null ? (
              <span className="text-[15px] font-semibold tabular-nums">{l.clicks.toLocaleString()}</span>
            ) : (
              <span className="max-w-[180px] text-right text-[12px] text-muted" title={l.error ?? undefined}>
                {l.error ? "Couldn’t count" : "No count"}
              </span>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}
