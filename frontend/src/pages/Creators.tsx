import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { zodResolver } from "@hookform/resolvers/zod";
import { useState } from "react";
import { useForm } from "react-hook-form";
import { CircleCheck, Clapperboard, Plus, Search as SearchIcon, Send, Users } from "lucide-react";
import { useNavigate } from "react-router-dom";
import { endpoints, inr, type Creator, type CreatorInput } from "../api/client";
import { Confirm } from "../components/ui/confirm";
import { Kpi } from "../components/ui/kpi";
import { setCreator, useCreatorId } from "../creator";
import { newCreator, type NewCreator, type NewCreatorForm } from "../schemas/creator";

const TYPES: [string, string][] = [
  ["individual", "Individual"],
  ["brand", "Brand"],
  ["company", "Company"],
  ["show", "Show"],
  ["podcast", "Podcast"],
  ["channel", "Channel"],
  ["client", "Client"],
];
const STATUS: Record<string, [string, string]> = {
  active: ["Active", "bg-ok-bg text-ok"],
  paused: ["Paused", "bg-wait-bg text-wait"],
  archived: ["Archived", "border border-line text-muted"],
};

const initials = (name: string) =>
  name
    .split(/\s+/)
    .map((w) => w[0])
    .join("")
    .slice(0, 2)
    .toUpperCase();

function CreatorCard({ c, isOwner }: { c: Creator; isOwner: boolean }) {
  const qc = useQueryClient();
  const nav = useNavigate();
  const working = useCreatorId() === c.id;
  const set = useMutation({
    meta: { success: `${c.name} updated` },
    mutationFn: (status: CreatorInput["status"]) => endpoints.updateCreator(c.id, { status }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["creators"] }),
  });
  const [editing, setEditing] = useState(false);
  const [label, tone] = STATUS[c.status] ?? [c.status, ""];
  const id = `creator-${c.id}`;
  return (
    <article aria-labelledby={id} className={`panel flex flex-col gap-4 p-5 ${working ? "live-edge" : ""} ${c.status === "archived" ? "opacity-75" : ""}`}>
      <header className="flex items-start gap-3">
        <span aria-hidden="true" className="grid size-11 shrink-0 place-items-center rounded-full bg-action text-sm font-bold text-on-action">
          {initials(c.name)}
        </span>
        <div className="min-w-0 flex-1">
          <h2 id={id} className="text-lg leading-tight font-bold break-words">
            {c.name}
          </h2>
          <p className="hint truncate">{[c.handle && `@${c.handle}`, c.niche].filter(Boolean).join(" · ")}</p>
        </div>
        <span className={`inline-flex shrink-0 items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-semibold ${tone}`}>
          <span aria-hidden="true" className="size-1.5 rounded-full bg-current" />
          {label}
        </span>
      </header>
      <span className="w-fit rounded-md bg-raise px-2 py-0.5 text-xs font-semibold text-action">
        {TYPES.find(([v]) => v === c.creator_type)?.[1] ?? c.creator_type}
      </span>
      <dl className="grid grid-cols-3 gap-2 border-t border-line pt-3">
        {(
          [
            ["In production", c.in_production],
            ["For review", c.awaiting_approval],
            ["Published", c.published],
          ] as const
        ).map(([k, v]) => (
          <div key={k}>
            <dt className="text-[13px] text-muted">{k}</dt>
            <dd className="font-display text-lg font-bold tabular-nums">{v}</dd>
          </div>
        ))}
      </dl>
      <p className="hint">
        {c.monthly_budget_minor == null
          ? "No budget of its own; the workspace budget applies."
          : `${inr(c.committed_minor)} of ${inr(c.monthly_budget_minor)} used this month`}
      </p>
      {c.voice && <p className="hint">Voice: {c.voice}</p>}
      {isOwner && editing && <EditProfile c={c} done={() => setEditing(false)} />}
      {isOwner && editing && <EditBudget c={c} />}
      {set.isError && (
        <p role="alert" className="text-sm text-danger">
          {set.error.message}
        </p>
      )}
      <div className="mt-auto flex flex-wrap gap-2">
        {c.status === "active" && (
          <button
            className={working ? "btn-secondary" : "btn-primary"}
            onClick={() => {
              setCreator(c.id);
              nav("/jobs");
            }}
          >
            {working ? "Working as this creator" : `Work as ${c.name}`}
          </button>
        )}
        {isOwner && c.status === "active" && (
          <button className="btn-secondary" aria-label={`Pause ${c.name}`} disabled={set.isPending} onClick={() => set.mutate("paused")}>
            Pause
          </button>
        )}
        {isOwner && c.status !== "active" && (
          <button className="btn-primary" aria-label={`Restore ${c.name}`} disabled={set.isPending} onClick={() => set.mutate("active")}>
            Restore
          </button>
        )}
        {isOwner && (
          <button className="btn-secondary" aria-label={`Edit ${c.name}`} aria-expanded={editing} onClick={() => setEditing(!editing)}>
            {editing ? "Close" : "Edit"}
          </button>
        )}
        {isOwner && c.status !== "archived" && (
          <Confirm
            title={`Archive ${c.name}?`}
            body="It takes no new videos and leaves the creator list. Nothing is deleted, and you can restore it later."
            action="Archive"
            onConfirm={() => set.mutate("archived")}
          >
          <button className="btn-secondary" aria-label={`Archive ${c.name}`} disabled={set.isPending}>
            Archive
          </button>
          </Confirm>
        )}
      </div>
    </article>
  );
}

