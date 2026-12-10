// Pieces of the Analytics screen and the post statistics panel: number
// formatting, metric cards, a small SVG line chart (no chart library),
// breakdown bars and the panel for answers that are not "ok".
//
// Follows Postiz `render.analytics.tsx` and `analytics.metric.tsx`: a metric
// is a series when it has more than one point; its card shows the period
// value, the change against the previous period when the platform gives it,
// and otherwise what the value means (latest, average per day, total).

import { useId, useMemo, useState } from "react";
import { format, parseISO } from "date-fns";
import { ArrowDownRight, ArrowUpRight, RefreshCw } from "lucide-react";
import type { AnalyticsBreakdown, AnalyticsMetric, AnalyticsStatus, PermissionHint } from "../lib/types";
import { navigate } from "../lib/store";
import { Button, EmptyState, IconButton } from "./ui";

const compact = new Intl.NumberFormat(undefined, { notation: "compact", maximumFractionDigits: 1 });
const full = new Intl.NumberFormat(undefined, { maximumFractionDigits: 2 });

/** 12.4K, 980, 3.2M; percentages keep one decimal. */
export function formatValue(v: number | null | undefined, m?: Pick<AnalyticsMetric, "percent">): string {
  if (v === null || v === undefined || !Number.isFinite(v)) return "–";
  if (m?.percent) return `${v.toFixed(1)}%`;
  if (Math.abs(v) >= 10_000) return compact.format(v);
  // Averages of large counts read better whole; small ones keep a decimal.
  return full.format(Math.abs(v) >= 100 ? Math.round(v) : Math.round(v * 10) / 10);
}

export const isSeries = (m: AnalyticsMetric) => m.data.length > 1;

const day = (s: string) => {
  try {
    return format(parseISO(s), "d MMM");
  } catch {
    return s;
  }
};

/** Postiz TileContext: the change, else what the number is. */
function context(m: AnalyticsMetric, single?: string): { text: string; change?: number; title?: string } {
  if (single && !isSeries(m) && !m.previous) return { text: single };
  if (m.previous && m.total !== null) {
    const before = m.previous.total;
    const title = `${day(m.previous.from)} – ${day(m.previous.to)}: ${formatValue(before, m)}`;
    if (before === 0) return { text: m.total === 0 ? "No change" : "New this period", title };
    const change = ((m.total - before) / Math.abs(before)) * 100;
    return { text: `${Math.abs(change).toFixed(change !== 0 && Math.abs(change) < 10 ? 1 : 0)}% vs. ${formatValue(before, m)}`, change, title };
  }
  if (m.aggregation === "latest") return { text: isSeries(m) ? "Latest value" : "As of today" };
  if (m.aggregation === "average") return { text: isSeries(m) ? "Average per day" : "Average" };
  if (isSeries(m) && m.total !== null) return { text: `${formatValue(m.total / m.data.length, m)} per day` };
  return { text: "This period" };
}

function Sparkline({ data }: { data: { value: number }[] }) {
  if (data.length < 2) return null;
  const w = 96;
  const h = 28;
  const vals = data.map((d) => d.value);
  const max = Math.max(...vals);
  const min = Math.min(...vals);
  const span = max - min || 1;
  const pts = vals.map((v, i) => `${((i / (vals.length - 1)) * w).toFixed(1)},${(h - 2 - ((v - min) / span) * (h - 4)).toFixed(1)}`);
  return (
    <svg width={w} height={h} viewBox={`0 0 ${w} ${h}`} aria-hidden className="shrink-0 overflow-visible">
      <polyline points={pts.join(" ")} fill="none" stroke="currentColor" strokeWidth={1.5} strokeLinejoin="round" strokeLinecap="round" />
    </svg>
  );
}

export function MetricCard({
  metric,
  selected,
  onSelect,
  single,
}: {
  metric: AnalyticsMetric;
  selected?: boolean;
  onSelect?: () => void;
  /** What a single value means here ("Since published" for a post). */
  single?: string;
}) {
  const c = context(metric, single);
  const up = c.change !== undefined && c.change > 0;
  const down = c.change !== undefined && c.change < 0;
  const body = (
    <>
      <div className="flex items-start justify-between gap-2">
        <p className="truncate text-muted">{metric.label}</p>
      </div>
      <div className="mt-1 flex items-end justify-between gap-3">
        <p className="text-[24px] leading-[1.15] font-semibold tracking-[-0.02em] tabular-nums">{formatValue(metric.total, metric)}</p>
        {isSeries(metric) && (
          <span className={selected ? "text-ink" : "text-faint"}>
            <Sparkline data={metric.data} />
          </span>
        )}
      </div>
      <p className={`mt-1 flex items-center gap-1 text-[12px] ${up ? "text-st-published" : down ? "text-st-failed" : "text-muted"}`} title={c.title}>
        {up && <ArrowUpRight size={13} aria-hidden />}
        {down && <ArrowDownRight size={13} aria-hidden />}
        {c.change !== undefined && <span className="sr-only">{up ? "Up" : "Down"}</span>}
        {c.text}
      </p>
    </>
  );
  const cls = `rounded-[8px] border px-3.5 py-3 text-left transition-colors ${selected ? "border-ink shadow-[0_0_0_1px_#111]" : "border-line"}`;
  if (!onSelect) return <div className={cls}>{body}</div>;
  return (
    <button type="button" aria-pressed={selected} onClick={onSelect} className={`${cls} hover:border-line-strong`}>
      {body}
    </button>
  );
}

