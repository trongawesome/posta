import { useEffect, useMemo, useState } from "react";
import { isToday, isYesterday, startOfDay } from "date-fns";
import { Cancel01Icon, Delete02Icon, ImageAdd01Icon, Link01Icon, Search01Icon, Upload04Icon, Video01Icon } from "../components/icons";
import * as api from "../lib/api";
import type { Media as MediaItem } from "../lib/types";
import { Button, EmptyState, ErrorNote, IconButton, MediaThumb, PageHeader, Segmented, Spinner, useToast } from "../components/ui";
import { MediaFromUrl } from "../components/MediaFromUrl";
import { errorText, t } from "../i18n";
import { formatDate, formatNumber } from "../i18n/format";

type Kind = "all" | "image" | "video";

function dayLabel(d: Date) {
  if (isToday(d)) return t("common.today");
  if (isYesterday(d)) return t("media.yesterday");
  return formatDate(d, "EEEE d MMMM yyyy");
}

function sizeLabel(bytes: number) {
  if (!bytes) return "";
  if (bytes < 1024 * 1024) return t("media.sizeKb", { n: Math.max(1, Math.round(bytes / 1024)) });
  return t("media.sizeMb", { n: formatNumber(bytes / 1024 / 1024, { minimumFractionDigits: 1, maximumFractionDigits: 1 }) });
}

function fileName(path: string, mime: string) {
  if (path.startsWith("data:") || path.startsWith("blob:")) {
    // Mock data URLs carry the name inside the SVG text.
    const m = decodeURIComponent(path).match(/>([\w.-]+\.(?:jpg|png|mp4|gif|webp|mov))</);
    return m?.[1] ?? (mime.startsWith("video/") ? t("media.video") : t("media.image"));
  }
  return path.split(/[\\/]/).pop() ?? path;
}

