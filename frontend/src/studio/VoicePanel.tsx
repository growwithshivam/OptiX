import { useMutation, useQueryClient } from "@tanstack/react-query";
import { AudioLines, Check, Trash2 } from "lucide-react";
import { useEffect } from "react";
import { inr } from "../api/client";
import { studio, type StudioAsset, type StudioOverview, type StudioRun } from "../api/studio";
import { Confirm } from "../components/ui/confirm";
import { notify } from "../lib/notify";
import { clock } from "./format";
import { Bar, useRemoveFile } from "./MediaPanel";
import { total } from "./model";
import { needsPlan, PlanCard } from "./PlanCard";
import type { Edit } from "./useEdit";

/** Type a script, get a voice-over (ADR 0029). `assets` holds only the voice-overs of this project. */
export function VoicePanel({ id, edit, assets, runs, o }: { id: string; edit: Edit; assets: StudioAsset[]; runs: StudioRun[]; o?: StudioOverview }) {
  const qc = useQueryClient();
  const { c, change } = edit;
  const remove = useRemoveFile(id, edit);
  const script = c.script ?? { text: "", voice: o?.voice?.voices[0].id ?? "", style: "natural" };
  const set = (v: Partial<typeof script>) => change((x) => ({ ...x, script: { ...script, ...x.script, ...v } }), "script");
  const create = useMutation({
    mutationFn: () => studio.speak(id, script),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["studio"] }),
    onError: notify.error,
  });
  const making = runs.some((r) => r.op === "speak" && (r.status === "queued" || r.status === "running"));
  // The real cost replaces the estimate when a voice is done.
  useEffect(() => void qc.invalidateQueries({ queryKey: ["studio", "overview"] }), [making, qc]);
  // A page can be newer than its server for a moment during a release.
  if (!o?.voice) return <p className="hint">Loading.</p>;
  const { provider, paise_per_minute, chars_per_minute, max_chars, voices, styles } = o.voice;
  const chars = [...script.text.trim()].length;
  const price = Math.ceil((chars * paise_per_minute) / chars_per_minute);
  const busy = create.isPending || making;
  const used = assets.find((a) => a.id === c.voice?.asset);
  const over = used?.duration_ms ? used.duration_ms - total(c.clips) : 0;

  return (
    <div className="space-y-4">
      {!provider ? (
        <p className="hint">New voice-overs are off on this server.</p>
      ) : needsPlan(o) ? (
        <PlanCard o={o} />
      ) : (
        <form
          className="space-y-3"
          onSubmit={(e) => {
            e.preventDefault();
            create.mutate();
          }}
        >
          <label className="block text-sm">
            Script
            <textarea className="field min-h-32" required maxLength={max_chars} value={script.text} onChange={(e) => set({ text: e.target.value })} />
          </label>
          <div className="grid grid-cols-2 gap-2">
            <label className="block text-sm">
              Voice
              <select className="field" value={script.voice} onChange={(e) => set({ voice: e.target.value })}>
                {voices.map((v) => (
                  <option key={v.id} value={v.id}>
                    {v.id}, {v.about.toLowerCase()}
                  </option>
                ))}
              </select>
            </label>
            <label className="block text-sm">
              Style
              <select className="field" value={script.style} onChange={(e) => set({ style: e.target.value })}>
                {styles.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
              </select>
            </label>
          </div>
          <p className="rounded-md bg-well p-3 text-sm">
            {provider === "gemini"
              ? "Your script is sent to Google to make the voice. Your videos are not."
              : "This is a free, robotic practice voice made on this server. Voice and style do not change it yet."}
          </p>
          <div className="flex flex-wrap items-center gap-3">
            <button className="btn-primary" disabled={busy || !chars}>
              <AudioLines aria-hidden="true" className="size-4" /> {busy ? "Creating" : "Create voice-over"}
            </button>
            {paise_per_minute > 0 && chars > 0 && <span className="text-sm text-muted">About {inr(price)}</span>}
          </div>
          {paise_per_minute > 0 && (
            <p className="hint">
              {inr(o.spent_minor)} spent this month{o.plan?.budget_minor ? ` of your ${inr(o.plan.budget_minor)} limit` : ", pay as you go"}.
            </p>
          )}
        </form>
      )}

      {used && (
        <div className="space-y-2 rounded-md bg-well p-3">
          <label className="block text-sm">
            Original sound: {c.voice!.keep ? `${c.voice!.keep}%` : "off"}
            <input
              type="range"
              min={0}
              max={100}
              step={5}
              value={c.voice!.keep}
              className="w-full accent-action"
              onChange={(e) => change((v) => (v.voice ? { ...v, voice: { ...v.voice, keep: Number(e.target.value) } } : v), "keep")}
            />
          </label>
          {over > 0 && (
            <p role="alert" className="text-sm text-wait">
              The voice-over is {Math.ceil(over / 1000)} seconds longer than your video, so its end is cut off.
            </p>
          )}
        </div>
      )}

      <ul aria-label="Voice-overs" className="space-y-2">
        {assets.toReversed().map((a) => {
          const run = runs.find((r) => r.asset_id === a.id && r.op === "speak");
          const on = a.id === c.voice?.asset;
          return (
            <li key={a.id} aria-label={a.filename} className={`space-y-2 rounded-md border p-3 ${on ? "border-action" : "border-line"}`}>
              <p className="flex justify-between gap-2 text-sm">
                <span className="truncate font-medium">{a.filename}</span>
                {a.duration_ms != null && <span className="text-muted tabular-nums">{clock(a.duration_ms)}</span>}
              </p>
              {a.status === "processing" && (
                <>
                  <p role="status" className="text-xs text-muted">
                    Creating the voice. You can keep editing.
                  </p>
                  <Bar label={`Creating ${a.filename}`} value={run?.progress ?? 0} />
                </>
              )}
              {a.status === "failed" && <p className="text-xs text-danger">{run?.error?.message ?? "This voice-over was not made."}</p>}
              {a.status === "ready" && a.url && <audio controls preload="none" src={a.url} aria-label={`Listen to ${a.filename}`} className="w-full" />}
              <div className="flex gap-1.5">
                {a.status === "ready" && (
                  <button type="button" className="btn-secondary btn-sm" aria-pressed={on} onClick={() => change((v) => ({ ...v, voice: on ? undefined : { asset: a.id, keep: v.voice?.keep ?? 0 } }))}>
                    {on && <Check aria-hidden="true" className="size-4" />} {on ? "In the video" : "Use in the video"}
                  </button>
                )}
                {a.status !== "processing" && (
                  <Confirm title="Remove this voice-over?" body="It leaves this project with its captions. This cannot be undone, and its cost is not refunded." action="Remove voice-over" onConfirm={() => remove.mutate(a)}>
                    <button type="button" className="btn-danger btn-icon" aria-label={`Remove ${a.filename}`} disabled={remove.isPending}>
                      <Trash2 aria-hidden="true" className="size-4" />
                    </button>
                  </Confirm>
                )}
              </div>
            </li>
          );
        })}
      </ul>
    </div>
  );
}
