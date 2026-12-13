import { statusText } from "../api/client";

type Tone = "wait" | "ok" | "danger" | "neutral" | "busy";

function tone(status: string): Tone {
  if (status === "AWAITING_APPROVAL" || status === "REVISION_REQUIRED" || status === "PUBLISH_UNKNOWN") return "wait";
  if (status === "APPROVED" || status === "PUBLISHED" || status === "SCHEDULED") return "ok";
  if (status === "FAILED") return "danger";
  if (status === "CANCELLED" || status === "DRAFT") return "neutral";
  return "busy";
}

const TONES: Record<Tone, string> = {
  wait: "bg-wait-bg text-wait",
  ok: "bg-ok-bg text-ok",
  danger: "bg-danger-bg text-danger",
  neutral: "bg-paper text-muted border border-line",
  busy: "bg-surface text-ink border border-line",
};

export function StatusBadge({ status }: { status: string }) {
  return (
    <span className={`inline-flex items-center gap-1.5 whitespace-nowrap rounded-full px-2.5 py-0.5 text-xs font-semibold ${TONES[tone(status)]}`}>
      <span aria-hidden="true" className="size-1.5 rounded-full bg-current" />
      {statusText(status)}
    </span>
  );
}
