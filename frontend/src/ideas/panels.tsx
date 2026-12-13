import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { ist } from "../api/client";
import { radar, type Idea, type PatchIdeaRequest } from "../api/radar";
import { references } from "../api/references";
import { Synthetic } from "../components/RadarBits";
import { Sheet, SheetClose, SheetContent, SheetTrigger } from "../components/ui/sheet";
import { safeHref } from "../lib/utils";
import { HookTemplate } from "./HookTemplate";
import { lines, spoken, STARTER_HOOKS, VARIABLES } from "./variables";

/** Saves one part of an idea and leaves the rest of the page as it is. */
function usePatch(id: string, success?: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (b: PatchIdeaRequest) => radar.patchIdea(id, b),
    meta: { success },
    onSuccess: (idea) => {
      qc.setQueryData(["idea", id], idea);
      void qc.invalidateQueries({ queryKey: ["ideas"] });
      void qc.invalidateQueries({ queryKey: ["idea-history", id] });
    },
  });
}

/** `locked`: the idea is being written or is already a video. `busy`: that, or it has unsaved text a new version would replace. */
type Panel = { idea: Idea; locked: boolean; busy: boolean };

const Problem = ({ error }: { error: Error | null }) =>
  error && (
    <p role="alert" className="text-sm text-danger">
      {error.message}
    </p>
  );

export function RemixPanel({ idea, locked }: Panel) {
  const [plan, setPlan] = useState(idea.variables);
  const save = usePatch(idea.id, "Plan saved");
  const own = [plan.topic, plan.angle].some((c) => c?.mode === "change");
  return (
    <form
      aria-labelledby="rp-h"
      className="panel space-y-3 p-5"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate({ variables: plan });
      }}
    >
      <h3 id="rp-h" className="font-semibold">
        {idea.source_url ? "Remix plan" : "Plan"}
      </h3>
      {idea.source_url && (
        <p className="hint">
          Made from{" "}
          <a href={safeHref(idea.source_url)} target="_blank" rel="noreferrer" className="underline">
            this source
          </a>
          . Keep what works, change the rest.
        </p>
      )}
      <fieldset disabled={locked} className="space-y-2">
        {VARIABLES.map(([k, label, help]) => {
          const c = plan[k] ?? { mode: "change" as const, value: "" };
          return (
            <div key={k} className="flex flex-wrap items-center gap-2">
              <label htmlFor={`rp-${k}`} className="w-28 shrink-0 text-sm font-medium">
                {label}
              </label>
              <select
                className="field w-auto"
                aria-label={`Keep or change: ${label}`}
                value={c.mode}
                onChange={(e) => setPlan({ ...plan, [k]: { ...c, mode: e.target.value as typeof c.mode } })}
              >
                <option value="keep">Keep</option>
                <option value="change">Change to</option>
              </select>
              <input
                id={`rp-${k}`}
                className="field min-w-40 flex-1"
                maxLength={400}
                placeholder={help}
                value={c.value}
                onChange={(e) => setPlan({ ...plan, [k]: { ...c, value: e.target.value } })}
              />
            </div>
          );
        })}
      </fieldset>
      {idea.source_url && !own && <p className="text-sm text-wait">Change the topic or the angle, so the video is your own and not a copy.</p>}
      <Problem error={save.error} />
      <button type="submit" className="btn-secondary" disabled={locked || save.isPending}>
        Save plan
      </button>
    </form>
  );
}

const QUESTIONS = [
  ["interesting", "What do you wish the creator had said more about?"],
  ["questions", "What do you still want to know after watching?"],
  ["beginner", "What would a beginner still ask?"],
] as const;

