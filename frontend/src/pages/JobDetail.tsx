import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Link, useParams } from "react-router-dom";
import {
  endpoints,
  inr,
  ist,
  stageName,
  STAGES,
  statusText,
  type JobDetail,
  type JobEvent,
  type Task,
} from "../api/client";
import { subscribeJobEvents } from "../api/sse";
import { safeHref } from "../lib/utils";
import { StageStrip, statesFromTasks } from "../components/StageStrip";
import { Comments } from "../components/Comments";
import { Confirm } from "../components/ui/confirm";
import { PublishPanel } from "../components/PublishPanel";
import { RetentionCard, type Retention } from "../components/RetentionCard";
import { StatusBadge } from "../components/StatusBadge";
import { explainFailure } from "../lib/failure";

/** The latest live (not superseded) output of a stage. */
function liveOutput(tasks: Task[], stage: string): Record<string, unknown> | undefined {
  const t = tasks.filter((x) => x.stage === stage && x.status === "succeeded").pop();
  return (t?.output ?? undefined) as Record<string, unknown> | undefined;
}

function Player({ job }: { job: JobDetail }) {
  const video = job.assets.find((a) => a.kind === "video" && a.job_version === job.version);
  const thumb = job.assets.find((a) => a.kind === "thumbnail" && a.job_version === job.version);
  const synthetic = job.assets.some((a) => a.provenance.synthetic || a.provenance.synthetic_inputs);
  const v = useQuery({
    queryKey: ["asset-url", job.id, video?.id],
    queryFn: () => endpoints.assetUrl(job.id, video!.id),
    enabled: !!video,
    staleTime: 120_000,
  });
  const t = useQuery({
    queryKey: ["asset-url", job.id, thumb?.id],
    queryFn: () => endpoints.assetUrl(job.id, thumb!.id),
    enabled: !!thumb,
    staleTime: 120_000,
  });
  return (
    <figure className="space-y-2">
      <div className="relative mx-auto aspect-[9/16] w-full max-w-[280px] lg:max-w-[340px] overflow-hidden rounded-xl dark-scope bg-well">
        {v.data ? (
          <video
            key={v.data.url}
            controls
            preload="metadata"
            poster={t.data?.url}
            src={v.data.url}
            aria-label="Rendered video preview"
            className="h-full w-full object-contain"
          />
        ) : (
          <div className="flex h-full items-center justify-center p-6 text-center text-sm text-muted">
            {v.isError ? `Preview unavailable: ${v.error.message}` : video ? "Loading preview…" : `${statusText(job.status)}. The video appears here when it is rendered.`}
          </div>
        )}
      </div>
      {video && (
        <figcaption className="flex flex-wrap items-center justify-center gap-x-3 gap-y-1 text-xs text-muted">
          <span>{video.duration_seconds?.toFixed(1)}s · 1080×1920</span>
          {synthetic && <span className="rounded-full bg-wait-bg px-2 text-wait">practice voice and pictures</span>}
          {v.data && <span>Link expires {ist(v.data.expires_at)} IST</span>}
        </figcaption>
      )}
    </figure>
  );
}

