import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowUpRight, Building2, Check, CircleCheck, Clock, Copy, Crown, Eye, Fingerprint, Lock, Pencil, Plug, Plus, Search as SearchIcon, ShieldCheck, Users, Wallet, Zap, type LucideIcon } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { endpoints, inr, type Controls } from "../api/client";

/** Autonomy levels in the operator's words (ADR 0004). Publishing always needs a human. */
const LEVELS = [
  {
    level: 0,
    name: "Manual",
    what: "People create every video by hand. Supervised runs are refused.",
  },
  {
    level: 1,
    name: "Recommendations",
    what: "Runs are saved as proposals. Nothing starts on its own.",
  },
  {
    level: 2,
    name: "Approved plans",
    what: "A run starts only after someone approves its exact plan.",
  },
  {
    level: 3,
    name: "Autonomous within policy",
    what: "Approved contracts and runs start without a per-run approval.",
  },
  {
    level: 4,
    name: "Outcome-driven within policy",
    what: "As level 3, plus bounded optimization as it arrives.",
  },
] as const;

function Autonomy({
  controls,
  isOwner,
}: {
  controls: Controls;
  isOwner: boolean;
}) {
  const qc = useQueryClient();
  // Remounted (via key) when the saved level changes, so local state starts from it.
  const [level, setLevel] = useState(controls.autonomy_level);
  const save = useMutation({
    mutationFn: () => endpoints.setAutonomy(level),
    onSuccess: (c) => qc.setQueryData(["controls"], c),
  });
  return (
    <form
      className="panel space-y-4 p-5"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate();
      }}
    >
      <fieldset className="space-y-2">
        <legend className="text-lg font-semibold">Autonomy</legend>
        <p className="hint">
          How much the system may do without asking. Every published video still
          needs your approval.
        </p>
        {LEVELS.map((l) => (
          <label
            key={l.level}
            className="flex min-h-11 cursor-pointer gap-3 rounded-md border border-line p-3 has-[:checked]:border-action has-[:checked]:bg-raise has-[:disabled]:cursor-not-allowed"
          >
            <input
              type="radio"
              name="autonomy"
              className="mt-1"
              value={l.level}
              checked={level === l.level}
              disabled={!isOwner}
              onChange={() => setLevel(l.level)}
            />
            <span>
              <span className="block text-sm font-semibold">
                Level {l.level}: {l.name}
              </span>
              <span className="hint block">{l.what}</span>
            </span>
          </label>
        ))}
      </fieldset>
      {isOwner ? (
        <button
          className="btn-primary"
          type="submit"
          disabled={save.isPending || level === controls.autonomy_level}
        >
          Save autonomy level
        </button>
      ) : (
        <p className="hint">Only a workspace owner can change this.</p>
      )}
      {save.isError && (
        <p
          role="alert"
          className="rounded-md bg-danger-bg p-3 text-sm text-danger"
        >
          {save.error.message}
        </p>
      )}
    </form>
  );
}

