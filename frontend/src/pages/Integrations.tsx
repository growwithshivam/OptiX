import { useQuery } from "@tanstack/react-query";
import { Check, ChevronDown, KeyRound, Layers, Link2, RefreshCw, Search as SearchIcon, Wallet } from "lucide-react";
import { useState } from "react";
import { ApiError, endpoints, inr, type ProviderStatus } from "../api/client";

/** A colour per provider for its letter tile; unknown providers get the brand lime. */
const TILE: Record<string, string> = {
  openrouter: "#4a5a78",
  elevenlabs: "#3a4260",
  huggingface: "#f5a524",
  vidiq: "#e5312f",
  youtube: "#ff0033",
  instagram: "#e1306c",
};
const initials = (name: string) =>
  name
    .split(/[\s-]+/)
    .map((w) => w[0])
    .join("")
    .slice(0, 2)
    .toUpperCase();

const FILTERS: [string, string, (p: ProviderStatus) => boolean][] = [
  ["all", "All", () => true],
  ["use", "In use", (p) => p.in_use],
  ["set", "Key set", (p) => p.configured],
  ["none", "No key", (p) => !p.configured],
];

function ProviderCard({ p, mock }: { p: ProviderStatus; mock: boolean }) {
  const [open, setOpen] = useState(false);
  const color = TILE[p.id] ?? "#4a5a78";
  return (
    <li aria-label={p.name} className="panel flex flex-col gap-4 p-5">
      <div className="flex items-start gap-3">
        <span className="grid size-12 shrink-0 place-items-center rounded-xl text-base font-bold text-white" style={{ background: color }} aria-hidden="true">
          {initials(p.name)}
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-lg leading-tight font-bold">{p.name}</h2>
            <span className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-semibold ${p.configured ? "bg-ok-bg text-ok" : "bg-well text-muted"}`}>
              <span aria-hidden="true" className="size-1.5 rounded-full bg-current" />
              {p.configured ? "Connected" : "Not connected"}
            </span>
          </div>
          <p className="mt-1 text-sm text-muted">{p.purpose}</p>
        </div>
      </div>
      <ul className="space-y-1.5 border-t border-line pt-3 text-[13px]">
        <li className="flex items-center gap-2">
          <RefreshCw aria-hidden="true" className="size-4 shrink-0 text-muted" />
          {p.configured ? `Key set, ${p.key_hint === "set" ? "too short to hint" : p.key_hint}` : "No key"}
        </li>
        <li className="flex items-center gap-2">
          <Check aria-hidden="true" className="size-4 shrink-0 text-muted" />
          {p.in_use
            ? "In use: live calls to this provider can spend money."
            : p.configured
              ? mock
                ? "Not used while mock mode is on."
                : "Not in use."
              : "Add the key to turn this provider on."}
        </li>
        <li className="flex items-center gap-2">
          <KeyRound aria-hidden="true" className="size-4 shrink-0 text-muted" />
          Set with <code className="text-xs">{p.env_var}</code>
        </li>
        <li className="flex items-center gap-2">
          <Wallet aria-hidden="true" className="size-4 shrink-0 text-muted" />
          Spent this month <span className="ml-auto font-semibold tabular-nums">{inr(p.spent_minor)}</span>
        </li>
      </ul>
      <div className="mt-auto">
        <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className="press flex min-h-10 w-full items-center justify-center gap-2 rounded-xl bg-raise text-sm font-semibold text-action hover:brightness-95">
          How to connect
          <ChevronDown aria-hidden="true" className={`size-4 transition-transform ease-out ${open ? "rotate-180" : ""}`} />
        </button>
        {open && (
          <p className="mt-3 text-sm text-muted">
            Put the key in the server's <code>.env</code> file under the name above, then restart the stack. The key is never shown here.
          </p>
        )}
      </div>
    </li>
  );
}

/** Which AI and research providers this server can use. A key is never shown, only its last four characters. */
export function IntegrationsPage() {
  const q = useQuery({ queryKey: ["providers"], queryFn: endpoints.providers, retry: false });
  const forbidden = q.error instanceof ApiError && q.error.status === 403;
  const [mine, setMine] = useState(false);
  const [filter, setFilter] = useState("all");
  const [term, setTerm] = useState("");
  const items = q.data?.items ?? [];
  const t = term.trim().toLowerCase();
  const base = items.filter((p) => (!mine || p.configured) && (!t || `${p.name} ${p.purpose}`.toLowerCase().includes(t)));
  const shown = base.filter(FILTERS.find(([k]) => k === filter)![2]);
  const connected = items.filter((p) => p.configured).length;
  const tiles: [typeof Link2, string, string, string][] = [
    [Link2, String(connected), "Connected providers", `${items.filter((p) => p.in_use).length} in use right now`],
    [Layers, String(items.length), "Available providers", "Add a key to give agents more tools"],
    [Wallet, inr(items.reduce((n, p) => n + p.spent_minor, 0)), "Spent this month", "Across every provider"],
  ];
  return (
    <section aria-labelledby="integrations-h" className="space-y-6">
      <header>
                <p className="eyebrow">Platform</p>
                <h1 id="integrations-h" className="page-title">
          Integrations
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">
          The providers this server can call, and what each cost this month. Keys are set in the server's <code>.env</code> file and take effect after a restart. They are never shown here.
        </p>
      </header>
      {q.isPending && <p className="hint">Loading providers…</p>}
      {forbidden && <p className="panel p-5">Only an owner can see provider settings.</p>}
      {q.isError && !forbidden && (
        <p role="alert" className="text-danger">
          Could not load providers: {q.error.message}
        </p>
      )}
      {q.data && (
        <>
          <ul aria-label="Provider numbers" className="grid gap-4 md:grid-cols-3">
            {tiles.map(([Icon, n, label, sub]) => (
              <li key={label} aria-label={label} className="panel relative flex items-center gap-4 overflow-hidden p-5">
                <span className="grid size-14 shrink-0 place-items-center rounded-full bg-raise text-action">
                  <Icon aria-hidden="true" className="size-6" />
                </span>
                <span className="min-w-0">
                  <span className="flex flex-wrap items-baseline gap-x-3">
                    <span className="stat-value">{n}</span>
                    <span className="font-semibold">{label}</span>
                  </span>
                  <span className="mt-1 block text-sm text-muted">{sub}</span>
                </span>
                <span aria-hidden="true" className="pointer-events-none absolute -right-6 -bottom-10 size-36 rounded-full bg-highlight/10" />
              </li>
            ))}
          </ul>
          <nav aria-label="Provider lists" className="flex gap-1 border-b border-line">
            {(
              [
                [true, "Connected"],
                [false, "All providers"],
              ] as const
            ).map(([m, name]) => (
              <button key={name} type="button" aria-pressed={mine === m} onClick={() => setMine(m)} className={`-mb-px border-b-2 px-4 py-3 text-[15px] font-medium ${mine === m ? "border-action text-action" : "border-transparent text-muted hover:text-ink"}`}>
                {name}
              </button>
            ))}
          </nav>
          <div className="flex flex-col gap-3 lg:flex-row lg:items-center">
            <div className="relative lg:w-96">
              <SearchIcon aria-hidden="true" className="pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2 text-muted" />
              <input type="search" aria-label="Search providers" placeholder="Search providers (e.g. OpenRouter, vidIQ)" className="field mt-0 min-h-11 rounded-xl bg-surface pl-10" value={term} onChange={(e) => setTerm(e.target.value)} />
            </div>
            <div role="group" aria-label="Filter providers" className="flex flex-wrap gap-2">
              {FILTERS.map(([k, name, test]) => (
                <button key={k} type="button" className="chip min-h-10" aria-pressed={filter === k} onClick={() => setFilter(k)}>
                  {name} ({base.filter(test).length})
                </button>
              ))}
            </div>
          </div>
          <h2 className="text-xl font-bold">
            {mine ? "Connected providers" : "All providers"} ({shown.length})
          </h2>
          <ul aria-label="Providers" className="grid gap-5 md:grid-cols-2 xl:grid-cols-4">
            {shown.map((p) => (
              <ProviderCard key={p.id} p={p} mock={q.data.mock_providers} />
            ))}
          </ul>
          {shown.length === 0 && <p className="hint">{mine && connected === 0 ? "No provider has a key yet. Switch to All providers to see what you can connect." : "No provider matches."}</p>}
        </>
      )}
    </section>
  );
}
