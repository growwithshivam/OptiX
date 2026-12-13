import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleCheck, Hourglass, ListChecks, Play } from "lucide-react";
import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import { endpoints, ist } from "../api/client";
import { AgentTabs } from "../components/AgentTabs";
import { Kpi } from "../components/ui/kpi";

const RUN_TEXT: Record<string, string> = {
  proposed: "Proposal only",
  awaiting_approval: "Waiting for approval",
  active: "Running",
  paused: "Paused",
  blocked: "Blocked, needs a new plan",
  completed: "Completed",
  cancelled: "Cancelled",
};

const NODE_TEXT: Record<string, string> = {
  pending: "waiting",
  running: "in progress",
  succeeded: "done",
  failed: "failed",
  cancelled: "cancelled",
};

const NODE_FILL: Record<string, string> = {
  pending: "bg-line",
  running: "bg-action",
  succeeded: "bg-ink",
  failed: "bg-danger",
  cancelled: "bg-line",
};

const RUN_TONE: Record<string, string> = {
  active: "bg-raise text-action",
  awaiting_approval: "bg-wait-bg text-wait",
  blocked: "bg-danger-bg text-danger",
  completed: "bg-ok-bg text-ok",
};
const RUN_FILTERS: [string, string, (s: string) => boolean][] = [
  ["all", "All", () => true],
  ["live", "In progress", (s) => ["proposed", "awaiting_approval", "active", "paused", "blocked"].includes(s)],
  ["completed", "Completed", (s) => s === "completed"],
  ["cancelled", "Cancelled", (s) => s === "cancelled"],
];

