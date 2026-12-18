// Settings → Appearance: theme, interface language and time zone (Additions 0.12).

import { useEffect, useMemo, useState, type ReactNode } from "react";
import * as api from "../lib/api";
import { setThemePref, themePref } from "../lib/theme";
import type { Theme, TimeZoneSetting } from "../lib/types";
import { setZone, zoneAbbreviation } from "../lib/zone";
import { ErrorNote, Segmented, useToast } from "../components/ui";
import { WindowColourPicker } from "../components/WindowColour";
import { onTextSizeChange, setTextSize, textSizePref, TEXT_SIZES, type TextSize } from "../lib/textSize";
import { LANGUAGES, currentLanguage, languagePref, setLanguagePref, systemLanguage, t, tr, type LanguageCode } from "../i18n";

/** Where the catalogues live, for "Help improve them". */
const TRANSLATIONS_URL = "https://github.com/trongawesome/posta/tree/HEAD/apps/desktop/src/i18n/locales";

export function SettingsSection({ title, description, children }: { title: string; description?: ReactNode; children: ReactNode }) {
  return (
    <section className="border-b border-line pb-8 not-first:pt-8 last:border-b-0">
      <h2 className="font-medium">{title}</h2>
      {description && <p className="mt-1 text-muted">{description}</p>}
      <div className="mt-4">{children}</div>
    </section>
  );
}

const themes = (): { value: Theme; label: string }[] => [
  { value: "light", label: t("appearance.themeLight") },
  { value: "dark", label: t("appearance.themeDark") },
  { value: "system", label: t("appearance.matchSystem") },
];

/** "14:05" now in `zone`. */
const clockIn = (zone: string) => {
  try {
    const lang = currentLanguage();
    return new Intl.DateTimeFormat(lang === "en" ? "en-GB" : lang, { timeZone: zone, hour: "2-digit", minute: "2-digit", weekday: "short" }).format(new Date());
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
      toast(s.zone ? t("appearance.nowPlansIn", { zone: s.effective }) : t("appearance.nowFollowsComputer"));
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
      const region = z.includes("/") ? z.slice(0, z.indexOf("/")) : t("appearance.otherRegion");
      m.set(region, [...(m.get(region) ?? []), z]);
    }
    return [...m.entries()];
  }, [zones]);

  return (
    <>
      <SettingsSection title={t("appearance.theme")} description={t("appearance.themeHelp")}>
        <Segmented label={t("appearance.theme")} value={theme} onChange={changeTheme} options={themes()} />
      </SettingsSection>
      <SettingsSection title={t("appearance.windowColour")} description={t("appearance.windowColourHelp")}>
        <WindowColourPicker />
      </SettingsSection>
      <TextSizeSection />
      <LanguageSection />
      <SettingsSection title={t("appearance.timeZone")} description={t("appearance.timeZoneHelp")}>
        <label htmlFor="time-zone" className="font-medium">
          {t("appearance.planIn")}
        </label>
        <div className="mt-2 flex flex-wrap items-center gap-3">
          <select
            id="time-zone"
            value={zone?.zone ?? ""}
            disabled={!zone || saving}
            onChange={(e) => void changeZone(e.target.value)}
            className="h-8 max-w-[320px] rounded-btn border border-line-strong bg-field px-2 outline-none focus:border-ink"
          >
            {!zone && <option value="">{t("common.loading")}</option>}
            {zone && <option value="">{t("appearance.computerZone", { zone: zone.computer })}</option>}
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
              {t("appearance.clockThere", { time: clockIn(zone.effective), zone: zoneAbbreviation(zone.effective) })}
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

/** Text size: the whole interface, bigger or smaller. The keys change it too, so it follows them. */
function TextSizeSection() {
  const [size, setSize] = useState<TextSize>(textSizePref);
  useEffect(() => onTextSizeChange(() => setSize(textSizePref())), []);
  const mac = /Mac/.test(navigator.userAgent);
  const percent = new Intl.NumberFormat(currentLanguage(), { style: "percent" });
  return (
    <SettingsSection
      title={t("appearance.textSize")}
      description={t("appearance.textSizeHelp", { bigger: mac ? "⌘+" : "Ctrl +", smaller: mac ? "⌘−" : "Ctrl −", reset: mac ? "⌘0" : "Ctrl 0" })}
    >
      <Segmented
        label={t("appearance.textSize")}
        value={String(size)}
        onChange={(v) => setTextSize(Number(v) as TextSize)}
        options={TEXT_SIZES.map((s) => ({ value: String(s), label: percent.format(s) }))}
      />
    </SettingsSection>
  );
}

/** The interface language: the computer's, or one picked from the list. Changing it reloads the window. */
function LanguageSection() {
  const [pref, setPref] = useState<LanguageCode | "system">(languagePref);
  const system = LANGUAGES.find((l) => l.code === systemLanguage())?.name ?? LANGUAGES[0].name;
  const change = (v: string) => {
    const next = v === "system" ? "system" : (v as LanguageCode);
    setPref(next);
    setLanguagePref(next);
  };
  return (
    <SettingsSection title={t("appearance.language")} description={t("appearance.languageHelp")}>
      <label htmlFor="language" className="font-medium">
        {t("appearance.languageLabel")}
      </label>
      <div className="mt-2">
        <select
          id="language"
          value={pref}
          onChange={(e) => change(e.target.value)}
          className="h-8 max-w-[320px] rounded-btn border border-line-strong bg-field px-2 outline-none focus:border-ink"
        >
          <option value="system">{t("appearance.languageSystem", { language: system })}</option>
          {LANGUAGES.map((l) => (
            <option key={l.code} value={l.code} lang={l.code} dir={l.rtl ? "rtl" : "ltr"}>
              {l.name}
            </option>
          ))}
        </select>
      </div>
      <p className="mt-2 text-[12px] text-muted">
        {tr("appearance.languageNote", {
          link: (
            <a href={TRANSLATIONS_URL} target="_blank" rel="noreferrer" className="underline underline-offset-2 hover:text-ink">
              {t("appearance.languageNoteLink")}
            </a>
          ),
        })}
      </p>
    </SettingsSection>
  );
}
