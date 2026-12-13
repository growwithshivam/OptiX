import { useId } from "react";
import { smooth } from "./kpi";

const short = (d: string) => new Date(`${d}T00:00:00`).toLocaleDateString("en-IN", { day: "numeric", month: "short" });

/** An axis number short enough for the margin: 13045 is "13K". */
const tick = new Intl.NumberFormat("en-IN", { notation: "compact", maximumSignificantDigits: 3 });
const margin = (top: number) => (top >= 1000 ? 40 : 28);

/**
 * Daily counts as a smooth area with a light grid. With `rate` (0–100 per day, null on days
 * with nothing finished) a second line with dots is drawn against a percentage axis on the right.
 * The label carries every value for screen readers.
 */
export function TrendChart({
  values,
  days,
  label,
  color = "var(--color-highlight)",
  rate,
}: {
  values: number[];
  days: string[];
  label: string;
  color?: string;
  rate?: (number | null)[];
}) {
  const id = useId();
  const top = Math.max(4, Math.ceil(Math.max(...values) / 4) * 4);
  const [w, h, l, b] = [520, 180, margin(top), 22];
  const r = rate ? 40 : 8;
  const x = (i: number) => l + (i / Math.max(1, values.length - 1)) * (w - l - r);
  const y = (v: number) => 8 + (1 - v / top) * (h - b - 8);
  const yr = (p: number) => 8 + (1 - p / 100) * (h - b - 8);
  const line = smooth(values.map((v, i) => [x(i), y(v)]));
  const last = values.length - 1;
  const ticks = [0, 1, 2, 3, 4].map((k) => (top / 4) * k);
  const every = Math.ceil(days.length / 7);
  const ratePts = (rate ?? []).flatMap((p, i): [number, number][] => (p == null ? [] : [[x(i), yr(p)]]));
  return (
    <svg role="img" aria-label={label} viewBox={`0 0 ${w} ${h}`} className="h-auto w-full">
      <defs>
        <linearGradient id={id} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor={color} stopOpacity="0.3" />
          <stop offset="1" stopColor={color} stopOpacity="0" />
        </linearGradient>
      </defs>
      {ticks.map((t, k) => (
        <g key={t}>
          <line x1={l} x2={w - r} y1={y(t)} y2={y(t)} stroke="var(--color-line)" strokeDasharray={t ? "3 4" : undefined} />
          <text x={l - 8} y={y(t) + 4} textAnchor="end" className="fill-muted text-[11px]">
            {tick.format(t)}
          </text>
          {rate && (
            <text x={w - r + 8} y={y(t) + 4} className="fill-muted text-[11px]">
              {k * 25}%
            </text>
          )}
        </g>
      ))}
      {days.map((d, i) =>
        (last - i) % every === 0 ? (
          <text key={d} x={x(i)} y={h - 4} textAnchor={i === last ? "end" : i === 0 ? "start" : "middle"} className="fill-muted text-[11px]">
            {short(d)}
          </text>
        ) : null,
      )}
      <path d={`${line} L${x(last)},${y(0)} L${x(0)},${y(0)} Z`} fill={`url(#${id})`} />
      <path d={line} fill="none" stroke={color} strokeWidth="2.5" strokeLinecap="round" />
      {!rate && <circle cx={x(last)} cy={y(values[last] ?? 0)} r="4.5" fill="var(--color-surface)" stroke={color} strokeWidth="2.5" />}
      {ratePts.length > 1 && <path d={ratePts.map(([px, py], i) => `${i ? "L" : "M"}${px},${py}`).join(" ")} fill="none" stroke="var(--color-highlight)" strokeWidth="2" />}
      {ratePts.map(([px, py], i) => (
        <circle key={i} cx={px} cy={py} r="3.5" fill="var(--color-surface)" stroke="var(--color-highlight)" strokeWidth="2" />
      ))}
    </svg>
  );
}

/** Vertical bars with the value on top and a name underneath. */
export function BarChart({ bars, label }: { bars: { name: string; value: number; color: string }[]; label: string }) {
  const top = Math.max(4, Math.ceil(Math.max(0, ...bars.map((x) => x.value)) / 4) * 4);
  const [w, h, l, b] = [520, 180, margin(top), 26];
  const y = (v: number) => 18 + (1 - v / top) * (h - b - 18);
  const slot = (w - l - 8) / Math.max(1, bars.length);
  return (
    <svg role="img" aria-label={label} viewBox={`0 0 ${w} ${h}`} className="h-auto w-full">
      {[0, 1, 2, 3, 4].map((k) => (
        <g key={k}>
          <line x1={l} x2={w - 8} y1={y((top / 4) * k)} y2={y((top / 4) * k)} stroke="var(--color-line)" strokeDasharray={k ? "3 4" : undefined} />
          <text x={l - 8} y={y((top / 4) * k) + 4} textAnchor="end" className="fill-muted text-[11px]">
            {tick.format((top / 4) * k)}
          </text>
        </g>
      ))}
      {bars.map((bar, i) => {
        const bx = l + i * slot + slot * 0.18;
        const bw = slot * 0.64;
        return (
          <g key={bar.name}>
            <rect x={bx} y={y(bar.value)} width={bw} height={Math.max(0, y(0) - y(bar.value))} rx="6" fill={bar.color} />
            <text x={bx + bw / 2} y={y(bar.value) - 6} textAnchor="middle" className="fill-ink text-[13px] font-bold">
              {bar.value}
            </text>
            <text x={bx + bw / 2} y={h - 6} textAnchor="middle" className="fill-ink text-[12px] font-medium">
              {bar.name}
            </text>
          </g>
        );
      })}
    </svg>
  );
}

/** A ring split by share, with the total in the middle. Decorative; the legend beside it states the numbers. */
export function Donut({ parts, total, caption }: { parts: { value: number; color: string }[]; total: string; caption: string }) {
  const c = 2 * Math.PI * 40;
  const sum = parts.reduce((n, p) => n + p.value, 0);
  let at = 0;
  return (
    <svg aria-hidden="true" viewBox="0 0 100 100" className="size-36 shrink-0">
      <circle cx="50" cy="50" r="40" fill="none" stroke="var(--color-line)" strokeWidth="14" />
      {sum > 0 &&
        parts.map((p, i) => {
          const len = (p.value / sum) * c;
          const el = <circle key={i} cx="50" cy="50" r="40" fill="none" stroke={p.color} strokeWidth="14" strokeDasharray={`${len} ${c - len}`} strokeDashoffset={-at} transform="rotate(-90 50 50)" />;
          at += len;
          return el;
        })}
      <text x="50" y="50" textAnchor="middle" className="fill-ink font-display font-bold" style={{ fontSize: Math.min(15, 108 / total.length) }}>
        {total}
      </text>
      <text x="50" y="63" textAnchor="middle" className="fill-muted text-[8px]">
        {caption}
      </text>
    </svg>
  );
}
