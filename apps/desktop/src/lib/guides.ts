// Setup guides for the own-keys screens. The text lives in one place,
// docs/guides/steps.json (written alongside docs/guides/*.md); it is bundled
// at build time, never copied here.
//
// Text may contain placeholders in double braces. `{{redirect_uri}}` is filled
// from the core (ProviderInfo.oauth.redirectUri). The website, privacy policy
// and terms come from SITE_VALUES below. Anything without a value (the logo
// file) shows as a clearly marked "not available yet" note, never a made-up
// address.

import raw from "../../../../docs/guides/steps.json";
import { t } from "../i18n";

export interface GuideStep {
  title: string;
  /** The part of the setup the step belongs to ("Create the app"); steps of one part come together. */
  part?: string;
  /**
   * Something Posta can see for itself, shown under the step so the person
   * needn't go and look: "bucket" (a storage bucket is connected),
   * "bucket_domain" (its public address is on the person's own domain),
   * "bucket_domain_done" (the same, only ticking the step off, for a step
   * before the one that says it),
   * "bucket_domain_copy" (that domain, ready to copy).
   */
  check?: "bucket" | "bucket_domain" | "bucket_domain_done" | "bucket_domain_copy";
  body: string;
  /** Something to copy as it is, such as a command, shown in a copy box. */
  copy?: string;
  link: string | null;
  /** Shown only when this sign-in choice (`OAuthInfo.optionalScopes` key) is turned on. */
  option?: string;
}

export type GuideCheck = NonNullable<GuideStep["check"]>;

/** A need Posta can check, such as a storage bucket. */
export interface GuideNeed {
  text: string;
  check: GuideCheck;
}

/** A "before" item's text, whether or not it carries a check. */
export const needText = (n: string | GuideNeed): string => (typeof n === "string" ? n : n.text);

export interface Guide {
  /** What you can and can't do with your own app. Shown before any step. */
  limits: string[];
  /**
   * The first item says what you are about to make; the rest are what you
   * need. A need Posta can see for itself carries a check, shown under it.
   */
  before: (string | GuideNeed)[];
  steps: GuideStep[];
  /** Per form field (by the core's field key): the platform's own label and help. */
  fields: { key: string; platformLabel: string; help: string }[];
  troubleshooting: { problem: string; fix: string }[];
}

const GUIDES = raw as unknown as Record<string, Guide>;

/** The guide for a provider id (or "storage-bucket"), if there is one. */
export function guideFor(id: string): Guide | undefined {
  return GUIDES[id];
}

/** The steps to show, given the sign-in choices that are turned on. */
export function visibleSteps(guide: Guide, options: string[] = []): GuideStep[] {
  return guide.steps.filter((s) => !s.option || options.includes(s.option));
}

/**
 * Posta's public site, whose pages users may name in their own developer
 * apps (its terms say so). The domain is temporary: it matches
 * DEFAULT_SIGN_IN_PAGE_URL in crates/posta-core/src/oauth.rs and site/README.md.
 */
export const POSTA_SITE = "https://posta.undivided.app";
export const SITE_VALUES = {
  website_url: `${POSTA_SITE}/`,
  privacy_policy_url: `${POSTA_SITE}/privacy/`,
  terms_of_service_url: `${POSTA_SITE}/terms/`,
} as const;

/** Placeholders and what they stand for, for the "not available yet" note. */
const PLACEHOLDERS = ["redirect_uri", "website_url", "privacy_policy_url", "terms_of_service_url", "app_logo"] as const;
const placeholderName = (name: string): string | undefined =>
  (PLACEHOLDERS as readonly string[]).includes(name) ? t(`guides.placeholder.${name as (typeof PLACEHOLDERS)[number]}`) : undefined;

export type GuidePart = { kind: "text"; text: string } | { kind: "value"; name: string; value: string } | { kind: "missing"; name: string; label: string };

/**
 * Splits guide text into plain text and placeholders. A placeholder with a
 * value in `values` becomes a value part; any other is a missing part.
 */
export function guideParts(text: string, values: Record<string, string | null | undefined>): GuidePart[] {
  const out: GuidePart[] = [];
  const re = /\{\{(\w+)\}\}/g;
  let last = 0;
  for (let m = re.exec(text); m; m = re.exec(text)) {
    if (m.index > last) out.push({ kind: "text", text: text.slice(last, m.index) });
    const name = m[1];
    const value = values[name];
    out.push(value ? { kind: "value", name, value } : { kind: "missing", name, label: placeholderName(name) ?? name.replace(/_/g, " ") });
    last = m.index + m[0].length;
  }
  if (last < text.length) out.push({ kind: "text", text: text.slice(last) });
  return out;
}

/** Whether the text names a placeholder. */
export const mentions = (text: string, name: string) => text.includes(`{{${name}}}`);

/** A limit line split into its lead ("You can", "You can't") and the rest. */
export function splitLimit(line: string): { lead: string | null; text: string } {
  const m = /^(You can(?:'|’)t|You can):\s*(.*)$/s.exec(line);
  return m ? { lead: m[1], text: m[2] } : { lead: null, text: line };
}
