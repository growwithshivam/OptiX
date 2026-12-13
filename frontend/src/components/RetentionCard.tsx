/** QC retention estimate (slice R2). Mirrors media_worker/retention.py output. */
export type Retention = {
  model: string;
  calibrated: boolean;
  score: number;
  avg_watch_seconds: number;
  duration_seconds: number;
  curve: number[];
  fixes: { at_seconds: number; issue: string; fix: string }[];
  warn_below: number;
  below_threshold: boolean;
};

function clock(s: number) {
  const t = Math.floor(s);
  return `${Math.floor(t / 60)}:${String(t % 60).padStart(2, "0")}`;
}

export function RetentionCard({ retention: r }: { retention: Retention }) {
  const w = 240;
  const h = 64;
  const n = Math.max(r.curve.length - 1, 1);
  const points = r.curve.map((v, i) => `${((i / n) * w).toFixed(1)},${(h - (v / 100) * h).toFixed(1)}`).join(" ");
  return (
    <section aria-labelledby="ret-h" className="panel space-y-3 p-5">
      <div className="flex items-baseline justify-between gap-3">
        <h2 id="ret-h" className="font-semibold">
          Retention estimate
        </h2>
        <span className="hint">
          Estimate, {r.calibrated ? "calibrated" : "uncalibrated"} ({r.model})
        </span>
      </div>
      <p className="flex items-baseline gap-2">
        <span className="text-3xl font-bold tabular-nums">{r.score}</span>
        <span className="hint">/ 100</span>
        {r.below_threshold && (
          <span className="rounded bg-wait-bg px-2 py-0.5 text-sm text-wait">Below {r.warn_below}: worth a look</span>
        )}
      </p>
      <svg
        role="img"
        aria-label={`Estimated viewers still watching each second. Average watch ${r.avg_watch_seconds}s of ${r.duration_seconds}s.`}
        viewBox={`0 0 ${w} ${h}`}
        className="h-16 w-full max-w-sm"
        preserveAspectRatio="none"
      >
        <polyline points={points} fill="none" stroke="currentColor" strokeWidth="2" vectorEffect="non-scaling-stroke" />
      </svg>
      {r.fixes.length === 0 ? (
        <p className="hint">No pacing fixes suggested.</p>
      ) : (
        <ul className="space-y-1 text-sm">
          {r.fixes.map((f, i) => (
            <li key={i}>
              <span className="font-mono tabular-nums">{clock(f.at_seconds)}</span> {f.issue}: {f.fix}
            </li>
          ))}
        </ul>
      )}
      <p className="hint">Pacing rules only, not measured viewers. It will be calibrated against your analytics later.</p>
    </section>
  );
}
