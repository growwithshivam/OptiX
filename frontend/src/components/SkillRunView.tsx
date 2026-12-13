import { useState } from "react";
import { ist, type SkillRun } from "../api/client";

/** What a text skill agent returns (worker-sdk `SkillOutput` plus the humanizer report). */
type TextOutput = {
  title?: string;
  summary?: string;
  mock?: boolean;
  sections?: { heading: string; body: string }[];
  deliverables?: { label: string; text: string }[];
  next_steps?: string[];
  humanizer?: Record<string, number>;
};

const STATUS: Record<string, [string, string]> = {
  queued: ["Waiting to start", "bg-surface text-ink border border-line"],
  running: ["Working", "bg-surface text-ink border border-line"],
  succeeded: ["Done", "bg-ok-bg text-ok"],
  failed: ["Failed", "bg-danger-bg text-danger"],
};

export function RunStatus({ status }: { status: string }) {
  const [text, tone] = STATUS[status] ?? [status, STATUS.queued[1]];
  return <span className={`inline-flex whitespace-nowrap rounded-full px-2.5 py-0.5 text-xs font-semibold ${tone}`}>{text}</span>;
}

export const isOpen = (r: SkillRun) => r.status === "queued" || r.status === "running";

export function CopyButton({ label, text, children = "Copy" }: { label: string; text: string; children?: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      className="btn-secondary"
      aria-label={`Copy ${label}`}
      onClick={() => void navigator.clipboard?.writeText(text).then(() => setCopied(true))}
    >
      {copied ? "Copied" : children}
    </button>
  );
}

/** One run of a text skill agent: the request, then what it made. */
export function SkillRunView({ run }: { run: SkillRun }) {
  const out = (run.output ?? {}) as TextOutput;
  const fixes = Object.values(out.humanizer ?? {}).reduce((a, b) => a + b, 0);
  const id = `run-${run.id}`;
  return (
    <article aria-labelledby={id} className="panel space-y-4 p-5">
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h3 id={id} className="font-semibold">
            {run.input.request}
          </h3>
          <p className="hint">{ist(run.created_at)} IST</p>
        </div>
        <RunStatus status={run.status} />
      </header>
      {run.status === "failed" && (
        <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
          {run.error?.message ?? "The run failed."}
        </p>
      )}
      {isOpen(run) && <p className="hint">The agent is working. This updates on its own.</p>}
      {run.status === "succeeded" && (
        <>
          {out.mock && (
            <p className="rounded-md bg-wait-bg p-3 text-sm text-wait">
              Mock output. No AI provider is connected, so this shows the flow, not the agent's real writing.
            </p>
          )}
          {out.title && <p className="text-lg font-semibold">{out.title}</p>}
          {out.summary && <p className="max-w-prose text-sm">{out.summary}</p>}
          {out.deliverables?.map((d, i) => (
            <div key={i} className="rounded-md border border-line p-4">
              <div className="flex items-center justify-between gap-3">
                <p className="label">{d.label}</p>
                <CopyButton label={d.label} text={d.text} />
              </div>
              <p className="mt-2 max-w-prose whitespace-pre-wrap text-sm">{d.text}</p>
            </div>
          ))}
          {fixes > 0 && (
            <p className="hint">
              Humanizer made {fixes} {fixes === 1 ? "fix" : "fixes"} to the text above (machine punctuation and stock AI words).
            </p>
          )}
          {out.sections && out.sections.length > 0 && (
            <details>
              <summary className="cursor-pointer text-sm font-medium">How the agent got there</summary>
              <div className="mt-3 space-y-3">
                {out.sections.map((s, i) => (
                  <div key={i}>
                    <p className="label">{s.heading}</p>
                    <p className="max-w-prose whitespace-pre-wrap text-sm">{s.body}</p>
                  </div>
                ))}
              </div>
            </details>
          )}
          {out.next_steps && out.next_steps.length > 0 && (
            <div>
              <p className="label">Next</p>
              <ul className="mt-1 list-disc space-y-1 pl-5 text-sm">
                {out.next_steps.map((s, i) => (
                  <li key={i}>{s}</li>
                ))}
              </ul>
            </div>
          )}
        </>
      )}
    </article>
  );
}