export function ResearchPanel({ idea, locked, busy }: Panel) {
  const qc = useQueryClient();
  const [notes, setNotes] = useState(idea.research);
  const [points, setPoints] = useState((idea.research.points ?? []).join("\n"));
  const save = usePatch(idea.id, "Research saved");
  const angle = usePatch(idea.id, "Angle set");
  const h = useQuery({
    queryKey: ["idea-history", idea.id],
    queryFn: () => radar.ideaHistory(idea.id),
    refetchInterval: (q) => (q.state.data?.briefs.some((b) => b.status === "queued" || b.status === "running") ? 2000 : false),
  });
  const report = h.data?.briefs[0];
  const writing = report?.status === "queued" || report?.status === "running";
  const body = { research: { ...notes, points: lines(points) } };
  const ask = useMutation({
    // The questions are saved first, because the report answers what the server has.
    mutationFn: async () => {
      await save.mutateAsync(body);
      return radar.ideaBrief(idea.id);
    },
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["idea-history", idea.id] }),
  });
  return (
    <form
      aria-labelledby="re-h"
      className="panel space-y-3 p-5"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate(body);
      }}
    >
      <h3 id="re-h" className="font-semibold">
        Research
      </h3>
      <fieldset disabled={locked} className="space-y-3">
        {QUESTIONS.map(([k, label]) => (
          <div key={k}>
            <label htmlFor={`re-${k}`} className="label">
              {label}
            </label>
            <textarea id={`re-${k}`} className="field" maxLength={2000} value={notes[k] ?? ""} onChange={(e) => setNotes({ ...notes, [k]: e.target.value })} />
          </div>
        ))}
        <div>
          <label htmlFor="re-points" className="label">
            Key points, 3 to 5 facts or opinions, one per line
          </label>
          <textarea id="re-points" className="field min-h-28" value={points} onChange={(e) => setPoints(e.target.value)} />
          <p className="hint mt-1">The script makes these points and adds no other facts. Your own notes are enough; the report is optional.</p>
        </div>
      </fieldset>
      <Problem error={save.error ?? angle.error ?? ask.error} />
      <div className="flex flex-wrap gap-2">
        <button type="submit" className="btn-secondary" disabled={locked || save.isPending}>
          Save research
        </button>
        <button type="button" className="btn-secondary" disabled={locked || writing || ask.isPending} onClick={() => ask.mutate()}>
          {report ? "Write a new report" : "Write a research report"}
        </button>
      </div>
      {writing && <p className="hint">Writing the report from collected evidence…</p>}
      {report?.status === "failed" && <p className="text-sm text-danger">The last report failed. Try again.</p>}
      {report?.result && (
        <div className="space-y-2 border-t border-line pt-3 text-sm">
          <p>
            {report.result.summary} <Synthetic on={report.synthetic} />
          </p>
          <h4 className="label">Angles</h4>
          <ul className="space-y-1">
            {report.result.angles?.map((a) => (
              <li key={a.angle}>
                {a.angle} <span className="text-muted">({a.why_original})</span>{" "}
                <button type="button" className="hint underline" disabled={busy || angle.isPending} onClick={() => angle.mutate({ angle: a.angle })}>
                  Use this angle
                </button>
              </li>
            ))}
          </ul>
          <h4 className="label">Findings</h4>
          <ul className="space-y-1">
            {report.result.hypotheses?.map((x) => (
              <li key={x.hypothesis}>
                {x.hypothesis}{" "}
                <button type="button" className="hint underline" disabled={locked} onClick={() => setPoints((p) => [...lines(p), x.hypothesis].join("\n"))}>
                  Add to key points
                </button>
              </li>
            ))}
          </ul>
          {report.sources.length > 0 && (
            <p>
              Sources:{" "}
              {report.sources.map((s, i) => (
                <a key={i} href={safeHref(s.url)} target="_blank" rel="noreferrer" className="mr-2 underline">
                  {String(s.title ?? s.url ?? "Trend score")}
                </a>
              ))}
            </p>
          )}
        </div>
      )}
    </form>
  );
}

