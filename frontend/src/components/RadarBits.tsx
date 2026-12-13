/** Small shared labels for the Radar, Ideas and Sources pages. */
export function Synthetic({ on }: { on: boolean | null | undefined }) {
  return on ? <span className="rounded-full bg-wait-bg px-2 text-xs text-wait">practice data</span> : null;
}

export function Confidence({ label }: { label: string | null | undefined }) {
  const l = label ?? "insufficient";
  const tone = l === "high" ? "text-ok" : l === "medium" ? "text-ink" : "text-muted";
  return <span className={`text-sm ${tone}`}>{l === "insufficient" ? "Not enough data" : `${l[0].toUpperCase()}${l.slice(1)} confidence`}</span>;
}

/** Views over time as a tiny line. Points are [captured_at, views], oldest first. */
export function Sparkline({ points, label }: { points: [string, number][]; label: string }) {
  if (points.length < 2) return <span className="hint">1 reading</span>;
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
