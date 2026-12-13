import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Link, useNavigate, useParams } from "react-router-dom";
import {
  endpoints,
  inr,
  ist,
  type ContractSpec,
  type OptimizationCycle,
  type ResultContract,
  type Verification,
} from "../api/client";

const STATUS_TEXT: Record<string, string> = {
  draft: "Draft, needs approval",
  approved: "Approved, not started",
  active: "Running",
  paused: "Paused",
  completed: "Completed",
  partially_achieved: "Partly achieved",
  failed: "Not achieved",
  cancelled: "Cancelled",
};

const TONE: Record<string, string> = {
  draft: "bg-wait-bg text-wait",
  approved: "bg-surface text-ink border border-line",
  active: "bg-surface text-ink border border-line",
  paused: "bg-wait-bg text-wait",
  completed: "bg-ok-bg text-ok",
  partially_achieved: "bg-wait-bg text-wait",
  failed: "bg-danger-bg text-danger",
  cancelled: "bg-paper text-muted border border-line",
};

function ContractStatus({ status }: { status: string }) {
  return (
    <span className={`inline-flex whitespace-nowrap rounded-full px-2.5 py-0.5 text-xs font-semibold ${TONE[status] ?? ""}`}>
      {STATUS_TEXT[status] ?? status}
    </span>
  );
}

const current = (c: ResultContract) => c.versions[c.versions.length - 1];

