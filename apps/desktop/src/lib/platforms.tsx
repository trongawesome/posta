// Simple platform glyphs (plain inline SVG, no official artwork) and short
// per-platform notes for the connect screens. The own-keys setup guides
// (limits, steps, troubleshooting) come from docs/guides/steps.json, see
// ./guides.ts; what a provider needs (fields, redirect address, account
// choice, media hosting) comes from the core's ProviderInfo.

import type { ReactNode } from "react";
import type { ProviderInfo } from "./types";

interface PlatformMeta {
  color: string;
  /** Where the user creates keys. */
  portal?: { label: string; url: string };
  /** Plain-language note about what the user needs. */
  needs: string;
  /** Steps shown before the per-field steps (paste-a-token platforms). */
  intro?: string[];
  /** How long setup takes, shown in the platform list. */
  effort: string;
  /** Label of the account picker, when the provider asks for one (ProviderInfo.accountSelection). */
  picker?: string;
  /**
   * Own keys are an advanced path: "Connect with Posta" is the main option,
   * because an unreviewed app of your own can barely post (private or
   * role-only posts).
   */
  ownKeysAdvanced?: boolean;
  /** Where in the platform's own settings the user removes Posta's access (menu names vary by version). */
  appSettings?: string;
}

const META: Record<string, PlatformMeta> = {
  x: {
    color: "#111111",
    portal: { label: "developer.x.com", url: "https://developer.x.com/en/portal/dashboard" },
    needs: "An X developer account and an app of your own.",
    appSettings: "Settings and privacy, then Security and account access, then Apps and sessions",
    effort: "Needs a developer app",
  },
  linkedin: {
    color: "#0A66C2",
    portal: { label: "linkedin.com/developers", url: "https://www.linkedin.com/developers/apps" },
    needs: "A LinkedIn developer app. It must be linked to a company page you manage.",
    appSettings: "Settings, then Data privacy, then Permitted services",
    effort: "Needs a developer app",
  },
  facebook: {
    color: "#1877F2",
    portal: { label: "developers.facebook.com", url: "https://developers.facebook.com/apps" },
    needs: "A Meta developer app, and a Facebook Page you can create content on. The app can stay unpublished.",
    appSettings: "Settings, then Apps and websites (or Business integrations)",
    effort: "Needs a developer app",
    picker: "Choose the Pages to post to",
    ownKeysAdvanced: true,
  },
  instagram: {
    color: "#D62976",
    portal: { label: "developers.facebook.com", url: "https://developers.facebook.com/apps" },
    needs: "An Instagram professional account linked to a Facebook Page, a Meta developer app, and a storage bucket for photos.",
    appSettings: "Settings, then Apps and websites (or Business integrations)",
    effort: "Needs a developer app",
    picker: "Choose the Instagram accounts",
    ownKeysAdvanced: true,
  },
  tiktok: {
    color: "#111111",
    portal: { label: "developers.tiktok.com", url: "https://developers.tiktok.com/apps" },
    needs: "A TikTok developer app with Login Kit and the Content Posting API.",
    appSettings: "Settings and privacy, then Security and permissions, then Apps",
    effort: "Needs a developer app",
    ownKeysAdvanced: true,
  },
  bluesky: {
    color: "#1185FE",
    portal: { label: "bsky.app/settings", url: "https://bsky.app/settings/app-passwords" },
    needs: "Your handle and an app password. No developer account needed.",
    appSettings: "Settings, then App passwords (delete the one you made for Posta)",
    effort: "About 2 minutes",
    intro: ["Open Bluesky in your browser and sign in."],
  },
  mastodon: {
    color: "#6364FF",
    needs: "An access token from your Mastodon server. No developer account needed.",
    appSettings: "Preferences, then Development (delete the application you made for Posta), or Account, then Authorized apps",
    effort: "About 2 minutes",
    intro: ["Sign in to your Mastodon server in the browser."],
  },
  mock: {
    color: "#8a8a86",
    needs: "Nothing. This test platform only exists when Posta runs with POSTA_ENABLE_MOCK=1, and it sends nothing anywhere.",
    effort: "Instant, for testing",
    intro: ["Pick any account name. Posts to this channel are marked published without leaving your computer."],
  },
  threads: {
    color: "#111111",
    portal: { label: "developers.facebook.com", url: "https://developers.facebook.com/apps" },
    needs: "A Threads profile and a Meta developer app. Your Threads account must accept the app’s tester invitation before you sign in.",
    effort: "Needs a developer app",
  },
};

