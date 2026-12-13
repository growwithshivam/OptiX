import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleCheck, CircleX } from "lucide-react";
import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import { endpoints, inr, ist } from "../api/client";
import { platform, type AgentQuality } from "../api/platform";
import { AgentTabs } from "../components/AgentTabs";
import { Failure } from "../components/Form";
import { QueryState } from "../components/QueryState";
import { Confirm } from "../components/ui/confirm";

type Version = AgentQuality["versions"][number];

function VersionRow({ q, v, owner, canCheck, shown, show }: { q: AgentQuality; v: Version; owner: boolean; canCheck: boolean; shown: boolean; show: (check: string) => void }) {
  const qc = useQueryClient();
  const fresh = () => Promise.all([qc.invalidateQueries({ queryKey: ["quality", q.id] }), qc.invalidateQueries({ queryKey: ["agents"] }), qc.invalidateQueries({ queryKey: ["skills"] })]);
  const check = useMutation({ meta: { success: "Check started" }, mutationFn: () => platform.check(q.id, v.version), onSuccess: fresh });
  const use = useMutation({ meta: { success: "Version in use" }, mutationFn: () => platform.useVersion(q.id, v.version), onSuccess: fresh });
  const c = v.check;
  const running = !!c && !c.finished_at;
  const now = q.versions.find((x) => x.in_use);
  const same = !v.in_use && v.prompt_version === now?.prompt_version && v.allowed_tools.join() === now.allowed_tools.join();
  return (
    <li aria-label={`Version ${v.version}`} className="space-y-3 p-4 sm:p-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <p className="font-semibold">
            Version {v.version}
            {v.in_use && <span className="ml-2 rounded-full bg-ok-bg px-2 py-0.5 text-xs font-semibold text-ok">In use</span>}
            {!v.released && !same && <span className="ml-2 rounded-full bg-wait-bg px-2 py-0.5 text-xs font-semibold text-wait">Not live</span>}
          </p>
          <p className="hint">
            Prompt {v.prompt_version} · tools: {v.allowed_tools.join(", ") || "none"}
            {!v.enabled && " · turned off"}
            {same && " · same settings as the version in use"} · made {ist(v.created_at)}
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          {canCheck && (
            <button type="button" className="btn-secondary" disabled={check.isPending || running} onClick={() => check.mutate()}>
              {running ? `Checking, ${c.finished} of ${c.total}` : c ? "Check again" : "Check"}
            </button>
          )}
          {owner && !v.in_use && !same && !v.not_yet && (
            <Confirm title={`Use version ${v.version}?`} body="New work uses it from now on. Work that already started keeps its version." action="Use it" onConfirm={() => use.mutate()}>
              <button type="button" className="btn-primary" disabled={use.isPending}>
                {v.released ? "Go back to this" : "Use this version"}
              </button>
            </Confirm>
          )}
        </div>
      </div>
      {c ? (
        <p className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm">
          <span className="font-semibold">
            Passed {c.passed} of {running ? `${c.finished} so far` : c.total}
          </span>
          {c.simulated && <span className="rounded-full bg-wait-bg px-2 py-0.5 text-xs font-semibold text-wait">Placeholder text</span>}
          <span className="text-muted">
            {inr(c.cost_minor)} · {ist(c.created_at)}
          </span>
          <button type="button" className="min-h-9 font-medium underline underline-offset-4 hover:text-action" aria-pressed={shown} onClick={() => show(shown ? "" : c.id)}>
            {shown ? "Hide the answers" : "See the answers"}
          </button>
        </p>
      ) : (
        <p className="hint">Not checked with the current test cases.</p>
      )}
      {v.not_yet && !same && !running && <p className="text-sm text-wait">Cannot go live yet. {v.not_yet}</p>}
      <Failure error={check.error ?? use.error} />
    </li>
  );
}

function Answers({ id }: { id: string }) {
  const q = useQuery({ queryKey: ["agent-check", id], queryFn: () => platform.checkDetail(id), refetchInterval: (x) => (x.state.data?.check.finished_at ? false : 2000) });
  return (
    <section aria-labelledby="answers-h" className="panel p-5">
      <h2 id="answers-h" className="text-lg font-semibold">
        Answers
      </h2>
      <QueryState q={q} what="the answers" lines={5} />
      {q.data?.check.simulated && (
        <p className="mt-2 rounded-md bg-wait-bg p-3 text-sm text-wait">
          No AI provider is connected, so these answers are placeholders. They prove that the agent runs. They say nothing about how well it writes.
        </p>
      )}
      <ul className="mt-2 divide-y divide-line">
        {q.data?.items.map((i) => (
          <li key={i.key} className="py-3">
            <details>
              <summary className="cursor-pointer py-1">
                <span className="inline-flex items-center gap-2 font-medium">
                  {i.passed == null ? null : i.passed ? <CircleCheck aria-hidden="true" className="size-4 text-ok" /> : <CircleX aria-hidden="true" className="size-4 text-danger" />}
                  {i.name}
                </span>
                <span className="ml-2 text-sm text-muted">{i.passed == null ? (i.status === "running" ? "running" : "waiting") : i.passed ? "passed" : "did not pass"}</span>
              </summary>
              <div className="space-y-3 pt-2 pl-5 text-sm">
                <p>
                  <span className="text-muted">Asked: </span>
                  {i.request}
                </p>
                {i.source && (
                  <p>
                    <span className="text-muted">Pasted text: </span>
                    {i.source}
                  </p>
                )}
                {i.answers.map((a, n) => (
                  <p key={n} className="rounded-md bg-well p-3 break-words whitespace-pre-wrap">
                    {a}
                  </p>
                ))}
                <p className="text-muted">
                  {i.model ?? "No model"} · {inr(i.cost_minor)} · {i.seconds == null ? "not finished" : `${i.seconds.toFixed(1)} s`} · {i.attempts} {i.attempts === 1 ? "attempt" : "attempts"}
                </p>
              </div>
            </details>
            {i.problems.map((p) => (
              <p key={p} className="pl-5 text-sm text-danger">
                {p}
              </p>
            ))}
          </li>
        ))}
      </ul>
    </section>
  );
}

