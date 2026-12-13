import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router-dom";
import { ist } from "../api/client";
import { platform, type ApprovalLog } from "../api/platform";
import { GATES } from "../api/campaigns";
import { AgentTabs } from "../components/AgentTabs";
import { QueryState } from "../components/QueryState";

const OUTCOME: Record<ApprovalLog["items"][number]["outcome"], [string, string]> = {
  approved: ["Approved", "bg-ok-bg text-ok"],
  rejected: ["Rejected", "bg-danger-bg text-danger"],
  pending: ["Waiting", "bg-wait-bg text-wait"],
  expired: ["Ran out of time", "bg-well text-muted"],
  superseded: ["Replaced by a newer one", "bg-well text-muted"],
};
const KIND: Record<string, string> = { video: "Publish this video", "run.dispatch": "Start this plan of videos", ...GATES };

export function ApprovalLogPage() {
  const [days, setDays] = useState(30);
  const q = useQuery({ queryKey: ["approval-log", days], queryFn: () => platform.approvalLog(days) });
  const d = q.data;
  return (
    <section aria-labelledby="log-h" className="space-y-6">
      <header>
        <p className="eyebrow">Agents</p>
        <h1 id="log-h" className="page-title">
          Approval log
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">What the agents proposed and what a person decided. Agents can ask, but only a person can approve.</p>
      </header>
      <AgentTabs at="/approval-log" />
      <label className="block w-fit text-sm" htmlFor="log-days">
        Period
        <select id="log-days" className="field" value={days} onChange={(e) => setDays(Number(e.target.value))}>
          <option value={30}>Last 30 days</option>
          <option value={90}>Last 90 days</option>
          <option value={366}>Last 12 months</option>
        </select>
      </label>
      <QueryState q={q} what="the approval log" lines={5} />
      {d && (
        <>
          <p className="panel max-w-2xl p-5">
            {d.override_rate == null ? (
              "Nobody decided anything in this period, so there is no rate yet."
            ) : (
              <>
                <strong className="stat-value mr-2">{d.override_rate.toFixed(d.override_rate % 1 ? 1 : 0)}%</strong>
                People went against the agent in {d.reversed} of {d.decided} {d.decided === 1 ? "decision" : "decisions"}.
              </>
            )}
          </p>
          {d.items.length > 0 && (
            <ul aria-label="Decisions" className="panel divide-y divide-line">
              {d.items.map((i, n) => (
                <li key={n} className="flex flex-wrap items-start justify-between gap-x-6 gap-y-2 p-4">
                  <div className="min-w-0 flex-1 basis-64">
                    <Link to={i.link} className="font-medium break-words hover:text-action">
                      {i.title}
                    </Link>
                    <p className="hint">{KIND[i.kind] ?? i.kind}</p>
                    {i.reason && <p className="mt-1 text-sm break-words">Reason: {i.reason}</p>}
                  </div>
                  <div className="text-sm">
                    <span className={`rounded-full px-2.5 py-0.5 text-xs font-semibold whitespace-nowrap ${OUTCOME[i.outcome][1]}`}>{OUTCOME[i.outcome][0]}</span>
                    <p className="mt-1 text-muted">
                      {i.decided_by && `${i.decided_by}, `}
                      {ist(i.at)}
                    </p>
                  </div>
                </li>
              ))}
            </ul>
          )}
          {d.items.length === 200 && <p className="hint">Only the newest 200 are listed. The rate counts all of them.</p>}
        </>
      )}
    </section>
  );
}