function EmergencyStop({
  controls,
  isOwner,
}: {
  controls: Controls;
  isOwner: boolean;
}) {
  const qc = useQueryClient();
  const [reason, setReason] = useState("");
  const toggle = useMutation({
    mutationFn: (stop: boolean) =>
      endpoints.setStop(stop, reason.trim() || "Resumed from Settings"),
    onSuccess: (c) => {
      qc.setQueryData(["controls"], c);
      setReason("");
    },
  });
  const stopped = controls.workspace_stop;
  return (
    <section aria-labelledby="stop-h" className="panel space-y-3 p-5">
      <h2 id="stop-h" className="text-lg font-semibold">
        Emergency stop
      </h2>
      {controls.global_stop && (
        <p className="rounded-md bg-danger-bg p-3 text-sm text-danger">
          A global stop is on for every workspace
          {controls.global_stop_reason
            ? `: ${controls.global_stop_reason}`
            : ""}
          . Only the operator can lift it.
        </p>
      )}
      {stopped ? (
        <>
          <p className="text-sm">
            This workspace is stopped
            {controls.workspace_stop_reason
              ? `: ${controls.workspace_stop_reason}`
              : ""}
            . No new videos start, queued work waits, and a stage already
            running may finish.
          </p>
          {isOwner ? (
            <button
              className="btn-primary"
              disabled={toggle.isPending}
              onClick={() => toggle.mutate(false)}
            >
              Resume work
            </button>
          ) : (
            <p className="hint">Only a workspace owner can resume.</p>
          )}
        </>
      ) : (
        <form
          className="space-y-3"
          onSubmit={(e) => {
            e.preventDefault();
            toggle.mutate(true);
          }}
        >
          <p className="hint">
            Stops new videos, queued stages and supervised runs in this
            workspace right away.
          </p>
          <div>
            <label htmlFor="stop-reason" className="label">
              Why are you stopping?
            </label>
            <input
              id="stop-reason"
              className="field"
              maxLength={300}
              value={reason}
              onChange={(e) => setReason(e.target.value)}
            />
          </div>
          <button
            className="btn-danger"
            type="submit"
            disabled={!reason.trim() || toggle.isPending}
          >
            Stop all work
          </button>
        </form>
      )}
      {toggle.isError && (
        <p
          role="alert"
          className="rounded-md bg-danger-bg p-3 text-sm text-danger"
        >
          {toggle.error.message}
        </p>
      )}
    </section>
  );
}

const ROLES: [string, string, LucideIcon][] = [
  ["owner", "Changes agents, autonomy, the stop switch and providers", Crown],
  ["editor", "Creates videos, runs agents and reviews drafts", Pencil],
  ["viewer", "Sees everything, changes nothing", Eye],
];
const SECTIONS: [string, string, LucideIcon][] = [
  ["#workspace", "Workspace", Building2],
  ["#budget", "Budget", Wallet],
  ["#roles", "Roles", ShieldCheck],
  ["#safety", "Safety", Lock],
  ["/integrations", "Integrations", Plug],
];

/** A settings card: icon, title, one line on what it is for, and an optional action on the right. */
function Card({ id, icon: Icon, title, about, action, children }: { id: string; icon: LucideIcon; title: string; about: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section id={id} aria-labelledby={`${id}-h`} className="panel scroll-mt-6 space-y-5 p-5">
      <div className="flex flex-wrap items-start gap-3">
        <span className="grid size-11 shrink-0 place-items-center rounded-xl bg-raise text-action">
          <Icon aria-hidden="true" className="size-5" />
        </span>
        <div className="min-w-0 flex-1">
          <h2 id={`${id}-h`} className="text-xl font-bold">
            {title}
          </h2>
          <p className="text-sm text-muted">{about}</p>
        </div>
        {action}
      </div>
      {children}
    </section>
  );
}