/** "Nice" upper bound for the axis: 1, 2, 2.5 or 5 times a power of ten. */
function niceMax(v: number) {
  if (v <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  for (const m of [1, 2, 2.5, 5, 10]) if (m * p >= v) return m * p;
  return 10 * p;
}

/** A daily series with its axis, gridlines and a hover readout. */
export function LineChart({ metric, height = 220 }: { metric: AnalyticsMetric; height?: number }) {
  const id = useId();
  const [hover, setHover] = useState<number | null>(null);
  const w = 720;
  const pad = { l: 44, r: 12, t: 12, b: 26 };
  const data = metric.data;
  const max = useMemo(() => niceMax(Math.max(0, ...data.map((d) => d.value))), [data]);
  if (data.length < 2) return null;
  const x = (i: number) => pad.l + (i / (data.length - 1)) * (w - pad.l - pad.r);
  const y = (v: number) => pad.t + (1 - v / max) * (height - pad.t - pad.b);
  const line = data.map((d, i) => `${i ? "L" : "M"}${x(i).toFixed(1)},${y(d.value).toFixed(1)}`).join("");
  const area = `${line}L${x(data.length - 1).toFixed(1)},${y(0)}L${x(0).toFixed(1)},${y(0)}Z`;
  const ticks = [0, 0.5, 1].map((f) => f * max);
  const labelIdx = data.length <= 8 ? data.map((_, i) => i) : [0, Math.round((data.length - 1) / 3), Math.round(((data.length - 1) * 2) / 3), data.length - 1];
  const h = hover !== null ? data[hover] : null;

  return (
    <figure className="relative">
      <svg
        viewBox={`0 0 ${w} ${height}`}
        className="h-auto w-full select-none"
        role="img"
        aria-labelledby={`${id}-t`}
        onMouseLeave={() => setHover(null)}
        onMouseMove={(e) => {
          const r = (e.currentTarget as SVGSVGElement).getBoundingClientRect();
          const px = ((e.clientX - r.left) / r.width) * w;
          const i = Math.round(((px - pad.l) / (w - pad.l - pad.r)) * (data.length - 1));
          setHover(Math.max(0, Math.min(data.length - 1, i)));
        }}
      >
        <title id={`${id}-t`}>
          {metric.label}, {day(data[0].date)} to {day(data[data.length - 1].date)}
        </title>
        <defs>
          <linearGradient id={`${id}-g`} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0" stopColor="var(--color-ink)" stopOpacity="0.08" />
            <stop offset="1" stopColor="var(--color-ink)" stopOpacity="0" />
          </linearGradient>
        </defs>
        {ticks.map((t) => (
          <g key={t}>
            <line x1={pad.l} x2={w - pad.r} y1={y(t)} y2={y(t)} stroke="var(--color-line)" strokeDasharray={t === 0 ? undefined : "3 3"} />
            <text x={pad.l - 8} y={y(t) + 4} textAnchor="end" fontSize={11} fill="var(--color-faint)" className="tabular-nums">
              {formatValue(t, metric)}
            </text>
          </g>
        ))}
        {labelIdx.map((i) => (
          <text key={i} x={x(i)} y={height - 8} textAnchor={i === 0 ? "start" : i === data.length - 1 ? "end" : "middle"} fontSize={11} fill="var(--color-faint)">
            {day(data[i].date)}
          </text>
        ))}
        <path d={area} fill={`url(#${id}-g)`} />
        <path d={line} fill="none" stroke="var(--color-ink)" strokeWidth={1.75} strokeLinejoin="round" strokeLinecap="round" />
        {hover !== null && (
          <g>
            <line x1={x(hover)} x2={x(hover)} y1={pad.t} y2={y(0)} stroke="var(--color-line-strong)" />
            <circle cx={x(hover)} cy={y(data[hover].value)} r={3.5} fill="var(--color-surface)" stroke="var(--color-ink)" strokeWidth={1.75} />
          </g>
        )}
      </svg>
      {h && hover !== null && (
        <div
          className="pointer-events-none absolute top-1 rounded-[6px] bg-ink px-2 py-1 text-[12px] whitespace-nowrap text-on-ink tabular-nums"
          style={{ left: `${(x(hover) / w) * 100}%`, transform: `translateX(${hover > data.length / 2 ? "-105%" : "5%"})` }}
        >
          {day(h.date)}: {formatValue(h.value, metric)}
        </div>
      )}
    </figure>
  );
}

/** A split of a metric as bars, largest share first in the platform's order. */
export function Breakdown({ breakdown, metric }: { breakdown: AnalyticsBreakdown; metric: AnalyticsMetric }) {
  const total = breakdown.values.reduce((a, b) => a + b.value, 0) || 1;
  const max = Math.max(...breakdown.values.map((v) => v.value), 1);
  return (
    <div>
      <p className="mb-2 text-[12px] text-muted">{/ by /i.test(metric.label) ? metric.label : `${metric.label} by ${breakdown.label.toLowerCase()}`}</p>
      <ul className="flex flex-col gap-1.5">
        {breakdown.values.map((p) => (
          <li key={p.label} className="grid grid-cols-[110px_1fr_64px] items-center gap-3">
            <span className="truncate">{p.label}</span>
            <span className="h-1.5 overflow-hidden rounded-full bg-hover">
              <span className="block h-full rounded-full bg-ink" style={{ width: `${(p.value / max) * 100}%`, opacity: p.value ? 1 : 0 }} />
            </span>
            <span className="text-right text-muted tabular-nums">
              {formatValue(p.value)} <span className="text-faint">{Math.round((p.value / total) * 100)}%</span>
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** Every answer but "ok", with what to do next. */
export function StatusPanel({
  status,
  reason,
  permission,
  provider,
  channelId,
  platform,
  onRetry,
}: {
  status: Exclude<AnalyticsStatus, "ok">;
  reason: string | null;
  permission: PermissionHint | null;
  provider: string;
  channelId: string;
  platform: string;
  onRetry: () => void;
}) {
  // Opens the sign-in screen with the statistics choice already turned on.
  const reconnect = () =>
    navigate({ name: "channel-setup", provider, reconnect: channelId, options: permission ? [permission.option] : undefined });
  if (status === "notAvailable")
    return <EmptyState title={`No statistics from ${platform} yet`} body={reason ?? undefined} />;
  if (status === "tryLater")
    return (
      <EmptyState
        title={`${platform} asked Posta to wait`}
        body={reason ?? undefined}
        action={
          <Button onClick={onRetry}>
            <RefreshCw size={13} aria-hidden /> Try again
          </Button>
        }
      />
    );
  if (status === "needsReconnect")
    return (
      <EmptyState
        title="This channel needs reconnecting"
        body={reason ?? undefined}
        action={
          <Button variant="primary" onClick={reconnect}>
            Reconnect channel
          </Button>
        }
      />
    );
  return (
    <div className="mx-auto my-10 w-full max-w-[460px] rounded-[10px] border border-line p-5">
      <p className="font-medium">Statistics need one more permission</p>
      <p className="mt-1 text-muted">
        {permission ? `This channel was connected without the permission ${platform} needs before Posta can read statistics.` : reason}
      </p>
      {permission && (
        <ol className="mt-4 flex list-decimal flex-col gap-1.5 pl-5 text-ink-soft">
          <li>
            Add {permission.permissions.map((p, i) => (
              <span key={p}>
                {i > 0 && " and "}
                <code className="rounded bg-hover px-1 py-px font-mono text-[12px]">{p}</code>
              </span>
            ))}{" "}
            to your {platform} developer app.
          </li>
          <li>
            Reconnect the channel with <span className="font-medium">{permission.label || "the statistics choice"}</span> turned on.
          </li>
        </ol>
      )}
      <div className="mt-5 flex gap-2">
        <Button variant="primary" onClick={reconnect}>
          Reconnect channel
        </Button>
        <Button variant="ghost" onClick={onRetry}>
          Check again
        </Button>
      </div>
    </div>
  );
}

export function RefreshButton({ busy, onClick, label = "Read again from the platform" }: { busy: boolean; onClick: () => void; label?: string }) {
  return (
    <IconButton label={label} onClick={onClick} disabled={busy}>
      <RefreshCw size={14} className={busy ? "animate-spin" : ""} />
    </IconButton>
  );
}
