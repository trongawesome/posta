// Renders a setup guide from docs/guides/steps.json (see lib/guides.ts):
// the limits, what you need, the numbered steps and the troubleshooting list.

import { useEffect, useId, useState, type ReactNode } from "react";
import { Alert02Icon, ArrowDown01Icon, Cancel01Icon, Copy01Icon, InformationCircleIcon, LinkSquare02Icon, Tick02Icon } from "./icons";
import { guideParts, mentions, needText, splitLimit, visibleSteps, type Guide, type GuideCheck, type GuidePart, type GuideStep } from "../lib/guides";
import { IconButton } from "./ui";
import * as api from "../lib/api";
import { routeHref, useStore } from "../lib/store";
import { t } from "../i18n";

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
      title={t("guide.missingTitle", { label: part.label })}
    >
      <Alert02Icon size={11} aria-hidden />
      {t("guide.notAvailableYet", { label: part.label })}
    </span>
  );
}

/** A limit's first sentence, and the rest. */
function firstSentence(text: string): [string, string] {
  const m = /^(.+?[.!?])\s+(.+)$/s.exec(text);
  return m ? [m[1], m[2]] : [text, ""];
}

/**
 * "You can / You can't" before any setup step: each limit's first sentence,
 * two columns when there is room; the rest of each opens with Show details.
 * `skip`: limits to leave out (the screen already says them another way).
 */
export function GuideLimits({ guide, title = t("guide.limitsTitle"), skip }: { guide: Guide; title?: string; skip?: (line: string) => boolean }) {
  const [open, setOpen] = useState(false);
  const lines = guide.limits.filter((l) => !skip?.(l));
  if (!lines.length) return null;
  const more = lines.some((l) => firstSentence(splitLimit(l).text)[1]);
  return (
    <aside aria-labelledby="limits-h" className="rounded-item border border-line px-4 py-3.5">
      <div className="flex items-center gap-3">
        <h3 id="limits-h" className="flex-1 font-medium">
          {title}
        </h3>
        {more && (
          <button type="button" aria-expanded={open} onClick={() => setOpen((o) => !o)} className="flex items-center gap-1 rounded-inner px-1.5 text-[12px] text-muted hover:text-ink">
            {open ? t("guide.hideDetails") : t("guide.showDetails")}
            <ArrowDown01Icon size={13} className={`transition-transform ${open ? "rotate-180" : ""}`} aria-hidden />
          </button>
        )}
      </div>
      <ul className="mt-2.5 grid-12 gap-y-2">
        {lines.map((l) => {
          const { lead, text } = splitLimit(l);
          const [first, rest] = firstSentence(text);
          const can = lead && !/’t|'t/.test(lead);
          return (
            <li key={l} className="col-span-12 flex gap-2.5 @3xl:col-span-6">
              {lead ? (
                can ? (
                  <Tick02Icon size={14} className="mt-[3px] shrink-0 text-ok-ink" aria-hidden />
                ) : (
                  <Cancel01Icon size={14} className="mt-[3px] shrink-0 text-danger-ink" aria-hidden />
                )
              ) : (
                <InformationCircleIcon size={14} className="mt-[3px] shrink-0 text-muted" aria-hidden />
              )}
              <span className="min-w-0">
                {lead && <span className="sr-only">{lead}: </span>}
                <span className="text-ink">{first}</span>
                {open && rest && <span className="mt-0.5 block text-muted">{rest}</span>}
              </span>
            </li>
          );
        })}
      </ul>
    </aside>
  );
}

