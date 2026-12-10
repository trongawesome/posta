// Simple platform glyphs (plain inline SVG, no official artwork) and the setup
// guide copy shown on each platform's connect screen. The facts in the guides
// come from docs/PLATFORM-RULES.md.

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
  /**
   * Own-keys sign-in steps for OAuth platforms. `{redirect}` is replaced with
   * the redirect address to register.
   */
  oauthSteps?: string[];
  /** The honest limits of using your own unreviewed app, in plain language. */
  limits?: string[];
  /** How long setup takes, shown in the platform list. */
  effort: string;
  /** Label of the account picker step, when the platform needs one. */
  picker?: string;
  /** Posts need a public media address (Settings > Media hosting). */
  needsPublicMedia?: boolean;
}

const META: Record<string, PlatformMeta> = {
  x: {
    color: "#111111",
    portal: { label: "developer.x.com", url: "https://developer.x.com/en/portal/dashboard" },
    needs: "An X developer account and an app of your own.",
    effort: "Needs a developer app",
    oauthSteps: [
      "Sign in to the X developer portal and create a project with an app inside it.",
      "Open the app’s User authentication settings. Turn on OAuth 2.0, choose Native app as the type, and set permissions to Read and write.",
      "Add this callback address exactly as shown: {redirect}. X wants 127.0.0.1 here, not localhost.",
      "Open Keys and tokens and copy the OAuth 2.0 Client ID. X doesn’t give native apps a secret, so that is all you need.",
      "Click Sign in with X and approve Posta in your browser.",
    ],
    limits: [
      "X charges for posting through its API: about $0.015 a post, and $0.20 for a post with a link, billed to your developer account.",
      "X’s docs don’t say whether new apps still get a free allowance.",
    ],
  },
  linkedin: {
    color: "#0A66C2",
    portal: { label: "linkedin.com/developers", url: "https://www.linkedin.com/developers/apps" },
    needs: "A LinkedIn developer app. It must be linked to a company page you manage.",
    effort: "Needs a developer app",
    oauthSteps: [
      "Create an app on LinkedIn Developers. Pick any company page you manage as the app’s page.",
      "On the Products tab, add Share on LinkedIn and Sign In with LinkedIn using OpenID Connect.",
      "On the Auth tab, add this authorized redirect address: {redirect}.",
      "Copy the Client ID and the Primary client secret from the Auth tab and paste them here.",
      "Click Sign in with LinkedIn and approve Posta in your browser.",
    ],
    limits: [
      "Posts go to your personal profile.",
      "Posting as a company page needs LinkedIn’s Community Management API, which LinkedIn only grants to registered businesses.",
    ],
  },
  facebook: {
    color: "#1877F2",
    portal: { label: "developers.facebook.com", url: "https://developers.facebook.com/apps" },
    needs: "A Meta developer app, and admin access to the Facebook Page you want to post to.",
    effort: "Needs a developer app",
    picker: "Choose the Page to post to",
    oauthSteps: [
      "Create an app on Meta for Developers and choose the Business type.",
      "Add the Facebook Login for Business product. In its settings, add {redirect} as a valid OAuth redirect address.",
      "Check that you are an admin of the Page. As the app’s creator you already have a role on the app.",
      "Open App settings, then Basic, and copy the App ID and App secret.",
      "Click Sign in with Facebook, approve Posta, then choose the Page.",
    ],
    limits: [
      "While your Meta app is in development mode, Meta says what it posts can only be seen by people with a role on the app. That likely includes Page posts.",
      "Making posts public needs Meta’s App Review and business verification.",
      "Local addresses like the one above only work while the app is in development mode.",
    ],
  },
  instagram: {
    color: "#D62976",
    portal: { label: "developers.facebook.com", url: "https://developers.facebook.com/apps" },
    needs: "An Instagram professional account linked to a Facebook Page, a Meta developer app, and a storage bucket for photos.",
    effort: "Needs a developer app",
    picker: "Choose the Instagram account",
    needsPublicMedia: true,
    oauthSteps: [
      "Make sure your Instagram account is a professional (business or creator) account linked to a Facebook Page.",
      "Create a Business app on Meta for Developers, or reuse your Facebook one, and add the Instagram product.",
      "Add {redirect} as a valid OAuth redirect address.",
      "Open App settings, then Basic, and copy the App ID and App secret.",
      "Click Sign in with Instagram, approve Posta, then choose the account.",
    ],
    limits: [
      "Instagram fetches photos from a public web address. Posta uploads them to your own storage bucket for the moment of posting, so set one up under Settings, Media hosting.",
      "In development mode, posts may only be visible to people with a role on the app. Meta’s docs don’t say for sure.",
    ],
  },
  tiktok: {
    color: "#111111",
    portal: { label: "developers.tiktok.com", url: "https://developers.tiktok.com/apps" },
    needs: "A TikTok developer app with Login Kit and the Content Posting API.",
    effort: "Needs a developer app",
    oauthSteps: [
      "Create an app on TikTok for Developers. Add Login Kit for Desktop and the Content Posting API.",
      "Add {redirect} as a redirect address. TikTok accepts local addresses for desktop apps.",
      "Copy the Client key and Client secret from the app’s page.",
      "Click Sign in with TikTok and approve Posta in your browser.",
    ],
    limits: [
      "Until TikTok reviews your app, everything it posts is private, and your account itself must be set to private when posting. At most 5 people a day can use the app.",
      "To make a post public later, switch your account to public, then set each post to Everyone in TikTok.",
      "TikTok doesn’t approve apps made only to post to your own accounts, so expect your app to stay unreviewed.",
    ],
  },
  bluesky: {
    color: "#1185FE",
    portal: { label: "bsky.app/settings", url: "https://bsky.app/settings/app-passwords" },
    needs: "Your handle and an app password. No developer account needed.",
    effort: "About 2 minutes",
    intro: ["Open Bluesky in your browser and sign in."],
  },
  mastodon: {
    color: "#6364FF",
    needs: "An access token from your Mastodon server. No developer account needed.",
    effort: "About 2 minutes",
    intro: ["Sign in to your Mastodon server in the browser."],
  },
  mock: {
    color: "#8a8a86",
    needs: "Nothing. This test platform only exists when Posta runs with POSTA_ENABLE_MOCK=1, and it sends nothing anywhere.",
    effort: "Instant, for testing",
    intro: ["Pick any account name. Posts to this channel are marked published without leaving your computer."],
  },
  threads: { color: "#111111", needs: "", effort: "Needs a developer app", needsPublicMedia: true },
};

const FALLBACK: PlatformMeta = { color: "#6b6b6b", intro: [], needs: "", effort: "" };

export function platformMeta(id: string): PlatformMeta {
  return META[id] ?? FALLBACK;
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

/** Numbered own-keys steps for OAuth platforms. Steps with `redirect` contain `{redirect}`. */
export function oauthSteps(p: ProviderInfo): { text: string; redirect?: boolean }[] {
  const meta = platformMeta(p.id);
  const steps = meta.oauthSteps ?? [
    `Create a developer app for ${p.name}.`,
    "Register the redirect address shown here.",
    "Copy the app’s keys and paste them here.",
    `Click Sign in with ${p.name}.`,
  ];
  return steps.map((s) => (s.includes("{redirect}") ? { text: s, redirect: true } : { text: s }));
}

// ---------------------------------------------------------------- glyphs

/** Line and fill glyphs on a 24 unit grid. Simple shapes, not official logos. */
function glyph(provider: string, color: string): ReactNode {
  switch (provider) {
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
  const g = glyph(provider, m.color);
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