export function ContractsPage() {
  const q = useQuery({ queryKey: ["contracts"], queryFn: endpoints.contracts, refetchInterval: 10000 });
  return (
    <section aria-labelledby="contracts-h" className="space-y-6">
      <header className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <p className="eyebrow">Intelligence</p>
          <h1 id="contracts-h" className="page-title">
            Results-as-a-Service
          </h1>
          <p className="mt-1 max-w-3xl text-[15px] text-muted">A result contract states what to deliver, what to aim for and what it may spend.</p>
        </div>
        <Link to="/results/new" className="btn-primary">
          New result contract
        </Link>
      </header>
      {q.isPending && <p className="hint">Loading contracts…</p>}
      {q.isError && (
        <p role="alert" className="text-danger">
          Could not load contracts: {q.error.message}
        </p>
      )}
      {q.data && q.data.items.length === 0 && (
        <div className="panel p-6">
          <p className="font-medium">No result contracts yet.</p>
          <p className="hint mt-1">Start with a short series: a few topics, one target, a budget you're comfortable with.</p>
        </div>
      )}
      {q.data && q.data.items.length > 0 && (
        <ul className="panel divide-y divide-line">
          {q.data.items.map((c) => {
            const s = current(c).spec;
            return (
              <li key={c.id}>
                <Link to={`/results/${c.id}`} className="flex flex-wrap items-center justify-between gap-3 p-4 hover:bg-raise">
                  <span className="min-w-0">
                    <span className="block truncate font-semibold">{c.title}</span>
                    <span className="hint block truncate">
                      v{c.current_version} · {s.approved_videos} {s.approved_videos === 1 ? "video" : "videos"} ·{" "}
                      {s.duration_days} days · budget{" "}
                      {inr(s.budget_limit_minor)}
                    </span>
                  </span>
                  <ContractStatus status={c.status} />
                </Link>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

export function NewContractPage() {
  const nav = useNavigate();
  const qc = useQueryClient();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const [title, setTitle] = useState("");
  const [objective, setObjective] = useState("");
  const [topics, setTopics] = useState("");
  const [days, setDays] = useState(30);
  const [budget, setBudget] = useState("1000");
  const [views, setViews] = useState("");
  const list = topics.split("\n").map((t) => t.trim()).filter(Boolean);
  const create = useMutation({
    mutationFn: () => {
      const spec: ContractSpec = {
        objective: objective.trim(),
        brand_id: me.data?.brands[0]?.id ?? "",
        topics: list,
        duration_days: days,
        approved_videos: list.length,
        targets: views
          ? [{ metric: "views", target: Number(views), unit: "views", baseline: 0, source: "youtube_analytics" }]
          : [],
        budget_limit_minor: Math.round(Number(budget) * 100),
        platforms: ["youtube"],
        max_parallel: 2,
      };
      return endpoints.createContract(title.trim(), spec);
    },
    onSuccess: (c) => {
      void qc.invalidateQueries({ queryKey: ["contracts"] });
      nav(`/results/${c.id}`);
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    create.mutate();
  };
  const ready = title.trim().length >= 3 && objective.trim().length >= 3 && list.length > 0 && Number(budget) > 0;
  return (
    <section aria-labelledby="new-contract-h" className="max-w-xl space-y-6">
      <header>
        <p className="eyebrow">Intelligence</p>
        <h1 id="new-contract-h" className="page-title">
          New result contract
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">It starts as a draft. An owner approves it before anything runs.</p>
      </header>
      <form onSubmit={submit} className="panel space-y-5 p-5" noValidate>
        <div>
          <label htmlFor="c-title" className="label">
            Title
          </label>
          <input id="c-title" className="field" maxLength={120} value={title} onChange={(e) => setTitle(e.target.value)} />
        </div>
        <div>
          <label htmlFor="c-objective" className="label">
            Objective
          </label>
          <input
            id="c-objective"
            className="field"
            maxLength={300}
            value={objective}
            onChange={(e) => setObjective(e.target.value)}
          />
        </div>
        <div>
          <label htmlFor="c-topics" className="label">
            Topics, one per line
          </label>
          <p className="hint">Each topic becomes one video. Every one must be approved for the contract to be delivered.</p>
          <textarea id="c-topics" className="field" rows={4} value={topics} onChange={(e) => setTopics(e.target.value)} />
        </div>
        <div className="grid gap-4 sm:grid-cols-3">
          <div>
            <label htmlFor="c-days" className="label">
              Window (days)
            </label>
            <input
              id="c-days"
              type="number"
              min={1}
              max={90}
              className="field"
              value={days}
              onChange={(e) => setDays(Number(e.target.value))}
            />
          </div>
          <div>
            <label htmlFor="c-budget" className="label">
              Budget (₹)
            </label>
            <input
              id="c-budget"
              type="number"
              min={1}
              className="field"
              value={budget}
              onChange={(e) => setBudget(e.target.value)}
            />
          </div>
          <div>
            <label htmlFor="c-views" className="label">
              Views target (optional)
            </label>
            <input
              id="c-views"
              type="number"
              min={1}
              className="field"
              value={views}
              onChange={(e) => setViews(e.target.value)}
            />
          </div>
        </div>
        <p className="hint">Targets are aims, not promises. Missing data is reported as unknown, never as zero.</p>
        {create.isError && (
          <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
            {create.error.message}
          </p>
        )}
        <button className="btn-primary" type="submit" disabled={!ready || create.isPending}>
          Create draft contract
        </button>
      </form>
    </section>
  );
}

const OUTCOME: Record<string, { text: string; tone: string }> = {
  pass: { text: "Met", tone: "bg-ok-bg text-ok" },
  fail: { text: "Missed", tone: "bg-danger-bg text-danger" },
  unknown: { text: "Not known yet", tone: "bg-paper text-muted border border-line" },
};

function Outcome({ outcome }: { outcome: string }) {
  const o = OUTCOME[outcome] ?? OUTCOME.unknown;
  return <span className={`rounded-full px-2.5 py-0.5 text-xs font-semibold ${o.tone}`}>{o.text}</span>;
}

function VerificationView({ v }: { v: Verification }) {
  const d = v.delivery.evidence as { approved?: number; required?: number };
  return (
    <section aria-labelledby="verify-h" className="space-y-3">
      <h2 id="verify-h" className="text-lg font-semibold">
        Latest check
      </h2>
      <div className="grid gap-3 sm:grid-cols-2">
        <div role="group" aria-label="Delivery" className="panel space-y-2 p-4">
          <div className="flex items-center justify-between gap-2">
            <p className="font-semibold">Delivery</p>
            <Outcome outcome={v.delivery.outcome} />
          </div>
          <p className="text-sm">
            {d.approved ?? 0} of {d.required ?? 0} videos approved
          </p>
          <p className="hint">Work we control: videos made and approved by a person.</p>
        </div>
        {v.targets.map((t) => {
          const e = t.evidence as { observed?: number | null; synthetic?: boolean; source?: string;
            detail?: { metric?: string; target?: number } };
          const metric = e.detail?.metric ?? t.check_id.replace("target.", "");
          const name = `${metric.charAt(0).toUpperCase()}${metric.slice(1).replace(/_/g, " ")} target`;
          return (
            <div key={t.check_id} role="group" aria-label={name} className="panel space-y-2 p-4">
              <div className="flex items-center justify-between gap-2">
                <p className="font-semibold">{name}</p>
                <Outcome outcome={t.outcome} />
              </div>
              <p className="text-sm">
                {e.observed == null ? "No data yet" : `${e.observed} observed`} · aim {e.detail?.target}
              </p>
              {e.synthetic && (
                <p className="inline-block rounded-full bg-wait-bg px-2 text-xs text-wait">practice data</p>
              )}
              <p className="hint">Outside our control: an aim, never a guarantee.</p>
            </div>
          );
        })}
      </div>
    </section>
  );
}

const STOPPED: Record<string, string> = {
  contract_ended: "the contract's window has ended",
  budget_exhausted: "the budget left can't pay for another video",
  targets_met: "every target is met",
  insufficient_improvement: "the last experiment didn't improve results enough (under 5%)",
  max_cycles: "it has already run the maximum of 3 experiments",
};
const count = new Intl.NumberFormat("en-IN");

function Experiment({ x }: { x: OptimizationCycle }) {
  const e = x.evaluation as { metric?: string; observed?: number; target?: number; result?: { outcome: string; observed?: number; improvement?: number } };
  const r = e.result;
  return (
    <li aria-label={`Experiment ${x.cycle}`} className="space-y-1 p-4">
      <p className="font-semibold">
        Experiment {x.cycle}{" "}
        <span className="text-sm font-normal text-muted">{x.status === "running" ? "Running" : "Measured"}</span>
      </p>
      <p className="text-sm">{x.hypothesis}</p>
      {e.metric && (
        <p className="hint">
          At the start: {e.metric} {count.format(e.observed ?? 0)} of {count.format(e.target ?? 0)}.
        </p>
      )}
      {r?.outcome === "measured" && r.improvement != null && (
        <p className="text-sm">
          {e.metric} went from {count.format(e.observed ?? 0)} to {count.format(r.observed ?? 0)} (
          {r.improvement >= 0 ? "+" : ""}
          {(r.improvement * 100).toFixed(1)}%)
        </p>
      )}
      {r?.outcome === "not_completed" && <p className="hint">The experiment video wasn't finished, so it wasn't measured.</p>}
    </li>
  );
}

/** Bounded optimization (ADR 0009): one experiment at a time, with honest stop reasons. */
function Optimization({ c }: { c: ResultContract }) {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["optimizations", c.id], queryFn: () => endpoints.optimizations(c.id) });
  const run = useMutation({
    mutationFn: () => endpoints.optimize(c.id),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["optimizations", c.id] });
      void qc.invalidateQueries({ queryKey: ["contract", c.id] });
    },
  });
  const items = q.data?.items ?? [];
  const stopped = items.find((x) => x.status === "stopped");
  const experiments = items.filter((x) => x.status !== "stopped");
  const running = experiments.find((x) => x.status === "running");
  if (c.status !== "active" && items.length === 0) return null;
  return (
    <section aria-labelledby="optimize-h" className="panel space-y-3 p-5">
      <h2 id="optimize-h" className="text-lg font-semibold">
        Improve results
      </h2>
      <p className="hint">
        Compares the latest measurements with the targets and adds one experiment video to the run, within the remaining
        budget and window. The next step measures it before trying anything else.
      </p>
      {experiments.length > 0 && (
        <ol className="divide-y divide-line rounded-md border border-line">
          {experiments.map((x) => (
            <Experiment key={x.id} x={x} />
          ))}
        </ol>
      )}
      {stopped ? (
        <p className="text-sm font-semibold">Stopped: {STOPPED[stopped.stop_reason ?? ""] ?? stopped.stop_reason}.</p>
      ) : (
        c.status === "active" && (
          <button className="btn-secondary" disabled={run.isPending} onClick={() => run.mutate()}>
            {running ? `Measure experiment ${running.cycle}` : "Try one experiment"}
          </button>
        )
      )}
      {run.isError && (
        <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
          {run.error.message}
        </p>
      )}
    </section>
  );
}

export function ContractDetailPage() {
  const { id = "" } = useParams();
  const qc = useQueryClient();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const q = useQuery({ queryKey: ["contract", id], queryFn: () => endpoints.contract(id) });
  const [verification, setVerification] = useState<Verification | null>(null);
  const refresh = (c: ResultContract) => {
    qc.setQueryData(["contract", id], c);
    void qc.invalidateQueries({ queryKey: ["contracts"] });
  };
  const approve = useMutation({ mutationFn: (v: number) => endpoints.approveContract(id, v), onSuccess: refresh });
  const act = useMutation({
    mutationFn: (a: "start" | "pause" | "resume" | "cancel") => endpoints.contractAction(id, a),
    onSuccess: refresh,
  });
  const verify = useMutation({
    mutationFn: () => endpoints.verifyContract(id),
    onSuccess: (v) => {
      setVerification(v);
      void qc.invalidateQueries({ queryKey: ["contract", id] });
    },
  });
  if (q.isPending) return <p className="hint">Loading contract…</p>;
  if (q.isError)
    return (
      <p role="alert" className="text-danger">
        Could not load contract: {q.error.message}. <Link to="/results" className="underline">Back to results</Link>
      </p>
    );
  const c = q.data;
  const v = current(c);
  const s = v.spec;
  const error = approve.error ?? act.error ?? verify.error;
  const busy = approve.isPending || act.isPending || verify.isPending;
  return (
    <article aria-labelledby="contract-h" className="space-y-8">
      <header className="space-y-2">
        <Link to="/results" className="text-sm text-muted underline-offset-4 hover:underline">
          All results
        </Link>
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0">
            <p className="eyebrow">Intelligence</p>
            <h1 id="contract-h" className="page-title">
              {c.title}
            </h1>
          </div>
          <ContractStatus status={c.status} />
        </div>
        <p className="hint">{s.objective}</p>
      </header>

      <section aria-labelledby="actions-h" className="panel space-y-3 p-5">
        <h2 id="actions-h" className="text-lg font-semibold">
          {c.status === "draft" ? `Version ${c.current_version} needs approval` : "What happens next"}
        </h2>
        <div className="flex flex-wrap gap-2">
          {c.status === "draft" &&
            (me.data?.role === "owner" ? (
              <button className="btn-primary" disabled={busy} onClick={() => approve.mutate(c.current_version)}>
                Approve version {c.current_version}
              </button>
            ) : (
              <p className="hint">An owner approves contracts because they commit budget.</p>
            ))}
          {c.status === "approved" && (
            <button className="btn-primary" disabled={busy} onClick={() => act.mutate("start")}>
              Start
            </button>
          )}
          {c.status === "active" && (
            <button className="btn-secondary" disabled={busy} onClick={() => act.mutate("pause")}>
              Pause
            </button>
          )}
          {c.status === "paused" && (
            <button className="btn-primary" disabled={busy} onClick={() => act.mutate("resume")}>
              Resume
            </button>
          )}
          {["active", "paused", "completed", "partially_achieved", "failed"].includes(c.status) && (
            <button className="btn-secondary" disabled={busy} onClick={() => verify.mutate()}>
              Check results now
            </button>
          )}
          {["draft", "approved", "active", "paused"].includes(c.status) && (
            <button className="btn-danger" disabled={busy} onClick={() => act.mutate("cancel")}>
              Cancel contract
            </button>
          )}
        </div>
        {c.run_id && (
          <p className="text-sm">
            Work runs as{" "}
            <Link to={`/runs/${c.run_id}`} className="underline underline-offset-4">
              a supervised run
            </Link>
            {c.ends_at ? ` until ${ist(c.ends_at)} IST` : ""}.
          </p>
        )}
        {error && (
          <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
            {error.message}
          </p>
        )}
      </section>

      {verification && <VerificationView v={verification} />}

      <Optimization c={c} />

      <section aria-labelledby="terms-h" className="space-y-3">
        <h2 id="terms-h" className="text-lg font-semibold">
          Terms of version {v.version}
        </h2>
        <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
          <dt className="text-muted">Deliver</dt>
          <dd>
            {s.approved_videos} approved {s.approved_videos === 1 ? "video" : "videos"}
          </dd>
          <dt className="text-muted">Window</dt>
          <dd>{s.duration_days} days</dd>
          <dt className="text-muted">Budget</dt>
          <dd>{inr(s.budget_limit_minor)}</dd>
          <dt className="text-muted">Targets</dt>
          <dd>{s.targets?.length ? s.targets.map((t) => `${t.target} ${t.unit} (${t.source})`).join(", ") : "None"}</dd>
          <dt className="text-muted">Topics</dt>
          <dd>
            <ol className="list-decimal pl-5">
              {s.topics.map((t) => (
                <li key={t}>{t}</li>
              ))}
            </ol>
          </dd>
        </dl>
      </section>

      <section aria-labelledby="history-h" className="space-y-2">
        <h2 id="history-h" className="text-lg font-semibold">
          Version history
        </h2>
        <ol className="space-y-1 text-sm">
          {c.versions.map((x) => (
            <li key={x.version}>
              Version {x.version}: {x.reason}
              {x.approved_at ? ` · approved ${ist(x.approved_at)} IST` : ""}
            </li>
          ))}
        </ol>
      </section>
    </article>
  );
}
