// Settings → Appearance & time zone (Additions 0.12).

import { useEffect, useMemo, useState, type ReactNode } from "react";
import * as api from "../lib/api";
import { setThemePref, themePref } from "../lib/theme";
import type { Theme, TimeZoneSetting } from "../lib/types";
import { setZone, zoneAbbreviation } from "../lib/zone";
import { ErrorNote, Segmented, useToast } from "../components/ui";

export function SettingsSection({ title, description, children }: { title: string; description?: ReactNode; children: ReactNode }) {
  return (
    <section className="border-b border-line pb-8 not-first:pt-8 last:border-b-0">
      <h2 className="font-medium">{title}</h2>
      {description && <p className="mt-1 text-muted">{description}</p>}
      <div className="mt-4">{children}</div>
    </section>
  );
}

const THEMES: { value: Theme; label: string }[] = [
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
  { value: "system", label: "Match system" },
];

/** "14:05" now in `zone`. */
const clockIn = (zone: string) => {
  try {
    return new Intl.DateTimeFormat("en-GB", { timeZone: zone, hour: "2-digit", minute: "2-digit", weekday: "short" }).format(new Date());
  } catch {
    return "";
  }
};

export function AppearanceSettings() {
  const toast = useToast();
  const [theme, setTheme] = useState<Theme>(themePref);
  const changeTheme = (t: Theme) => {
    setTheme(t);
    setThemePref(t);
    // The window's own colours at the next start; the page has already changed.
    api.saveTheme(t).catch(() => {});
  };

  const [zone, setZoneSetting] = useState<TimeZoneSetting | null>(null);
  const [zones, setZones] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  useEffect(() => {
    Promise.all([api.timeZone(), api.timeZones()])
      .then(([z, list]) => {
        setZoneSetting(z);
        setZones(list);
      })
      .catch((e: Error) => setError(e.message));
  }, []);
  const changeZone = async (name: string) => {
    setSaving(true);
    setError(null);
    try {
      const s = await api.setTimeZone(name || null);
      setZoneSetting(s);
      setZone(s.zone ? s.effective : null);
      toast(s.zone ? `Posta now plans in ${s.effective}` : "Posta now follows this computer’s time zone");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setSaving(false);
    }
  };
  // Group the long list by region ("Europe/Paris" under Europe).
  const groups = useMemo(() => {
    const m = new Map<string, string[]>();
    for (const z of zones) {
      const region = z.includes("/") ? z.slice(0, z.indexOf("/")) : "Other";
      m.set(region, [...(m.get(region) ?? []), z]);
    }
    return [...m.entries()];
  }, [zones]);

  return (
    <>
      <SettingsSection title="Theme" description="Match system follows your computer’s light or dark setting, including when it changes during the day.">
        <Segmented label="Theme" value={theme} onChange={changeTheme} options={THEMES} />
      </SettingsSection>
      <SettingsSection
        title="Time zone"
        description="The calendar, the time you pick for a post, your channels’ posting times and repeating posts all use this time zone. Posts still go out at the right moment wherever your computer is."
      >
        <label htmlFor="time-zone" className="font-medium">
          Plan in
        </label>
        <div className="mt-2 flex flex-wrap items-center gap-3">
          <select
            id="time-zone"
            value={zone?.zone ?? ""}
            disabled={!zone || saving}
            onChange={(e) => void changeZone(e.target.value)}
            className="h-8 max-w-[320px] rounded-[6px] border border-line-strong bg-surface px-2 outline-none focus:border-ink"
          >
            {!zone && <option value="">Loading</option>}
            {zone && <option value="">This computer’s time zone ({zone.computer})</option>}
            {groups.map(([region, list]) => (
              <optgroup key={region} label={region}>
                {list.map((z) => (
                  <option key={z} value={z}>
                    {z.replace(/_/g, " ")}
                  </option>
                ))}
              </optgroup>
            ))}
          </select>
          {zone && (
            <span className="text-muted">
              {clockIn(zone.effective)} there now · {zoneAbbreviation(zone.effective)}
            </span>
          )}
        </div>
        {error && (
          <div className="mt-2">
            <ErrorNote message={error} />
          </div>
        )}
      </SettingsSection>
    </>
  );
}
