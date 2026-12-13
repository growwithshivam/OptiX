import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Download, Target, X } from "lucide-react";
import { useState } from "react";
import { Link, Navigate, useParams, useSearchParams } from "react-router-dom";
import { endpoints, inr, ist } from "../api/client";
import { platform, ROLES, rolesOf, type Dashboard, type DashboardRole, type Kpi } from "../api/platform";
import { Failure } from "../components/Form";
import { QueryState } from "../components/QueryState";
import { TrendChart } from "../components/ui/chart";
import { Sheet, SheetClose, SheetContent, SheetTrigger } from "../components/ui/sheet";
import { ViewTabs } from "../components/ui/view-tabs";
import { useCreatorId } from "../creator";
import { saveCsv, toCsv } from "../lib/csv";
import { useModules } from "../modules";
import { RateCard } from "./Finance";

const num = new Intl.NumberFormat("en-IN", { maximumFractionDigits: 1 });
/** Days as people in India count them, whatever the computer's own time zone. */
const istDay = (ago = 0) => new Date(Date.now() + 5.5 * 3600000 - ago * 86400000).toISOString().slice(0, 10);
const day = (d: string) => new Date(`${d}T00:00:00`).toLocaleDateString("en-IN", { day: "numeric", month: "short", year: "numeric" });

const PERIODS = { month: "This month", "30": "Last 30 days", "90": "Last 90 days", own: "Choose dates" } as const;
type Period = keyof typeof PERIODS;
const startOf = (p: Period) => (p === "month" ? `${istDay().slice(0, 8)}01` : istDay(Number(p) - 1));

function show(v: number, unit: Kpi["unit"]): string {
  if (unit === "percent") return `${num.format(v)}%`;
  if (unit === "inr") return inr(v);
  if (unit === "count") return num.format(v);
  const s = unit === "hours" ? v * 3600 : v;
  if (s < 120) return `${num.format(s)} s`;
  if (s < 7200) return `${num.format(s / 60)} min`;
  return s < 172800 ? `${num.format(s / 3600)} h` : `${num.format(s / 86400)} days`;
}

/** The change since the period before: points for a percentage, a share for everything else. */
export function change(k: Kpi): { text: string; good: boolean | null } | null {
  if (k.value == null || k.previous == null) return null;
  const by = k.value - k.previous;
  if (by === 0) return { text: "Same as the period before", good: null };
  const size = k.unit === "percent" ? `${num.format(Math.abs(by))} points` : k.previous === 0 ? show(Math.abs(by), k.unit) : `${num.format((Math.abs(by) / Math.abs(k.previous)) * 100)}%`;
  return { text: `${by > 0 ? "Up" : "Down"} ${size} on the period before`, good: by > 0 === k.higher_is_better };
}

export const onTarget = (k: Kpi) =>
  k.value == null || k.target_for_period == null ? null : k.higher_is_better ? k.value >= k.target_for_period : k.value <= k.target_for_period;

export const dashboardCsv = (d: Dashboard) =>
  toCsv([
    ["Number", "From", "To", "Value", "Unit", "Period before", "Target for the period", "Target is", "Test data", "How it is counted", "Source"],
    ...d.kpis.map((k) => {
      const v = (n: number | null) => (n == null ? "" : k.unit === "inr" ? n / 100 : Math.round(n * 100) / 100);
      return [k.label, d.from, d.to, v(k.value), k.unit === "inr" ? "rupees" : k.unit, v(k.previous), v(k.target_for_period), k.target == null ? "" : k.target_is_proposal ? "proposed" : "set by owner", k.demo ? "yes" : "no", k.formula, k.source];
    }),
    ...d.unmeasured.map((u) => [u.label, d.from, d.to, "", "", "", "", "", "", `Not measured yet: ${u.needs}`, ""]),
  ]);

const UNIT_NAME: Record<Kpi["unit"], string> = { count: "", percent: "%", inr: "rupees", hours: "hours", seconds: "seconds" };

