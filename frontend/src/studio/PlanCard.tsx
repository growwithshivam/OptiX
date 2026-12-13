import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { inr } from "../api/client";
import { studio, type StudioOverview } from "../api/studio";
import { notify } from "../lib/notify";

/** Change `terms` in backend/services/core-api/src/studio_voice.rs whenever these words change, so everyone is asked again. */
const PRACTICE_TERMS = [
  "The voice is a robotic practice voice, made on this server. Your script, videos and recordings are not sent to another company.",
  "Practice voice-overs are free.",
  "Before a better, paid voice is switched on, you are asked again. Nothing is charged until you agree.",
];
const TERMS = [
  "When you create a voice-over, the script you type is sent to Google to make the audio. Your videos and recordings are not sent.",
  "Do not put private or confidential information in a script.",
  "Voice-overs are paid. You see the estimated price before you create one, and the real cost is added to your month.",
];

/** A creator chooses how they pay. Nothing is chosen for them, and no amount is suggested as a default. */
export function PlanCard({ o, onDone }: { o: StudioOverview; onDone?: () => void }) {
  const qc = useQueryClient();
  const [kind, setKind] = useState(o.plan?.kind);
  const [rupees, setRupees] = useState(o.plan?.budget_minor ? String(o.plan.budget_minor / 100) : "");
  const [adult, setAdult] = useState(false);
  const [agreed, setAgreed] = useState(false);
  const save = useMutation({
    meta: { success: "Plan saved" },
    mutationFn: () => studio.savePlan({ kind: kind!, budget_minor: kind === "budget" ? Math.round(Number(rupees) * 100) : null, terms: o.terms, adult }),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ["studio", "overview"] });
      onDone?.();
    },
    onError: notify.error,
  });
  const practice = o.voice.provider === "practice";
  const amount = Number(rupees);
  const whole = kind === "payg" || (kind === "budget" && amount >= 1 && amount <= 1_000_000);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (whole && adult && agreed) save.mutate();
  };
  return (
    <form aria-labelledby="plan-h" className="panel space-y-4 p-5" onSubmit={submit}>
      <div>
        <h2 id="plan-h" className="text-lg font-semibold">
          {o.plan && !o.plan.terms_current ? "The Creator Studios terms have changed" : "Choose how you pay for voice-overs"}
        </h2>
        {practice && <p className="text-sm font-medium">Voice-overs are free for now. Your choice counts once paid voices start.</p>}
        <p className="hint">Only you can set this, and you can change it at any time. Editing, captions and exports stay free.</p>
      </div>
      <fieldset className="grid gap-3 sm:grid-cols-2">
        <legend className="sr-only">Plan</legend>
        {(
          [
            ["budget", "Set my own budget", "Voice-overs stop when you reach your monthly limit."],
            ["payg", "Pay as you go", "No limit. You pay for what you use each month."],
          ] as const
        ).map(([value, title, about]) => (
          <label key={value} className={`flex cursor-pointer gap-3 rounded-md border p-4 ${kind === value ? "border-action bg-raise" : "border-line"}`}>
            <input type="radio" name="plan" className="mt-1 accent-action" checked={kind === value} onChange={() => setKind(value)} />
            <span>
              <span className="block font-semibold">{title}</span>
              <span className="hint block">{about}</span>
            </span>
          </label>
        ))}
      </fieldset>
      {kind === "budget" && (
        <label className="block max-w-60 text-sm">
          Monthly limit in ₹
          <input type="number" inputMode="decimal" min={1} max={1_000_000} step="0.01" required className="field" value={rupees} onChange={(e) => setRupees(e.target.value)} />
        </label>
      )}
      <div className="space-y-2 text-sm">
        <ul className="list-disc space-y-1 pl-5 text-muted">
          {(practice ? PRACTICE_TERMS : TERMS).map((t) => (
            <li key={t}>{t}</li>
          ))}
        </ul>
        <label className="flex items-start gap-2">
          <input type="checkbox" className="mt-1 accent-action" checked={agreed} onChange={(e) => setAgreed(e.target.checked)} />I agree to these Creator Studios terms
        </label>
        <label className="flex items-start gap-2">
          <input type="checkbox" className="mt-1 accent-action" checked={adult} onChange={(e) => setAdult(e.target.checked)} />I am 18 or older
        </label>
      </div>
      <div className="flex gap-2">
        <button className="btn-primary" disabled={!whole || !adult || !agreed || save.isPending}>
          Save my plan
        </button>
        {o.plan?.terms_current && onDone && (
          <button type="button" className="btn-secondary" onClick={onDone}>
            Keep my current plan
          </button>
        )}
      </div>
    </form>
  );
}

export const needsPlan = (o: StudioOverview) => !o.plan?.terms_current;

/** The plan in use and this month's spending. */
export function MyPlan({ o, onChange }: { o: StudioOverview; onChange: () => void }) {
  const limit = o.plan?.budget_minor;
  return (
    <section aria-labelledby="my-plan-h" className="panel space-y-3 p-5">
      <h2 id="my-plan-h" className="font-semibold">
        Your voice-over plan
      </h2>
      <p className="text-sm">{limit ? `Monthly limit: ${inr(limit)}` : "Pay as you go, no limit"}</p>
      <p className="flex justify-between text-sm">
        <span className="text-muted">Spent this month</span>
        <span className="font-semibold tabular-nums">{inr(o.spent_minor)}</span>
      </p>
      {limit && (
        <div
          role="meter"
          aria-label="Monthly limit used"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.min(100, Math.round((o.spent_minor / limit) * 100))}
          className="h-2 overflow-hidden rounded-full bg-well"
        >
          <div className="h-full rounded-full bg-action" style={{ width: `${Math.min(100, (o.spent_minor / limit) * 100)}%` }} />
        </div>
      )}
      <button type="button" className="btn-secondary btn-sm" onClick={onChange}>
        Change plan
      </button>
    </section>
  );
}