export function RunsPage() {
  const q = useQuery({ queryKey: ["runs"], queryFn: endpoints.runs, refetchInterval: 10000 });
  const [filter, setFilter] = useState("all");
  const items = q.data?.items ?? [];
  const shown = items.filter((r) => RUN_FILTERS.find(([k]) => k === filter)![2](r.status));
  const count = (s: string) => items.filter((r) => r.status === s).length;
  return (
    <section aria-labelledby="runs-h" className="space-y-6">
      <header>
        <p className="eyebrow">Agents</p>
        <h1 id="runs-h" className="page-title">
          Agent runs
        </h1>
        <p className="mt-1 text-[15px] text-muted">A run is a plan of videos the supervisor starts in order, a few at a time.</p>
      </header>
      <AgentTabs at="/runs" />
      {q.isPending && <p className="hint">Loading runs…</p>}
      {q.isError && (
        <p role="alert" className="text-danger">
          Could not load runs: {q.error.message}
        </p>
      )}
      {q.data && items.length === 0 && (
        <div className="panel p-6">
          <p className="font-medium">No runs yet.</p>
          <p className="hint mt-1">Starting a result contract creates its run.</p>
        </div>
      )}
      {items.length > 0 && (
        <>
          <ul aria-label="Run numbers" className="grid grid-cols-2 gap-3 sm:gap-4 xl:grid-cols-4">
            <Kpi icon={ListChecks} hue="action" label="Runs" value={items.length} />
            <Kpi icon={Play} hue="blue" label="Running" value={count("active")} />
            <Kpi icon={Hourglass} hue="amber" label="Waiting for approval" value={count("awaiting_approval")} />
            <Kpi icon={CircleCheck} hue="teal" label="Completed" value={count("completed")} />
          </ul>
          <div role="group" aria-label="Filter runs" className="flex flex-wrap gap-2">
            {RUN_FILTERS.map(([k, name, test]) => (
              <button key={k} type="button" className="chip min-h-10" aria-pressed={filter === k} onClick={() => setFilter(k)}>
                {name} ({items.filter((r) => test(r.status)).length})
              </button>
            ))}
          </div>
          <div className="panel relative overflow-x-auto">
            <table className="w-full min-w-[640px] text-left text-sm">
              <thead className="bg-well text-xs text-muted">
                <tr>
                  {["Objective", "Status", "Progress", "Plan", "Started (IST)"].map((h) => (
                    <th key={h} scope="col" className="px-4 py-3 font-medium">
                      {h}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {shown.map((r) => {
                  const done = r.nodes.filter((n) => n.status === "succeeded").length;
                  return (
                    <tr key={r.id} className="border-t border-line hover:bg-raise/50">
                      <td className="px-4 py-3">
                        <Link to={`/runs/${r.id}`} className="font-semibold hover:text-action">
                          {r.objective}
                        </Link>
                      </td>
                      <td className="px-4 py-3">
                        <span className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-semibold whitespace-nowrap ${RUN_TONE[r.status] ?? "bg-well text-muted"}`}>
                          <span aria-hidden="true" className="size-1.5 rounded-full bg-current" />
                          {RUN_TEXT[r.status] ?? r.status}
                        </span>
                      </td>
                      <td className="px-4 py-3">
                        <span className="flex items-center gap-2">
                          <span aria-hidden="true" className="h-1.5 w-20 overflow-hidden rounded-full bg-well">
                            <span className="block h-full rounded-full bg-action" style={{ width: `${r.nodes.length ? (done / r.nodes.length) * 100 : 0}%` }} />
                          </span>
                          <span className="whitespace-nowrap">
                            {done} of {r.nodes.length} videos done
                          </span>
                        </span>
                      </td>
                      <td className="px-4 py-3">v{r.plan_version}</td>
                      <td className="px-4 py-3 whitespace-nowrap">{ist(r.created_at)}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
          {shown.length === 0 && <p className="hint">No run matches.</p>}
        </>
      )}
    </section>
  );
}

export function RunDetailPage() {
  const { id = "" } = useParams();
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["run", id], queryFn: () => endpoints.run(id), refetchInterval: 5000 });
  const cancel = useMutation({
    mutationFn: () => endpoints.cancelRun(id),
    onSuccess: (r) => qc.setQueryData(["run", id], r),
  });
  if (q.isPending) return <p className="hint">Loading run…</p>;
  if (q.isError)
    return (
      <p role="alert" className="text-danger">
        Could not load run: {q.error.message}. <Link to="/runs" className="underline">Back to runs</Link>
      </p>
    );
  const r = q.data;
  const live = ["proposed", "awaiting_approval", "active", "paused", "blocked"].includes(r.status);
  return (
    <article aria-labelledby="run-h" className="space-y-8">
      <header className="space-y-2">
        <Link to="/runs" className="text-sm text-muted underline-offset-4 hover:underline">
          All runs
        </Link>
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0">
            <p className="eyebrow">Agents</p>
            <h1 id="run-h" className="page-title">
              {r.objective}
            </h1>
          </div>
          <span className="text-sm font-semibold">{RUN_TEXT[r.status] ?? r.status}</span>
        </div>
        <p className="hint">
          Plan version {r.plan_version} · up to {r.max_parallel} videos at once
        </p>
        {r.status === "awaiting_approval" && (
          <p className="text-sm">
            Nothing starts until this plan is approved in{" "}
            <Link to="/approvals" className="underline underline-offset-4">
              Approvals
            </Link>
            .
          </p>
        )}
        {r.last_error && <p className="rounded-md bg-wait-bg p-3 text-sm text-wait">Last hold-up: {r.last_error}</p>}
      </header>

      <section aria-labelledby="plan-h" className="space-y-3">
        <h2 id="plan-h" className="text-lg font-semibold">
          Plan
        </h2>
        <ol className="panel divide-y divide-line">
          {r.nodes.map((n) => (
            <li key={n.key} aria-label={`${n.key}: ${NODE_TEXT[n.status] ?? n.status}`} className="flex flex-wrap items-center gap-3 p-4">
              <span aria-hidden="true" className={`h-8 w-1.5 shrink-0 rounded-full ${NODE_FILL[n.status] ?? "bg-line"}`} />
              <span className="min-w-0 flex-1">
                <span className="block font-semibold">{n.topic}</span>
                <span className="hint block">
                  {n.key} · {NODE_TEXT[n.status] ?? n.status}
                  {n.depends_on.length > 0 ? ` · after ${n.depends_on.join(", ")}` : ""}
                </span>
              </span>
              {n.job_id && (
                <Link to={`/jobs/${n.job_id}`} className="btn-secondary">
                  Open video job
                </Link>
              )}
            </li>
          ))}
        </ol>
      </section>

      <section aria-labelledby="versions-h" className="space-y-2">
        <h2 id="versions-h" className="text-lg font-semibold">
          Plan history
        </h2>
        <ol className="space-y-1 text-sm">
          {r.versions.map((v) => (
            <li key={v.version}>
              <span className="font-medium">Version {v.version}</span> · {ist(v.created_at)} IST · <span>{v.reason}</span>
            </li>
          ))}
        </ol>
      </section>

      {live && (
        <div className="border-t border-line pt-4">
          <button className="btn-danger" disabled={cancel.isPending} onClick={() => cancel.mutate()}>
            Cancel run
          </button>
          {cancel.isError && (
            <p role="alert" className="mt-2 text-sm text-danger">
              {cancel.error.message}
            </p>
          )}
        </div>
      )}
    </article>
  );
}
