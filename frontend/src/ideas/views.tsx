import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router-dom";
import { PLATFORM } from "../api/client";
import { radar, type Idea } from "../api/radar";
import { safeHref } from "../lib/utils";
import { patterns, VARIABLES } from "./variables";

/** Ideas one at a time, for the creator to say go, later or no. */
export function Pitch({ ideas }: { ideas: Idea[] }) {
  const qc = useQueryClient();
  const [note, setNote] = useState("");
  const open = ideas.filter((i) => i.status === "saved" || i.status === "scripted");
  const waiting = open.filter((i) => !i.pitch);
  const later = open.filter((i) => i.pitch === "later");
  const decide = useMutation({
    mutationFn: ({ id, pitch }: { id: string; pitch: "go" | "later" | "no_go" | null }) =>
      radar.patchIdea(id, { pitch, ...(note.trim() ? { pitch_note: note.trim() } : {}), ...(pitch === "no_go" ? { status: "archived" } : {}) }),
    onSuccess: (idea) => {
      setNote("");
      qc.setQueryData(["idea", idea.id], idea);
      return qc.invalidateQueries({ queryKey: ["ideas"] });
    },
  });
  const i = waiting[0];
  return (
    <div className="max-w-3xl space-y-4">
      {decide.isError && (
        <p role="alert" className="text-danger">
          {decide.error.message}
        </p>
      )}
      {!i ? (
        <p className="hint">No idea is waiting for a decision.</p>
      ) : (
        <article aria-labelledby="pi-h" className="panel space-y-3 p-5">
          <p className="hint">
            {waiting.length} {waiting.length === 1 ? "idea" : "ideas"} to decide · {PLATFORM[i.platform] ?? i.platform}
          </p>
          <h2 id="pi-h" className="text-xl font-semibold">
            <Link to={`/ideas/${i.id}`} className="hover:underline">
              {i.title}
            </Link>
          </h2>
          {i.angle && <p>{i.angle}</p>}
          {i.hooks[0] && <p className="font-medium">“{i.hooks[0]}”</p>}
          {safeHref(i.source_url) && (
            <a href={safeHref(i.source_url)} target="_blank" rel="noreferrer" className="text-sm underline">
              Open the source
            </a>
          )}
          <dl className="grid gap-x-6 gap-y-1 text-sm sm:grid-cols-2">
            {VARIABLES.filter(([k]) => i.variables[k]?.value).map(([k, label]) => (
              <div key={k}>
                <dt className="text-muted">
                  {label} ({i.variables[k]!.mode})
                </dt>
                <dd>{i.variables[k]!.value}</dd>
              </div>
            ))}
          </dl>
          <div>
            <label htmlFor="pi-note" className="label">
              Note (optional)
            </label>
            <input id="pi-note" className="field" maxLength={1000} value={note} onChange={(e) => setNote(e.target.value)} />
          </div>
          <div className="flex flex-wrap gap-2">
            <button className="btn-primary" disabled={decide.isPending} onClick={() => decide.mutate({ id: i.id, pitch: "go" })}>
              Go
            </button>
            <button className="btn-secondary" disabled={decide.isPending} onClick={() => decide.mutate({ id: i.id, pitch: "later" })}>
              Later
            </button>
            <button className="btn-secondary" disabled={decide.isPending} onClick={() => decide.mutate({ id: i.id, pitch: "no_go" })}>
              No-go
            </button>
          </div>
          <p className="hint">No-go archives the idea.</p>
        </article>
      )}
      {later.length > 0 && (
        <section aria-labelledby="la-h" className="panel space-y-2 p-5">
          <h2 id="la-h" className="font-semibold">
            Later
          </h2>
          <ul className="divide-y divide-line">
            {later.map((x) => (
              <li key={x.id} className="flex flex-wrap items-center justify-between gap-3 py-2 text-sm">
                <span>
                  <Link to={`/ideas/${x.id}`} className="font-medium hover:underline">
                    {x.title}
                  </Link>
                  {x.pitch_note && <span className="hint block">{x.pitch_note}</span>}
                </span>
                <button className="btn-secondary" aria-label={`Pitch ${x.title} again`} disabled={decide.isPending} onClick={() => decide.mutate({ id: x.id, pitch: null })}>
                  Pitch again
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

/** Which choices keep coming back across the saved ideas. */
export function Patterns({ ideas }: { ideas: Idea[] }) {
  const plans = ideas.map((i) => i.variables);
  const groups = VARIABLES.map(([k, label]) => [label, patterns(plans, k)] as const).filter(([, rows]) => rows.length);
  if (!groups.length) return <p className="hint">No plans yet. Open an idea and fill in its plan, or save a video from the outlier feed.</p>;
  return (
    <div className="grid items-start gap-4 md:grid-cols-2 xl:grid-cols-3">
      {groups.map(([label, rows]) => (
        <section key={label} aria-label={label} className="panel space-y-2 p-5">
          <h2 className="font-semibold">{label}</h2>
          <ol className="space-y-1 text-sm">
            {rows.slice(0, 8).map(([value, n]) => (
              <li key={value} className="flex justify-between gap-3">
                <span className="min-w-0 break-words">{value}</span>
                <span className="shrink-0 tabular-nums text-muted">
                  {n} {n === 1 ? "idea" : "ideas"}
                </span>
              </li>
            ))}
          </ol>
        </section>
      ))}
    </div>
  );
}