function TargetSheet({ k }: { k: Kpi }) {
  const qc = useQueryClient();
  const [open, setOpen] = useState(false);
  const scale = k.unit === "inr" ? 100 : 1;
  const [value, setValue] = useState(k.target == null ? "" : String(k.target / scale));
  const [from, setFrom] = useState(istDay());
  const history = useQuery({ queryKey: ["kpi-targets", k.key], queryFn: () => platform.targets(k.key), enabled: open });
  const save = useMutation({
    meta: { success: "Target saved" },
    mutationFn: () => platform.setTarget(k.key, Number(value) * scale, from),
    onSuccess: () => Promise.all([qc.invalidateQueries({ queryKey: ["kpi-targets", k.key] }), qc.invalidateQueries({ queryKey: ["dashboard"] })]),
  });
  return (
    <Sheet open={open} onOpenChange={setOpen}>
      <SheetTrigger className="btn-secondary btn-icon btn-sm shrink-0" aria-label={`Set the target for ${k.label}`}>
        <Target aria-hidden="true" className="size-4" />
      </SheetTrigger>
      <SheetContent side="right" title={`Target for ${k.label}`} className="inset-y-0 right-0 w-[min(92vw,26rem)] gap-5 overflow-y-auto border-l border-line bg-surface p-5">
        <div className="flex items-start justify-between gap-3">
          <div>
            <p aria-hidden="true" className="text-lg font-semibold">
              Target for {k.label}
            </p>
            <p className="hint">
              {k.formula}. {k.higher_is_better ? "Higher is better." : "Lower is better."}
            </p>
          </div>
          <SheetClose className="btn-secondary btn-icon" aria-label="Close">
            <X aria-hidden="true" className="size-4" />
          </SheetClose>
        </div>
        <form
          className="space-y-4"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <label className="block text-sm" htmlFor="target-value">
            Target{k.unit !== "count" && ` in ${UNIT_NAME[k.unit]}`}
            {k.monthly_target && " for 30 days"}
            <input id="target-value" className="field" type="number" min={0} max={k.unit === "percent" ? 100 : undefined} step="any" required value={value} onChange={(e) => setValue(e.target.value)} />
          </label>
          <label className="block text-sm" htmlFor="target-from">
            Counts from
            <input id="target-from" className="field" type="date" required value={from} onChange={(e) => setFrom(e.target.value)} />
          </label>
          <Failure error={save.error} />
          <button type="submit" className="btn-primary" disabled={save.isPending}>
            Save target
          </button>
        </form>
        <section aria-labelledby="history-h" className="space-y-2 text-sm">
          <h3 id="history-h" className="font-semibold">
            Earlier targets
          </h3>
          <QueryState q={history} what="the earlier targets" />
          <ul className="divide-y divide-line">
            {history.data?.items.map((t) => (
              <li key={t.created_at} className="py-2">
                <span className="font-medium">{show(t.target, k.unit)}</span> from {day(t.effective_from)}
                <span className="hint block">
                  Set by {t.by}, {ist(t.created_at)}
                </span>
              </li>
            ))}
            {history.data?.proposed != null && <li className="py-2 text-muted">{show(history.data.proposed, k.unit)}, proposed by the plan</li>}
            {history.data && history.data.proposed == null && !history.data.items.length && <li className="py-2 text-muted">No target yet.</li>}
          </ul>
        </section>
      </SheetContent>
    </Sheet>
  );
}

