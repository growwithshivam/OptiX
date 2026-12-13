import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, endpoints, ist } from "../api/client";
import type { components } from "../api/schema";
import { Failure } from "../components/Form";
import { QueryState } from "../components/QueryState";

type Modules = components["schemas"]["Modules"];
type Module = Modules["items"][number];

function Row({ m, all, ws, can }: { m: Module; all: Module[]; ws: string; can: boolean }) {
  const qc = useQueryClient();
  const set = useMutation({
    meta: { success: `${m.name} is ${m.on ? "off" : "on"}` },
    mutationFn: (on: boolean) => api(`/api/v1/workspaces/${ws}/modules/${m.key}`, { method: "PUT", body: JSON.stringify({ on }) }),
    onSuccess: () => Promise.all([qc.invalidateQueries({ queryKey: ["modules"] }), qc.invalidateQueries({ queryKey: ["me"] })]),
  });
  const name = (key: string) => all.find((x) => x.key === key)?.name ?? key;
  const missing = m.needs.filter((k) => !all.find((x) => x.key === k)?.works);
  return (
    <li aria-label={m.name} className="space-y-2 p-4">
      <div className="flex items-center justify-between gap-4">
        <div className="min-w-0">
          <p className="font-semibold">{m.name}</p>
          <p className="hint" id={`about-${m.key}`}>
            {m.about}
            {m.needs.length > 0 && `. Needs ${m.needs.map(name).join(" and ")}`}
          </p>
        </div>
        <button
          type="button"
          role="switch"
          aria-checked={m.on}
          aria-label={m.name}
          aria-describedby={`about-${m.key}`}
          disabled={!can || m.locked || set.isPending}
          onClick={() => set.mutate(!m.on)}
          className="group flex min-h-11 shrink-0 items-center gap-3 text-sm font-medium disabled:cursor-not-allowed disabled:opacity-60"
        >
          <span aria-hidden="true">{m.on ? "On" : "Off"}</span>
          <span aria-hidden="true" className="flex h-6 w-11 items-center rounded-full border border-control bg-well p-0.5 transition-colors group-aria-checked:border-action group-aria-checked:bg-action">
            <span className="size-4.5 rounded-full bg-muted transition-transform ease-out group-aria-checked:translate-x-5 group-aria-checked:bg-on-action" />
          </span>
        </button>
      </div>
      {m.on && missing.length > 0 && <p className="text-sm text-wait">Does not work now, because {missing.map(name).join(" and ")} is off.</p>}
      {!m.on && m.off_since && (
        <p className="hint">
          Off since {ist(m.off_since)} IST.{m.locked && " The administrator of Opti X switched it off; ask them to switch it on."}
        </p>
      )}
      <Failure error={set.error} />
    </li>
  );
}

export function ModulesPage() {
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const [picked, setPicked] = useState("");
  const ws = picked || me.data?.workspace_id || "";
  const q = useQuery({ queryKey: ["modules", ws], queryFn: () => api<Modules>(`/api/v1/workspaces/${ws}/modules`), enabled: !!ws });
  // The list of workspaces comes with every answer; keep the last one while the next loads.
  const own = useQuery({ queryKey: ["modules", me.data?.workspace_id ?? ""], queryFn: () => api<Modules>(`/api/v1/workspaces/${me.data?.workspace_id}/modules`), enabled: !!me.data });
  const workspaces = own.data?.workspaces ?? [];
  return (
    <section aria-labelledby="modules-h" className="space-y-6">
      <header className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <p className="eyebrow">Administration</p>
          <h1 id="modules-h" className="page-title">
            Modules
          </h1>
          <p className="mt-1 max-w-3xl text-[15px] text-muted">
            Choose what this workspace uses. A module that is off disappears for everyone here, starts no new work and keeps its data. Posts already approved and scheduled still go out.
          </p>
        </div>
        {workspaces.length > 1 && (
          <label className="text-sm">
            Workspace
            <select className="field" value={ws} onChange={(e) => setPicked(e.target.value)}>
              {workspaces.map((w) => (
                <option key={w.id} value={w.id}>
                  {w.name}
                  {w.id === me.data?.workspace_id ? " (this one)" : ""}
                </option>
              ))}
            </select>
          </label>
        )}
      </header>
      {q.data && !q.data.can_change && <p className="panel max-w-xl p-4 text-sm">Only an owner can change this.</p>}
      {ws !== me.data?.workspace_id && ws && <p className="panel max-w-3xl p-4 text-sm">You are changing another workspace. What you switch off here, its owner cannot switch on.</p>}
      <QueryState q={q} what="the modules" lines={6} />
      {q.data && (
        <ul aria-label="Modules" className="panel max-w-3xl divide-y divide-line">
          {q.data.items.map((m) => (
            <Row key={ws + m.key} m={m} all={q.data.items} ws={ws} can={q.data.can_change} />
          ))}
        </ul>
      )}
      <p className="hint max-w-3xl">Overview, approvals, creators, guidelines, the agent registry, budget, team, integrations and settings are always on: a workspace cannot be run without them.</p>
    </section>
  );
}