export function HookStylePanel({ idea, locked, busy }: Panel) {
  const qc = useQueryClient();
  const [template, setTemplate] = useState(idea.hook_template ?? "");
  const [style, setStyle] = useState(idea.style_ref_id ?? "");
  const vault = useQuery({ queryKey: ["references"], queryFn: references.list });
  const refs = vault.data?.items ?? [];
  const save = usePatch(idea.id, "Hook and style saved");
  const first = usePatch(idea.id, "Opening line set");
  const body = { hook_template: template, style_ref_id: style || null };
  const more = useMutation({
    mutationFn: async () => {
      await save.mutateAsync(body);
      return radar.editIdea(idea.id, { target: "hooks", instruction: "Write two new hooks for this idea." });
    },
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["idea", idea.id] }),
  });
  return (
    <form
      aria-labelledby="hs-h"
      className="panel space-y-3 p-5"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate(body);
      }}
    >
      <h3 id="hs-h" className="font-semibold">
        Hook and style
      </h3>
      <fieldset disabled={locked} className="space-y-3">
        <div>
          <label htmlFor="hs-pick" className="label">
            Start from a hook template
          </label>
          <select id="hs-pick" className="field" value="" onChange={(e) => setTemplate(e.target.value)}>
            <option value="">Pick one…</option>
            <optgroup label="Your swipe file">
              {refs
                .filter((r) => r.hook_template)
                .map((r) => (
                  <option key={r.id} value={r.hook_template!}>
                    {r.hook_template}
                  </option>
                ))}
            </optgroup>
            <optgroup label="Starter set">
              {STARTER_HOOKS.map((h) => (
                <option key={h}>{h}</option>
              ))}
            </optgroup>
          </select>
        </div>
        <div>
          <label htmlFor="hs-template" className="label">
            Hook template, with the changeable parts in [brackets]
          </label>
          <input id="hs-template" className="field" maxLength={300} value={template} onChange={(e) => setTemplate(e.target.value)} />
        </div>
        {template && <HookTemplate text={template} />}
        <div>
          <label htmlFor="hs-style" className="label">
            Write in the style of
          </label>
          <select id="hs-style" className="field" value={style} onChange={(e) => setStyle(e.target.value)}>
            <option value="">The creator's own voice</option>
            {/* Older than the newest 100 references: keep it selected instead of silently showing "own voice". */}
            {style && !refs.some((r) => r.id === style) && <option value={style}>The saved reference</option>}
            {refs.map((r) => (
              <option key={r.id} value={r.id}>
                {r.title}
              </option>
            ))}
          </select>
          <p className="hint mt-1">
            Only tone, rhythm and structure are followed, never the words. Save more in the{" "}
            <Link to="/swipe" className="underline">
              swipe file
            </Link>
            .
          </p>
        </div>
      </fieldset>
      {idea.hooks.length > 0 && (
        <div>
          <h4 className="label">Hooks to pick from</h4>
          <ol className="space-y-1 text-sm">
            {idea.hooks.map((h, i) => (
              <li key={`${i}${h}`}>
                {h}{" "}
                {i === 0 ? (
                  <span className="hint">opens the script</span>
                ) : (
                  <button
                    type="button"
                    className="hint underline"
                    aria-label={`Open with: ${h}`}
                    disabled={busy || first.isPending}
                    onClick={() => first.mutate({ hooks: [h, ...idea.hooks.filter((_, n) => n !== i)] })}
                  >
                    Open with this
                  </button>
                )}
              </li>
            ))}
          </ol>
        </div>
      )}
      <Problem error={save.error ?? first.error ?? more.error} />
      <div className="flex flex-wrap gap-2">
        <button type="submit" className="btn-secondary" disabled={locked || save.isPending}>
          Save hook and style
        </button>
        <button type="button" className="btn-secondary" disabled={busy || more.isPending} onClick={() => more.mutate()}>
          Write 2 more hooks
        </button>
      </div>
    </form>
  );
}

const QUICK = ["Make it shorter", "Add one concrete example", "Make the tone warmer", "Replace the fact with a different one"];