function Decision({ job, onDone }: { job: JobDetail; onDone: () => void }) {
  const [asking, setAsking] = useState(false);
  const [reason, setReason] = useState("");
  const [from, setFrom] = useState<string>("script");
  const approve = useMutation({
    mutationFn: () => endpoints.approve(job.id, job.version, job.artifact_hash ?? ""),
    onSuccess: onDone,
  });
  const reject = useMutation({
    mutationFn: () => endpoints.reject(job.id, job.version, job.artifact_hash ?? "", reason.trim()),
    onSuccess: () => {
      setAsking(false);
      setReason("");
      onDone();
    },
  });
  const revise = useMutation({ mutationFn: () => endpoints.revise(job.id, from), onSuccess: onDone });
  const retry = useMutation({ mutationFn: () => endpoints.retry(job.id), onSuccess: onDone });
  const cancel = useMutation({ mutationFn: () => endpoints.cancel(job.id), onSuccess: onDone });
  const error = approve.error ?? reject.error ?? revise.error ?? retry.error ?? cancel.error;
  const cancellable = !["CANCELLED", "PUBLISHED", "SCHEDULED"].includes(job.status);
  const errorStage = (job.error as { stage?: string } | null)?.stage;
  const failure = explainFailure(job.error);

  return (
    <section aria-labelledby="decision-h" className="panel space-y-4 p-5">
      <h2 id="decision-h" className="text-lg font-semibold">
        {job.status === "AWAITING_APPROVAL" ? `Review version ${job.version}` : statusText(job.status)}
      </h2>

      {job.status === "AWAITING_APPROVAL" && !asking && (
        <>
          <p className="hint">Approving locks this exact render. Any later change needs a new approval.</p>
          <div className="flex flex-wrap gap-2">
            <button className="btn-primary" disabled={approve.isPending} onClick={() => approve.mutate()}>
              Approve v{job.version}
            </button>
            <button className="btn-secondary" onClick={() => setAsking(true)}>
              Request changes
            </button>
          </div>
        </>
      )}

      {job.status === "AWAITING_APPROVAL" && asking && (
        <form
          className="space-y-3"
          onSubmit={(e) => {
            e.preventDefault();
            reject.mutate();
          }}
        >
          <div>
            <label htmlFor="reason" className="label">
              What should change?
            </label>
            <textarea
              id="reason"
              className="field"
              rows={3}
              maxLength={500}
              value={reason}
              onChange={(e) => setReason(e.target.value)}
              autoFocus
            />
          </div>
          <div className="flex flex-wrap gap-2">
            <button className="btn-primary" type="submit" disabled={!reason.trim() || reject.isPending}>
              Send back for changes
            </button>
            <button className="btn-secondary" type="button" onClick={() => setAsking(false)}>
              Keep reviewing
            </button>
          </div>
        </form>
      )}

      {job.status === "REVISION_REQUIRED" && (
        <form
          className="space-y-3"
          onSubmit={(e) => {
            e.preventDefault();
            revise.mutate();
          }}
        >
          <p className="hint">
            Stages before the one you pick keep their work. This reserves the job budget again and creates version{" "}
            {job.version + 1}.
          </p>
          <div>
            <label htmlFor="from" className="label">
              Start again from
            </label>
            <select id="from" className="field" value={from} onChange={(e) => setFrom(e.target.value)}>
              {STAGES.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))}
            </select>
          </div>
          <button className="btn-primary" type="submit" disabled={revise.isPending}>
            Re-run from {stageName(from)}
          </button>
        </form>
      )}

      {job.status === "FAILED" && (
        <>
          <div className="space-y-1 text-sm">
            <p>
              {failure.retry && errorStage && (
                <>
                  Stopped at <strong>{stageName(errorStage)}</strong>.{" "}
                </>
              )}
              {failure.why}
            </p>
            <p>
              <strong>What to do:</strong> {failure.next}{" "}
              {failure.link && (
                <Link className="underline" to={failure.link.to}>
                  {failure.link.label}
                </Link>
              )}
            </p>
            {failure.retry && <p className="hint">Retry starts from this stage. Finished stages are kept.</p>}
            {failure.code && (
              <details className="text-xs text-muted">
                <summary className="cursor-pointer">Technical details</summary>
                <p className="mt-1 break-words">
                  {failure.code}
                  {failure.message && `: ${failure.message}`}
                </p>
              </details>
            )}
          </div>
          {failure.retry && (
            <button className="btn-primary" disabled={retry.isPending} onClick={() => retry.mutate()}>
              Retry failed stage
            </button>
          )}
        </>
      )}

      {job.status === "APPROVED" && <p className="hint">Approved. Publish it below.</p>}

      {STAGES.some((s) => s.id === job.status.toLowerCase()) && (
        <p className="hint">This page updates live as each stage finishes.</p>
      )}

      {cancellable && (
        <div className="border-t border-line pt-4">
          <Confirm
            title="Cancel this video?"
            body="Work on it stops and its reserved budget is released. A cancelled video cannot be resumed."
            action="Cancel the video"
            onConfirm={() => cancel.mutate()}
          >
            <button className="btn-danger" disabled={cancel.isPending}>
              Cancel job
            </button>
          </Confirm>
        </div>
      )}

      {error && (
        <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
          {error.message}
        </p>
      )}
    </section>
  );
}

