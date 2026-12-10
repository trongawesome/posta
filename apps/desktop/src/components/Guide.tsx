// Renders a setup guide from docs/guides/steps.json (see lib/guides.ts):
// the limits, what you need, the numbered steps and the troubleshooting list.

import { useState, type ReactNode } from "react";
import { Check, ChevronDown, Copy, ExternalLink, Info, TriangleAlert } from "lucide-react";
import { guideParts, mentions, splitLimit, visibleSteps, type Guide, type GuidePart } from "../lib/guides";
import { IconButton } from "./ui";

/** Values for the placeholders a guide may use. Leave a name out when Posta doesn't have it. */
export type GuideValues = Record<string, string | null | undefined>;

/** Guide text with its placeholders filled in or marked as not available yet. */
export function GuideText({ text, values }: { text: string; values: GuideValues }) {
  return (
    <>
      {guideParts(text, values).map((p, i) => (
        <Part key={i} part={p} />
      ))}
    </>
  );
}

function Part({ part }: { part: GuidePart }) {
  if (part.kind === "text") return <>{part.text}</>;
  if (part.kind === "value") return <code className="rounded-[4px] bg-hover px-1 py-px font-mono text-[12px] break-all">{part.value}</code>;
  return (
    <span
      className="mx-0.5 inline-flex items-center gap-1 rounded-[4px] border border-dashed border-st-review px-1.5 py-px align-baseline text-[12px] text-st-review"
      title={`Posta doesn’t have this yet: ${part.label}. Leave the field empty if the platform allows it, or come back once Posta publishes it.`}
    >
      <TriangleAlert size={11} aria-hidden />
      {part.label}: not available yet
    </span>
  );
}

/** "You can / You can't" before any setup step. */
export function GuideLimits({ guide, title = "What you can and can’t do with your own app" }: { guide: Guide; title?: string }) {
  if (!guide.limits.length) return null;
  return (
    <aside aria-labelledby="limits-h" className="rounded-[8px] border border-line bg-side px-4 py-3.5">
      <h3 id="limits-h" className="flex items-center gap-1.5 font-medium">
        <Info size={14} className="text-muted" aria-hidden />
        {title}
      </h3>
      <ul className="mt-2 flex list-disc flex-col gap-1.5 pl-5 text-[#3d3d3b] marker:text-faint">
        {guide.limits.map((l) => {
          const { lead, text } = splitLimit(l);
          return (
            <li key={l}>
              {lead && <span className="font-medium text-ink">{lead}: </span>}
              {text}
            </li>
          );
        })}
      </ul>
    </aside>
  );
}

