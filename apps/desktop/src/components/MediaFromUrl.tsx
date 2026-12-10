// Media → From a web address (additions 0.11): download an image or video
// into the library.

import { useState } from "react";
import * as api from "../lib/api";
import { Button, ErrorNote, useToast } from "./ui";
import { errorText, t } from "../i18n";

export function MediaFromUrl({ onAdded, onClose }: { onAdded: () => void; onClose: () => void }) {
  const toast = useToast();
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const add = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.uploadMediaFromUrl(url.trim());
      toast(t("composer.mediaUrl.added"));
      setUrl("");
      onAdded();
      onClose();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <form
      className="mb-4 flex flex-col gap-2 rounded-[10px] border border-line p-3"
      onSubmit={(e) => {
        e.preventDefault();
        if (url.trim()) void add();
      }}
    >
      <label htmlFor="media-url" className="text-[13px] font-medium">
        {t("composer.mediaUrl.label")}
      </label>
      <div className="flex items-center gap-2">
        <input
          id="media-url"
          value={url}
          onChange={(e) => {
            setUrl(e.target.value);
            setError(null);
          }}
          // i18n-ignore: an example address
          placeholder="https://example.com/photo.jpg"
          spellCheck={false}
          autoComplete="off"
          autoFocus
          aria-invalid={!!error || undefined}
          className={`h-9 min-w-0 flex-1 rounded-[8px] border bg-white px-3 outline-none placeholder:text-faint focus:border-ink ${error ? "border-st-failed" : "border-line-strong"}`}
        />
        <Button type="submit" variant="primary" busy={busy} disabled={!url.trim()}>
          {t("common.add")}
        </Button>
        <Button variant="ghost" onClick={onClose}>
          {t("common.cancel")}
        </Button>
      </div>
      <p className="text-[12px] text-muted">{t("composer.mediaUrl.note")}</p>
      {error && <ErrorNote message={error} />}
    </form>
  );
}