function Card({ k, owner }: { k: Kpi; owner: boolean }) {
  const c = change(k);
  const ok = onTarget(k);
  return (
    <li aria-label={k.label} className="panel flex min-w-0 flex-col gap-3 p-4 sm:p-5">
      <div className="flex items-start justify-between gap-2">
        <h3 className="text-[15px] font-medium text-muted">{k.label}</h3>
        {owner && <TargetSheet k={k} />}
      </div>
      <p className="flex flex-wrap items-center gap-2">
        {k.value == null ? <span className="text-[15px] font-semibold">Nothing to measure {k.now ? "now" : "in this period"}</span> : <span className="stat-value break-words">{show(k.value, k.unit)}</span>}
        {k.demo && k.value != null && <span className="rounded-full bg-wait-bg px-2 py-0.5 text-xs font-semibold text-wait">Test data</span>}
      </p>
      <div className="mt-auto space-y-1 text-[13px]">
        {k.now ? <p className="text-muted">Right now</p> : c && <p className={c.good == null ? "text-muted" : c.good ? "text-ok" : "text-danger"}>{c.text}</p>}
        {k.target_for_period != null && (
          <p className="text-muted">
            {k.higher_is_better ? "Target" : "At most"} {show(k.target_for_period, k.unit)}
            {k.target_is_proposal && " (proposed)"}
            {ok != null && <span className={`font-semibold ${ok ? "text-ok" : "text-wait"}`}>{k.higher_is_better ? (ok ? ", reached" : ", not reached") : ok ? ", within it" : ", over it"}</span>}
          </p>
        )}
        <details className="text-muted">
          <summary className="cursor-pointer py-1 hover:text-ink">How it is counted</summary>
          <p className="pt-1">
            {k.formula}. From: {k.source}.
          </p>
        </details>
      </div>
    </li>
  );
}

const KIND: Record<Dashboard["attention"][number]["kind"], string> = {
  review: "Waiting for approval",
  changes: "Changes asked for",
  failed: "Video failed",
  agent_failed: "Agent run failed",
  request: "Request waiting",
  overdue: "Overdue",
  contract: "Contract",
  creator: "Creator to review",
  demo: "Demo request",
};

