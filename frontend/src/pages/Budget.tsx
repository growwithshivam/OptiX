import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router-dom";
import { endpoints, inr, ist, stageName } from "../api/client";
import { Donut, TrendChart } from "../components/ui/chart";

const KIND: Record<string, string> = {
  reservation: "Reserved",
  actual: "Spent",
  release: "Released",
};

const TONE: Record<string, string> = {
  reservation: "bg-wait-bg text-wait",
  actual: "bg-raise text-action",
  release: "bg-ok-bg text-ok",
};
const PAGE = 20;
const PROVIDER_COLORS = ["var(--color-highlight)", "#14a6a0", "#4b8df8", "#d08a10", "#8b93a7", "#e1306c"];

export function BudgetPage() {
  const usage = useQuery({ queryKey: ["usage"], queryFn: endpoints.usage });
  const ledger = useQuery({ queryKey: ["ledger"], queryFn: endpoints.ledger, refetchInterval: 15000 });
  const [want, setPage] = useState(0);
  const u = usage.data;
  const rows = ledger.data?.items ?? [];
  // Clamped: the ledger can shrink under us (month rollover).
  const page = Math.min(want, Math.max(0, Math.ceil(rows.length / PAGE) - 1));
  const spent = rows.filter((r) => r.kind === "actual");
  // Days of this month so far, in IST, oldest first.
  const istDay = (d: Date) => d.toLocaleDateString("en-CA", { timeZone: "Asia/Kolkata" });
  const today = istDay(new Date());
  const days = Array.from({ length: Number(today.slice(8)) }, (_, i) => `${today.slice(0, 8)}${String(i + 1).padStart(2, "0")}`);
  const perDay = days.map((d) => spent.filter((r) => istDay(new Date(r.created_at)) === d).reduce((n, r) => n + r.amount_minor, 0) / 100);
  const providers = [...new Set(spent.map((r) => r.provider))].map((name, i) => ({
    name,
    value: spent.filter((r) => r.provider === name).reduce((n, r) => n + r.amount_minor, 0),
    color: PROVIDER_COLORS[i % PROVIDER_COLORS.length],
  }));
  const pct = u && u.monthly_cap_minor > 0 ? Math.min(100, Math.round((u.committed_minor / u.monthly_cap_minor) * 100)) : 0;
  return (
    <section aria-labelledby="budget-h" className="space-y-6">
      <header>
        <p className="eyebrow">Administration</p>
        <h1 id="budget-h" className="page-title">
          Usage & Budget
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">
          Each video reserves its budget before work starts. What it actually spends is recorded, and the rest is released when it finishes, fails or is cancelled.
        </p>
      </header>
      {usage.isError && (
        <p role="alert" className="text-danger">
          Could not load usage: {usage.error.message}
        </p>
      )}
      {u && (
        <>
          <div className="panel space-y-4 p-5 sm:p-6">
            <div className="flex flex-wrap items-baseline justify-between gap-2">
              <p className="font-display text-2xl font-bold sm:text-[28px]">
                {inr(u.committed_minor)} <span className="text-base font-medium text-muted">of {inr(u.monthly_cap_minor)} this month</span>
              </p>
              <span className="text-lg font-bold text-action">{pct}%</span>
            </div>
            <div role="meter" aria-label="Budget used this month" aria-valuemin={0} aria-valuemax={100} aria-valuenow={pct} className="h-3 overflow-hidden rounded-full bg-well">
              <div className={`h-full rounded-full ${pct >= 90 ? "bg-danger" : "bg-gradient-to-r from-action to-highlight"}`} style={{ width: `${Math.max(pct, 1)}%` }} />
            </div>
            <dl className="grid gap-3 sm:grid-cols-4">
              {(
                [
                  ["Monthly cap", u.monthly_cap_minor],
                  ["Committed", u.committed_minor],
                  ["Spent", u.actual_minor],
                  ["Still reserved", u.reserved_minor],
                ] as const
              ).map(([k, v]) => (
                <div key={k} className="rounded-xl bg-well p-3">
                  <dt className="text-[13px] text-muted">{k}</dt>
                  <dd className="mt-0.5 text-lg font-bold tabular-nums">{inr(v)}</dd>
                </div>
              ))}
            </dl>
          </div>
          <div className="grid gap-4 lg:grid-cols-3">
            <section aria-labelledby="daily-h" className="panel p-5 lg:col-span-2">
              <h2 id="daily-h" className="text-lg font-bold">
                Daily spend this month
              </h2>
              <p className="hint">Rupees actually spent each day, from the ledger.</p>
              <div className="mt-3">
                <TrendChart values={perDay} days={days} label={`Spent per day: ${days.map((d, i) => `${d} ₹${perDay[i]}`).join(", ")}`} />
              </div>
            </section>
            <section aria-labelledby="prov-h" className="panel p-5">
              <h2 id="prov-h" className="text-lg font-bold">
                By provider
              </h2>
              {providers.length === 0 ? (
                <p className="hint mt-2">Nothing spent yet this month.</p>
              ) : (
                <div className="mt-3 flex flex-wrap items-center gap-5">
                  <Donut parts={providers} total={inr(spent.reduce((n, r) => n + r.amount_minor, 0))} caption="spent" />
                  <ul className="min-w-0 flex-1 basis-40 space-y-2 text-sm">
                    {providers.map((p) => (
                      <li key={p.name} className="flex items-center gap-2">
                        <span aria-hidden="true" className="size-2.5 shrink-0 rounded-full" style={{ background: p.color }} />
                        <span className="min-w-0 flex-1 truncate">{p.name}</span>
                        <span className="font-semibold tabular-nums">{inr(p.value)}</span>
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </section>
          </div>
        </>
      )}
      <section aria-labelledby="ledger-h" className="space-y-3">
        <h2 id="ledger-h" className="text-lg font-bold">
          Usage ledger
        </h2>
        {ledger.isPending && <p className="hint">Loading the ledger…</p>}
        {ledger.isError && (
          <p role="alert" className="text-danger">
            Could not load the ledger: {ledger.error.message}
          </p>
        )}
        {ledger.data && rows.length === 0 && <p className="hint">No budget activity this month yet.</p>}
        {rows.length > 0 && (
          <div className="panel overflow-x-auto">
            <table className="w-full text-left text-sm">
              <thead className="bg-well text-xs text-muted">
                <tr>
                  {["When (IST)", "Entry", "Amount", "Video", "Stage", "Provider"].map((h) => (
                    <th key={h} scope="col" className="px-3 py-2.5 font-medium">
                      {h}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {rows.slice(page * PAGE, (page + 1) * PAGE).map((r) => (
                  <tr key={r.id} className="border-t border-line">
                    <td className="px-3 py-2 whitespace-nowrap">{ist(r.created_at)}</td>
                    <td className="px-3 py-2">
                      <span className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-semibold ${TONE[r.kind] ?? "bg-well text-muted"}`}>
                        <span aria-hidden="true" className="size-1.5 rounded-full bg-current" />
                        {KIND[r.kind] ?? r.kind}
                      </span>
                    </td>
                    <td className="px-3 py-2 font-semibold whitespace-nowrap tabular-nums">{inr(r.amount_minor)}</td>
                    <td className="px-3 py-2">
                      {r.job_id ? (
                        <Link to={`/jobs/${r.job_id}`} className="underline underline-offset-4">
                          {r.job_topic ?? "Video"}
                        </Link>
                      ) : (
                        "—"
                      )}
                    </td>
                    <td className="px-3 py-2">{r.stage ? stageName(r.stage) : "—"}</td>
                    <td className="px-3 py-2">{r.provider}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            <div className="flex items-center justify-between gap-3 border-t border-line px-3 py-2.5 text-sm">
              <span className="text-muted tabular-nums">
                {page * PAGE + 1}–{Math.min(rows.length, (page + 1) * PAGE)} of {rows.length}
              </span>
              <span className="flex gap-2">
                <button type="button" className="btn-secondary btn-sm" disabled={page === 0} onClick={() => setPage(page - 1)}>
                  Previous
                </button>
                <button type="button" className="btn-secondary btn-sm" disabled={(page + 1) * PAGE >= rows.length} onClick={() => setPage(page + 1)}>
                  Next
                </button>
              </span>
            </div>
          </div>
        )}
      </section>
    </section>
  );
}