/** A creator's own monthly cap, in rupees. Empty means no cap of its own. New videos past the cap are refused. */
function EditBudget({ c }: { c: Creator }) {
  const qc = useQueryClient();
  const [rupees, setRupees] = useState(c.monthly_budget_minor == null ? "" : String(c.monthly_budget_minor / 100));
  const save = useMutation({
    mutationFn: () => endpoints.setCreatorBudget(c.id, rupees.trim() === "" ? null : Math.round(Number(rupees) * 100)),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["creators"] }),
  });
  return (
    <form
      aria-label={`Budget for ${c.name}`}
      className="flex flex-wrap items-end gap-3 border-t border-line pt-4"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate();
      }}
    >
      <div>
        <label htmlFor={`budget-${c.id}`} className="label">
          Monthly budget (₹)
        </label>
        <input id={`budget-${c.id}`} className="field w-40" type="number" min={0} step="1" placeholder="No cap" value={rupees} onChange={(e) => setRupees(e.target.value)} />
      </div>
      <button type="submit" className="btn-secondary btn-sm" disabled={save.isPending}>
        Save budget
      </button>
      {save.isSuccess && <p className="hint">Saved.</p>}
      {save.isError && (
        <p role="alert" className="text-sm text-danger">
          {save.error.message}
        </p>
      )}
    </form>
  );
}

/** Change what agents read about a creator. Videos already made keep the profile they started with. */
function EditProfile({ c, done }: { c: Creator; done: () => void }) {
  const qc = useQueryClient();
  const [f, setF] = useState({ niche: c.niche, audience: c.audience, voice: c.voice, style: c.style });
  const save = useMutation({
    meta: { success: "Profile saved" },
    mutationFn: () => endpoints.updateCreator(c.id, f),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["creators"] });
      done();
    },
  });
  const field = (k: keyof typeof f, label: string) => (
    <div>
      <label htmlFor={`ed-${c.id}-${k}`} className="label">
        {label}
      </label>
      <input id={`ed-${c.id}-${k}`} className="field" value={f[k]} onChange={(e) => setF({ ...f, [k]: e.target.value })} />
    </div>
  );
  return (
    <form
      aria-label={`Edit ${c.name}`}
      className="space-y-3 border-t border-line pt-4"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate();
      }}
    >
      {field("niche", "Niche")}
      {field("audience", "Audience")}
      {field("voice", "Voice")}
      {field("style", "Style")}
      {save.isError && (
        <p role="alert" className="text-sm text-danger">
          {save.error.message}
        </p>
      )}
      <button type="submit" className="btn-primary btn-sm" disabled={save.isPending}>
        Save profile
      </button>
    </form>
  );
}

function AddCreator() {
  const qc = useQueryClient();
  const form = useForm<NewCreatorForm, unknown, NewCreator>({
    resolver: zodResolver(newCreator),
    mode: "onChange",
    defaultValues: { name: "", handle: "", creator_type: "individual", niche: "", audience: "", voice: "", style: "" },
  });
  const { register, formState } = form;
  const add = useMutation({
    meta: { success: "Creator added" },
    mutationFn: ({ handle, ...rest }: NewCreator) =>
      endpoints.createCreator({ ...rest, creator_type: rest.creator_type as CreatorInput["creator_type"], ...(handle ? { handle } : {}) }),
    onSuccess: () => {
      form.reset();
      void qc.invalidateQueries({ queryKey: ["creators"] });
      void qc.invalidateQueries({ queryKey: ["me"] });
    },
  });
  const submit = form.handleSubmit((v) => add.mutate(v));
  type Text = "name" | "handle" | "niche" | "audience" | "voice" | "style";
  const field = (k: Text, label: string, hint?: string) => {
    const error = formState.errors[k]?.message;
    return (
      <div>
        <label htmlFor={`cr-${k}`} className="label">
          {label}
        </label>
        <input id={`cr-${k}`} className="field" aria-invalid={!!error} aria-describedby={error || hint ? `cr-${k}-help` : undefined} {...register(k)} />
        {error ? (
          <p id={`cr-${k}-help`} className="mt-1 text-sm text-danger">
            {error}
          </p>
        ) : (
          hint && (
            <p id={`cr-${k}-help`} className="hint mt-1">
              {hint}
            </p>
          )
        )}
      </div>
    );
  };
  return (
    <form onSubmit={submit} aria-label="Add a creator" className="panel space-y-4 p-5">
      <h2 className="section-label">Add a creator</h2>
      <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
        {field("name", "Name")}
        {field("handle", "Handle (optional)")}
        <div>
          <label htmlFor="cr-type" className="label">
            Type
          </label>
          <select id="cr-type" className="field" {...register("creator_type")}>
            {TYPES.map(([v, l]) => (
              <option key={v} value={v}>
                {l}
              </option>
            ))}
          </select>
        </div>
        {field("niche", "Niche")}
        {field("audience", "Audience", "Who they talk to.")}
        {field("voice", "Voice", "How they sound. Agents write in this voice.")}
        {field("style", "Style", "How their videos look.")}
      </div>
      {add.isError && (
        <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
          {add.error.message}
        </p>
      )}
      <button type="submit" className="btn-primary" disabled={!formState.isValid || add.isPending}>
        Add creator
      </button>
    </form>
  );
}

