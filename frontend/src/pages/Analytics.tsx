import { useQuery } from "@tanstack/react-query";
import { ChartColumn, CircleCheck, Clock, Database, Eye, Heart, Layers, Send, Sparkles, TrendingUp, Users, Zap } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router-dom";
import { useModules } from "../modules";
import { endpoints, inr, ist, PLATFORM, type PostAnalytics, type SkillRun } from "../api/client";
import { saveCsv, toCsv } from "../lib/csv";
import { BarChart, Donut, TrendChart } from "../components/ui/chart";
import { Bars, HUES, Kpi, Spark } from "../components/ui/kpi";
import { useCreatorId } from "../creator";

const WINDOWS: [string, string][] = [
  ["d1", "Day 1"],
  ["d3", "Day 3"],
  ["d7", "Day 7"],
  ["d30", "Day 30"],
];
const METRICS: [string, string][] = [
  ["views", "Views"],
  ["likes", "Likes"],
  ["comments", "Comments"],
  ["shares", "Shares"],
  ["saves", "Saves"],
  ["avg_view_seconds", "Avg. watch (s)"],
];
const num = new Intl.NumberFormat("en-IN");

/** One row per post and measured window. A number the platform did not report stays blank, never zero. */
export function reportCsv(posts: PostAnalytics[]): string {
  const rows = [["Video", "Platform", "Published (UTC)", "After", ...METRICS.map(([, l]) => l), "Leads", "Numbers"]];
  for (const p of posts)
    for (const [w, label] of WINDOWS) {
      const s = p.snapshots.find((x) => x.window === w);
      if (s) rows.push([p.topic, p.platform, p.published_at, label, ...METRICS.map(([k]) => (k in s.metrics ? String(s.metrics[k]) : "")), String(p.leads), s.synthetic ? "test" : s.source]);
    }
  return toCsv(rows);
}

/** The newest window measured for a post, so totals never mix day 1 of one post with day 30 of another unknowingly. */
const latest = (p: PostAnalytics) => [...WINDOWS].reverse().map(([w]) => p.snapshots.find((x) => x.window === w)).find(Boolean);

/** Sum of one metric over the posts that reported it; null when none did (shown as a dash, not zero). */
function total(posts: PostAnalytics[], keys: string[]): number | null {
  const got = posts.map(latest).flatMap((s) => (s ? keys.filter((k) => k in s.metrics).map((k) => s.metrics[k]) : []));
  return got.length ? got.reduce((a, b) => a + b, 0) : null;
}

function Summary({ posts }: { posts: PostAnalytics[] }) {
  const views = posts.map((p) => [p, latest(p)?.metrics.views] as const);
  const max = Math.max(1, ...views.map(([, v]) => v ?? 0));
  const fmt = (n: number | null) => (n == null ? null : num.format(n));
  return (
    <>
      <ul aria-label="Totals" className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        <Kpi icon={Send} label="Published videos" value={posts.length} />
        <Kpi icon={Eye} label="Views, latest count" value={fmt(total(posts, ["views"]))} />
        <Kpi icon={Heart} label="Likes, comments, shares, saves" value={fmt(total(posts, ["likes", "comments", "shares", "saves"]))} />
        <Kpi icon={Users} label="Leads" value={num.format(posts.reduce((n, p) => n + p.leads, 0))} />
      </ul>
      <section aria-labelledby="views-h" className="panel space-y-4 p-5">
        <h2 id="views-h" className="text-lg font-semibold">
          Views by video
        </h2>
        <ul className="space-y-3">
          {views.map(([p, v]) => (
            <li key={p.post_id} className="grid gap-1 sm:grid-cols-[minmax(0,14rem)_1fr_auto] sm:items-center sm:gap-4">
              <span className="truncate text-sm font-medium">{p.topic}</span>
              <span aria-hidden="true" className="h-2.5 overflow-hidden rounded-full bg-well">
                <span className="block h-full rounded-full bg-highlight" style={{ width: `${((v ?? 0) / max) * 100}%` }} />
              </span>
              <span className="text-sm tabular-nums text-muted">{v == null ? "not reported" : `${num.format(v)} views`}</span>
            </li>
          ))}
        </ul>
      </section>
    </>
  );
}

