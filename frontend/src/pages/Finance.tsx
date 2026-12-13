import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router-dom";
import { campaigns } from "../api/campaigns";
import { inr, ist } from "../api/client";
import { Failure } from "../components/Form";
import { QueryState } from "../components/QueryState";
import { paise } from "../schemas/campaign";
import { DemoBadge, StatusPill } from "./Campaigns";

type Item = Awaited<ReturnType<typeof campaigns.finance>>["items"][number];

const ended = (x: Item) => x.status === "closed" || x.status === "cancelled";
const PARTS: [string, (x: Item) => number][] = [
  ["Held for the brand", (x) => x.hold_minor],
  ["To creators", (x) => x.creator_pay_minor],
  ["Platform fee", (x) => x.platform_fee_minor],
  ["Back to the brand", (x) => x.refund_minor],
  ["Not used yet", (x) => (ended(x) ? 0 : x.hold_minor - x.creator_pay_minor - x.platform_fee_minor)],
  ["Frozen by a dispute", (x) => x.frozen_minor],
];

function Money({ items }: { items: Item[] }) {
  return (
    <dl className="grid grid-cols-2 gap-x-6 gap-y-3 text-sm sm:grid-cols-3 lg:grid-cols-6">
      {PARTS.map(([name, of]) => (
        <div key={name}>
          <dt className="text-muted">{name}</dt>
          <dd className="font-semibold tabular-nums">{inr(items.reduce((n, x) => n + of(x), 0))}</dd>
        </div>
      ))}
    </dl>
  );
}

const day = (d: string) => new Date(`${d}T00:00:00Z`).toLocaleDateString("en-IN", { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });

export function RateCard() {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["rate-card"], queryFn: campaigns.rates });
  const today = new Date().toLocaleDateString("en-CA", { timeZone: "Asia/Kolkata" });
  const [price, setPrice] = useState("");
  const [from, setFrom] = useState(today);
  const save = useMutation({
    meta: { success: "Price saved" },
    mutationFn: () => campaigns.setRate(paise(price) || 0, from),
    onSuccess: () => {
      setPrice("");
      return qc.invalidateQueries({ queryKey: ["rate-card"] });
    },
  });
  return (
    <section aria-labelledby="rate-h" className="panel space-y-4 p-5">
      <div>
        <h2 id="rate-h" className="text-lg font-semibold">
          Rate card
        </h2>
        <p className="hint">Your price of one verified post. It fills in new contracts, where it can still be changed. Contracts that exist keep their own price.</p>
      </div>
      <QueryState q={q} what="the rate card" />
      {q.data && <p className="font-semibold">{q.data.unit_price_minor === null ? "No price in force yet." : `Today: ${inr(q.data.unit_price_minor)} a post`}</p>}
      <form
        className="flex flex-wrap items-end gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate();
        }}
      >
        <label className="block text-sm" htmlFor="rate-price">
          New price of one verified post (₹)
          <input id="rate-price" className="field" inputMode="decimal" required value={price} onChange={(e) => setPrice(e.target.value)} />
        </label>
        <label className="block text-sm" htmlFor="rate-from">
          Counts from
          <input id="rate-from" className="field" type="date" min={today} required value={from} onChange={(e) => setFrom(e.target.value)} />
        </label>
        <button className="btn-primary" disabled={save.isPending}>
          Save price
        </button>
      </form>
      <Failure error={save.error} />
      {!!q.data?.items.length && (
        <ul aria-label="Prices set" className="divide-y divide-line text-sm">
          {q.data.items.map((r) => (
            <li key={r.created_at} className="py-2">
              <span className="font-medium tabular-nums">{inr(r.unit_price_minor)}</span> from {day(r.effective_from)}
              <span className="hint block">
                Set by {r.by}, {ist(r.created_at)}
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

export function FinancePage() {
  const q = useQuery({ queryKey: ["finance"], queryFn: campaigns.finance });
  const items = q.data?.items ?? [];
  const wrong = items.filter((x) => !x.matches).length;
  return (
    <section aria-labelledby="fin-h" className="space-y-6">
      <header>
        <p className="eyebrow">Administration</p>
        <h1 id="fin-h" className="page-title">
          Finance
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">
          Practice money of every campaign; no real money moves. Each line is checked against the contract and against the state of every post. Frozen money is already counted under creators and fee.
        </p>
      </header>
      <QueryState q={q} what="the campaign money" lines={4} />
      {q.data && !items.length && <p className="panel max-w-xl p-5 text-sm">No campaign holds money yet. Money is held when the plan of a campaign is approved.</p>}
      {items.length > 0 && (
        <>
          <section aria-labelledby="fin-all" className="panel space-y-4 p-5">
            <h2 id="fin-all" className="text-lg font-semibold">
              All campaigns ({items.length})
            </h2>
            <Money items={items} />
            <p className={`text-sm font-medium ${wrong ? "text-danger" : "text-ok"}`}>{wrong ? `${wrong} of ${items.length} campaigns do not add up. Look at them before you close anything.` : "Every campaign adds up, to the paisa."}</p>
          </section>
          <ul aria-label="Campaign money" className="panel divide-y divide-line">
            {items.map((x) => (
              <li key={x.id} aria-label={x.name} className="space-y-3 p-4 sm:p-5">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <p className="min-w-0">
                    <Link to={`/campaigns/${x.id}`} className="font-semibold break-words hover:text-action">
                      {x.name}
                    </Link>{" "}
                    <span className="hint">{x.brand}</span>
                  </p>
                  <span className="flex flex-wrap items-center gap-2">
                    {x.demo && <DemoBadge />}
                    <StatusPill status={x.status} />
                    <span className={`text-sm font-medium ${x.matches ? "text-ok" : "text-danger"}`}>{x.matches ? "Adds up" : "Does not add up"}</span>
                  </span>
                </div>
                <Money items={[x]} />
              </li>
            ))}
          </ul>
        </>
      )}
      <RateCard />
    </section>
  );
}