/** The server puts the rewrite back in place, so text outside the selection can not change. */
export function AiEdit({ idea, busy, selection }: Omit<Panel, "locked"> & { selection: string }) {
  const qc = useQueryClient();
  const [instruction, setInstruction] = useState("");
  const edit = useMutation({
    mutationFn: () => radar.editIdea(idea.id, { target: "script", instruction: instruction.trim(), selection }),
    onSuccess: () => {
      setInstruction("");
      void qc.invalidateQueries({ queryKey: ["idea", idea.id] });
    },
  });
  if (!idea.script) return null;
  return (
    <div className="space-y-2 rounded-md bg-well p-3">
      <label htmlFor="ae-text" className="label">
        Ask AI to change {selection ? "the selected text" : "the script"}
      </label>
      <div className="flex flex-wrap gap-2">
        {QUICK.map((q) => (
          <button key={q} type="button" className="press rounded-full bg-raise px-3 py-1 text-sm" onClick={() => setInstruction(q)}>
            {q}
          </button>
        ))}
      </div>
      <div className="flex flex-wrap gap-2">
        <input id="ae-text" className="field min-w-48 flex-1" maxLength={500} value={instruction} onChange={(e) => setInstruction(e.target.value)} />
        <button type="button" className="btn-secondary" disabled={busy || edit.isPending || !instruction.trim()} onClick={() => edit.mutate()}>
          {selection ? "Rewrite selection" : "Rewrite whole script"}
        </button>
      </div>
      <p className="hint">
        {selection ? `Selected: “${selection.length > 80 ? `${selection.slice(0, 80)}…` : selection}”` : "Select part of the saved script to change only that part."}
      </p>
      <Problem error={edit.error} />
    </div>
  );
}

export function Versions({ idea, busy }: Omit<Panel, "locked">) {
  // The version is in the key, so a finished rewrite brings the script it replaced.
  const h = useQuery({ queryKey: ["idea-history", idea.id, idea.version], queryFn: () => radar.ideaHistory(idea.id) });
  const restore = usePatch(idea.id, "Script restored");
  if (!h.data?.versions.length) return null;
  return (
    <section aria-labelledby="ve-h" className="panel space-y-2 p-5">
      <h3 id="ve-h" className="font-semibold">
        Earlier scripts
      </h3>
      <Problem error={restore.error} />
      {h.data.versions.map((v) => (
        <details key={v.version} className="text-sm">
          <summary className="cursor-pointer">
            Version {v.version}, replaced {ist(v.created_at)} IST
          </summary>
          <p className="my-2 whitespace-pre-wrap">{v.script}</p>
          <button
            type="button"
            className="btn-secondary"
            disabled={busy || restore.isPending}
            onClick={() => restore.mutate({ angle: v.angle, hooks: v.hooks, outline: v.outline, script: v.script })}
          >
            Restore version {v.version}
          </button>
        </details>
      ))}
    </section>
  );
}

/** Full-screen script that scrolls by itself. */
export function Teleprompter({ script }: { script: string }) {
  const [speed, setSpeed] = useState(40);
  const [size, setSize] = useState(48);
  const [on, setOn] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!on) return;
    // The position is kept here because the browser rounds scrollTop, which would stall slow speeds.
    let at = box.current?.scrollTop ?? 0;
    let last = performance.now();
    let frame = requestAnimationFrame(function step(now) {
      const el = box.current;
      if (!el) return;
      at += (speed * (now - last)) / 1000;
      last = now;
      el.scrollTop = at;
      if (at >= el.scrollHeight - el.clientHeight) setOn(false);
      else frame = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(frame);
  }, [on, speed]);
  return (
    <Sheet onOpenChange={() => setOn(false)}>
      <SheetTrigger className="btn-secondary">Teleprompter</SheetTrigger>
      <SheetContent title="Teleprompter" className="inset-0 bg-black text-white">
        <div className="flex flex-wrap items-center gap-4 p-3 text-sm">
          <button type="button" className="btn-primary" onClick={() => setOn(!on)}>
            {on ? "Pause" : "Start"}
          </button>
          <label className="flex items-center gap-2">
            Speed
            <input type="range" min={10} max={160} value={speed} onChange={(e) => setSpeed(Number(e.target.value))} />
          </label>
          <label className="flex items-center gap-2">
            Text size
            <input type="range" min={24} max={96} value={size} onChange={(e) => setSize(Number(e.target.value))} />
          </label>
          <span>{spoken(script)}</span>
          <SheetClose className="btn-secondary ml-auto">Close</SheetClose>
        </div>
        <div ref={box} tabIndex={0} role="region" aria-label="Script" className="flex-1 overflow-y-auto px-6" style={{ fontSize: size, lineHeight: 1.4 }}>
          <p className="mx-auto max-w-4xl py-[40vh] whitespace-pre-wrap">{script}</p>
        </div>
      </SheetContent>
    </Sheet>
  );
}