function Script({ job }: { job: JobDetail }) {
  const s = liveOutput(job.tasks, "script") as
    | { hook?: string; body?: { text: string }[]; example?: string; cta?: string; estimated_seconds?: number }
    | undefined;
  if (!s?.hook) return null;
  return (
    <section aria-labelledby="script-h" className="space-y-3">
      <h2 id="script-h" className="text-lg font-semibold">
        Script <span className="text-sm font-normal text-muted">· about {s.estimated_seconds?.toFixed(0)}s read aloud</span>
      </h2>
      <div className="space-y-3 border-l-2 border-line pl-4 text-[15px] leading-relaxed">
        <p className="font-semibold">{s.hook}</p>
        {s.body?.map((b, i) => (
          <p key={i}>{b.text}</p>
        ))}
        {s.example && <p className="text-muted">{s.example}</p>}
        {s.cta && <p className="font-medium">{s.cta}</p>}
      </div>
    </section>
  );
}

const SOURCE_LABELS: Record<string, string> = {
  "vidiq:keywords": "vidIQ, YouTube search demand",
  "vidiq:youtube": "vidIQ, YouTube Shorts",
  "vidiq:instagram": "vidIQ, Instagram Reels",
};

function Sources({ job }: { job: JobDetail }) {
  const sources = liveOutput(job.tasks, "research")?.sources as
    | { source_id: string; url: string; title: string; license: string; excerpt: string; synthetic?: boolean }[]
    | undefined;
  if (!sources?.length) return null;
  return (
    <section aria-labelledby="sources-h">
      <h2 id="sources-h" className="mb-2 text-lg font-semibold">
        Research sources
      </h2>
      <ul className="space-y-2 text-sm">
        {sources.map((s) => (
          <li key={s.source_id}>
            <a href={safeHref(s.url)} target="_blank" rel="noreferrer" className="font-medium underline">
              {s.title}
            </a>
            <span className="text-muted">
              {" "}
              · {s.synthetic ? "practice data" : (SOURCE_LABELS[s.license] ?? s.license)}
            </span>
            <p className="text-muted">{s.excerpt}</p>
          </li>
        ))}
      </ul>
    </section>
  );
}

