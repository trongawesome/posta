// Setup guides for the own-keys screens. The text lives in one place,
// docs/guides/steps.json (written alongside docs/guides/*.md); it is bundled
// at build time, never copied here.
//
// Text may contain placeholders in double braces. `{{redirect_uri}}` is filled
// from the core (ProviderInfo.oauth.redirectUri). The others name things Posta
// does not have yet (its website, privacy policy, terms, logo): the screen
// shows them as clearly marked "not available yet" notes, never a made-up
// address.

import raw from "../../../../docs/guides/steps.json";

export interface GuideStep {
  title: string;
  body: string;
  link: string | null;
  /** Shown only when this sign-in choice (`OAuthInfo.optionalScopes` key) is turned on. */
  option?: string;
}

export interface Guide {
  /** What you can and can't do with your own app. Shown before any step. */
  limits: string[];
  /** The first item says what you are about to make; the rest are what you need. */
  before: string[];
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

/** Placeholders and what they stand for, for the "not available yet" note. */
export const PLACEHOLDER_NAMES: Record<string, string> = {
  redirect_uri: "Posta’s redirect address",
  website_url: "Posta’s website address",
  privacy_policy_url: "Posta’s privacy policy address",
  terms_of_service_url: "Posta’s terms of service address",
  app_logo: "Posta’s app logo",
};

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
    out.push(value ? { kind: "value", name, value } : { kind: "missing", name, label: PLACEHOLDER_NAMES[name] ?? name.replace(/_/g, " ") });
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