export function CreatorsPage() {
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const q = useQuery({ queryKey: ["creators"], queryFn: endpoints.creators });
  const isOwner = me.data?.role === "owner";
  const [filter, setFilter] = useState("live");
  const [term, setTerm] = useState("");
  const items = q.data?.items ?? [];
  const t = term.trim().toLowerCase();
  const found = items.filter((c) => !t || `${c.name} ${c.handle ?? ""} ${c.niche ?? ""}`.toLowerCase().includes(t));
  const FILTERS: [string, string, (c: Creator) => boolean][] = [
    ["live", "Not archived", (c) => c.status !== "archived"],
    ["active", "Active", (c) => c.status === "active"],
    ["paused", "Paused", (c) => c.status === "paused"],
    ["archived", "Archived", (c) => c.status === "archived"],
  ];
  const shown = found.filter(FILTERS.find(([k]) => k === filter)![2]);
  const sum = (k: "in_production" | "awaiting_approval" | "published") => items.reduce((n, c) => n + c[k], 0);
  return (
    <section aria-labelledby="creators-h" className="space-y-6">
      <header className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <p className="eyebrow">Workspace</p>
          <h1 id="creators-h" className="page-title">
            Creators
          </h1>
          <p className="mt-1 max-w-prose text-[15px] text-muted">
            Each creator has its own voice, audience and videos. A paused or archived creator takes no new videos; nothing is deleted.
          </p>
        </div>
        {isOwner && (
          <a href="#add-creator" className="btn-primary">
            <Plus aria-hidden="true" className="size-4" />
            New creator
          </a>
        )}
      </header>
      {q.isPending && <p className="hint">Loading creators…</p>}
      {q.isError && (
        <p role="alert" className="text-danger">
          Could not load creators: {q.error.message}
        </p>
      )}
      {q.data && (
        <>
          <ul aria-label="Creator numbers" className="grid grid-cols-2 gap-3 sm:gap-4 xl:grid-cols-4">
            <Kpi icon={Users} hue="lime" label="Active creators" value={items.filter((c) => c.status === "active").length} />
            <Kpi icon={Clapperboard} hue="blue" label="Videos in production" value={sum("in_production")} />
            <Kpi icon={CircleCheck} hue="teal" label="Waiting for review" value={sum("awaiting_approval")} />
            <Kpi icon={Send} hue="action" label="Published" value={sum("published")} />
          </ul>
          <div className="flex flex-col gap-3 lg:flex-row lg:items-center">
            <div className="relative lg:w-80">
              <SearchIcon aria-hidden="true" className="pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2 text-muted" />
              <input type="search" aria-label="Search creators" placeholder="Search by name, handle or niche" className="field mt-0 min-h-11 rounded-xl bg-surface pl-10" value={term} onChange={(e) => setTerm(e.target.value)} />
            </div>
            <div role="group" aria-label="Filter creators" className="flex flex-wrap gap-2">
              {FILTERS.map(([k, name, test]) => (
                <button key={k} type="button" className="chip min-h-10" aria-pressed={filter === k} onClick={() => setFilter(k)}>
                  {name} ({found.filter(test).length})
                </button>
              ))}
            </div>
          </div>
          <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
            {shown.map((c) => (
              <CreatorCard key={c.id} c={c} isOwner={isOwner} />
            ))}
          </div>
          {shown.length === 0 && <p className="hint">No creator matches.</p>}
        </>
      )}
      <div id="add-creator" className="scroll-mt-24">
        {isOwner ? <AddCreator /> : me.data && <p className="hint">Only a workspace owner can add or change creators.</p>}
      </div>
    </section>
  );
}
