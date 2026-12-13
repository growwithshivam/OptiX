import { safeHref, shortLink } from "../lib/utils";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent, type ReactNode } from "react";
import { Link, useLocation, useNavigate, useParams, useSearchParams } from "react-router-dom";
import { endpoints, ist, PLATFORM } from "../api/client";
import { fmtRatio, fmtShare, fmtViews, LIFECYCLE, radar, viewCount, type Breakdown, type ContentDetail, type EvidenceItem, type Opportunity } from "../api/radar";
import { Confidence, CreatorCell, Measured, Sparkline, Synthetic, VideoCell } from "../components/RadarBits";
import { ViewTabs } from "../components/ui/view-tabs";
import { useCreatorId } from "../creator";
import { VARIABLES } from "../ideas/variables";
import { CollectionPicker, Collections, CollectionView } from "../radar/Collections";
import { Weekly } from "../radar/Weekly";
import { useUi } from "../stores/ui";

const VIEWS: [string, string][] = [
  ["/radar", "Opportunities"],
  ["/radar/outliers", "Outliers"],
  ["/radar/topics", "Topic Explorer"],
  ["/radar/discover", "Discover"],
  ["/radar/collections", "Collections"],
  ["/radar/weekly", "Weekly report"],
];

const COMPONENT_NAMES: Record<string, string> = {
  outlier_strength: "Beats creators' usual",
  velocity: "Speed",
  acceleration: "Speeding up",
  niche_relevance: "Fits your niche",
  cross_source: "Seen across creators",
  freshness: "Freshness",
};

function Header({ current }: { current: string }) {
  return (
    <header className="flex flex-wrap items-end justify-between gap-3">
      <div>
        <p className="eyebrow">Intelligence</p>
        <h1 id="radar-h" className="page-title">
          Trend Radar
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">
          Scores come from collected view counts against each creator's own usual, never from AI guesses. Add sources on the{" "}
          <Link to="/sources" className="underline">
            Sources
          </Link>{" "}
          page.
        </p>
      </div>
      <ViewTabs views={VIEWS} current={current} />
    </header>
  );
}

function ScoreCell({ o }: { o: Opportunity }) {
  const s = o.opportunity_score;
  return (
    <div className="flex items-center gap-3">
      <span className="w-10 shrink-0 text-xl font-bold">{s == null ? "–" : Math.round(s)}</span>
      <div
        role="meter"
        aria-label="Opportunity score"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={s == null ? 0 : Math.round(s)}
        aria-valuetext={s == null ? "not measured yet" : `${Math.round(s)} of 100`}
        className="h-1.5 w-24 shrink-0 overflow-hidden rounded-full bg-line"
      >
        <div className="h-full bg-ink" style={{ width: `${s ?? 0}%` }} />
      </div>
    </div>
  );
}

