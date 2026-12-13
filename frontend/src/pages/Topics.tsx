import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router-dom";
import { endpoints, ist, type Topic } from "../api/client";
import { useCreatorId } from "../creator";
import { safeHref } from "../lib/utils";

const TABS = [
  { id: "new", name: "New" },
  { id: "planned", name: "Planned" },
  { id: "used", name: "Used" },
  { id: "rejected", name: "Rejected" },
] as const;

/** Spec §7 weights, in the operator's words. */
const DIMENSIONS = [
  ["relevance", "Relevance", 25],
  ["business", "Business value", 20],
  ["momentum", "Momentum", 15],
  ["originality", "Originality", 15],
  ["feasibility", "Feasibility", 10],
  ["monetization", "Monetization", 15],
] as const;

function TopicRow({ t, who }: { t: Topic; who?: string }) {
  const qc = useQueryClient();
  const act = useMutation({
    mutationFn: (a: "reject" | "restore") => endpoints.setTopic(t.id, a),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["topics"] }),
  });
  return (
    <li aria-label={who ? `${t.title}, for ${who}` : t.title} className="grid gap-3 p-4 sm:grid-cols-[minmax(0,1fr)_auto] sm:items-start">
      <div className="min-w-0 space-y-2">
        <div className="flex items-center gap-3">
          <span className="w-10 shrink-0 text-xl font-bold">{Math.round(t.score)}</span>
          <div
            role="meter"
            aria-label="Score"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(t.score)}
            className="h-1.5 w-24 shrink-0 overflow-hidden rounded-full bg-line"
          >
            <div className="h-full bg-ink" style={{ width: `${t.score}%` }} />
          </div>
          <p className="min-w-0 font-semibold">{t.title}</p>
        </div>
        {who && <p className="text-sm font-medium text-olive">For {who}</p>}
        <p className="hint">
          {DIMENSIONS.map(([k, name]) => `${name.split(" ")[0]} ${t.scores[k] ?? "?"}`).join(" · ")}
        </p>
        <p className="text-sm">{t.rationale}</p>
        <p className="hint">
          {t.sources.map((s, i) => (
            <span key={s.url}>
              {i > 0 ? ", " : ""}
              <a href={safeHref(s.url)} target="_blank" rel="noreferrer" className="underline">
                {s.title}
              </a>{" "}
              · {s.source_name}
              {s.published_at ? ` (${ist(s.published_at).split(",")[0]})` : ""}
            </span>
          ))}
          {t.synthetic && <span className="ml-2 rounded-full bg-wait-bg px-2 text-xs text-wait">practice data</span>}
        </p>
        {act.isError && (
          <p role="alert" className="text-sm text-danger">
            {act.error.message}
          </p>
        )}
      </div>
      {t.status === "new" && (
        <div className="flex flex-wrap gap-2">
          <Link className="btn-primary" to={`/jobs/new?${new URLSearchParams({ topic: t.title, creator: t.brand_id })}`}>
            Make a video
          </Link>
          <button className="btn-secondary" disabled={act.isPending} onClick={() => act.mutate("reject")}>
            Reject
          </button>
        </div>
      )}
      {t.status === "rejected" && (
        <button className="btn-secondary" disabled={act.isPending} onClick={() => act.mutate("restore")}>
          Restore
        </button>
      )}
    </li>
  );
}

export function TopicsPage() {
  const [tab, setTab] = useState<(typeof TABS)[number]["id"]>("new");
  const q = useQuery({ queryKey: ["topics", tab], queryFn: () => endpoints.topics(tab === "new" ? undefined : tab) });
  // A topic belongs to one creator: the same idea found for two creators is two topics.
  const creatorId = useCreatorId();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const names: Record<string, string> = Object.fromEntries((me.data?.brands ?? []).map((b) => [b.id, b.name]));
  const items = q.data?.items.filter((t) => (tab !== "new" || t.status === "new") && (!creatorId || t.brand_id === creatorId));
  return (
    <section aria-labelledby="topics-h" className="space-y-6">
      <header>
        <p className="eyebrow">Intelligence</p>
        <h1 id="topics-h" className="page-title">
          Topics
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">
          {creatorId ? `Showing ${names[creatorId] ?? "one creator"}.` : "Showing all creators."} Found daily and scored out of 100: {DIMENSIONS.map(([, n, w]) => `${n.toLowerCase()} ${w}%`).join(", ")}. The
          best new topics fill the calendar.
        </p>
      </header>
      <div role="tablist" aria-label="Topic status" className="flex flex-wrap gap-1">
        {TABS.map((x) => (
          <button
            key={x.id}
            role="tab"
            aria-selected={tab === x.id}
            className={`min-h-11 rounded-md px-3 text-sm font-medium ${tab === x.id ? "is-active" : "text-muted hover:bg-raise hover:text-ink"}`}
            onClick={() => setTab(x.id)}
          >
            {x.name}
          </button>
        ))}
      </div>
      {q.isPending && <p className="hint">Loading topics…</p>}
      {q.isError && (
        <p role="alert" className="text-danger">
          Could not load topics: {q.error.message}
        </p>
      )}
      {items && items.length === 0 && (
        <div className="panel p-6">
          <p className="font-medium">No {TABS.find((x) => x.id === tab)!.name.toLowerCase()} topics.</p>
          {tab === "new" && <p className="hint mt-1">Discovery runs once a day per brand; new ideas appear here.</p>}
        </div>
      )}
      {items && items.length > 0 && (
        <ul className="panel divide-y divide-line">
          {items.map((t) => (
            <TopicRow key={t.id} t={t} who={names[t.brand_id]} />
          ))}
        </ul>
      )}
    </section>
  );
}