/** Providers that are another way to connect the same platform (ProviderInfo.connectionMethod.group) look like it. */
const SAME_AS: Record<string, string> = { "instagram-facebook": "instagram" };

/** The platform a provider belongs to, for its look: `instagram-facebook` is Instagram. */
export function platformOf(id: string): string {
  return SAME_AS[id] ?? id;
}

const FALLBACK: PlatformMeta = { color: "#6b6b6b", intro: [], needs: "", effort: "" };

export function platformMeta(id: string): PlatformMeta {
  return META[platformOf(id)] ?? FALLBACK;
}

/** Numbered setup steps for paste-a-token platforms: intro steps, then one per field. */
export function setupSteps(p: ProviderInfo): { text: string; fieldKey?: string }[] {
  const meta = platformMeta(p.id);
  const steps: { text: string; fieldKey?: string }[] = (meta.intro ?? []).map((text) => ({ text }));
  for (const f of p.fields) {
    steps.push({ text: f.hint ? `${f.label}: ${f.hint}.`.replace(/\.\.$/, ".") : `Copy the ${f.label.toLowerCase()} and paste it here.`, fieldKey: f.key });
  }
  steps.push({ text: "Click Test connection. Posta checks the details before saving them." });
  return steps;
}

/**
 * Generic own-keys steps for an OAuth provider that has no guide in
 * docs/guides/steps.json (for example the mock-oauth test platform).
 * `redirect` marks the step that shows the redirect address.
 */
export function oauthSteps(p: ProviderInfo): { text: string; redirect?: boolean }[] {
  const keys = p.fields.map((f) => f.label.toLowerCase());
  const keyList = keys.length > 1 ? `${keys.slice(0, -1).join(", ")} and ${keys[keys.length - 1]}` : (keys[0] ?? "keys");
  return [
    { text: `Create a developer app for ${p.name}.` },
    { text: "Register this redirect address in the app:", redirect: true },
    { text: `Copy the app’s ${keyList} and paste ${keys.length > 1 ? "them" : "it"} here.` },
    { text: p.accountSelection ? `Click Sign in with ${p.name}, approve Posta, then choose the accounts to add.` : `Click Sign in with ${p.name} and approve Posta.` },
  ];
}

// ---------------------------------------------------------------- glyphs