/** Make a version with another prompt. It does not go live by itself. */
function TryPrompt({ q }: { q: AgentQuality }) {
  const qc = useQueryClient();
  const now = q.versions.find((v) => v.in_use);
  const others = Array.from({ length: q.prompts }, (_, i) => i + 1).filter((p) => !q.versions.some((v) => v.prompt_version === p));
  const make = useMutation({
    meta: { success: "Version made. Check it next." },
    mutationFn: async (prompt: number) => {
      const agent = (await endpoints.agents()).items.find((a) => a.id === q.id);
      if (!agent) throw new Error("agent not found");
      const { stages, allowed_tools, timeout_seconds, cost_limit_minor, concurrency_limit, enabled, prompt_versions } = agent.current;
      return endpoints.versionAgent(q.id, { stages, allowed_tools, timeout_seconds, cost_limit_minor, concurrency_limit, enabled, prompt_versions: { ...prompt_versions, [q.prompt_id]: prompt } });
    },
    onSuccess: () => qc.invalidateQueries({ queryKey: ["quality", q.id] }),
  });
  if (!now || !others.length) return null;
  return (
    <section aria-labelledby="try-h" className="panel space-y-3 p-5">
      <h2 id="try-h" className="text-lg font-semibold">
        Newer prompt available
      </h2>
      <p className="text-sm text-muted">Version {now.version} uses prompt {now.prompt_version}. Make a version with another prompt, check it, and put it to work if it scores at least as well.</p>
      <div className="flex flex-wrap gap-2">
        {others.map((p) => (
          <button key={p} type="button" className="btn-primary" disabled={make.isPending} onClick={() => make.mutate(p)}>
            Try prompt {p}
          </button>
        ))}
      </div>
      <Failure error={make.error} />
    </section>
  );
}

export function AgentQualityPage() {
  const { id = "" } = useParams();
  const [open, setOpen] = useState("");
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const q = useQuery({
    queryKey: ["quality", id],
    queryFn: () => platform.quality(id),
    refetchInterval: (x) => (x.state.data?.versions.some((v) => v.check && !v.check.finished_at) ? 2000 : false),
  });
  const owner = me.data?.role === "owner";
  return (
    <section aria-labelledby="quality-h" className="space-y-6">
      <header>
        <Link to="/agents" className="text-sm text-muted underline-offset-4 hover:underline">
          All agents
        </Link>
        <h1 id="quality-h" className="page-title">
          {q.data?.name ?? "Agent quality"}
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">
          Every version answers the same fixed test cases. A changed version can go live only when it passes at least as many as the one in use.
        </p>
      </header>
      <AgentTabs at="/agents" />
      <QueryState q={q} what="this agent" lines={5} />
      {q.data && q.data.cases.length === 0 && <p className="panel max-w-xl p-5">There are no test cases for this agent.</p>}
      {q.data && q.data.cases.length > 0 && (
        <div className="grid items-start gap-6 xl:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
          <div className="space-y-6">
            <ul aria-label="Versions" className="panel divide-y divide-line">
              {q.data.versions.map((v) => (
                <VersionRow key={v.version} q={q.data} v={v} owner={owner} canCheck={!!me.data && me.data.role !== "viewer"} shown={!!v.check && open === v.check.id} show={setOpen} />
              ))}
            </ul>
            {open && <Answers key={open} id={open} />}
          </div>
          <div className="space-y-6">
            {owner && <TryPrompt q={q.data} />}
            <section aria-labelledby="cases-h" className="panel p-5">
              <h2 id="cases-h" className="text-lg font-semibold">
                The {q.data.cases.length} test cases
              </h2>
              <p className="hint mt-1">One check runs the agent {q.data.cases.length} times, and each run costs what a normal run costs.</p>
              <ul className="mt-3 list-disc space-y-1.5 pl-5 text-sm">
                {q.data.cases.map((c) => (
                  <li key={c.key}>{c.name}</li>
                ))}
              </ul>
            </section>
          </div>
        </div>
      )}
    </section>
  );
}
