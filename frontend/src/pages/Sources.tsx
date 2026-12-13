import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, Power, Rss, TriangleAlert } from "lucide-react";
import { Kpi } from "../components/ui/kpi";
import { useState, type FormEvent } from "react";
import { endpoints, ist } from "../api/client";
import { radar, type CreateSourceRequest, type Source } from "../api/radar";
import { Synthetic } from "../components/RadarBits";

const CONNECTORS: { id: CreateSourceRequest["connector"]; name: string; types: CreateSourceRequest["source_type"][]; key: string }[] = [
  { id: "mock", name: "Sample data (no network)", types: ["search"], key: "Niche to simulate" },
  { id: "youtube_data", name: "YouTube Data API", types: ["search", "channel", "playlist"], key: "Search words, channel ID or playlist ID" },
  { id: "web", name: "Web page or feed", types: ["page", "feed"], key: "Page or RSS/Atom feed URL" },
];

const HEALTH: Record<string, string> = {
  running: "Collecting now",
  succeeded: "Healthy",
  degraded: "Partial data",
  failed: "Failing",
  expired: "Worker stopped",
};

function SourceRow({ s, owner, brandName }: { s: Source; owner: boolean; brandName?: string }) {
  const qc = useQueryClient();
  const [terms, setTerms] = useState(s.permitted_use);
  const done = () => void qc.invalidateQueries({ queryKey: ["sources"] });
  const patch = useMutation({ mutationFn: (enabled: boolean) => radar.patchSource(s.id, { enabled, permitted_use: terms.trim() || undefined }), onSuccess: done });
  const run = useMutation({ mutationFn: () => radar.runSource(s.id), onSuccess: done });
  const err = patch.error ?? run.error;
  const health = s.last_status ? HEALTH[s.last_status] : "Never run";
  return (
    <li className="space-y-2 p-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0">
          <p className="font-medium">
            {s.display_name} {s.connector === "mock" && <Synthetic on />}
          </p>
          <p className="hint">
            {CONNECTORS.find((c) => c.id === s.connector)?.name ?? s.connector} · {s.source_type} · {s.source_key}
            {brandName ? ` · for ${brandName}` : ""}
          </p>
          <p className="text-sm">
            <span className={s.last_status === "failed" ? "text-danger" : ""}>{s.enabled ? health : "Off"}</span>
            <span className="hint">
              {" "}
              · {s.items} items
              {s.last_success_at ? ` · last success ${ist(s.last_success_at)} IST` : ""}
              {s.backoff_until && new Date(s.backoff_until) > new Date() ? ` · waiting until ${ist(s.backoff_until)} IST` : ""}
            </span>
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          {s.enabled && (
            <button className="btn-secondary" disabled={run.isPending} onClick={() => run.mutate()}>
              Collect now
            </button>
          )}
          {owner && (
            <button className={s.enabled ? "btn-secondary" : "btn-primary"} disabled={patch.isPending || (!s.enabled && !terms.trim())} onClick={() => patch.mutate(!s.enabled)}>
              {s.enabled ? "Turn off" : "Turn on"}
            </button>
          )}
        </div>
      </div>
      {owner && !s.enabled && (
        <div>
          <label htmlFor={`terms-${s.id}`} className="label">
            Terms review (required to turn on)
          </label>
          <input
            id={`terms-${s.id}`}
            className="field"
            value={terms}
            maxLength={500}
            placeholder="What the source's terms allow, or a link to your review"
            onChange={(e) => setTerms(e.target.value)}
          />
        </div>
      )}
      {!owner && !s.enabled && <p className="hint">Only the workspace owner can turn a source on.</p>}
      {err && (
        <p role="alert" className="text-sm text-danger">
          {err.message}
        </p>
      )}
    </li>
  );
}

function AddSource({ brands }: { brands: { id: string; name: string }[] }) {
  const qc = useQueryClient();
  const [connector, setConnector] = useState<CreateSourceRequest["connector"]>("mock");
  const c = CONNECTORS.find((x) => x.id === connector)!;
  const [type, setType] = useState<CreateSourceRequest["source_type"]>("search");
  const [key, setKey] = useState("");
  const [name, setName] = useState("");
  const [brand, setBrand] = useState("");
  const create = useMutation({
    mutationFn: () =>
      radar.createSource({
        connector,
        source_type: c.types.includes(type) ? type : c.types[0],
        source_key: key.trim(),
        display_name: name.trim() || key.trim(),
        brand_id: brand || brands[0]?.id || null,
        permitted_use: connector === "mock" ? "Synthetic sample data; no third-party terms" : null,
      }),
    onSuccess: () => {
      setKey("");
      setName("");
      void qc.invalidateQueries({ queryKey: ["sources"] });
    },
  });
  return (
    <form
      className="panel space-y-4 p-5"
      onSubmit={(e: FormEvent) => {
        e.preventDefault();
        create.mutate();
      }}
    >
      <h2 className="font-semibold">Add a source</h2>
      <div className="grid gap-4 sm:grid-cols-2">
        <div>
          <label htmlFor="s-conn" className="label">
            Kind
          </label>
          <select id="s-conn" className="field" value={connector} onChange={(e) => setConnector(e.target.value as typeof connector)}>
            {CONNECTORS.map((x) => (
              <option key={x.id} value={x.id}>
                {x.name}
              </option>
            ))}
          </select>
        </div>
        <div>
          <label htmlFor="s-type" className="label">
            Type
          </label>
          <select id="s-type" className="field" value={c.types.includes(type) ? type : c.types[0]} onChange={(e) => setType(e.target.value as typeof type)}>
            {c.types.map((t) => (
              <option key={t} value={t}>
                {t}
              </option>
            ))}
          </select>
        </div>
        <div>
          <label htmlFor="s-key" className="label">
            {c.key}
          </label>
          <input id="s-key" className="field" value={key} maxLength={500} onChange={(e) => setKey(e.target.value)} />
        </div>
        <div>
          <label htmlFor="s-name" className="label">
            Name (optional)
          </label>
          <input id="s-name" className="field" value={name} maxLength={120} onChange={(e) => setName(e.target.value)} />
        </div>
        {brands.length > 1 && (
          <div>
            <label htmlFor="s-brand" className="label">
              For creator
            </label>
            <select id="s-brand" className="field" value={brand || brands[0]?.id} onChange={(e) => setBrand(e.target.value)}>
              {brands.map((b) => (
                <option key={b.id} value={b.id}>
                  {b.name}
                </option>
              ))}
            </select>
          </div>
        )}
      </div>
      <p className="hint">
        New sources start off. Live YouTube and web collection also need to be switched on for the workers; until then they collect nothing.
      </p>
      {create.isError && (
        <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
          {create.error.message}
        </p>
      )}
      <button type="submit" className="btn-primary" disabled={create.isPending || !key.trim()}>
        Add source
      </button>
    </form>
  );
}