/** What you are about to make, and what you need for it. */
export function GuideBefore({ guide }: { guide: Guide }) {
  if (!guide.before.length) return null;
  const [intro, ...needs] = guide.before;
  return (
    <div className="mt-1">
      <p className="text-muted">{intro}</p>
      {needs.length > 0 && (
        <>
          <p className="mt-3 font-medium">You need</p>
          <ul className="mt-1 flex list-disc flex-col gap-1 pl-5 text-[#3d3d3b] marker:text-faint">
            {needs.map((n) => (
              <li key={n}>{n}</li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

/** The numbered steps. A step that names the redirect address gets a copy box under it. */
export function GuideSteps({
  guide,
  values,
  activeIndex,
  redirectNote,
  redirectMissing,
  options,
}: {
  guide: Guide;
  values: GuideValues;
  /** Sign-in choices turned on: steps marked with another choice are left out. */
  options?: string[];
  activeIndex?: number | null;
  redirectNote?: ReactNode;
  /** Shown instead of the copy box when there is no redirect address (the sign-in page is turned off). */
  redirectMissing?: ReactNode;
}) {
  return (
    <StepList
      items={visibleSteps(guide, options).map((s, i) => ({
        text: <GuideText text={s.title} values={values} />,
        extra: (
          <>
            {mentions(s.title + s.body, "redirect_uri") && <CopyBox value={values.redirect_uri ?? null} note={redirectNote} label="Copy the redirect address" missing={redirectMissing} />}
            {s.body && (
              <p className="mt-1 text-muted">
                <GuideText text={s.body} values={values} />
              </p>
            )}
            {s.link && (
              <a href={s.link} target="_blank" rel="noreferrer" className="mt-1.5 inline-flex items-center gap-1 text-[12px] text-ink underline underline-offset-2">
                {s.link.replace(/^https?:\/\//, "").replace(/\/$/, "")}
                <ExternalLink size={11} aria-hidden />
              </a>
            )}
          </>
        ),
        active: activeIndex === i,
      }))}
    />
  );
}

/** Problems and fixes, folded away until needed. */
export function GuideTroubleshooting({ guide, values }: { guide: Guide; values: GuideValues }) {
  const [open, setOpen] = useState(false);
  if (!guide.troubleshooting.length) return null;
  return (
    <div className="mt-6 rounded-[8px] border border-line">
      <button type="button" aria-expanded={open} onClick={() => setOpen((o) => !o)} className="flex h-10 w-full items-center gap-2 px-3.5 text-left font-medium hover:bg-[#fcfcfb]">
        If something goes wrong
        <span className="flex-1" />
        <ChevronDown size={15} className={`text-muted transition-transform ${open ? "rotate-180" : ""}`} aria-hidden />
      </button>
      {open && (
        <dl className="flex flex-col gap-3 border-t border-line px-3.5 py-3">
          {guide.troubleshooting.map((t) => (
            <div key={t.problem}>
              <dt className="font-medium">{t.problem}</dt>
              <dd className="mt-0.5 text-[#3d3d3b]">
                <GuideText text={t.fix} values={values} />
              </dd>
            </div>
          ))}
        </dl>
      )}
    </div>
  );
}

/** Numbered steps with a line between them. */
export function StepList({ items }: { items: { text: ReactNode; extra?: ReactNode; after?: ReactNode; active?: boolean; done?: boolean }[] }) {
  return (
    <ol className="mt-6 flex flex-col">
      {items.map((s, i) => (
        <li key={i} className="relative flex gap-3 pb-5 last:pb-0">
          {i < items.length - 1 && <span className="absolute top-7 bottom-1 left-[11px] w-px bg-line" aria-hidden />}
          <span
            className={`relative flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-[12px] font-medium transition-colors ${
              s.done ? "bg-ink text-white" : s.active ? "border border-ink bg-white text-ink" : "border border-line-strong bg-white text-muted"
            }`}
            aria-hidden
          >
            {s.done ? <Check size={12} /> : i + 1}
          </span>
          <div className="min-w-0 flex-1 pt-0.5">
            <p className={`transition-colors ${s.active ? "text-ink" : "text-[#3d3d3b]"}`}>{s.text}</p>
            {s.extra}
            {s.after && <p className="mt-2 text-[#3d3d3b]">{s.after}</p>}
          </div>
        </li>
      ))}
    </ol>
  );
}

/** A value to copy exactly (the redirect address). */
export function CopyBox({ value, note, label, missing }: { value: string | null; note?: ReactNode; label: string; missing?: ReactNode }) {
  const [copied, setCopied] = useState(false);
  if (!value) return <div className="mt-2 text-[12px] text-muted">{missing ?? "Posta couldn’t get this address from the app. Restart Posta and open this screen again."}</div>;
  return (
    <>
      <div className="mt-2 flex items-center gap-2 rounded-[8px] border border-line bg-side py-1 pr-1 pl-3">
        <code className="min-w-0 flex-1 overflow-x-auto font-mono text-[12px] whitespace-nowrap">{value}</code>
        <IconButton
          label={copied ? "Copied" : label}
          onClick={async () => {
            try {
              await navigator.clipboard.writeText(value);
              setCopied(true);
              setTimeout(() => setCopied(false), 1500);
            } catch {
              /* clipboard not available */
            }
          }}
        >
          {copied ? <Check size={14} /> : <Copy size={14} />}
        </IconButton>
      </div>
      {note && <p className="mt-1 text-[12px] text-muted">{note}</p>}
    </>
  );
}
