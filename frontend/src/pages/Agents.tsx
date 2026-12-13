import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { AgentTabs } from "../components/AgentTabs";
import { endpoints, inr, STAGES, stageName, type Agent } from "../api/client";

/** Pipeline order, so agents read in the order their stages run. */
// Skill agents (ADR 0012) have no pipeline stage, so they list after the pipeline.
const order = (a: Agent) =>
  Math.min(...a.current.stages.map((s) => STAGES.findIndex((x) => x.id === s)).map((i) => (i < 0 ? STAGES.length : i)));

function AgentRow({ a, isOwner }: { a: Agent; isOwner: boolean }) {
  const qc = useQueryClient();
  const v = a.current;
  // Changing anything publishes a new immutable version (ADR 0002).
  const toggle = useMutation({
    mutationFn: () =>
      endpoints.versionAgent(a.id, {
        stages: v.stages,
        allowed_tools: v.allowed_tools,
        prompt_versions: v.prompt_versions,
        timeout_seconds: v.timeout_seconds,
        cost_limit_minor: v.cost_limit_minor,
        concurrency_limit: v.concurrency_limit,
        enabled: !v.enabled,
      }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["agents"] }),
  });
  return (
    <li aria-label={a.name} className="panel flex flex-wrap items-start justify-between gap-3 p-4">
      <div className="min-w-0 space-y-1">
        <p className="font-semibold">
          {a.name} <span className="text-sm font-normal text-muted">· {a.slug}</span>
        </p>
        <p className="text-sm">
          Runs: {v.stages.map(stageName).join(", ")} · Version {v.version}
          {v.enabled ? "" : " · disabled"}
        </p>
        <p className="hint">
          Tools: {v.allowed_tools.length ? v.allowed_tools.join(", ") : "none"} · limit {inr(v.cost_limit_minor)} per task ·{" "}
          {v.timeout_seconds}s timeout · {v.concurrency_limit} at once
        </p>
        {toggle.isError && (
          <p role="alert" className="text-sm text-danger">
            {toggle.error.message}
          </p>
        )}
      </div>
      <div className="flex flex-wrap gap-2">
        {v.capability === "ai" && v.stages[0].startsWith("skill:") && (
          <Link to={`/agents/${a.id}`} className="btn-secondary" aria-label={`Quality of ${a.name}`}>
            Quality
          </Link>
        )}
        {isOwner && (
          <button
            className={v.enabled ? "btn-secondary" : "btn-primary"}
            disabled={toggle.isPending}
            onClick={() => toggle.mutate()}
          >
            {v.enabled ? "Disable" : "Enable"}
          </button>
        )}
      </div>
    </li>
  );
}

export function AgentsPage() {
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const q = useQuery({ queryKey: ["agents"], queryFn: endpoints.agents });
  return (
    <section aria-labelledby="agents-h" className="space-y-6">
      <header>
        <p className="eyebrow">Agents</p>
        <h1 id="agents-h" className="page-title">
          Agent library
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">
          Each stage is run by an agent that may only use the tools listed. Skill agents and the editor crew run on
          request from the AI Agents and Creator Studios pages. Every change makes a new version; work already
          started keeps the version it began with.
        </p>
      </header>
      <AgentTabs at="/agents" />
      {q.isPending && <p className="hint">Loading agents…</p>}
      {q.isError && (
        <p role="alert" className="text-danger">
          Could not load agents: {q.error.message}
        </p>
      )}
      {q.data && (
        <ul className="grid gap-3 xl:grid-cols-2">
          {[...q.data.items].sort((x, y) => order(x) - order(y)).map((a) => (
            <AgentRow key={a.id} a={a} isOwner={me.data?.role === "owner"} />
          ))}
        </ul>
      )}
      {me.data && me.data.role !== "owner" && <p className="hint">Only a workspace owner can change agents.</p>}
    </section>
  );
}
