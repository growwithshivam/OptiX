import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Play } from "lucide-react";
import { Link } from "react-router-dom";
import { GATES } from "../api/campaigns";
import { endpoints, ist, type ApprovalRequest } from "../api/client";

const ACTION_TEXT: Record<string, string> = { "run.dispatch": "Start a supervised run", ...GATES };

function ActionRequest({ r }: { r: ApprovalRequest }) {
  const qc = useQueryClient();
  const decide = useMutation({
    mutationFn: (d: "approved" | "rejected") => endpoints.resolveRequest(r.id, d, r.action_digest),
    onSuccess: () => {
      for (const key of [["approval-requests"], ["runs"], ["run", r.subject_id]]) void qc.invalidateQueries({ queryKey: key });
    },
  });
  const campaign = r.action !== "run.dispatch";
  const label = `${ACTION_TEXT[r.action] ?? r.action}: ${r.summary}`;
  return (
    <li aria-label={label} className="flex flex-wrap items-center justify-between gap-3 p-4">
      <div className="min-w-0">
        <p className="font-semibold">{label}</p>
        <p className="hint">
          Expires {ist(r.expires_at)} IST · approves this exact {campaign ? "version" : "plan"} only
          {!campaign && (
            <>
              {" · "}
              <Link to={r.link} className="underline underline-offset-4">
                View the plan
              </Link>
            </>
          )}
        </p>
        {decide.isError && (
          <p role="alert" className="mt-2 text-sm text-danger">
            {decide.error.message}
          </p>
        )}
      </div>
      {campaign ? (
        <Link to={r.link} className="btn-primary" aria-label={`Read and decide: ${r.summary}`}>
          Read and decide
        </Link>
      ) : (
        <span className="flex gap-2">
          <button className="btn-primary" disabled={decide.isPending} onClick={() => decide.mutate("approved")}>
            Approve
          </button>
          <button className="btn-secondary" disabled={decide.isPending} onClick={() => decide.mutate("rejected")}>
            Reject
          </button>
        </span>
      )}
    </li>
  );
}

function ActionRequests() {
  const q = useQuery({ queryKey: ["approval-requests"], queryFn: endpoints.approvalRequests, refetchInterval: 10000 });
  if (!q.data || q.data.items.length === 0) return null;
  return (
    <section aria-labelledby="actions-h" className="space-y-3">
      <h2 id="actions-h" className="text-lg font-semibold">
        Actions waiting for approval
      </h2>
      <ul className="panel divide-y divide-line">
        {q.data.items.map((r) => (
          <ActionRequest key={r.id} r={r} />
        ))}
      </ul>
    </section>
  );
}

export function ApprovalsPage() {
  const q = useQuery({ queryKey: ["approvals"], queryFn: endpoints.approvals, refetchInterval: 10000 });
  const creators = useQuery({ queryKey: ["creators"], queryFn: endpoints.creators });
  const name = (id: string) => creators.data?.items.find((c) => c.id === id)?.name;
  const items = q.data?.items ?? [];
  return (
    <section aria-labelledby="approvals-h" className="space-y-6">
      <header>
        <p className="eyebrow">Workspace</p>
        <h1 id="approvals-h" className="page-title">
          Approvals
        </h1>
        <p className="mt-1 text-[15px] text-muted">Videos the agents finished. Nothing is posted until you approve the exact version.</p>
      </header>
      <ActionRequests />
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 className="text-lg font-bold">Videos waiting for review</h2>
        {q.data && (
          <span className="rounded-full bg-raise px-3 py-1 text-sm font-semibold text-action">
            Waiting ({items.length})
          </span>
        )}
      </div>
      {q.isPending && <p className="hint">Loading the review queue…</p>}
      {q.isError && (
        <p role="alert" className="text-danger">
          Could not load the review queue: {q.error.message}
        </p>
      )}
      {q.data && items.length === 0 && (
        <div className="panel p-6">
          <p className="font-medium">Nothing is waiting for review.</p>
          <p className="hint mt-1">Finished videos appear here after their quality check passes.</p>
        </div>
      )}
      {items.length > 0 && (
        <ul aria-label="Waiting for review" className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
          {items.map((j) => (
            <li key={j.id} className="panel flex gap-4 p-4">
              <span aria-hidden="true" className="relative grid aspect-[9/16] w-16 shrink-0 place-items-center rounded-lg bg-gradient-to-b from-raise to-highlight/30 text-action">
                <Play className="size-5" />
                <span className="absolute right-1 bottom-1 rounded bg-ink/80 px-1 text-[10px] font-semibold text-paper">{Math.floor(j.target_seconds / 60)}:{String(j.target_seconds % 60).padStart(2, "0")}</span>
              </span>
              <div className="flex min-w-0 flex-1 flex-col gap-2">
                <div className="min-w-0">
                  <p className="font-semibold text-balance">{j.topic}</p>
                  <p className="hint">{[name(j.brand_id), j.platforms.join(", ")].filter(Boolean).join(" · ")}</p>
                </div>
                <dl className="grid grid-cols-3 gap-2 text-[13px]">
                  <div>
                    <dt className="text-muted">Version</dt>
                    <dd className="font-semibold">v{j.version}</dd>
                  </div>
                  <div className="col-span-2 min-w-0" title="Your approval counts for exactly this version">
                    <dt className="text-muted">Fingerprint</dt>
                    <dd className="truncate font-mono text-xs">{j.artifact_hash ? j.artifact_hash.slice(0, 12) : "—"}</dd>
                  </div>
                </dl>
                <div className="mt-auto flex flex-wrap items-center justify-between gap-2">
                  <span className="inline-flex items-center gap-1.5 rounded-full bg-ok-bg px-2.5 py-0.5 text-xs font-semibold text-ok">
                    <span aria-hidden="true" className="size-1.5 rounded-full bg-current" />
                    QC passed
                  </span>
                  <span className="hint">Ready {ist(j.updated_at)} IST</span>
                </div>
                <Link to={`/jobs/${j.id}`} className="btn-primary w-full" aria-label={`Review ${j.topic}`}>
                  Review v{j.version}
                </Link>
              </div>
            </li>
          ))}
        </ul>
      )}
      {items.length > 0 && <p className="hint">Approval is tied to the exact version. Any edit asks again.</p>}
    </section>
  );
}
