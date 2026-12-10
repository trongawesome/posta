// Browser-preview versions of the Additions 0.12 commands (appearance,
// notifications, time zone). Same shapes as app_commands.rs. Nothing is
// sent: "Send test" only checks the fields.

import { PostaError } from "./errors";
import type { EmailSettings, NotificationSettings, Theme, TimeZoneSetting } from "./types";

const delay = (ms = 150) => new Promise((r) => setTimeout(r, ms));

const computerZone = (): string => {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  } catch {
    return "UTC";
  }
};

const allZones = (): string[] => {
  try {
    const list = (Intl as unknown as { supportedValuesOf?: (k: string) => string[] }).supportedValuesOf?.("timeZone");
    if (list?.length) return [...new Set([...list, "UTC"])].sort();
  } catch {
    // Older engines.
  }
  return ["UTC", "America/New_York", "America/Los_Angeles", "Europe/London", "Europe/Paris", "Asia/Tokyo", "Australia/Sydney"];
};

const ZONE_KEY = "posta.mock.timeZone";
let zone: string | null = (() => {
  try {
    return localStorage.getItem(ZONE_KEY);
  } catch {
    return null;
  }
})();

const off = { published: false, failed: false, attention: false, reconnect: false };
let notifications: NotificationSettings = { desktop: { ...off }, email: { ...off } };
let email: EmailSettings | null = null;
let theme: Theme = "system";

const setting = (): TimeZoneSetting => ({ zone, effective: zone ?? computerZone(), computer: computerZone() });

const ADDRESS = /^([^<>]*<)?[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+>?$/;

function checkEmail(s: EmailSettings): EmailSettings {
  const host = s.host.trim();
  if (!host) throw new PostaError("invalid", "Fill in the mail server.");
  if (/[/\s]/.test(host)) throw new PostaError("invalid", "The mail server is a host name such as smtp.example.com, without https:// or a path.");
  for (const [field, v] of [
    ["sender", s.from],
    ["recipient", s.to],
  ] as const) {
    if (!ADDRESS.test(v.trim())) throw new PostaError("invalid", `The ${field} address \`${v.trim()}\` doesn’t look like an email address.`);
  }
  const port = s.port || (s.security === "tls" ? 465 : s.security === "starttls" ? 587 : 25);
  return { ...s, host, port, from: s.from.trim(), to: s.to.trim(), username: s.username.trim() };
}

export const appMock = {
  async time_zone(): Promise<TimeZoneSetting> {
    await delay();
    return setting();
  },
  async set_time_zone(args: { zone: string | null }): Promise<TimeZoneSetting> {
    await delay();
    const want = args.zone?.trim();
    if (!want) zone = null;
    else {
      const found = allZones().find((z) => z.toLowerCase() === want.toLowerCase());
      if (!found) throw new PostaError("invalid", `Unknown time zone \`${want}\`. Use a name such as Europe/London or America/New_York.`);
      zone = found;
    }
    try {
      if (zone) localStorage.setItem(ZONE_KEY, zone);
      else localStorage.removeItem(ZONE_KEY);
    } catch {
      // Not kept; fine.
    }
    return setting();
  },
  async time_zones(): Promise<string[]> {
    return allZones();
  },
  async theme(): Promise<Theme> {
    return theme;
  },
  async set_theme(args: { theme: Theme }): Promise<Theme> {
    theme = args.theme;
    return theme;
  },
  async notification_settings(): Promise<NotificationSettings> {
    await delay();
    return structuredClone(notifications);
  },
  async set_notification_settings(args: { settings: NotificationSettings }): Promise<NotificationSettings> {
    await delay();
    notifications = structuredClone(args.settings);
    return structuredClone(notifications);
  },
  async send_test_notification(): Promise<void> {
    await delay();
  },
  async email_settings(): Promise<EmailSettings | null> {
    await delay();
    return email ? { ...email, password: "" } : null;
  },
  async set_email_settings(args: { settings: EmailSettings }): Promise<EmailSettings> {
    await delay(300);
    const s = checkEmail(args.settings);
    const passwordSaved = !!s.password || !!email?.passwordSaved;
    email = { ...s, password: "", passwordSaved };
    return { ...email };
  },
  async clear_email_settings(): Promise<void> {
    await delay();
    email = null;
  },
  async send_test_email(args: { settings: EmailSettings | null }): Promise<string> {
    await delay(700);
    const s = args.settings ? checkEmail(args.settings) : email;
    if (!s) throw new PostaError("invalid", "Set up email first.");
    return s.to;
  },
};
