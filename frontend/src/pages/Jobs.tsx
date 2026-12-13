import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { CalendarDays, CircleCheck, Layers, Play, Plus, Radar, Search as SearchIcon, Sparkles, type LucideIcon } from "lucide-react";
import { useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { endpoints, ist, type Job } from "../api/client";
import { useCreatorId } from "../creator";
import { StageStrip, statesFromStatus } from "../components/StageStrip";
import { StatusBadge } from "../components/StatusBadge";
import { Kpi } from "../components/ui/kpi";
import { ViewTabs } from "../components/ui/view-tabs";

const PAGE = 20;

/** Board columns, in pipeline order. A video sits in exactly one. */
const COLUMNS: [string, string[]][] = [
  ["Research", ["DRAFT", "RESEARCH"]],
  ["Script", ["SCRIPT"]],
  ["Storyboard", ["STORYBOARD"]],
  ["Production", ["ASSETS", "RENDER"]],
  ["Quality check", ["QC"]],
  ["Approval", ["AWAITING_APPROVAL", "REVISION_REQUIRED"]],
  ["Scheduled", ["APPROVED", "SCHEDULED"]],
  ["Published", ["PUBLISHED"]],
  ["Needs attention", ["FAILED", "PUBLISH_UNKNOWN"]],
];

function Board({ creatorId }: { creatorId: string }) {
  // shortcut: the board shows the newest 100 videos, page it when a workspace has more in flight.
  const q = useQuery({ queryKey: ["jobs", "board", creatorId], queryFn: () => endpoints.listJobs(100, 0, creatorId), refetchInterval: 5000 });
  if (q.isPending) return <p className="hint">Loading the board…</p>;
  if (q.isError)
    return (
      <p role="alert" className="text-danger">
        Could not load the board: {q.error.message}
      </p>
    );
  const jobs = q.data.items.filter((j) => j.status !== "CANCELLED");
  const why = (j: Job) => {
    const stage = (j.error as { stage?: string } | null)?.stage;
    return j.status === "FAILED" ? `Failed${stage ? ` at ${stage}` : ""}` : j.status === "PUBLISH_UNKNOWN" ? "Publish result unknown" : null;
  };
  return (
    <>
      <div className="flex gap-3 overflow-x-auto pb-2">
        {COLUMNS.map(([name, statuses]) => {
          const items = jobs.filter((j) => statuses.includes(j.status));
          const id = `col-${name.replace(/\W+/g, "-")}`;
          return (
            <section key={name} aria-labelledby={id} className="w-56 shrink-0 space-y-2 rounded-lg border border-line bg-well p-3">
              <h2 id={id} className="section-label flex justify-between">
                {name}
                <span aria-hidden="true" className="tabular-nums">
                  {items.length}
                </span>
              </h2>
              {items.length === 0 && <p className="hint text-xs">None</p>}
              {items.map((j) => (
                <Link key={j.id} to={`/jobs/${j.id}`} className="panel press block space-y-1 p-3 hover:border-action">
                  <span className="block text-sm font-medium">{j.topic}</span>
                  <span className="hint block text-xs">
                    v{j.version} · {j.target_seconds}s
                  </span>
                  {why(j) && <span className="block text-xs font-medium text-danger">{why(j)}</span>}
                </Link>
              ))}
            </section>
          );
        })}
      </div>
      {q.data.total > q.data.items.length && <p className="hint">Showing the newest {q.data.items.length} of {q.data.total} videos.</p>}
    </>
  );
}

/** Status tabs over the loaded videos, in pipeline order. */
const TABS: [string, string, string[] | null][] = [
  ["all", "All videos", null],
  ["making", "In production", ["DRAFT", "RESEARCH", "SCRIPT", "STORYBOARD", "ASSETS", "RENDER", "QC"]],
  ["review", "Waiting for you", ["AWAITING_APPROVAL", "REVISION_REQUIRED"]],
  ["scheduled", "Scheduled", ["APPROVED", "SCHEDULED"]],
  ["published", "Published", ["PUBLISHED"]],
  ["failed", "Needs attention", ["FAILED", "PUBLISH_UNKNOWN"]],
];
const SORTS: [string, string, (a: Job, b: Job) => number][] = [
  ["recent", "Recent", (a, b) => b.created_at.localeCompare(a.created_at)],
  ["oldest", "Oldest", (a, b) => a.created_at.localeCompare(b.created_at)],
  ["updated", "Last change", (a, b) => b.updated_at.localeCompare(a.updated_at)],
  ["topic", "Topic", (a, b) => a.topic.localeCompare(b.topic)],
];
const WAYS: [string, string, string, LucideIcon][] = [
  ["/jobs/new", "Video from a topic", "Research → Script → Voice and visuals → Render → Review", Play],
  ["/radar", "Video from a trend", "Pick a rising topic on Trend Radar, then make it", Radar],
  ["/skills", "Draft with an agent", "Hooks, captions, carousels and plans for review", Sparkles],
];

function JobsList({ creatorId }: { creatorId: string }) {
  // shortcut: tabs, search and sort work on the newest 100 videos, add server-side filters when a workspace has more.
  const q = useQuery({ queryKey: ["jobs", "list", creatorId], queryFn: () => endpoints.listJobs(100, 0, creatorId), placeholderData: keepPreviousData, refetchInterval: 5000 });
  const [tab, setTab] = useState("all");
  const [term, setTerm] = useState("");
  const [sort, setSort] = useState("recent");
  const [page, setPage] = useState(0);
  const items = q.data?.items.filter((j) => j.status !== "CANCELLED") ?? [];
  const inTab = (id: string) => items.filter((j) => !TABS.find(([k]) => k === id)?.[2] || TABS.find(([k]) => k === id)![2]!.includes(j.status));
  const t = term.trim().toLowerCase();
  const rows = inTab(tab)
    .filter((j) => !t || j.topic.toLowerCase().includes(t))
    .sort(SORTS.find(([k]) => k === sort)![2]);
  const shown = rows.slice(page * PAGE, page * PAGE + PAGE);
  const finished = items.filter((j) => ["PUBLISHED", "FAILED"].includes(j.status));
  const rate = finished.length ? `${Math.round((items.filter((j) => j.status === "PUBLISHED").length / finished.length) * 100)}%` : null;
  const reset = () => setPage(0);
  return (
    <>
      <ul aria-label="Pipeline numbers" className="grid grid-cols-2 gap-3 sm:gap-4 xl:grid-cols-4">
        <Kpi icon={Play} hue="blue" label="In production" value={q.data ? inTab("making").length : null} />
        <Kpi icon={Layers} hue="lime" label="Videos in total" value={q.data ? items.length : null} />
        <Kpi icon={CalendarDays} hue="action" label="Scheduled" value={q.data ? inTab("scheduled").length : null} />
        <Kpi icon={CircleCheck} hue="lime" label="Published of finished" value={rate} />
      </ul>
      <div className="grid gap-5 xl:grid-cols-[minmax(0,26rem)_1fr]">
        <section aria-labelledby="jobs-create" className="relative overflow-hidden rounded-2xl border border-line bg-gradient-to-br from-raise to-[color-mix(in_srgb,var(--color-highlight)_18%,var(--color-surface))] p-6">
          <Sparkles aria-hidden="true" className="size-7 text-action" />
          <h2 id="jobs-create" className="mt-3 text-xl font-bold">
            Create a video with agents
          </h2>
          <p className="mt-1 text-[15px] text-muted">Give a topic and the agents research, script, voice and render it. You approve before anything is published.</p>
          <Link to="/jobs/new" className="btn-primary mt-5">
            <Sparkles aria-hidden="true" className="size-4" />
            Start a video
          </Link>
        </section>
        <section aria-labelledby="jobs-ways" className="panel p-5">
          <h2 id="jobs-ways" className="text-lg font-bold">
            Ways to start
          </h2>
          <ul className="mt-4 grid gap-4 md:grid-cols-3">
            {WAYS.map(([to, name, about, Icon]) => (
              <li key={to} className="flex flex-col gap-3 rounded-xl border border-line p-4">
                <div className="flex items-start gap-3">
                  <span className="icon-chip size-10 rounded-lg">
                    <Icon aria-hidden="true" className="size-5" />
                  </span>
                  <div className="min-w-0">
                    <h3 className="font-semibold">{name}</h3>
                    <p className="text-sm text-muted">{about}</p>
                  </div>
                </div>
                <Link to={to} className="btn-secondary mt-auto self-center">
                  Start
                </Link>
              </li>
            ))}
          </ul>
        </section>
      </div>
      <section aria-labelledby="jobs-list" className="panel min-w-0 p-5">
        <div className="flex flex-wrap items-center gap-3">
          <h2 id="jobs-list" className="mr-2 text-2xl font-bold">
            Videos
          </h2>
          <div role="group" aria-label="Filter by status" className="flex flex-wrap gap-1.5">
            {TABS.map(([id, name]) => (
              <button key={id} type="button" className="chip min-h-8 px-3 text-[13px]" aria-pressed={tab === id} onClick={() => (setTab(id), reset())}>
                {name}
                <span className="rounded-full bg-well px-1.5 text-xs tabular-nums">{inTab(id).length}</span>
              </button>
            ))}
          </div>
          <div className="ml-auto flex flex-wrap gap-2">
            <div className="relative">
              <SearchIcon aria-hidden="true" className="pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2 text-muted" />
              <input type="search" aria-label="Search videos" placeholder="Search videos…" className="field mt-0 min-h-10 w-56 rounded-xl pl-10" value={term} onChange={(e) => (setTerm(e.target.value), reset())} />
            </div>
            <label>
              <span className="sr-only">Sort videos</span>
              <select className="field mt-0 min-h-10 w-auto rounded-xl pr-9 text-sm font-medium" value={sort} onChange={(e) => setSort(e.target.value)}>
                {SORTS.map(([k, name]) => (
                  <option key={k} value={k}>
                    Sort: {name}
                  </option>
                ))}
              </select>
            </label>
          </div>
        </div>
        <div className="mt-4">
          {q.isPending && <p className="hint">Loading videos…</p>}
          {q.isError && (
            <p role="alert" className="text-danger">
              Could not load videos: {q.error.message}
            </p>
          )}
        </div>
        {q.data && items.length === 0 && (
          <div className="space-y-3 py-4">
            <p className="font-medium">No videos yet.</p>
            <p className="hint">Start with a topic you know well. Research, script, voice and render run on their own.</p>
            <Link to="/jobs/new" className="btn-primary">
              Create your first video
            </Link>
          </div>
        )}
        {items.length > 0 && (
          <>
            {/* relative: keeps the visually hidden header inside the scroller instead of widening the page. */}
            <div className="relative overflow-x-auto">
              <table className="w-full min-w-[760px] text-left text-sm">
                <thead className="border-b border-line text-[13px] text-muted">
                  <tr>
                    <th scope="col" className="py-3 pr-3 font-medium">Video</th>
                    <th scope="col" className="px-3 py-3 font-medium">Stages</th>
                    <th scope="col" className="px-3 py-3 font-medium">Status</th>
                    <th scope="col" className="px-3 py-3 font-medium">Platforms</th>
                    <th scope="col" className="px-3 py-3 font-medium">Created</th>
                    <th scope="col" className="py-3 pl-3 font-medium"><span className="sr-only">Open</span></th>
                  </tr>
                </thead>
                <tbody>
                  {shown.map((j) => (
                    <tr key={j.id} className="border-b border-line last:border-0 hover:bg-well">
                      <td className="py-3 pr-3">
                        <Link to={`/jobs/${j.id}`} className="flex items-center gap-3">
                          <span className="icon-chip size-10 rounded-lg">
                            <Play aria-hidden="true" className="size-4" />
                          </span>
                          <span className="min-w-0">
                            <span className="block max-w-[22rem] truncate font-semibold">{j.topic}</span>
                            <span className="hint block text-xs">v{j.version} · {j.target_seconds}s</span>
                          </span>
                        </Link>
                      </td>
                      <td className="w-48 px-3 py-3">
                        <StageStrip compact states={statesFromStatus(j.status, (j.error as { stage?: string } | null)?.stage)} />
                      </td>
                      <td className="px-3 py-3">
                        <StatusBadge status={j.status} />
                      </td>
                      <td className="px-3 py-3 text-muted">{j.platforms.join(", ") || "—"}</td>
                      <td className="px-3 py-3 whitespace-nowrap text-muted">{ist(j.created_at)}</td>
                      <td className="py-3 pl-3 text-right">
                        <Link to={`/jobs/${j.id}`} aria-label={`Open ${j.topic}`} className="inline-grid size-9 place-items-center rounded-lg border border-line text-action hover:bg-raise">
                          <Play aria-hidden="true" className="size-4" fill="currentColor" />
                        </Link>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            {rows.length === 0 && <p className="hint py-4">No video matches.</p>}
            <nav aria-label="Pages" className="mt-4 flex flex-wrap items-center justify-between gap-3 text-sm">
              <span className="text-muted">
                {rows.length ? `${page * PAGE + 1}–${Math.min(page * PAGE + PAGE, rows.length)} of ${rows.length}` : "0"}
                {q.data && q.data.total > q.data.items.length && ` · newest ${q.data.items.length} of ${q.data.total} loaded`}
              </span>
              <span className="flex gap-2">
                <button className="btn-secondary" disabled={page === 0} onClick={() => setPage(page - 1)}>
                  Previous
                </button>
                <button className="btn-secondary" disabled={(page + 1) * PAGE >= rows.length} onClick={() => setPage(page + 1)}>
                  Next
                </button>
              </span>
            </nav>
          </>
        )}
      </section>
    </>
  );
}

export function JobsPage() {
  const creatorId = useCreatorId();
  const board = useSearchParams()[0].get("view") === "board";
  return (
    <section aria-labelledby="jobs-h" className="space-y-6">
      <header className="flex flex-wrap items-end justify-between gap-3">
        <div>
                    <p className="eyebrow">Content Pipeline</p>
                    <h1 id="jobs-h" className="page-title">
            Make videos with AI agents
          </h1>
          <p className="mt-1 text-[15px] text-muted">Each video starts from one topic and moves through research, script, voice and render on its own.</p>
        </div>
        <div className="flex flex-wrap items-center gap-3">
          <ViewTabs
            views={[
              ["/jobs", "List"],
              ["/jobs?view=board", "Board"],
            ]}
            current={board ? "/jobs?view=board" : "/jobs"}
          />
          <Link to="/jobs/new" className="btn-primary">
            <Plus aria-hidden="true" className="size-4" />
            New video
          </Link>
        </div>
      </header>
      {board ? <Board creatorId={creatorId} /> : <JobsList creatorId={creatorId} />}
    </section>
  );
}