function PostCard({ p }: { p: PostAnalytics }) {
  const name = PLATFORM[p.platform] ?? p.platform;
  const headingId = `post-${p.post_id}`;
  return (
    <article aria-labelledby={headingId} className="panel space-y-4 p-5">
      <header className="flex flex-wrap items-baseline justify-between gap-2">
        <div>
          <h2 id={headingId} className="text-lg font-semibold">
            <Link to={`/jobs/${p.job_id}`} className="underline-offset-4 hover:underline">
              {p.topic}
            </Link>
          </h2>
          <p className="hint">
            {name}, published {ist(p.published_at)} IST
            {p.synthetic && (
              <span className="ml-2 rounded-full bg-wait-bg px-2 text-xs text-wait">test numbers, not from {name}</span>
            )}
          </p>
        </div>
        <p className="text-sm font-semibold">{p.leads === 1 ? "1 lead" : `${p.leads} leads`}</p>
      </header>
      <div className="overflow-x-auto">
        <table className="w-full text-left text-sm">
          <thead className="text-xs text-muted">
            <tr>
              <th scope="col" className="px-3 py-2 font-medium">
                After
              </th>
              {METRICS.map(([, label]) => (
                <th key={label} scope="col" className="px-3 py-2 font-medium">
                  {label}
                </th>
              ))}
              <th scope="col" className="px-3 py-2 font-medium">
                Compared with your other posts
              </th>
            </tr>
          </thead>
          <tbody>
            {WINDOWS.map(([w, label]) => {
              const s = p.snapshots.find((x) => x.window === w);
              const b = p.baselines.find((x) => x.window === w);
              return (
                <tr key={w} className="border-t border-line">
                  <th scope="row" className="px-3 py-2 font-medium whitespace-nowrap">
                    {label}
                  </th>
                  {s ? (
                    METRICS.map(([k]) => (
                      <td key={k} className="px-3 py-2 whitespace-nowrap">
                        {k in s.metrics ? num.format(s.metrics[k]) : <span className="text-muted">not reported</span>}
                      </td>
                    ))
                  ) : (
                    <td colSpan={METRICS.length} className="px-3 py-2 text-muted">
                      Not yet
                    </td>
                  )}
                  <td className="px-3 py-2 whitespace-nowrap">
                    {b?.vs_typical != null ? (
                      `${b.vs_typical.toFixed(1)}× your typical reel`
                    ) : b && b.median_views == null ? (
                      <span className="text-muted">Needs 3 other posts ({b.sample} so far)</span>
                    ) : (
                      <span className="text-muted">—</span>
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      <p className="hint">
        Links in the description carry <code>{p.utm.utm_campaign}</code>, so a lead from a form or CRM is credited to this
        video.
      </p>
    </article>
  );
}

const dayAgo = (k: number) => new Date(Date.now() - k * 86400000).toISOString().slice(0, 10);
const secs = (r: SkillRun) => (r.started_at && r.finished_at ? (Date.parse(r.finished_at) - Date.parse(r.started_at)) / 1000 : null);
const mean = (xs: number[]) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : null);
const fmtSecs = (s: number | null) => (s == null ? null : s < 90 ? `${Math.round(s)}s` : `${Math.round(s / 60)}m`);
const isDone = (r: SkillRun) => r.status === "succeeded" || r.status === "failed";
const rateOf = (rs: SkillRun[]) => {
  const d = rs.filter(isDone);
  return d.length ? (d.filter((r) => r.status === "succeeded").length / d.length) * 100 : null;
};
const pct = (n: number | null) => (n == null ? null : `${n.toFixed(1)}%`);
const CHANNEL_HUE: Record<string, string> = { youtube: "var(--color-highlight)", instagram: "#4b8df8", linkedin: "#14a6a0", facebook: "#8b93a7", tiktok: "#d08a10" };
const PACK_PARTS: [string, string, string][] = [
  ["instagram", "Instagram agents", "#4b8df8"],
  ["youtube", "YouTube agents", "var(--color-highlight)"],
  ["campaign", "Campaign agents", "#d08a10"],
  ["editor", "Editor crew", "#14a6a0"],
];

/** How the agents and the line did over a period: every number from real runs, videos and the budget. */
function Period({ range, setRange }: { range: number; setRange: (n: number) => void }) {
  const from = dayAgo(range - 1);
  const fmt = (d: Date) => d.toLocaleDateString("en-IN", { day: "numeric", month: "short", year: "numeric" });
  return (
    <div className="flex flex-wrap items-center gap-3">
      <label>
        <span className="sr-only">Period</span>
        <select className="field mt-0 min-h-11 w-auto rounded-xl pr-9 text-sm font-semibold" value={range} onChange={(e) => setRange(Number(e.target.value))}>
          {[7, 14, 30].map((n) => (
            <option key={n} value={n}>
              Last {n} days
            </option>
          ))}
        </select>
      </label>
      <span className="rounded-xl border border-line bg-surface px-4 py-2.5 text-sm font-medium tabular-nums">
        {fmt(new Date(`${from}T00:00:00`))} – {fmt(new Date())}
      </span>
    </div>
  );
}

function AgentDashboard({ creatorId, range }: { creatorId: string; range: number }) {
  // shortcut: runs and videos come from the newest lists the API returns (100 videos), add server-side aggregates when a workspace outgrows them.
  const on = useModules();
  const runsQ = useQuery({ queryKey: ["skill-runs", "all", creatorId], queryFn: () => endpoints.skillRuns(undefined, creatorId), refetchInterval: 30000, enabled: on("agents") });
  const jobsQ = useQuery({ queryKey: ["jobs", "overview", creatorId], queryFn: () => endpoints.listJobs(100, 0, creatorId), refetchInterval: 30000, enabled: on("videos") });
  const usage = useQuery({ queryKey: ["usage"], queryFn: endpoints.usage });
  const skills = useQuery({ queryKey: ["skills"], queryFn: endpoints.skills, enabled: on("agents") });
  const days = Array.from({ length: range }, (_, k) => dayAgo(range - 1 - k));
  const from = days[0];
  const runs = (runsQ.data?.items ?? []).filter((r) => r.created_at.slice(0, 10) >= from);
  const jobs = (jobsQ.data?.items ?? []).filter((j) => j.created_at.slice(0, 10) >= from);
  const daily = <T,>(xs: T[], at: (x: T) => string) => days.map((d) => xs.filter((x) => at(x).slice(0, 10) === d));
  const runDays = daily(runs, (r) => r.created_at);
  const rate = rateOf(runs);
  const avg = mean(runs.map(secs).filter((x): x is number => x != null));
  const nameOf = (slug: string) => skills.data?.items.find((x) => x.slug === slug)?.name ?? slug;
  const packOf = (slug: string) => skills.data?.items.find((x) => x.slug === slug)?.pack ?? "editor";
  const bySkill = [...new Set(runs.map((r) => r.skill))]
    .map((slug) => ({ slug, rs: runs.filter((r) => r.skill === slug) }))
    .sort((x, y) => y.rs.length - x.rs.length);
  const channels = Object.keys(PLATFORM)
    .map((k) => ({ name: PLATFORM[k], value: jobs.filter((j) => j.platforms.includes(k)).length, color: CHANNEL_HUE[k] ?? HUES.lime }))
    .filter((c, i) => c.value > 0 || i < 2);
  const used = usage.data?.committed_minor ?? 0;
  const cap = usage.data?.monthly_cap_minor ?? 0;
  const capPct = cap ? Math.min(100, Math.round((used / cap) * 100)) : 0;
  const parts = PACK_PARTS.map(([pack, name, color]) => ({ name, color, value: runs.filter((r) => packOf(r.skill) === pack).length }));
  const top = bySkill[0];
  return (
    <div className="space-y-6">
      <ul aria-label="Agent numbers" className="grid grid-cols-2 gap-3 sm:gap-4 lg:grid-cols-3 xl:grid-cols-5">
        <Kpi icon={Layers} hue="blue" label="Agent runs" value={runsQ.data ? runs.length : null} spark={runDays.map((d) => d.length)} />
        <Kpi icon={Zap} hue="lime" label="Videos started" value={jobsQ.data ? jobs.length : null} spark={daily(jobs, (j) => j.created_at).map((d) => d.length)} />
        <Kpi icon={CircleCheck} hue="blue" label="Success rate" value={pct(rate)} spark={runDays.map((d) => rateOf(d) ?? 0)} />
        <Kpi icon={Clock} hue="lime" label="Average run time" value={fmtSecs(avg)} spark={runDays.map((d) => mean(d.map(secs).filter((x): x is number => x != null)) ?? 0)} />
        <li aria-label="Budget used this month" className="panel flex min-w-0 flex-col justify-between gap-3 p-4 max-lg:col-span-2 sm:p-5">
          <span className="flex gap-4 max-lg:items-center lg:flex-col">
            <span className="grid size-12 shrink-0 place-items-center rounded-2xl" style={{ color: HUES.action, background: `color-mix(in srgb, ${HUES.action} 12%, transparent)` }}>
              <Database aria-hidden="true" className="size-6" strokeWidth={1.8} />
            </span>
            <span className="min-w-0">
              <span className="stat-value block lg:text-2xl xl:text-xl">{inr(used)}</span>
              <span className="mt-1.5 block text-[15px] text-muted">of {inr(cap)} this month</span>
            </span>
          </span>
          <span className="flex items-center gap-3">
            <span className="h-2 flex-1 overflow-hidden rounded-full bg-well">
              <span className="block h-full rounded-full bg-highlight" style={{ width: `${Math.max(2, capPct)}%` }} />
            </span>
            <span className="text-sm font-semibold tabular-nums">{capPct}%</span>
          </span>
        </li>
      </ul>

      <div className="grid gap-6 xl:grid-cols-[1.5fr_1fr]">
        <section aria-labelledby="an-runs" className="panel min-w-0 space-y-3 p-5">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <h2 id="an-runs" className="text-lg font-bold">
              Agent runs &amp; success rate
            </h2>
            <p className="flex gap-4 text-xs text-muted">
              <span className="inline-flex items-center gap-1.5"><span aria-hidden="true" className="size-2 rounded-full bg-[#4b8df8]" />Runs</span>
              <span className="inline-flex items-center gap-1.5"><span aria-hidden="true" className="size-2 rounded-full bg-highlight" />Success rate</span>
            </p>
          </div>
          <TrendChart
            values={runDays.map((d) => d.length)}
            rate={runDays.map(rateOf)}
            days={days}
            color={HUES.blue}
            label={`Agent runs per day: ${runDays.map((d) => d.length).join(", ")}`}
          />
        </section>
        <section aria-labelledby="an-channels" className="panel min-w-0 space-y-3 p-5">
          <h2 id="an-channels" className="text-lg font-bold">
            Videos by channel
          </h2>
          <BarChart bars={channels} label={channels.map((c) => `${c.name} ${c.value}`).join(", ")} />
        </section>
      </div>

      <div className="grid gap-6 xl:grid-cols-[1.4fr_1fr_1fr]">
        <section aria-labelledby="an-perf" className="panel min-w-0 space-y-3 p-5">
          <h2 id="an-perf" className="text-lg font-bold">
            Agent performance
          </h2>
          {bySkill.length === 0 ? (
            <p className="hint">No agent has run in this period.</p>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full text-left text-sm">
                <thead className="text-[13px] text-muted">
                  <tr className="border-b border-line">
                    <th scope="col" className="py-2 pr-3 font-medium">Agent</th>
                    <th scope="col" className="px-3 py-2 font-medium">Runs</th>
                    <th scope="col" className="px-3 py-2 font-medium">Success</th>
                    <th scope="col" className="px-3 py-2 font-medium">Avg. time</th>
                    <th scope="col" className="py-2 pl-3 font-medium">Trend</th>
                  </tr>
                </thead>
                <tbody>
                  {bySkill.slice(0, 5).map(({ slug, rs }) => (
                    <tr key={slug} className="border-b border-line last:border-0">
                      <th scope="row" className="py-2.5 pr-3 font-semibold">{nameOf(slug)}</th>
                      <td className="px-3 py-2.5 tabular-nums">{rs.length}</td>
                      <td className="px-3 py-2.5 tabular-nums">{pct(rateOf(rs)) ?? "—"}</td>
                      <td className="px-3 py-2.5 tabular-nums">{fmtSecs(mean(rs.map(secs).filter((x): x is number => x != null))) ?? "—"}</td>
                      <td className="py-2.5 pl-3"><Spark values={days.map((d) => rs.filter((r) => r.created_at.slice(0, 10) === d).length)} color={HUES.teal} /></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </section>
        <div className="grid gap-6">
          <section aria-labelledby="an-vol" className="panel flex items-center justify-between gap-4 p-5">
            <div>
              <h2 id="an-vol" className="font-semibold">Run volume</h2>
              <p className="stat-value mt-1">{runs.length}</p>
              <p className="hint mt-1 text-xs">in the last {range} days</p>
            </div>
            <Bars values={runDays.slice(-12).map((d) => d.length)} label={`Runs per day, last 12 days: ${runDays.slice(-12).map((d) => d.length).join(", ")}`} />
          </section>
          <section aria-labelledby="an-rate" className="panel flex items-center justify-between gap-4 p-5">
            <div>
              <h2 id="an-rate" className="font-semibold">Success rate</h2>
              <p className="stat-value mt-1">{pct(rate) ?? "—"}</p>
              <p className="hint mt-1 text-xs">{runs.filter(isDone).length} finished runs</p>
            </div>
            <Donut parts={[{ value: rate ?? 0, color: HUES.lime }, { value: rate == null ? 0 : 100 - rate, color: "transparent" }]} total={pct(rate) ?? "—"} caption="succeeded" />
          </section>
        </div>
        <section aria-labelledby="an-mix" className="panel min-w-0 space-y-3 p-5">
          <h2 id="an-mix" className="text-lg font-bold">
            Usage breakdown
          </h2>
          <div className="flex flex-wrap items-center gap-5">
            <Donut parts={parts} total={String(runs.length)} caption="runs" />
            <ul className="min-w-40 flex-1 divide-y divide-line text-sm">
              {parts.map((p) => (
                <li key={p.name} className="flex items-center justify-between gap-3 py-2">
                  <span className="inline-flex items-center gap-2">
                    <span aria-hidden="true" className="size-2.5 rounded-full" style={{ background: p.color }} />
                    {p.name}
                  </span>
                  <span className="tabular-nums text-muted">{runs.length ? `${Math.round((p.value / runs.length) * 100)}%` : "—"}</span>
                </li>
              ))}
            </ul>
          </div>
        </section>
      </div>

      {top && (
        <section aria-labelledby="an-insights" className="grid gap-5 rounded-2xl border border-line bg-gradient-to-r from-raise to-surface p-6 md:grid-cols-[auto_1fr_1fr_1fr] md:items-center">
          <h2 id="an-insights" className="flex items-center gap-3 text-2xl font-bold">
            <Sparkles aria-hidden="true" className="size-7 text-action" />
            Key insights
          </h2>
          {(
            [
              [TrendingUp, `${runs.length} agent runs`, `in the last ${range} days, ${jobs.length} videos started`],
              [CircleCheck, `Success rate ${pct(rate) ?? "not measured yet"}`, `${runs.filter(isDone).length} runs finished`],
              [ChartColumn, `${nameOf(top.slug)} is the busiest agent`, `${top.rs.length} runs, ${pct(rateOf(top.rs)) ?? "none finished"} succeeded`],
            ] as const
          ).map(([Icon, head, sub]) => (
            <p key={head} className="flex items-start gap-3 md:border-l md:border-line md:pl-5">
              <Icon aria-hidden="true" className="mt-0.5 size-6 shrink-0 text-action" />
              <span>
                <span className="block font-semibold">{head}</span>
                <span className="hint block">{sub}</span>
              </span>
            </p>
          ))}
        </section>
      )}
    </div>
  );
}

export function AnalyticsPage() {
  const creatorId = useCreatorId();
  const [range, setRange] = useState(30);
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const who = me.data?.brands.find((b) => b.id === creatorId)?.name;
  const q = useQuery({ queryKey: ["analytics", creatorId], queryFn: () => endpoints.analytics(creatorId), refetchInterval: 60000 });
  return (
    <section aria-labelledby="analytics-h" className="space-y-6">
      <header className="flex flex-wrap items-end justify-between gap-3">
        <div>
        <p className="eyebrow">Intelligence</p>
        <h1 id="analytics-h" className="page-title">
          Analytics
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">
          {creatorId ? `Showing ${who ?? "one creator"}.` : "Showing all creators."} How the agents worked, and how each published video did after 1, 3, 7 and 30 days, and the leads it brought in. A number the platform
          doesn't report is shown as not reported, never as zero.
        </p>
        </div>
        <div className="flex flex-wrap items-center gap-3">
          <Period range={range} setRange={setRange} />
          {q.data && q.data.items.length > 0 && (
            <button type="button" className="btn-secondary" onClick={() => saveCsv(`opti-x-performance-${new Date().toISOString().slice(0, 10)}.csv`, reportCsv(q.data.items))}>
              Download report (CSV)
            </button>
          )}
        </div>
      </header>
      <AgentDashboard creatorId={creatorId} range={range} />
      <h2 className="pt-2 text-xl font-bold">Published videos</h2>
      {q.isPending && <p className="hint">Loading performance…</p>}
      {q.isError && (
        <p role="alert" className="text-danger">
          Could not load performance: {q.error.message}
        </p>
      )}
      {q.data && q.data.items.length === 0 && (
        <p className="panel p-5">
          Numbers appear here a day after a video is published. Approve a video and publish it from its page to start.
        </p>
      )}
      {q.data && q.data.items.length > 0 && <Summary posts={q.data.items} />}
      {q.data?.items.map((p) => <PostCard key={p.post_id} p={p} />)}
    </section>
  );
}
