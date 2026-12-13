import { STAGES, type Task } from "../api/client";

export type StageState = "done" | "in progress" | "failed" | "not started";

/** Stage states from the job's tasks (detail page). Superseded tasks are history, not state. */
export function statesFromTasks(tasks: Task[]): StageState[] {
  return STAGES.map(({ id }) => {
    const live = tasks.filter((t) => t.stage === id && t.status !== "superseded");
    const t = live[live.length - 1];
    if (!t) return "not started";
    if (t.status === "succeeded") return "done";
    if (t.status === "failed") return "failed";
    if (t.status === "running" || t.status === "queued") return "in progress";
    return "not started";
  });
}

/** Stage states from the job status alone (list rows carry no tasks). */
export function statesFromStatus(status: string, failedStage?: string): StageState[] {
  const current = STAGES.findIndex((s) => s.id === status.toLowerCase());
  const failed = STAGES.findIndex((s) => s.id === failedStage);
  return STAGES.map((_, i) => {
    if (status === "FAILED") return failed < 0 ? "not started" : i < failed ? "done" : i === failed ? "failed" : "not started";
    if (current >= 0) return i < current ? "done" : i === current ? "in progress" : "not started";
    if (["DRAFT", "CANCELLED"].includes(status)) return "not started";
    return "done"; // review, approved, scheduled, published, changes requested
  });
}

const FILL: Record<StageState, string> = {
  done: "bg-ink",
  "in progress": "bg-action bg-[repeating-linear-gradient(135deg,transparent_0_6px,rgb(255_255_255/0.28)_6px_12px)]",
  failed: "bg-danger",
  "not started": "bg-line",
};

/** The pipeline as six joined segments. `compact` hides the stage names (list rows). */
export function StageStrip({ states, compact = false }: { states: StageState[]; compact?: boolean }) {
  const done = states.filter((st) => st === "done").length;
  const at = states.findIndex((st) => st === "failed" || st === "in progress");
  const strip = (
    <ol aria-label="Pipeline stages" className={`grid grid-cols-6 ${compact ? "gap-0.5" : "gap-1"}`}>
      {STAGES.map((s, i) => (
        <li key={s.id} aria-label={`${s.name}: ${states[i]}`} className="min-w-0">
          <span
            aria-hidden="true"
            className={`block ${compact ? "h-1.5" : "h-2.5"} ${i === 0 ? "rounded-l-full" : ""} ${
              i === STAGES.length - 1 ? "rounded-r-full" : ""
            } ${FILL[states[i]]}`}
          />
          {!compact && (
            <span aria-hidden="true" className="mt-2 hidden truncate text-xs text-muted sm:block">
              {s.name}
            </span>
          )}
        </li>
      ))}
    </ol>
  );
  if (compact) return strip;
  return (
    <div>
      {strip}
      {/* Phones have no room for six names, so they get the one that matters. */}
      <p aria-hidden="true" className="mt-2 text-xs text-muted sm:hidden">
        {at >= 0 ? `${STAGES[at].name}: ${states[at]}` : `${done} of ${STAGES.length} stages done`}
      </p>
    </div>
  );
}