/** What you are about to make, and what you need for it. */
export function GuideBefore({ guide }: { guide: Guide }) {
  const bucket = useBucketCheck(guide.before.some((n) => typeof n !== "string"));
  if (!guide.before.length) return null;
  const [intro, ...needs] = guide.before;
  return (
    <div className="mt-1">
      <p className="text-muted">{needText(intro)}</p>
      {needs.length > 0 && (
        <>
          <p className="mt-3 font-medium">{t("guide.youNeed")}</p>
          <ul className="mt-1 flex list-disc flex-col gap-1 ps-5 text-ink-soft marker:text-faint">
            {needs.map((n) => (
              <li key={needText(n)}>
                {needText(n)}
                {typeof n !== "string" && <StepCheck check={n.check} bucket={bucket} />}
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

/**
 * The numbered steps. A step that names the redirect address gets a copy box
 * under it. A guide whose steps name their part ("Create the app") shows the
 * parts one at a time: each opens to its own steps, and Next opens the one
 * after it.
 */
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
  const steps = visibleSteps(guide, options);
  const bucket = useBucketCheck(steps.some((s) => s.check));
  const item = (s: GuideStep, active: boolean) => ({
    text: <GuideText text={s.title} values={values} />,
    done: !!s.check && s.check !== "bucket_domain_copy" && checkPassed(s.check, bucket),
    extra: (
      <>
        {mentions(s.title + s.body, "redirect_uri") && <CopyBox value={values.redirect_uri ?? null} note={redirectNote} label={t("channels.setup.copyRedirect")} missing={redirectMissing} />}
        {s.body && (
          <p className="mt-1 text-muted">
            <GuideText text={s.body} values={values} />
          </p>
        )}
        {s.copy && <CopyBox value={s.copy} label={t("common.copy")} />}
        {s.check && <StepCheck check={s.check} bucket={bucket} />}
        {s.link && (
          <a href={s.link} target="_blank" rel="noreferrer" className="mt-1.5 inline-flex items-center gap-1 text-[12px] text-ink underline underline-offset-2">
            {s.link.replace(/^https?:\/\//, "").replace(/\/$/, "")}
            <LinkSquare02Icon size={11} aria-hidden />
          </a>
        )}
      </>
    ),
    active,
  });

  if (!steps.every((s) => s.part)) return <StepList items={steps.map((s, i) => item(s, activeIndex === i))} />;

  // Consecutive steps of one part, with each step's place in the whole list.
  const parts: { title: string; steps: { step: GuideStep; index: number }[] }[] = [];
  steps.forEach((step, index) => {
    const last = parts[parts.length - 1];
    if (last?.title === step.part) last.steps.push({ step, index });
    else parts.push({ title: step.part!, steps: [{ step, index }] });
  });
  return <GuideParts parts={parts} activeIndex={activeIndex} item={item} />;
}

function GuideParts({
  parts,
  activeIndex,
  item,
}: {
  parts: { title: string; steps: { step: GuideStep; index: number }[] }[];
  activeIndex?: number | null;
  item: (s: GuideStep, active: boolean) => StepItem;
}) {
  const [open, setOpen] = useState(0);
  // Parts the person moved on from with Next.
  const [done, setDone] = useState<number[]>([]);
  const baseId = useId();
  // Signing in (the last step is active): the last part opens.
  const activePart = activeIndex == null ? -1 : parts.findIndex((p) => p.steps.some((s) => s.index === activeIndex));
  useEffect(() => {
    if (activePart >= 0) setOpen(activePart);
  }, [activePart]);

  return (
    <ol className="mt-6 flex flex-col rounded-item border border-line">
      {parts.map((p, i) => {
        const isOpen = open === i;
        const isDone = done.includes(i);
        const bodyId = `${baseId}-${i}`;
        return (
          <li key={p.title} className="border-b border-line last:border-b-0">
            <h3>
              <button
                type="button"
                aria-expanded={isOpen}
                aria-controls={bodyId}
                onClick={() => setOpen(isOpen ? -1 : i)}
                className={`flex min-h-11 w-full items-center gap-3 px-3.5 py-2.5 text-start transition-colors hover:bg-subtle ${isOpen ? "rounded-t-[10px]" : i === parts.length - 1 ? "rounded-b-[10px]" : ""} ${i === 0 && !isOpen ? "rounded-t-[10px]" : ""}`}
              >
                <span
                  className={`flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-[12px] font-medium transition-colors ${
                    isDone ? "bg-ink text-on-ink" : isOpen ? "bg-accent text-on-accent" : "border border-line-strong text-muted"
                  }`}
                  aria-hidden
                >
                  {isDone ? <Tick02Icon size={12} /> : i + 1}
                </span>
                <span className={`min-w-0 flex-1 ${isOpen ? "font-medium text-ink" : "text-ink-soft"}`}>{p.title}</span>
                <span className="shrink-0 text-[12px] text-faint">{t("guide.stepCount", { count: p.steps.length })}</span>
                <ArrowDown01Icon size={15} className={`shrink-0 text-muted transition-transform ${isOpen ? "rotate-180" : ""}`} aria-hidden />
              </button>
            </h3>
            {isOpen && (
              <div id={bodyId} className="px-3.5 pt-1 pb-4">
                <StepList className="mt-2" items={p.steps.map((s) => item(s.step, activeIndex === s.index))} />
                {i < parts.length - 1 && (
                  <button
                    type="button"
                    onClick={() => {
                      setDone((d) => (d.includes(i) ? d : [...d, i]));
                      setOpen(i + 1);
                    }}
                    className="ms-9 mt-4 inline-flex h-8 items-center gap-1.5 rounded-full px-3.5 font-medium shadow-control hover:bg-hover"
                  >
                    {t("guide.nextPart", { part: parts[i + 1].title })}
                  </button>
                )}
              </div>
            )}
          </li>
        );
      })}
    </ol>
  );
}

/** The storage bucket as Posta has it: undefined while loading, null when there is none. */
type BucketCheck = { bucket: string; publicUrl: string | null } | null | undefined;

/** Reads the bucket only for a guide that has a step about it, again whenever it changes. */
function useBucketCheck(enabled: boolean): BucketCheck {
  // Moves on every change, including a bucket saved in Settings.
  const { postsVersion } = useStore();
  const [state, setState] = useState<BucketCheck>(undefined);
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    api
      .storageSettings()
      .then((s) => live && setState(s ? { bucket: s.bucket, publicUrl: s.publicUrl?.trim() || null } : null))
      .catch(() => live && setState(undefined));
    return () => {
      live = false;
    };
  }, [enabled, postsVersion]);
  return state;
}

/** The public address's host, when it is on the person's own domain (not r2.dev). */
function ownDomain(bucket: BucketCheck): string | null {
  if (!bucket?.publicUrl) return null;
  try {
    const host = new URL(bucket.publicUrl).hostname;
    return /(^|\.)r2\.dev$/i.test(host) ? null : host;
  } catch {
    return null;
  }
}

function checkPassed(check: GuideCheck, bucket: BucketCheck): boolean {
  if (check === "bucket") return !!bucket;
  return !!ownDomain(bucket);
}

/** What Posta already knows about a step, so the person needn't go and look. */
function StepCheck({ check, bucket }: { check: GuideCheck; bucket: BucketCheck }) {
  if (bucket === undefined) return null;
  const domain = ownDomain(bucket);
  if (check === "bucket_domain_done") return null;
  if (check === "bucket_domain_copy") return domain ? <CopyBox value={domain} label={t("guide.check.copyDomain")} /> : null;
  const settings = (
    <a href={routeHref({ name: "settings", tab: "media-hosting" })} className="text-ink underline underline-offset-2">
      {t("guide.check.openSettings")}
    </a>
  );
  const ok = (text: ReactNode) => (
    <p className="mt-2 flex items-start gap-1.5 text-[12px] text-ok-ink">
      <Tick02Icon size={13} className="mt-[2px] shrink-0" aria-hidden />
      <span className="min-w-0">{text}</span>
    </p>
  );
  const todo = (text: ReactNode, warn = false) => (
    <p className={`mt-2 flex items-start gap-1.5 text-[12px] ${warn ? "text-st-review" : "text-muted"}`}>
      {warn ? <Alert02Icon size={13} className="mt-[2px] shrink-0" aria-hidden /> : <InformationCircleIcon size={13} className="mt-[2px] shrink-0" aria-hidden />}
      <span className="min-w-0">
        {text} {settings}
      </span>
    </p>
  );
  if (check === "bucket") return bucket ? ok(t("guide.check.bucketOk", { bucket: bucket.bucket })) : todo(t("guide.check.bucketNone"));
  if (!bucket) return null;
  if (domain) return ok(t("guide.check.domainOk", { url: bucket.publicUrl ?? domain }));
  if (bucket.publicUrl) return todo(t("guide.check.domainR2", { url: bucket.publicUrl }), true);
  return todo(t("guide.check.domainNone"));
}

/** Problems and fixes, folded away until needed. */
export function GuideTroubleshooting({ guide, values }: { guide: Guide; values: GuideValues }) {
  const [open, setOpen] = useState(false);
  if (!guide.troubleshooting.length) return null;
  return (
    <div className="mt-6 rounded-btn border border-line">
      <button type="button" aria-expanded={open} onClick={() => setOpen((o) => !o)} className="flex h-10 w-full items-center gap-2 px-3.5 text-start font-medium hover:bg-subtle">
        {t("guide.troubleshooting")}
        <span className="flex-1" />
        <ArrowDown01Icon size={15} className={`text-muted transition-transform ${open ? "rotate-180" : ""}`} aria-hidden />
      </button>
      {open && (
        <dl className="flex flex-col gap-3 border-t border-line px-3.5 py-3">
          {guide.troubleshooting.map((item) => (
            <div key={item.problem}>
              <dt className="font-medium">{item.problem}</dt>
              <dd className="mt-0.5 text-ink-soft">
                <GuideText text={item.fix} values={values} />
              </dd>
            </div>
          ))}
        </dl>
      )}
    </div>
  );
}

/** Numbered steps with a line between them. */
type StepItem = { text: ReactNode; extra?: ReactNode; after?: ReactNode; active?: boolean; done?: boolean };

export function StepList({ items, className = "mt-6" }: { items: StepItem[]; className?: string }) {
  return (
    <ol className={`${className} flex flex-col`}>
      {items.map((s, i) => (
        <li key={i} className="relative flex gap-3 pb-5 last:pb-0">
          {i < items.length - 1 && <span className="absolute top-7 bottom-1 start-[11px] w-px bg-line" aria-hidden />}
          <span
            className={`relative flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-[12px] font-medium transition-colors ${
              s.done ? "bg-ink text-on-ink" : s.active ? "border border-ink bg-surface text-ink" : "border border-line-strong bg-surface text-muted"
            }`}
            aria-hidden
          >
            {s.done ? <Tick02Icon size={12} /> : i + 1}
          </span>
          <div className="min-w-0 flex-1 pt-0.5">
            <p className={`transition-colors ${s.active ? "text-ink" : "text-ink-soft"}`}>{s.text}</p>
            {s.extra}
            {s.after && <p className="mt-2 text-ink-soft">{s.after}</p>}
          </div>
        </li>
      ))}
    </ol>
  );
}

/** A value to copy exactly (the redirect address). */
export function CopyBox({ value, note, label, missing }: { value: string | null; note?: ReactNode; label: string; missing?: ReactNode }) {
  const [copied, setCopied] = useState(false);
  if (!value) return <div className="mt-2 text-[12px] text-muted">{missing ?? t("guide.addressMissing")}</div>;
  return (
    <>
      <div className="mt-2 flex items-center gap-2 rounded-btn border border-line bg-side py-1 pe-1 ps-3">
        <code className="min-w-0 flex-1 overflow-x-auto font-mono text-[12px] whitespace-nowrap">{value}</code>
        <IconButton
          label={copied ? t("common.copied") : label}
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
          {copied ? <Tick02Icon size={14} /> : <Copy01Icon size={14} />}
        </IconButton>
      </div>
      {note && <p className="mt-1 text-[12px] text-muted">{note}</p>}
    </>
  );
}