const CONNECTOR: Record<string, string> = { mock: "Synthetic (mock)", youtube_data: "YouTube Data API", vidiq: "vidIQ", web: "Web pages" };

function Health() {
  const h = useQuery({ queryKey: ["ingestion-health"], queryFn: radar.health, refetchInterval: 30000 });
  if (!h.data?.connectors.length) return null;
  return (
    <section aria-labelledby="hl-h" className="panel space-y-3 p-4">
      <h2 id="hl-h" className="font-semibold">
        Collection health, last 24 hours
      </h2>
      {h.data.connectors.map((c) => {
        const rows: [string, string, string?][] = [
          ["Sources on", String(c.sources_enabled)],
          ["Runs", String(c.runs_24h)],
          ["Success", c.success_rate_24h == null ? "–" : `${Math.round(c.success_rate_24h * 100)}%`],
          ["Stale", String(c.stale_sources), c.stale_sources ? "text-wait" : ""],
          ["Last success", c.last_success_at ? `${ist(c.last_success_at)} IST` : "never"],
          ["Quota today", c.quota_cap == null ? "no cap" : `${c.quota_used_today} / ${c.quota_cap}`],
        ];
        return (
          <div key={c.connector} className="rounded-xl border border-line p-3">
            <h3 className="text-sm font-semibold">{CONNECTOR[c.connector] ?? c.connector}</h3>
            <dl className="mt-2 grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-sm">
              {rows.map(([k, v, tone]) => (
                <div key={k} className="contents">
                  <dt className="text-muted">{k}</dt>
                  <dd className={`text-right tabular-nums ${tone ?? ""}`}>{v}</dd>
                </div>
              ))}
            </dl>
          </div>
        );
      })}
    </section>
  );
}

export function SourcesPage() {
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const list = useQuery({ queryKey: ["sources"], queryFn: radar.sources, refetchInterval: 10000 });
  const brands = me.data?.brands ?? [];
  const names = Object.fromEntries(brands.map((b) => [b.id, b.name]));
  const [filter, setFilter] = useState("all");
  const items = list.data?.items ?? [];
  const FILTERS: [string, string, (s: Source) => boolean][] = [
    ["all", "All", () => true],
    ["on", "On", (s) => s.enabled],
    ["off", "Off", (s) => !s.enabled],
  ];
  const shown = items.filter(FILTERS.find(([k]) => k === filter)![2]);
  return (
    <section aria-labelledby="sources-h" className="space-y-6">
      <header className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <p className="eyebrow">Operations</p>
          <h1 id="sources-h" className="page-title">
            Sources
          </h1>
          <p className="mt-1 max-w-3xl text-[15px] text-muted">Where the Trend Radar collects public videos and their view counts. Collected numbers are never guessed.</p>
        </div>
        <a href="#add-source" className="btn-primary">
          <Plus aria-hidden="true" className="size-4" />
          Add source
        </a>
      </header>
      <div className="grid items-start gap-6 xl:grid-cols-3">
        <div className="min-w-0 space-y-4 xl:col-span-2">
          {list.data && (
            <ul aria-label="Source numbers" className="grid gap-4 sm:grid-cols-3">
              <Kpi icon={Rss} hue="lime" label="Sources" value={items.length} />
              <Kpi icon={Power} hue="teal" label="Turned on" value={items.filter((s) => s.enabled).length} />
              <Kpi icon={TriangleAlert} hue="amber" label="Last run failed" value={items.filter((s) => s.last_status === "failed").length} />
            </ul>
          )}
          {!!items.length && (
            <div role="group" aria-label="Filter sources" className="flex flex-wrap gap-2">
              {FILTERS.map(([k, name, test]) => (
                <button key={k} type="button" className="chip min-h-10" aria-pressed={filter === k} onClick={() => setFilter(k)}>
                  {name} ({items.filter(test).length})
                </button>
              ))}
            </div>
          )}
          {list.isPending && <p className="hint">Loading sources…</p>}
          {list.isError && <p role="alert" className="text-danger">{list.error.message}</p>}
          {list.data?.items.length === 0 && <p className="hint">No sources yet.</p>}
          {!!shown.length && (
            <ul className="panel divide-y divide-line">
              {shown.map((s) => (
                <SourceRow key={s.id} s={s} owner={me.data?.role === "owner"} brandName={s.brand_id ? names[s.brand_id] : undefined} />
              ))}
            </ul>
          )}
        </div>
        <div className="min-w-0 space-y-4">
          <Health />
          <div id="add-source" className="scroll-mt-24">
            <AddSource brands={brands} />
          </div>
        </div>
      </div>
    </section>
  );
}