function Costs({ job }: { job: JobDetail }) {
  return (
    <section aria-labelledby="costs-h">
      <h2 id="costs-h" className="mb-2 text-lg font-semibold">
        Costs
      </h2>
      <dl className="grid grid-cols-3 gap-3 text-sm">
        {[
          ["Budget", job.budget_minor],
          ["Still reserved", job.costs.reserved_minor],
          ["Spent", job.costs.actual_minor],
        ].map(([k, v]) => (
          <div key={k as string} className="panel p-3">
            <dt className="text-xs text-muted">{k}</dt>
            <dd className="mt-1 font-semibold">{inr(v as number)}</dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

function Activity({ events }: { events: JobEvent[] }) {
  return (
    <section aria-labelledby="activity-h">
      <h2 id="activity-h" className="mb-2 text-lg font-semibold">
        Activity
      </h2>
      {events.length === 0 ? (
        <p className="hint">Live updates appear here while this page is open.</p>
      ) : (
        <ol aria-label="Job events" className="max-h-64 space-y-1 overflow-auto text-sm">
          {events.map((e) => (
            <li key={e.id} className="flex gap-3">
              <span className="shrink-0 text-muted">{ist(e.created_at).split(", ").pop()}</span>
              <span>
                {e.event_type.replace(/[._]/g, " ")}
                {typeof e.payload?.stage === "string" ? ` · ${stageName(e.payload.stage)}` : ""}
              </span>
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}

function Assets({ job }: { job: JobDetail }) {
  return (
    <section aria-labelledby="assets-h">
      <h2 id="assets-h" className="mb-2 text-lg font-semibold">
        Scene assets ({job.assets.length})
      </h2>
      {job.assets.length === 0 ? (
        <p className="hint">Voice and visuals for each scene are listed here once made.</p>
      ) : (
        <div className="panel overflow-x-auto">
          <table className="w-full text-left text-sm">
            <thead className="text-xs text-muted">
              <tr>
                {["Scene", "Kind", "Duration", "Size", "Made by"].map((h) => (
                  <th key={h} scope="col" className="px-3 py-2 font-medium">
                    {h}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {job.assets.map((a) => (
                <tr key={a.id} className="border-t border-line">
                  <td className="px-3 py-2">{a.scene_id ?? "—"}</td>
                  <td className="px-3 py-2">{a.kind}</td>
                  <td className="px-3 py-2">{a.duration_seconds ? `${a.duration_seconds.toFixed(2)}s` : "—"}</td>
                  <td className="px-3 py-2">{(a.bytes / 1024).toFixed(1)} KB</td>
                  <td className="px-3 py-2">
                    {String(a.provenance.provider ?? "?")}
                    {a.provenance.synthetic ? " (practice)" : ""}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

export function JobDetailPage() {
  const { id = "" } = useParams();
  const qc = useQueryClient();
  const [allEvents, setEvents] = useState<JobEvent[]>([]);
  const events = allEvents.filter((e) => e.job_id === id);
  const q = useQuery({ queryKey: ["job", id], queryFn: () => endpoints.getJob(id), refetchInterval: 15000 });

  // Nothing more happens to these, so the page does not keep a stream open.
  const over = ["PUBLISHED", "CANCELLED"].includes(q.data?.status ?? "");
  useEffect(() => {
    if (over) return;
    return subscribeJobEvents(
      id,
      (e) => {
        setEvents((prev) => (prev.some((p) => p.id === e.id) ? prev : [...prev, e].slice(-100)));
        void qc.invalidateQueries({ queryKey: ["job", id] });
      },
      () => void qc.invalidateQueries({ queryKey: ["job", id] }),
    );
  }, [id, qc, over]);

  const onDone = () => {
    for (const key of [["job", id], ["jobs"], ["usage"], ["approvals"]]) void qc.invalidateQueries({ queryKey: key });
  };

  if (q.isPending) return <p className="hint">Loading job…</p>;
  if (q.isError)
    return (
      <p role="alert" className="text-danger">
        Could not load job: {q.error.message}.{" "}
        <Link to="/jobs" className="underline">
          Back to jobs
        </Link>
      </p>
    );
  const job = q.data;

  return (
    <article aria-labelledby="job-h" className="space-y-8">
      <header className="space-y-3">
        <nav aria-label="Breadcrumb" className="eyebrow flex min-w-0 items-center gap-1.5">
          <Link to="/jobs" className="hover:underline">
            Content Pipeline
          </Link>
          <span aria-hidden="true">/</span>
          <span className="truncate text-muted normal-case">{job.topic}</span>
        </nav>
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0">
            <h1 id="job-h" className="page-title text-balance">
              {job.topic}
            </h1>
            <p className="mt-1 max-w-3xl text-[15px] text-muted">
              Version {job.version} · {job.target_seconds}s target · {job.language} · created {ist(job.created_at)} IST
            </p>
          </div>
          <div aria-live="polite">
            <StatusBadge status={job.status} />
          </div>
        </div>
        <StageStrip states={statesFromTasks(job.tasks)} />
      </header>

      {/* On phones the decision comes first; on desktop it sits beside the video. */}
      <div className="grid gap-8 lg:grid-cols-[340px_minmax(0,1fr)]">
        <div className="lg:row-span-3">
          <Player job={job} />
        </div>
        <div className="-order-1 lg:order-none">
          <Decision job={job} onDone={onDone} />
        </div>
        {["APPROVED", "SCHEDULED", "PUBLISHED", "PUBLISH_UNKNOWN"].includes(job.status) && (
          <PublishPanel job={job} onDone={onDone} />
        )}
        {/* Retention estimate from QC (roadmap R2, owned by the swipe-file session): a warning, never a gate. */}
        {(() => {
          const r = liveOutput(job.tasks, "qc")?.retention as Retention | undefined;
          return r ? <RetentionCard retention={r} /> : null;
        })()}
        <Comments jobId={job.id} />
        <Script job={job} />
        <Sources job={job} />
        <Costs job={job} />
      </div>

      <div className="grid gap-8 lg:grid-cols-2">
        <Activity events={events} />
        <Assets job={job} />
      </div>

      <details className="panel p-4">
        <summary className="cursor-pointer text-sm font-medium">Raw stage outputs (for debugging)</summary>
        <pre className="mt-3 max-h-96 overflow-auto text-xs">
          {JSON.stringify(
            job.tasks.map((t) => ({ stage: t.stage, status: t.status, output: t.output, error: t.error })),
            null,
            2,
          )}
        </pre>
      </details>
    </article>
  );
}