export function SettingsPage() {
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const controls = useQuery({ queryKey: ["controls"], queryFn: endpoints.controls });
  const usage = useQuery({ queryKey: ["usage"], queryFn: endpoints.usage });
  const creators = useQuery({ queryKey: ["creators"], queryFn: endpoints.creators });
  const [copied, setCopied] = useState(false);
  const [term, setTerm] = useState("");
  const isOwner = me.data?.role === "owner";
  const used = usage.data?.committed_minor ?? 0;
  const cap = usage.data?.monthly_cap_minor ?? 0;
  const pct = cap ? Math.min(100, Math.round((used / cap) * 100)) : 0;
  const list = (creators.data?.items ?? []).filter((c) => !term.trim() || c.name.toLowerCase().includes(term.trim().toLowerCase()));
  const first = me.data?.brands[0]?.name ?? "Workspace";
  return (
    <section aria-labelledby="settings-h" className="space-y-6">
      <header>
                <p className="eyebrow">Settings</p>
                <h1 id="settings-h" className="page-title">
          Workspace &amp; Access
        </h1>
        <p className="mt-1 text-[15px] text-muted">Who you are in this workspace, the budget, how much the agents may do alone, and the stop switch.</p>
      </header>
      <nav aria-label="Settings sections" className="panel flex gap-1 overflow-x-auto p-1.5">
        {SECTIONS.map(([to, name, Icon]) => (
          <a key={to} href={to} className={`flex min-h-11 shrink-0 items-center gap-2.5 rounded-xl px-4 text-[15px] font-medium whitespace-nowrap ${to === "#workspace" ? "bg-raise text-action" : "text-muted hover:bg-well hover:text-ink"}`}>
            <Icon aria-hidden="true" className="size-[18px]" />
            {name}
          </a>
        ))}
      </nav>
      <div className="grid items-start gap-6 xl:grid-cols-2">
        <div className="space-y-6">
          {me.data && (
            <Card id="workspace" icon={Building2} title="Workspace" about="Your role and the creators in this workspace.">
              <div className="flex items-center gap-4">
                <span aria-hidden="true" className="grid size-20 shrink-0 place-items-center rounded-2xl bg-action font-display text-2xl font-bold text-on-action">
                  {first
                    .split(/\s+/)
                    .map((w) => w[0])
                    .join("")
                    .slice(0, 2)
                    .toUpperCase()}
                </span>
                <div className="min-w-0">
                  <p className="flex flex-wrap items-center gap-2 text-lg font-bold">
                    {first}
                    <span className="rounded-full bg-ok-bg px-2.5 py-0.5 text-xs font-semibold text-ok">{me.data.mock_providers ? "Mock mode" : "Live"}</span>
                  </p>
                  <p className="text-sm text-muted">
                    {me.data.brands.length} {me.data.brands.length === 1 ? "creator" : "creators"} · you are <span className="capitalize">{me.data.role}</span>
                  </p>
                  <p className="text-sm">{me.data.mock_providers ? "Simulated (mock mode). Nothing is published." : "Live providers. Publishing still needs your approval."}</p>
                </div>
              </div>
              <dl className="grid gap-4 border-t border-line pt-4 text-sm sm:grid-cols-3">
                <div className="flex items-center gap-3">
                  <Fingerprint aria-hidden="true" className="size-5 shrink-0 text-muted" />
                  <div className="min-w-0">
                    <dt className="text-muted">Workspace ID</dt>
                    <dd className="flex items-center gap-1.5">
                      <code className="truncate text-xs">{me.data.workspace_id.slice(0, 8)}</code>
                      <button type="button" aria-label="Copy workspace ID" className="text-muted hover:text-ink" onClick={() => void navigator.clipboard?.writeText(me.data.workspace_id).then(() => setCopied(true))}>
                        {copied ? <Check aria-hidden="true" className="size-4 text-ok" /> : <Copy aria-hidden="true" className="size-4" />}
                      </button>
                    </dd>
                  </div>
                </div>
                <div className="flex items-center gap-3">
                  <Users aria-hidden="true" className="size-5 shrink-0 text-muted" />
                  <div>
                    <dt className="text-muted">Creators</dt>
                    <dd className="font-medium">{me.data.brands.map((b) => b.name).join(", ") || "None"}</dd>
                  </div>
                </div>
                <div className="flex items-center gap-3">
                  <Clock aria-hidden="true" className="size-5 shrink-0 text-muted" />
                  <div>
                    <dt className="text-muted">Times shown in</dt>
                    <dd className="font-medium">IST (UTC+5:30)</dd>
                  </div>
                </div>
              </dl>
            </Card>
          )}
          <Card
            id="creators-list"
            icon={Users}
            title={`Creators (${creators.data?.items.length ?? "…"})`}
            about="The people and brands this workspace makes videos for."
            action={
              <Link to="/creators" className="btn-primary btn-sm">
                <Plus aria-hidden="true" className="size-4" />
                Add creator
              </Link>
            }
          >
            <div className="relative">
              <SearchIcon aria-hidden="true" className="pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2 text-muted" />
              <input type="search" aria-label="Search creators" placeholder="Search creators…" className="field mt-0 rounded-xl pl-10" value={term} onChange={(e) => setTerm(e.target.value)} />
            </div>
            <div className="overflow-x-auto">
              <table className="w-full text-left text-sm">
                <thead className="text-[13px] text-muted">
                  <tr className="border-b border-line">
                    <th scope="col" className="py-2 pr-3 font-medium">Creator</th>
                    <th scope="col" className="px-3 py-2 font-medium">Type</th>
                    <th scope="col" className="px-3 py-2 font-medium">Status</th>
                    <th scope="col" className="py-2 pl-3 font-medium">Videos</th>
                  </tr>
                </thead>
                <tbody>
                  {list.map((c) => (
                    <tr key={c.id} className="border-b border-line last:border-0">
                      <td className="py-2.5 pr-3">
                        <span className="flex items-center gap-3">
                          <span aria-hidden="true" className="grid size-9 shrink-0 place-items-center rounded-full bg-raise text-xs font-bold text-action">
                            {c.name.slice(0, 2).toUpperCase()}
                          </span>
                          <span className="min-w-0">
                            <span className="block font-semibold">{c.name}</span>
                            <span className="hint block text-xs">{c.handle ?? c.niche}</span>
                          </span>
                        </span>
                      </td>
                      <td className="px-3 py-2.5 capitalize">{c.creator_type}</td>
                      <td className="px-3 py-2.5">
                        <span className={`inline-flex items-center gap-1.5 text-xs font-medium capitalize ${c.status === "active" ? "text-ok" : "text-muted"}`}>
                          <span aria-hidden="true" className="size-1.5 rounded-full bg-current" />
                          {c.status}
                        </span>
                      </td>
                      <td className="py-2.5 pl-3 tabular-nums text-muted">
                        {c.published} published · {c.in_production} in production
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </Card>
        </div>
        <div className="space-y-6">
          <Card
            id="budget"
            icon={Wallet}
            title="Budget"
            about="What the agents and providers may spend this month."
            action={
              <Link to="/budget" className="btn-secondary btn-sm">
                Open usage <ArrowUpRight aria-hidden="true" className="size-4" />
              </Link>
            }
          >
            <div className="grid gap-4 sm:grid-cols-2">
              <div className="flex items-center gap-3 rounded-2xl bg-gradient-to-br from-raise to-surface p-4">
                <Zap aria-hidden="true" className="size-6 shrink-0 text-action" />
                <div>
                  <p className="font-bold text-action">Monthly cap</p>
                  <p className="text-sm text-muted">Set by whoever runs this server</p>
                </div>
              </div>
              <div className="space-y-2 rounded-2xl border border-line p-4">
                <p className="flex items-baseline justify-between">
                  <span className="font-bold tabular-nums">
                    {inr(used)} / {inr(cap)}
                  </span>
                  <span className="text-sm text-muted">{pct}%</span>
                </p>
                <div className="h-1.5 overflow-hidden rounded-full bg-well">
                  <div className="h-full rounded-full bg-highlight" style={{ width: `${Math.max(2, pct)}%` }} />
                </div>
                <ul className="space-y-1 pt-1 text-sm">
                  {["Reserved before every expensive task", "Per-video and monthly caps", "Nothing spent while mock mode is on"].map((t) => (
                    <li key={t} className="flex items-center gap-2">
                      <CircleCheck aria-hidden="true" className="size-4 shrink-0 text-ok" />
                      {t}
                    </li>
                  ))}
                </ul>
              </div>
            </div>
          </Card>
          <Card id="roles" icon={ShieldCheck} title="Roles" about="What each role can do. Your role is highlighted.">
            <ul className="grid gap-3 sm:grid-cols-3">
              {ROLES.map(([role, what, Icon]) => (
                <li key={role} className={`rounded-xl border p-3 ${me.data?.role === role ? "border-action bg-raise" : "border-line"}`}>
                  <p className="flex items-center gap-2 font-semibold capitalize">
                    <Icon aria-hidden="true" className="size-4 text-action" />
                    {role}
                    {me.data?.role === role && <span className="text-xs font-medium text-action normal-case">(you)</span>}
                  </p>
                  <p className="mt-1 text-xs text-muted">{what}</p>
                </li>
              ))}
            </ul>
          </Card>
        </div>
      </div>
      <div id="safety" className="grid scroll-mt-6 items-start gap-6 xl:grid-cols-[1fr_2fr]">
        {controls.data && me.data && (
          <>
            <EmergencyStop controls={controls.data} isOwner={isOwner} />
            <Autonomy key={controls.data.autonomy_level} controls={controls.data} isOwner={isOwner} />
          </>
        )}
      </div>
    </section>
  );
}