export function Media() {
  const toast = useToast();
  const [items, setItems] = useState<MediaItem[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [kind, setKind] = useState<Kind>("all");
  const [dragging, setDragging] = useState(false);
  const [uploading, setUploading] = useState(false);
  const [confirmId, setConfirmId] = useState<string | null>(null);
  const [fromUrl, setFromUrl] = useState(false);
  const [searchInput, setSearchInput] = useState("");
  const [search, setSearch] = useState("");

  // Search by file name as the person types, after a short pause.
  useEffect(() => {
    const timer = setTimeout(() => setSearch(searchInput.trim()), 250);
    return () => clearTimeout(timer);
  }, [searchInput]);

  const load = () => {
    setError(null);
    api
      .searchMedia(search || null)
      .then((p) => setItems(p.items))
      .catch((e: Error) => setError(errorText(e)));
  };
  useEffect(load, [search]);

  // Inside Tauri, files dropped from Finder arrive as paths.
  useEffect(() => {
    if (!api.inTauri) return;
    let unlisten: (() => void) | undefined;
    import("@tauri-apps/api/webview").then(({ getCurrentWebview }) =>
      getCurrentWebview()
        .onDragDropEvent(async (e) => {
          if (e.payload.type === "over" || e.payload.type === "enter") setDragging(true);
          else if (e.payload.type === "leave") setDragging(false);
          else if (e.payload.type === "drop") {
            setDragging(false);
            setUploading(true);
            try {
              for (const p of e.payload.paths) await api.importMedia(p);
              load();
            } catch (err) {
              setError(errorText(err));
            } finally {
              setUploading(false);
            }
          }
        })
        .then((u) => (unlisten = u)),
    );
    return () => unlisten?.();
  }, []);

  const upload = async (files: File[]) => {
    if (!files.length) return;
    setUploading(true);
    setError(null);
    try {
      const added = await api.importBrowserFiles(files);
      toast(t("media.filesAdded", { count: added.length }));
      load();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setUploading(false);
    }
  };

  // The Upload button: the system file dialog in Tauri, a file input in the browser.
  const pick = async () => {
    setError(null);
    try {
      setUploading(true);
      const added = await api.pickAndImportMedia();
      if (added.length) {
        toast(t("media.filesAdded", { count: added.length }));
        load();
      }
    } catch (e) {
      setError(errorText(e));
    } finally {
      setUploading(false);
    }
  };

  const remove = async (m: MediaItem) => {
    if (confirmId !== m.id) return setConfirmId(m.id);
    try {
      await api.deleteMedia(m.id);
      setItems((xs) => xs?.filter((x) => x.id !== m.id) ?? null);
      toast(t("media.deleted"));
    } catch (e) {
      setError(errorText(e));
    }
    setConfirmId(null);
  };

  const groups = useMemo(() => {
    const list = (items ?? []).filter((m) => kind === "all" || m.mime.startsWith(`${kind}/`));
    const map = new Map<number, MediaItem[]>();
    for (const m of [...list].sort((a, b) => b.createdAt.localeCompare(a.createdAt))) {
      const k = startOfDay(new Date(m.createdAt)).getTime();
      map.set(k, [...(map.get(k) ?? []), m]);
    }
    return [...map.entries()];
  }, [items, kind]);

  return (
    <div
      className="relative flex min-h-0 flex-1 flex-col"
      onDragOver={(e) => {
        if (api.inTauri) return;
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={(e) => {
        if (e.currentTarget === e.target) setDragging(false);
      }}
      onDrop={(e) => {
        if (api.inTauri) return;
        e.preventDefault();
        setDragging(false);
        void upload([...e.dataTransfer.files]);
      }}
    >
      <PageHeader title={t("media.title")} description={t("media.description")}>
        <div className="relative flex h-8 w-[200px] items-center rounded-[8px] border border-line-strong bg-surface focus-within:border-ink">
          <Search01Icon size={14} className="pointer-events-none absolute start-2.5 text-faint" aria-hidden />
          <input
            type="search"
            value={searchInput}
            onChange={(e) => setSearchInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape" && searchInput) {
                e.preventDefault();
                setSearchInput("");
              }
            }}
            placeholder={t("media.searchPlaceholder")}
            aria-label={t("media.searchPlaceholder")}
            spellCheck={false}
            className="h-full min-w-0 flex-1 bg-transparent pe-7 ps-8 text-[13px] outline-none placeholder:text-faint [&::-webkit-search-cancel-button]:hidden"
          />
          {searchInput && (
            <button
              type="button"
              aria-label={t("media.clearSearch")}
              onClick={() => setSearchInput("")}
              className="absolute end-1 flex h-6 w-6 items-center justify-center rounded-[4px] text-muted hover:bg-hover hover:text-ink"
            >
              <Cancel01Icon size={13} />
            </button>
          )}
        </div>
        <Segmented
          label={t("media.type")}
          value={kind}
          onChange={setKind}
          options={[
            { value: "all", label: t("media.typeAll") },
            { value: "image", label: t("media.typeImages") },
            { value: "video", label: t("media.typeVideos") },
          ]}
        />
        <Button onClick={() => setFromUrl(true)} disabled={fromUrl}>
          <Link01Icon size={14} aria-hidden />
          {t("media.fromUrl")}
        </Button>
        <Button variant="primary" busy={uploading} onClick={() => void pick()}>
          <Upload04Icon size={14} aria-hidden />
          {t("media.upload")}
        </Button>
      </PageHeader>

      <div className="scroll-quiet min-h-0 flex-1 overflow-y-auto p-page">
        {fromUrl && <MediaFromUrl onAdded={load} onClose={() => setFromUrl(false)} />}
        {error && (
          <div className="mb-4">
            <ErrorNote message={error} onRetry={load} />
          </div>
        )}
        {!items ? (
          <Spinner />
        ) : groups.length === 0 && search ? (
          <div className="rounded-[8px] border border-dashed border-line-strong">
            <EmptyState
              icon={<Search01Icon size={28} />}
              title={t("media.noMatches", { search })}
              body={t("media.noMatchesBody")}
              action={<Button onClick={() => setSearchInput("")}>{t("media.clearSearch")}</Button>}
            />
          </div>
        ) : groups.length === 0 ? (
          <div className="rounded-[8px] border border-dashed border-line-strong">
            <EmptyState
              icon={<ImageAdd01Icon size={28} />}
              title={items.length ? (kind === "image" ? t("media.noImages") : t("media.noVideos")) : t("media.empty")}
              body={t("media.emptyBody")}
            />
          </div>
        ) : (
          <div className="flex flex-col gap-8">
            {groups.map(([day, list]) => (
              <section key={day} aria-label={dayLabel(new Date(day))}>
                <h2 className="mb-3 text-[12px] font-medium text-muted">{dayLabel(new Date(day))}</h2>
                <ul className="grid grid-cols-[repeat(auto-fill,minmax(160px,1fr))] gap-4">
                  {list.map((m) => {
                    const name = m.name || fileName(m.path, m.mime);
                    return (
                      <li key={m.id} className="group">
                        <div className="relative aspect-[4/3] overflow-hidden rounded-[8px] border border-line bg-hover">
                          <MediaThumb media={m} alt={m.alt ?? ""} className="h-full w-full object-cover" />
                          {m.mime.startsWith("video/") && (
                            <span className="absolute bottom-2 start-2 flex items-center gap-1 rounded-[4px] bg-black/60 px-1.5 py-0.5 text-[11px] text-white">
                              <Video01Icon size={11} aria-hidden /> {t("media.video")}
                            </span>
                          )}
                          <div className="absolute top-1.5 end-1.5 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100">
                            {confirmId === m.id ? (
                              <Button size="sm" variant="danger" onClick={() => remove(m)} onBlur={() => setConfirmId(null)} autoFocus>
                                {t("common.delete")}
                              </Button>
                            ) : (
                              <IconButton label={t("media.deleteItem", { name })} onClick={() => remove(m)} className="bg-surface/90 text-ink hover:bg-surface">
                                <Delete02Icon size={14} />
                              </IconButton>
                            )}
                          </div>
                        </div>
                        <p className="mt-1.5 truncate text-[12px]">{name}</p>
                        <p className="text-[12px] text-muted">
                          {[m.width && m.height ? `${m.width}×${m.height}` : null, sizeLabel(m.size)].filter(Boolean).join(" · ")}
                        </p>
                      </li>
                    );
                  })}
                </ul>
              </section>
            ))}
          </div>
        )}
      </div>

      {dragging && (
        <div className="anim-fade pointer-events-none absolute inset-3 flex items-center justify-center rounded-[12px] border-2 border-dashed border-ink bg-surface/85">
          <p className="font-medium">{t("media.dropToAdd")}</p>
        </div>
      )}
    </div>
  );
}
