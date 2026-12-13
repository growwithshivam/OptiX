import type { LucideIcon } from "lucide-react";
import { useId, type ReactNode } from "react";
import { Link } from "react-router-dom";

/** Tile tints from the reference: the icon square is the hue at 12%, the icon and line the hue itself. */
export const HUES = { blue: "#4b8df8", lime: "var(--color-highlight)", action: "var(--color-action)", teal: "#14a6a0", amber: "#d08a10" } as const;
type Hue = keyof typeof HUES;

/**
 * One headline number in an icon tile. `value` null means "not loaded or not measured":
 * it shows a dash, never an invented zero. `spark` draws daily counts; `note` sits beside it.
 */
export function Kpi({
  icon: Icon,
  label,
  value,
  of,
  to,
  tone = "",
  hue,
  spark,
  note,
  children,
}: {
  icon: LucideIcon;
  label: string;
  value: number | string | null;
  of?: string;
  to?: string;
  tone?: string;
  hue?: Hue;
  spark?: number[];
  note?: ReactNode;
  children?: ReactNode;
}) {
  const color = hue ? HUES[hue] : undefined;
  const body = (
    <>
      <span className="flex items-start justify-between gap-3">
        <span
          className={`grid size-12 shrink-0 place-items-center rounded-2xl ${color ? "" : `bg-raise text-action ${tone}`}`}
          style={color ? { color, background: `color-mix(in srgb, ${color} 12%, transparent)` } : undefined}
        >
          <Icon aria-hidden="true" className="size-6" strokeWidth={1.8} />
        </span>
        {spark && <Spark values={spark} color={color ?? HUES.lime} />}
      </span>
      <span className="min-w-0">
        <span className="stat-value block">
          {typeof value === "number" ? value.toLocaleString("en-IN") : (value ?? "—")}
          {of && <span className="ml-1 text-base font-medium text-muted">/ {of}</span>}
        </span>
        <span className="mt-1 block text-[15px] text-muted">{label}</span>
        {note && <span className="mt-1 block text-[13px] font-semibold text-muted">{note}</span>}
      </span>
      {children}
    </>
  );
  const cls = "panel flex h-full min-w-0 flex-col justify-between gap-4 p-4 sm:p-5";
  return (
    <li aria-label={label} className="min-w-0">
      {to ? (
        <Link to={to} className={`${cls} press [--press:0.985] hover:border-action/40`}>
          {body}
        </Link>
      ) : (
        <div className={cls}>{body}</div>
      )}
    </li>
  );
}

/** Smooth line through daily counts, with a soft fill. Decorative: the tile states the number. */
export function Spark({ values, color }: { values: number[]; color: string }) {
  const id = useId();
  const w = 104;
  const h = 32;
  const max = Math.max(1, ...values);
  const pts = values.map((v, i): [number, number] => [(i / Math.max(1, values.length - 1)) * w, h - 3 - (v / max) * (h - 6)]);
  const line = smooth(pts);
  return (
    <svg aria-hidden="true" viewBox={`0 0 ${w} ${h}`} className="h-8 w-26 max-w-full min-w-0 shrink overflow-visible">
      <defs>
        <linearGradient id={id} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor={color} stopOpacity="0.25" />
          <stop offset="1" stopColor={color} stopOpacity="0" />
        </linearGradient>
      </defs>
      <path d={`${line} L${w},${h} L0,${h} Z`} fill={`url(#${id})`} />
      <path d={line} fill="none" stroke={color} strokeWidth="2" strokeLinecap="round" />
    </svg>
  );
}

/** A Catmull-Rom curve through the points, as an SVG path. It never leaves the range of two neighbours, so a count cannot dip below zero. */
export function smooth(p: [number, number][]): string {
  if (p.length === 0) return "";
  let d = `M${p[0][0]},${p[0][1]}`;
  for (let i = 0; i < p.length - 1; i++) {
    const [a, b, c, e] = [p[i - 1] ?? p[i], p[i], p[i + 1], p[i + 2] ?? p[i + 1]];
    const within = (y: number) => Math.min(Math.max(y, Math.min(b[1], c[1])), Math.max(b[1], c[1]));
    d += ` C${b[0] + (c[0] - a[0]) / 6},${within(b[1] + (c[1] - a[1]) / 6)} ${c[0] - (e[0] - b[0]) / 6},${within(c[1] - (e[1] - b[1]) / 6)} ${c[0]},${c[1]}`;
  }
  return d;
}

/** Daily counts as small bars; the label says what they count, for screen readers too. */
export function Bars({ values, label }: { values: number[]; label: string }) {
  const max = Math.max(1, ...values);
  return (
    <span role="img" aria-label={label} className="flex h-8 items-end gap-[3px]">
      {values.map((v, i) => (
        <span key={i} className={`w-1.5 rounded-sm ${v ? "bg-highlight" : "bg-line"}`} style={{ height: `${Math.max(8, (v / max) * 100)}%` }} />
      ))}
    </span>
  );
}