function Attention({ items }: { items: Dashboard["attention"] }) {
  return (
    <section aria-labelledby="attention-h" className="panel min-w-0 p-5">
      <h2 id="attention-h" className="text-lg font-semibold">
        Needs attention
      </h2>
      {items.length === 0 ? (
        <p className="hint mt-2">Nothing is waiting.</p>
      ) : (
        <ul className="mt-2 divide-y divide-line text-sm">
          {items.map((a, i) => (
            <li key={i}>
              <Link to={a.link} className="flex min-h-11 flex-wrap items-baseline justify-between gap-x-4 gap-y-1 py-2.5 hover:text-action">
                <span className="min-w-0">
                  <span className="block font-medium break-words">{a.title}</span>
                  <span className="text-muted">{KIND[a.kind]}</span>
                </span>
                <span className="text-[13px] text-muted">{ist(a.since)}</span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function Board({ role, owner, creator }: { role: DashboardRole; owner: boolean; creator: string }) {
  const [params, setParams] = useSearchParams();
  const on = useModules();
  const asked = params.get("period") ?? "";
  const period: Period = asked in PERIODS ? (asked as Period) : "month";
  const from = period === "own" ? params.get("from") || istDay(29) : startOf(period);
  const to = period === "own" ? params.get("to") || istDay() : istDay();
  const set = (next: Record<string, string>) => setParams(next, { replace: true });
  const q = useQuery({ queryKey: ["dashboard", role, from, to, creator], queryFn: () => platform.dashboard(role, from, to, creator), refetchInterval: 60000 });
  const d = q.data;
  return (
    <>
      <div className="flex flex-wrap items-end gap-3">
        <label className="text-sm" htmlFor="period">
          Period
          <select id="period" className="field w-auto" value={period} onChange={(e) => set(e.target.value === "own" ? { period: "own", from, to } : { period: e.target.value })}>
            {Object.entries(PERIODS).map(([k, name]) => (
              <option key={k} value={k}>
                {name}
              </option>
            ))}
          </select>
        </label>
        {period === "own" && (
          <>
            <label className="text-sm" htmlFor="from">
              From
              <input id="from" type="date" className="field w-auto" max={to} value={from} onChange={(e) => e.target.value && set({ period, from: e.target.value, to })} />
            </label>
            <label className="text-sm" htmlFor="to">
              To
              <input id="to" type="date" className="field w-auto" min={from} max={istDay()} value={to} onChange={(e) => e.target.value && set({ period, from, to: e.target.value })} />
            </label>
          </>
        )}
        <button type="button" className="btn-secondary sm:ml-auto" disabled={!d} onClick={() => d && saveCsv(`opti-x-${role}-${d.from}-to-${d.to}.csv`, dashboardCsv(d))}>
          <Download aria-hidden="true" className="size-4" /> Download CSV
        </button>
      </div>
      <QueryState q={q} what={`the ${ROLES[role][0]} dashboard`} lines={6} />
      {d && (
        <>
          <p className="hint">
            {day(d.from)} to {day(d.to)}, compared with {day(d.previous_from)} to {day(d.previous_to)}. Measured {ist(d.measured_at)}.
            {creator && " Numbers about videos are for the chosen creator only."}
          </p>
          <ul aria-label="Key numbers" className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4">
            {d.kpis.map((k) => (
              <Card key={k.key} k={k} owner={owner} />
            ))}
          </ul>
          <div className="grid items-start gap-6 xl:grid-cols-2">
            <section aria-labelledby="trend-h" className="panel min-w-0 p-5">
              <h2 id="trend-h" className="mb-3 text-lg font-semibold">
                {d.series.label}, day by day
              </h2>
              {d.series.values.some(Boolean) ? (
                <TrendChart values={d.series.values} days={d.series.days} label={`${d.series.label} per day, ${d.series.values.reduce((a, b) => a + b, 0)} in all from ${day(d.from)} to ${day(d.to)}`} />
              ) : (
                <p className="hint">None in this period.</p>
              )}
            </section>
            <Attention items={d.attention} />
          </div>
          {role === "founder" && on("campaigns") && <RateCard />}
          {d.unmeasured.length > 0 && (
            <section aria-labelledby="unmeasured-h" className="panel p-5">
              <h2 id="unmeasured-h" className="text-lg font-semibold">
                Not measured yet
              </h2>
              <p className="hint">These belong on this dashboard, but nothing records them today. No number is shown until something does.</p>
              <dl className="mt-3 grid gap-x-8 gap-y-3 text-sm md:grid-cols-2">
                {d.unmeasured.map((u) => (
                  <div key={u.key}>
                    <dt className="font-medium">{u.label}</dt>
                    <dd className="text-muted">Needs: {u.needs}</dd>
                  </div>
                ))}
              </dl>
            </section>
          )}
        </>
      )}
    </>
  );
}

export function DashboardsPage() {
  const { role } = useParams();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const chosen = useCreatorId();
  const mine = rolesOf(me.data);
  const here = mine.find((r) => r === role);
  if (me.data && !role && mine.length) return <Navigate to={`/dashboards/${mine[0]}`} replace />;
  return (
    <section aria-labelledby="dash-h" className="space-y-6">
      <header>
        <p className="eyebrow">Role dashboards</p>
        <h1 id="dash-h" className="page-title">
          {here ? ROLES[here][0] : "Dashboards"}
        </h1>
        {here && <p className="mt-1 max-w-3xl text-[15px] text-muted">{ROLES[here][1]}.</p>}
      </header>
      <QueryState q={me} what="your account" />
      {mine.length > 1 && <ViewTabs views={mine.map((r) => [`/dashboards/${r}`, ROLES[r][0]])} current={`/dashboards/${role}`} />}
      {here ? (
        <Board key={here} role={here} owner={me.data?.role === "owner"} creator={me.data?.brands.some((b) => b.id === chosen) ? chosen : ""} />
      ) : (
        me.data && <p className="panel max-w-xl p-5">{mine.length ? "Choose one of your dashboards above." : "No dashboard is open to you yet. A workspace owner gives you one on the Team page."}</p>
      )}
    </section>
  );
}
