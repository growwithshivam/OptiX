import type { ReactNode } from "react";
import { LIFECYCLE } from "../api/radar";
import { shortLink } from "../lib/utils";

/** Small shared labels for the Radar, Ideas and Sources pages. */
export function Synthetic({ on }: { on: boolean | null | undefined }) {
  return on ? <span className="shrink-0 rounded-full bg-wait-bg px-2 text-xs whitespace-nowrap text-wait">practice data</span> : null;
}

export function Confidence({ label }: { label: string | null | undefined }) {
  const l = label ?? "insufficient";
  const tone = l === "high" ? "text-ok" : l === "medium" ? "text-ink" : "text-muted";
  return <span className={`text-sm ${tone}`}>{l === "insufficient" ? "Not enough data" : `${l[0].toUpperCase()}${l.slice(1)} confidence`}</span>;
}

/** An opportunity's stage and confidence. "Not enough data" for both is said once. */
export function Measured({ stage, confidence }: { stage: string | null; confidence: string | null }) {
  const known = (stage ?? "insufficient") !== "insufficient" || (confidence ?? "insufficient") !== "insufficient";
  return (
    <>
      {known && <span className="text-sm">{LIFECYCLE[stage ?? "insufficient"]}</span>}
      <Confidence label={confidence} />
    </>
  );
}

/** A video in a table: two lines at most, so the numbers beside it stay in view. The full title shows on hover. */
export function VideoCell({ video, children }: { video: { title: string | null; url: string; synthetic: boolean }; children: (text: string, className: string) => ReactNode }) {
  return (
    <div className="flex max-w-56 min-w-44 flex-col items-start gap-1 sm:max-w-sm sm:flex-row sm:items-center sm:gap-2" title={video.title ?? video.url}>
      {children(video.title ?? shortLink(video.url), "line-clamp-2 min-w-0 underline")}
      <Synthetic on={video.synthetic} />
    </div>
  );
}

export function CreatorCell({ name }: { name: string | null }) {
  return (
    <div className="line-clamp-2 max-w-48 min-w-28" title={name ?? undefined}>
      {name ?? "unknown"}
    </div>
  );
}

/** Views over time as a tiny line. Points are [captured_at, views], oldest first. */
export function Sparkline({ points, label }: { points: [string, number][]; label: string }) {
  if (points.length < 2) return <span className="hint">{points.length ? "1 reading" : "No readings yet"}</span>;
  const w = 96, h = 24;
  const ts = points.map((p) => Date.parse(p[0]));
  const vs = points.map((p) => p[1]);
  const [t0, t1] = [Math.min(...ts), Math.max(...ts)];
  const [v0, v1] = [Math.min(...vs), Math.max(...vs)];
  const x = (t: number) => (t1 === t0 ? 0 : ((t - t0) / (t1 - t0)) * w);
  const y = (v: number) => (v1 === v0 ? h / 2 : h - 2 - ((v - v0) / (v1 - v0)) * (h - 4));
  const d = points.map((_, i) => `${x(ts[i]).toFixed(1)},${y(vs[i]).toFixed(1)}`).join(" ");
  return (
    <svg role="img" aria-label={label} width={w} height={h} viewBox={`0 0 ${w} ${h}`} className="text-ink">
      <polyline points={d} fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinejoin="round" />
    </svg>
  );
}