function Opportunities() {
  const creatorId = useCreatorId();
  const [lifecycle, setLifecycle] = useState("");
  const [conf, setConf] = useState("any");
  const q = useQuery({
    queryKey: ["radar", creatorId, lifecycle, conf],
    queryFn: () => radar.list({ brand_id: creatorId || undefined, lifecycle: lifecycle || undefined, min_confidence: conf }),
  });
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap gap-3">
        <div>
          <label htmlFor="f-lc" className="label">
            Stage
          </label>
          <select id="f-lc" className="field" value={lifecycle} onChange={(e) => setLifecycle(e.target.value)}>
            <option value="">Any stage</option>
            {Object.entries(LIFECYCLE).map(([k, v]) => (
              <option key={k} value={k}>
                {v}
              </option>
            ))}
          </select>
        </div>
        <div>
          <label htmlFor="f-conf" className="label">
            Confidence
          </label>
          <select id="f-conf" className="field" value={conf} onChange={(e) => setConf(e.target.value)}>
            <option value="any">Any</option>
            <option value="medium">Medium or better</option>
            <option value="high">High only</option>
          </select>
        </div>
      </div>
      {q.isPending && <p className="hint">Loading opportunities…</p>}
      {q.isError && (
        <p role="alert" className="text-danger">
          Could not load the Radar: {q.error.message}
        </p>
      )}
      {q.data?.items.length === 0 && (
        <div className="panel p-6">
          <p className="font-medium">No opportunities yet.</p>
          <p className="hint mt-1">Turn on a source. Items are labelled and scored every few minutes after collection.</p>
        </div>
      )}
      {!!q.data?.items.length && (
        <ul className="panel divide-y divide-line">
          {q.data.items.map((o) => (
            <li key={o.id} className="grid gap-2 p-4 sm:grid-cols-[auto_minmax(0,1fr)] sm:items-start sm:gap-4">
              <ScoreCell o={o} />
              <div className="min-w-0 space-y-1">
                <Link to={`/radar/${o.id}`} className="font-semibold hover:underline">
                  {o.title}
                </Link>
                <p className="flex flex-wrap items-center gap-x-3 gap-y-1">
                  <Measured stage={o.lifecycle} confidence={o.confidence_label} />
                  <span className="hint">{o.evidence_count} {o.evidence_count === 1 ? "item" : "items"}</span>
                  {o.stale && <span className="text-sm text-wait">Data over 48 h old</span>}
                  <Synthetic on={o.synthetic} />
                </p>
                {o.explanation && <p className="text-sm text-muted">{o.explanation}</p>}
              </div>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function Evidence({ items }: { items: { id?: string; url: string; title: string | null; views: number | null; ratio: number | null; creator?: string | null; published_at: string | null; synthetic: boolean }[] }) {
  return (
    <ul className="divide-y divide-line">
      {items.map((e) => (
        <li key={e.url} className="py-2 text-sm">
          <a href={safeHref(e.url)} target="_blank" rel="noreferrer" title={e.title ? undefined : e.url} className="font-medium underline">
            <bdi>{e.title ?? shortLink(e.url)}</bdi>
          </a>
          <span className="hint ml-2">
            {e.creator && (
              <>
                <bdi>{e.creator}</bdi> ·{" "}
              </>
            )}
            {viewCount(e.views)} · {fmtRatio(e.ratio)}
            {e.published_at ? ` · ${ist(e.published_at).split(",")[0]}` : ""}
          </span>{" "}
          <Synthetic on={e.synthetic} />
        </li>
      ))}
    </ul>
  );
}

function OpportunityDetail({ id }: { id: string }) {
  const qc = useQueryClient();
  const nav = useNavigate();
  const d = useQuery({
    queryKey: ["radar-item", id],
    queryFn: () => radar.get(id),
    // Poll while a brief is being written.
    refetchInterval: (q) => (q.state.data?.briefs.some((b) => b.status === "queued" || b.status === "running") ? 2000 : false),
  });
  const cluster = d.data?.opportunity.cluster_id;
  const ev = useQuery({
    queryKey: ["radar-evidence", cluster],
    enabled: !!cluster,
    queryFn: () => radar.search({ cluster_id: cluster, brand_id: d.data!.opportunity.brand_id, sort: "outlier", limit: 12 }),
  });
  const brief = useMutation({
    mutationFn: () => radar.brief(id),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["radar-item", id] }),
  });
  const [platform, setPlatform] = useState("youtube");
  const refresh = () => {
    void qc.invalidateQueries({ queryKey: ["radar-item", id] });
    void qc.invalidateQueries({ queryKey: ["radar"] });
  };
  const dismiss = useMutation({ mutationFn: () => radar.reject(id), onSuccess: refresh });
  const [slot, setSlot] = useState("");
  const plan = useMutation({ mutationFn: () => radar.plan(id, slot), onSuccess: refresh });
  const save = useMutation({
    mutationFn: () => radar.createIdea({ topic_id: id, platform: platform as "youtube" }),
    onSuccess: (idea) => nav(`/ideas/${idea.id}`),
  });
  if (d.isPending) return <p className="hint">Loading…</p>;
  if (d.isError) return <p role="alert" className="text-danger">{d.error.message}</p>;
  const o = d.data.opportunity;
  const latest = d.data.briefs[0];
  const comps = (o.components ?? {}) as Record<string, number | null>;
  return (
    <article aria-labelledby="opp-h" className="space-y-4">
      <Link to="/radar" className="hint inline-block underline">
        ← All opportunities
      </Link>
      <div className="panel space-y-3 p-5">
        <div className="flex flex-wrap items-center gap-3">
          <ScoreCell o={o} />
          <h2 id="opp-h" className="text-xl font-semibold">
            {o.title}
          </h2>
          <Synthetic on={o.synthetic} />
        </div>
        <p className="flex flex-wrap gap-x-3 text-sm">
          <Measured stage={o.lifecycle} confidence={o.confidence_label} />
          <span className="hint">
            {o.scoring_version ?? "not scored"}
            {o.measured_at ? ` · measured ${ist(o.measured_at)} IST` : ""}
          </span>
        </p>
        {o.explanation && <p className="text-sm">{o.explanation}</p>}
        {Object.keys(comps).length > 0 && (
          <dl className="grid grid-cols-2 gap-x-6 gap-y-1 text-sm wrap-break-word sm:grid-cols-3">
            {Object.entries(COMPONENT_NAMES).map(([k, name]) => (
              <div key={k} className="flex justify-between gap-2">
                <dt className="text-muted">{name}</dt>
                <dd className="shrink-0">{comps[k] == null ? "unknown" : `${Math.round((comps[k] as number) * 100)}%`}</dd>
              </div>
            ))}
          </dl>
        )}
        {cluster && (
          <Link to={`/radar/topics/${cluster}`} className="hint underline">
            Topic history
          </Link>
        )}
        {d.data.history.length > 1 && (
          <p className="hint">
            Score history: {d.data.history.slice(0, 8).reverse().map((h) => (h.score == null ? "–" : Math.round(h.score))).join(" → ")}
          </p>
        )}
      </div>

      <section aria-labelledby="ev-h" className="panel space-y-2 p-5">
        <h3 id="ev-h" className="font-semibold">
          Evidence
        </h3>
        {ev.isPending && cluster && <p className="hint">Loading…</p>}
        {ev.data && <Evidence items={ev.data.items} />}
      </section>

      <section aria-labelledby="brief-h" className="panel space-y-3 p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 id="brief-h" className="font-semibold">
            Brief
          </h3>
          <button className="btn-secondary" disabled={brief.isPending || latest?.status === "queued" || latest?.status === "running"} onClick={() => brief.mutate()}>
            {latest ? "Write a new brief" : "Write a brief"}
          </button>
        </div>
        {brief.isError && (
          <p role="alert" className="text-sm text-danger">
            {brief.error.message}
          </p>
        )}
        {!latest && <p className="hint">A brief is written only from the evidence above, and cites it.</p>}
        {latest && (latest.status === "queued" || latest.status === "running") && <p className="hint">Writing the brief…</p>}
        {latest?.status === "failed" && <p className="text-sm text-danger">The last brief failed. Try again.</p>}
        {latest?.result && (
          <div className="space-y-2 text-sm">
            <p>{latest.result.summary}</p>
            <p>
              <strong>Promise:</strong> {latest.result.audience_promise} · <strong>Format:</strong> {latest.result.format}
            </p>
            <h4 className="label">Angles</h4>
            <ul className="list-disc pl-5">
              {latest.result.angles?.map((a) => (
                <li key={a.angle}>
                  {a.angle} <span className="text-muted">({a.why_original})</span>
                </li>
              ))}
            </ul>
            {!!latest.result.limitations?.length && <p className="hint">Limits: {latest.result.limitations.join("; ")}</p>}
            <Synthetic on={latest.synthetic} />
          </div>
        )}
      </section>

      <section aria-labelledby="save-h" className="panel flex flex-wrap items-end gap-3 p-5">
        <h3 id="save-h" className="sr-only">
          Save as idea
        </h3>
        <div>
          <label htmlFor="idea-platform" className="label">
            Platform
          </label>
          <select id="idea-platform" className="field" value={platform} onChange={(e) => setPlatform(e.target.value)}>
            {["youtube", "instagram", "tiktok", "linkedin", "facebook"].map((p) => (
              <option key={p} value={p}>
                {PLATFORM[p] ?? p}
              </option>
            ))}
          </select>
        </div>
        <button className="btn-primary" disabled={save.isPending} onClick={() => save.mutate()}>
          Save as idea
        </button>
        {save.isError && (
          <p role="alert" className="text-sm text-danger">
            {save.error.message}
          </p>
        )}
      </section>

      <section aria-labelledby="act-h" className="panel space-y-3 p-5">
        <h3 id="act-h" className="font-semibold">
          Plan or dismiss
        </h3>
        {o.status !== "new" ? (
          <p className="hint">This opportunity is {o.status}.</p>
        ) : (
          <div className="flex flex-wrap items-end gap-3">
            <div>
              <label htmlFor="plan-date" className="label">
                Calendar date (IST)
              </label>
              <input id="plan-date" type="date" className="field" value={slot} onChange={(e) => setSlot(e.target.value)} />
            </div>
            <button className="btn-secondary" disabled={!slot || plan.isPending} onClick={() => plan.mutate()}>
              Plan it
            </button>
            <button className="btn-secondary" disabled={dismiss.isPending} onClick={() => dismiss.mutate()}>
              Dismiss
            </button>
          </div>
        )}
        {(plan.error ?? dismiss.error) && (
          <p role="alert" className="text-sm text-danger">
            {(plan.error ?? dismiss.error)!.message}
          </p>
        )}
        {plan.isSuccess && <p className="text-sm text-ok">On the calendar for {plan.data.slot_date}.</p>}
        <ReportBadData kind="radar" id={id} />
      </section>
    </article>
  );
}

const FEED_FILTERS: [key: string, label: string, options: [string, string][]][] = [
  ["window_days", "Published in the last", [["7", "7 days"], ["14", "14 days"], ["30", "30 days"], ["60", "60 days"], ["90", "90 days"]]],
  ["platform", "Platform", [["", "Any"], ["youtube", "YouTube"], ["instagram", "Instagram"], ["tiktok", "TikTok"]]],
  ["min_ratio", "Against usual", [["", "Clear outliers"], ["0", "Any score"], ["1.5", "1.5× or more"], ["3", "3× or more"], ["5", "5× or more"], ["10", "10× or more"]]],
  ["min_engagement", "Engagement", [["", "Any"], ["0.005", "0.5% or more"], ["0.01", "1% or more"], ["0.03", "3% or more"], ["0.05", "5% or more"]]],
  ["sort", "Order", [["", "Biggest outliers"], ["views", "Most views"], ["engagement", "Most engagement"], ["recent", "Newest"]]],
];

function Select({ id, label, value, onChange, children }: { id: string; label: string; value: string; onChange: (v: string) => void; children: ReactNode }) {
  return (
    <div className="max-w-full">
      <label htmlFor={id} className="label">
        {label}
      </label>
      <select id={id} className="field w-auto max-w-full" value={value} onChange={(e) => onChange(e.target.value)}>
        {children}
      </select>
    </div>
  );
}

/** The filters live in the address, so a filtered feed can be bookmarked, shared and saved by name. */
function FeedFilters() {
  const [params, setParams] = useSearchParams();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const creators = useQuery({ queryKey: ["external-creators", true], queryFn: () => radar.creators() });
  const user = me.data?.user_id ?? "";
  const { feeds, setFeeds } = useUi();
  const saved = feeds[user] ?? [];
  const [name, setName] = useState("");
  const [open, setOpen] = useState(false); // on a phone the filters would fill the first screen
  const lists = [...new Set(creators.data?.items.flatMap((c) => c.lists) ?? [])].sort();
  const list = params.get("list");
  const set = (changes: Record<string, string>) => {
    const next = new URLSearchParams(params);
    for (const [k, v] of Object.entries(changes)) {
      if (v) next.set(k, v);
      else next.delete(k);
    }
    setParams(next, { replace: true });
  };
  const typed = (key: string, label: string, props: { type: string; placeholder?: string }) => (
    <div>
      <label htmlFor={`f-${key}`} className="label">
        {label}
      </label>
      <input
        key={params.get(key) ?? ""}
        id={`f-${key}`}
        className="field w-40"
        min={0}
        maxLength={200}
        defaultValue={params.get(key) ?? ""}
        onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
        onBlur={(e) => e.target.value.trim() !== (params.get(key) ?? "") && set({ [key]: e.target.value.trim() })}
        {...props}
      />
    </div>
  );
  return (
    <div className="panel space-y-3 p-4">
      <button type="button" className="btn-secondary w-full sm:hidden" aria-expanded={open} aria-controls="feed-filters" onClick={() => setOpen(!open)}>
        {open ? "Hide filters" : "Filters"}
      </button>
      <div id="feed-filters" className={`flex-wrap items-end gap-3 sm:flex ${open ? "flex" : "hidden"}`}>
        <Select
          id="f-who"
          label="Creators"
          value={list ? `list:${list}` : params.get("tracked") ? "tracked" : ""}
          onChange={(v) => set({ tracked: v === "tracked" ? "true" : "", list: v.startsWith("list:") ? v.slice(5) : "" })}
        >
          <option value="">All collected</option>
          <option value="tracked">Watched</option>
          {[...new Set([...lists, ...(list ? [list] : [])])].map((l) => (
            <option key={l} value={`list:${l}`}>
              {l}
            </option>
          ))}
        </Select>
        {FEED_FILTERS.map(([key, label, options]) => (
          <Select key={key} id={`f-${key}`} label={label} value={params.get(key) ?? (key === "window_days" ? "7" : "")} onChange={(v) => set({ [key]: v })}>
            {options.map(([v, text]) => (
              <option key={v} value={v}>
                {text}
              </option>
            ))}
          </Select>
        ))}
        {typed("min_views", "Views at least", { type: "number" })}
        {typed("q", "Title or description has", { type: "search" })}
      </div>
      <form
        className={`flex-wrap items-center gap-2 sm:flex ${open ? "flex" : "hidden"}`}
        onSubmit={(e) => {
          e.preventDefault();
          const n = name.trim();
          setFeeds(user, [...saved.filter((f) => f[0] !== n), [n, params.toString()]]);
          setName("");
        }}
      >
        {saved.map(([n, query]) => (
          <span key={n} className="flex items-center rounded-full bg-raise text-sm">
            <button type="button" className="min-h-9 px-3 font-medium" aria-pressed={query === params.toString()} onClick={() => setParams(query)}>
              {n}
            </button>
            <button type="button" className="min-h-9 shrink-0 pr-3 text-muted" aria-label={`Remove the saved filter ${n}`} onClick={() => setFeeds(user, saved.filter((f) => f[0] !== n))}>
              ×
            </button>
          </span>
        ))}
        <input className="field w-48" aria-label="Name for these filters" placeholder="Name these filters" maxLength={40} value={name} onChange={(e) => setName(e.target.value)} />
        <button type="submit" className="btn-secondary" disabled={!name.trim() || !user}>
          Save filters
        </button>
        <span className="hint">Saved in this browser.</span>
      </form>
    </div>
  );
}

function Outliers() {
  const creatorId = useCreatorId();
  const [params] = useSearchParams();
  const query = { window_days: "7", ...Object.fromEntries(params), brand_id: creatorId || undefined };
  const q = useQuery({ queryKey: ["outliers", query], queryFn: () => radar.outliers(query) });
  return (
    <div className="space-y-4">
      <FeedFilters />
      {q.isPending && <p className="hint">Loading outliers…</p>}
      {q.isError && <p role="alert" className="text-danger">{q.error.message}</p>}
      {q.data?.items.length === 0 && (
        <div className="panel p-6">
          <p className="font-medium">No videos match these filters.</p>
          <p className="hint mt-1">An outlier needs at least 5 earlier videos from the same creator to compare against.</p>
        </div>
      )}
      {!!q.data?.items.length && (
        <div className="panel overflow-x-auto">
          <table className="w-full text-left text-sm wrap-break-word">
            <caption className="sr-only">Videos doing better than their creator's usual</caption>
            <thead className="text-muted">
              <tr>
                <th className="p-3 font-medium">Video</th>
                <th className="p-3 font-medium">Creator</th>
                <th className="p-3 text-right font-medium">Views</th>
                <th className="p-3 text-right font-medium">Engagement</th>
                <th className="p-3 font-medium">Trend</th>
                <th className="p-3 text-right font-medium">Against usual</th>
                <th className="p-3 font-medium">Published</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {q.data.items.map((o) => (
                <tr key={o.content_item_id}>
                  <td className="p-3">
                    <VideoCell video={o}>
                      {(text, look) => (
                        <Link to={`/radar/content/${o.content_item_id}`} state={{ feed: params.toString() }} className={look}>
                          {text}
                        </Link>
                      )}
                    </VideoCell>
                  </td>
                  <td className="p-3">
                    <CreatorCell name={o.creator} />
                  </td>
                  <td className="p-3 text-right tabular-nums">{fmtViews(o.score.latest_views)}</td>
                  <td className="p-3 text-right tabular-nums">{fmtShare(o.engagement_rate)}</td>
                  <td className="p-3">
                    <Sparkline points={(o.series ?? []) as [string, number][]} label={`Views over time for ${o.title ?? "this video"}`} />
                  </td>
                  <td className="p-3 text-right tabular-nums">
                    {fmtRatio(o.score.ratio)}
                    {o.score.matched_age_h != null && <span className="hint block">at {Math.round(o.score.matched_age_h)} h</span>}
                  </td>
                  <td className="p-3">{o.published_at ? ist(o.published_at).split(",")[0] : "unknown"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

function Discover() {
  const creatorId = useCreatorId();
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<"relevance" | "outlier" | "recent">("relevance");
  const s = useMutation({
    mutationFn: () => radar.search({ query: query.trim() || null, sort, brand_id: creatorId || null, limit: 25 }),
  });
  function submit(e: FormEvent) {
    e.preventDefault();
    s.mutate();
  }
  const items: EvidenceItem[] | undefined = s.data?.items;
  return (
    <div className="space-y-4">
      <form onSubmit={submit} className="panel flex flex-wrap items-end gap-3 p-4" role="search">
        <div className="min-w-56 flex-1">
          <label htmlFor="d-q" className="label">
            Search collected content
          </label>
          <input id="d-q" className="field" value={query} maxLength={200} placeholder="e.g. claude agents" onChange={(e) => setQuery(e.target.value)} />
        </div>
        <div>
          <label htmlFor="d-sort" className="label">
            Order
          </label>
          <select id="d-sort" className="field" value={sort} onChange={(e) => setSort(e.target.value as typeof sort)}>
            <option value="relevance">Best match</option>
            <option value="outlier">Biggest outliers</option>
            <option value="recent">Newest</option>
          </select>
        </div>
        <button type="submit" className="btn-primary" disabled={s.isPending}>
          Search
        </button>
      </form>
      <p className="hint">Searches only what your sources collected. At most 3 results per creator.</p>
      {s.isError && <p role="alert" className="text-danger">{s.error.message}</p>}
      {items?.length === 0 && <p className="hint">Nothing matches.</p>}
      {!!items?.length && (
        <div className="panel p-4">
          <Evidence items={items} />
        </div>
      )}
    </div>
  );
}

function ReportBadData({ kind, id }: { kind: "radar" | "content"; id: string }) {
  const [open, setOpen] = useState(false);
  const [reason, setReason] = useState("");
  const r = useMutation({ mutationFn: () => radar.report(kind, id, reason.trim()) });
  if (r.isSuccess) return <p className="text-sm text-ok">Thanks. A person will review the report.</p>;
  if (!open)
    return (
      <button className="hint underline" onClick={() => setOpen(true)}>
        Report bad data
      </button>
    );
  return (
    <form
      className="flex flex-wrap items-end gap-3"
      onSubmit={(e) => {
        e.preventDefault();
        r.mutate();
      }}
    >
      <div className="min-w-56 flex-1">
        <label htmlFor={`rep-${id}`} className="label">
          What looks wrong?
        </label>
        <input id={`rep-${id}`} className="field" value={reason} maxLength={1000} onChange={(e) => setReason(e.target.value)} />
      </div>
      <button type="submit" className="btn-secondary" disabled={reason.trim().length < 3 || r.isPending}>
        Send report
      </button>
      {r.isError && (
        <p role="alert" className="w-full text-sm text-danger">
          {r.error.message}
        </p>
      )}
    </form>
  );
}

/** What the AI reading suggests for each variable. Nothing is stored until a person saves it. */
function suggested(c: ContentDetail): Breakdown["variables"] {
  const a = (c.analysis?.result ?? {}) as Record<string, unknown>;
  const text = (v: unknown) => (typeof v === "string" ? v.replace(/\s+/g, " ").slice(0, 400) : undefined);
  return {
    topic: text(c.topics[0]?.name),
    angle: text(a.promise),
    hook_format: text(a.hook),
    story_format: Array.isArray(a.structure) ? text(a.structure.join(" → ")) : undefined,
    visual_format: typeof a.format === "string" ? text(a.format.replace(/_/g, " ")) : undefined,
  };
}

function BreakdownForm({ c }: { c: ContentDetail }) {
  const qc = useQueryClient();
  const [vars, setVars] = useState<Breakdown["variables"]>(c.breakdown?.variables ?? suggested(c));
  const [why, setWhy] = useState(c.breakdown?.why_it_worked ?? "");
  const save = useMutation({
    mutationFn: () => radar.saveBreakdown(c.id, { variables: vars, why_it_worked: why }),
    meta: { success: "Breakdown saved" },
    onSuccess: (breakdown) => qc.setQueryData(["content", c.id], (old: ContentDetail | undefined) => old && { ...old, breakdown }),
  });
  return (
    <form
      aria-labelledby="bk-h"
      className="panel space-y-3 p-5"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate();
      }}
    >
      <h3 id="bk-h" className="font-semibold">
        Breakdown
      </h3>
      <p className="hint">
        {c.breakdown ? "Confirmed by a person." : c.analysis ? "Filled in by AI and not confirmed. Watch the video, correct it, then save." : "Watch the video and note the seven variables."}
      </p>
      <div className="grid gap-3 md:grid-cols-2">
        {VARIABLES.map(([k, label, help]) => (
          <div key={k}>
            <label htmlFor={`bk-${k}`} className="label">
              {label}
            </label>
            <input id={`bk-${k}`} className="field" maxLength={400} placeholder={help} value={vars[k] ?? ""} onChange={(e) => setVars({ ...vars, [k]: e.target.value })} />
          </div>
        ))}
      </div>
      <div>
        <label htmlFor="bk-why" className="label">
          Why you think it worked
        </label>
        <textarea id="bk-why" className="field" maxLength={2000} value={why} onChange={(e) => setWhy(e.target.value)} />
      </div>
      {save.isError && <p role="alert" className="text-sm text-danger">{save.error.message}</p>}
      <button type="submit" className="btn-secondary" disabled={save.isPending}>
        Save breakdown
      </button>
    </form>
  );
}

function UseVideo({ c }: { c: ContentDetail }) {
  const nav = useNavigate();
  const creatorId = useCreatorId();
  const [platform, setPlatform] = useState<"youtube" | "instagram" | "tiktok">(c.platform === "instagram" || c.platform === "tiktok" ? c.platform : "youtube");
  const save = useMutation({
    mutationFn: () => radar.createIdea({ content_item_id: c.id, platform, ...(creatorId ? { brand_id: creatorId } : {}) }),
    onSuccess: (i) => nav(`/ideas/${i.id}`),
  });
  return (
    <section aria-label="Use this video" className="panel flex flex-wrap items-end gap-3 p-5">
      <Select id="uv-platform" label="Platform" value={platform} onChange={(v) => setPlatform(v as typeof platform)}>
        {["youtube", "instagram", "tiktok"].map((p) => (
          <option key={p} value={p}>
            {PLATFORM[p] ?? p}
          </option>
        ))}
      </Select>
      <button className="btn-primary" disabled={save.isPending} onClick={() => save.mutate()}>
        Save as idea
      </button>
      <Link to={`/swipe?${new URLSearchParams({ title: c.title ?? "", url: c.url })}`} className="btn-secondary">
        Save to swipe file
      </Link>
      <p className="hint w-full">The idea starts with the saved breakdown. The swipe file needs the transcript, which you paste yourself.</p>
      {save.isError && <p role="alert" className="text-sm text-danger">{save.error.message}</p>}
    </section>
  );
}

function ContentView({ id }: { id: string }) {
  const feed = (useLocation().state as { feed?: string } | null)?.feed;
  const d = useQuery({ queryKey: ["content", id], queryFn: () => radar.content(id) });
  if (d.isPending) return <p className="hint">Loading…</p>;
  if (d.isError) return <p role="alert" className="text-danger">{d.error.message}</p>;
  const c = d.data;
  const pts = c.metrics.filter((m) => m.views != null).map((m) => [m.captured_at, m.views as number] as [string, number]);
  const a = c.analysis?.result as Record<string, unknown> | undefined;
  const why = (a?.why_it_may_work ?? []) as { point?: string }[];
  const structure = (a?.structure ?? []) as string[];
  return (
    <article aria-labelledby="ci-h" className="space-y-4">
      <Link to={`/radar/outliers${feed ? `?${feed}` : ""}`} className="hint inline-block underline">
        ← Outliers
      </Link>
      <div className="panel space-y-2 p-5">
        <div className="flex flex-wrap items-center gap-3">
          <h2 id="ci-h" className="text-xl font-semibold">
            {c.title ?? shortLink(c.url)}
          </h2>
          <Synthetic on={c.synthetic} />
        </div>
        <p className="hint">
          {PLATFORM[c.platform] ?? c.platform}
          {c.published_at ? ` · published ${ist(c.published_at)} IST` : ""} ·{" "}
          <a href={safeHref(c.url)} target="_blank" rel="noreferrer" className="underline">
            Open the original
          </a>
        </p>
        <Sparkline points={pts} label={`Views over time: ${pts.map((p) => fmtViews(p[1])).join(", ")}`} />
        {c.metrics.length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm wrap-break-word">
              <caption className="sr-only">Metric readings</caption>
              <thead className="text-muted">
                <tr>
                  <th className="p-2 font-medium">Read at (IST)</th>
                  <th className="p-2 text-right font-medium">Views</th>
                  <th className="p-2 text-right font-medium">Likes</th>
                  <th className="p-2 text-right font-medium">Comments</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-line">
                {c.metrics.map((m) => (
                  <tr key={m.captured_at}>
                    <td className="p-2 whitespace-nowrap">{ist(m.captured_at)}</td>
                    <td className="p-2 text-right tabular-nums">{fmtViews(m.views)}</td>
                    <td className="p-2 text-right tabular-nums">{fmtViews(m.likes)}</td>
                    <td className="p-2 text-right tabular-nums">{fmtViews(m.comments)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
      <section aria-labelledby="an-h" className="panel space-y-2 p-5">
        <h3 id="an-h" className="font-semibold">
          Why it may have worked
        </h3>
        {!a ? (
          <p className="hint">No AI reading for this video. Clear outliers from the last 14 days get one by themselves; for others, fill in the breakdown below.</p>
        ) : (
          <div className="space-y-2 text-sm">
            {typeof a.format === "string" && (
              <p>
                <strong>Format:</strong> {a.format.replace(/_/g, " ")}
              </p>
            )}
            {typeof a.hook === "string" && (
              <p>
                <strong>Hook:</strong> {a.hook}
              </p>
            )}
            {typeof a.promise === "string" && (
              <p>
                <strong>Promise:</strong> {a.promise}
              </p>
            )}
            {structure.length > 0 && (
              <p>
                <strong>Structure:</strong> {structure.join(" → ")}
              </p>
            )}
            {why.length > 0 && (
              <ul className="list-disc pl-5">
                {why.map((w, i) => (
                  <li key={i}>{w.point}</li>
                ))}
              </ul>
            )}
            <p className="hint">A reading of the evidence, not a measured cause.</p>
            <Synthetic on={c.analysis?.synthetic} />
          </div>
        )}
      </section>
      <BreakdownForm key={id} c={c} />
      <UseVideo c={c} />
      <CollectionPicker item={id} />
      <div className="panel p-5">
        <ReportBadData kind="content" id={id} />
      </div>
    </article>
  );
}

function Topics() {
  const q = useQuery({ queryKey: ["clusters"], queryFn: radar.clusters });
  if (q.isPending) return <p className="hint">Loading topics…</p>;
  if (q.isError) return <p role="alert" className="text-danger">{q.error.message}</p>;
  if (!q.data.items.length) return <p className="hint">No topics yet. Collected items are grouped into topics every few minutes.</p>;
  return (
    <ul className="panel divide-y divide-line">
      {q.data.items.map((c) => (
        <li key={c.id} className="flex flex-wrap items-center justify-between gap-3 p-4">
          <Link to={`/radar/topics/${c.id}`} className="font-medium hover:underline">
            {c.name}
          </Link>
          <span className="hint">
            {LIFECYCLE[c.lifecycle] ?? c.lifecycle} · {c.items} {c.items === 1 ? "item" : "items"}
          </span>
        </li>
      ))}
    </ul>
  );
}

function TopicView({ id }: { id: string }) {
  const q = useQuery({ queryKey: ["cluster", id], queryFn: () => radar.cluster(id) });
  if (q.isPending) return <p className="hint">Loading…</p>;
  if (q.isError) return <p role="alert" className="text-danger">{q.error.message}</p>;
  const c = q.data;
  return (
    <article aria-labelledby="tc-h" className="space-y-4">
      <Link to="/radar/topics" className="hint inline-block underline">
        ← All topics
      </Link>
      <div className="panel space-y-2 p-5">
        <h2 id="tc-h" className="text-xl font-semibold">
          {c.name}
        </h2>
        <p className="hint">
          {LIFECYCLE[c.lifecycle] ?? c.lifecycle} · {c.items} {c.items === 1 ? "item" : "items"} · first seen {ist(c.created_at)} IST
        </p>
        {c.opportunities.map((o) => (
          <Link key={o.id} to={`/radar/${o.id}`} className="mr-3 text-sm underline">
            Opportunity ({o.status})
          </Link>
        ))}
      </div>
      <section aria-labelledby="th-h" className="panel overflow-x-auto p-5">
        <h3 id="th-h" className="mb-2 font-semibold">
          Score history
        </h3>
        {!c.history.length ? (
          <p className="hint">Not scored yet.</p>
        ) : (
          <table className="w-full text-left text-sm wrap-break-word">
            <thead className="text-muted">
              <tr>
                <th className="p-2 font-medium">Measured (IST)</th>
                <th className="p-2 font-medium">Platform</th>
                <th className="p-2 text-right font-medium">Score</th>
                <th className="p-2 font-medium">Confidence</th>
                <th className="p-2 font-medium">Stage</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {c.history.slice(0, 30).map((h) => (
                <tr key={`${h.computed_at}-${h.platform}-${h.brand_id}`}>
                  <td className="p-2 whitespace-nowrap">{ist(h.computed_at)}</td>
                  <td className="p-2">{PLATFORM[h.platform] ?? h.platform}</td>
                  <td className="p-2 text-right tabular-nums">{h.score == null ? "–" : Math.round(h.score)}</td>
                  <td className="p-2">
                    <Confidence label={h.confidence_label} />
                  </td>
                  <td className="p-2">{LIFECYCLE[h.lifecycle] ?? h.lifecycle}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>
    </article>
  );
}

export function RadarPage() {
  const { id } = useParams();
  const { pathname } = useLocation();
  const current = pathname.startsWith("/radar/content")
    ? "/radar/outliers"
    : (VIEWS.find(([to]) => to !== "/radar" && pathname.startsWith(to))?.[0] ?? "/radar");
  const body =
    current === "/radar/outliers" ? (
      id ? <ContentView id={id} /> : <Outliers />
    ) : current === "/radar/discover" ? (
      <Discover />
    ) : current === "/radar/topics" ? (
      id ? <TopicView id={id} /> : <Topics />
    ) : current === "/radar/collections" ? (
      id ? <CollectionView key={id} id={id} /> : <Collections />
    ) : current === "/radar/weekly" ? (
      <Weekly />
    ) : id ? (
      <OpportunityDetail id={id} />
    ) : (
      <Opportunities />
    );
  return (
    <section aria-labelledby="radar-h" className="space-y-6 wrap-anywhere">
      <Header current={current} />
      {body}
    </section>
  );
}