/** Line and fill glyphs on a 24 unit grid. Simple shapes, not official logos. */
function glyph(provider: string, color: string): ReactNode {
  switch (platformOf(provider)) {
    case "x":
      return (
        <>
          <path d="M4.2 4h4.3l11.3 16h-4.3z" fill={color} />
          <path d="M19.2 4.2 4.8 19.8" stroke={color} strokeWidth="1.7" strokeLinecap="round" fill="none" />
        </>
      );
    case "linkedin":
      return (
        <>
          <rect x="2.5" y="2.5" width="19" height="19" rx="4" fill={color} />
          <circle cx="7.6" cy="7.4" r="1.45" fill="#fff" />
          <rect x="6.35" y="9.8" width="2.5" height="7.9" rx=".4" fill="#fff" />
          <path d="M10.9 9.8h2.4v1.1c.5-.8 1.4-1.3 2.6-1.3 2 0 3.1 1.3 3.1 3.6v4.5h-2.5v-4.1c0-1.1-.4-1.8-1.4-1.8s-1.7.7-1.7 1.8v4.1h-2.5z" fill="#fff" />
        </>
      );
    case "facebook":
      return (
        <>
          <circle cx="12" cy="12" r="9.6" fill={color} />
          <path d="M13.3 21.4v-6.9h2.2l.35-2.6h-2.55v-1.6c0-.75.25-1.3 1.3-1.3h1.35V6.7c-.25-.03-1.05-.1-1.95-.1-1.95 0-3.25 1.2-3.25 3.35v1.95H8.6v2.6h2.15v6.9z" fill="#fff" />
        </>
      );
    case "instagram":
      return (
        <g fill="none" stroke={color} strokeWidth="1.9">
          <rect x="3.5" y="3.5" width="17" height="17" rx="5" />
          <circle cx="12" cy="12" r="3.9" />
          <circle cx="16.9" cy="7.1" r=".6" fill={color} stroke="none" />
        </g>
      );
    case "tiktok":
      return <path d="M13.4 3.5h2.7c.2 1.9 1.5 3.3 3.5 3.5v2.7c-1.3 0-2.5-.4-3.5-1v5.7a5.1 5.1 0 1 1-5.1-5.1h.3v2.8h-.3a2.3 2.3 0 1 0 2.4 2.3z" fill={color} />;
    case "bluesky":
      return (
        <path
          d="M12 10.9C10.8 8.6 7.6 4.4 5 4.1c-1.6-.2-2.1.9-2 2.4.1 1.1.6 4 1.3 5 .9 1.4 2.8 1.8 4.6 1.6-2.7.5-4.6 1.7-2.8 3.9 2.5 2.9 4.3.1 5.9-2.4 1.6 2.5 3.4 5.3 5.9 2.4 1.8-2.2-.1-3.4-2.8-3.9 1.8.2 3.7-.2 4.6-1.6.7-1 1.2-3.9 1.3-5 .1-1.5-.4-2.6-2-2.4-2.6.3-5.8 4.5-7 6.8z"
          fill={color}
        />
      );
    case "mastodon":
      return (
        <>
          <path d="M20.6 9.4c0-3.8-2.5-4.9-2.5-4.9-1.3-.6-3.4-.9-5.7-.9h-.8c-2.3 0-4.4.3-5.7.9 0 0-2.5 1.1-2.5 4.9 0 4.5-.1 9.8 6.9 10.6 1.7.2 3.2.1 4.2-.1v-1.9s-1.4.5-3.1.4c-1.6-.1-3.4-.2-3.6-2.2v-.6s1.6.4 3.6.5c1.2.1 2.4-.1 3.5-.2 2.2-.3 4.1-1.6 4.4-2.9.4-2 .3-4.7.3-4.7z" fill={color} />
          <path d="M8.3 13.3V9.6a1.65 1.65 0 0 1 3.3 0v2.3M11.6 11.9V9.6a1.65 1.65 0 0 1 3.3 0v3.7" stroke="#fff" strokeWidth="1.7" strokeLinecap="round" fill="none" />
        </>
      );
    case "threads":
      return (
        <path
          d="M16.4 11.3c-.1-2.6-1.8-4-4.3-4-1.7 0-3 .8-3.6 2M15.7 11.4c-3.5-.9-7 .1-6.8 2.6.2 2.4 4.9 2.5 6.2-.2.9-1.9.9-5.6-.9-7.5C12.5 4.4 7 5 5.6 9.6c-1 3.3-.2 7.7 3.3 9.2 3.3 1.4 7.9.3 9.2-3 .9-2.3-.6-4.1-2.4-4.4z"
          stroke={color}
          strokeWidth="1.8"
          fill="none"
          strokeLinecap="round"
        />
      );
    case "mock":
      return <circle cx="12" cy="12" r="8" fill="none" stroke={color} strokeWidth="2" strokeDasharray="3.2 2.6" />;
    default:
      return null;
  }
}

export function PlatformMark({ provider, size = 16, className = "" }: { provider: string; size?: number; className?: string }) {
  const m = platformMeta(provider);
  // Black marks (X, Threads, TikTok) take the text colour around them, so they show on a dark page and on dark buttons.
  const black = m.color === "#111111";
  const g = glyph(provider, black ? "currentColor" : m.color);
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" className={`shrink-0 ${className}`} role="img" aria-label={provider}>
      {g ?? (
        <>
          <rect x="3" y="3" width="18" height="18" rx="5" fill="none" stroke={m.color} strokeWidth="1.8" />
          <text x="12" y="12" dy="0.36em" textAnchor="middle" fontSize="10" fontWeight={600} fontFamily="-apple-system, system-ui, sans-serif" fill={m.color}>
            {(provider[0] ?? "?").toUpperCase()}
          </text>
        </>
      )}
    </svg>
  );
}
