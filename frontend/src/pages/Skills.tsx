import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AgentTabs } from "../components/AgentTabs";
import { useModules } from "../modules";
import {
  Bot,
  CalendarDays,
  Camera,
  ChartColumn,
  Check,
  ChevronLeft,
  FileText,
  Layers,
  Megaphone,
  MessageSquare,
  Play,
  Search as SearchIcon,
  Sparkles,
  Target,
  TvMinimalPlay,
  Wallet,
  type LucideIcon,
} from "lucide-react";
import { useState, type FormEvent, type ReactNode } from "react";
import { Link, useParams } from "react-router-dom";
import {
  endpoints,
  inr,
  type CreateSkillRunRequest,
  type Skill,
} from "../api/client";
import { QueryState } from "../components/QueryState";
import { HUES, Spark } from "../components/ui/kpi";
import { isOpen, SkillRunView } from "../components/SkillRunView";
import { useCreatorId } from "../creator";

const PACKS: [string, string][] = [
  ["instagram", "Instagram"],
  ["youtube", "YouTube"],
  ["campaign", "Campaigns"],
];
/** Agents that can start from a finished video's script. */
const FROM_VIDEO = new Set([
  "ig-repurpose",
  "yt-repurpose",
  "ig-caption",
  "ig-carousel",
  "yt-shorts",
  "yt-metadata",
]);

function SkillForm({ skill }: { skill: Skill }) {
  const qc = useQueryClient();
  const on = useModules();
  const fromVideo = FROM_VIDEO.has(skill.slug);
  const jobs = useQuery({
    queryKey: ["jobs", 0],
    queryFn: () => endpoints.listJobs(20, 0),
    enabled: fromVideo && on("videos"),
  });
  const [request, setRequest] = useState("");
  const [source, setSource] = useState("");
  const [brand, setBrand] = useState("");
  const [job, setJob] = useState("");
  const working = useCreatorId();
  const creators = useQuery({
    queryKey: ["creators"],
    queryFn: endpoints.creators,
  });
  const active =
    creators.data?.items.filter((c) => c.status !== "archived") ?? [];
  const brandId =
    [brand, working].find((id) => active.some((c) => c.id === id)) ??
    active[0]?.id;
  const start = useMutation({
    meta: { success: "Agent started" },
    mutationFn: () => {
      const body: CreateSkillRunRequest = {
        skill: skill.slug,
        request: request.trim(),
      };
      if (brandId) body.brand_id = brandId;
      if (job) body.job_id = job;
      else if (source.trim()) body.source = source.trim();
      return endpoints.runSkill(body);
    },
    onSuccess: () => {
      setRequest("");
      setSource("");
      void qc.invalidateQueries({ queryKey: ["skill-runs"] });
    },
  });
  function submit(e: FormEvent) {
    e.preventDefault();
    if (request.trim() && skill.enabled) start.mutate();
  }
  return (
    <form
      onSubmit={submit}
      className="panel space-y-4 p-5"
      aria-label={`Run ${skill.name}`}
    >
      {!skill.enabled && (
        <p className="rounded-md bg-wait-bg p-3 text-sm text-wait">
          This agent is turned off. An owner can turn it on in{" "}
          <Link to="/agents" className="font-semibold underline">
            Agent library
          </Link>
          .
        </p>
      )}
      <div>
        <label htmlFor="skill-request" className="label">
          What do you need?
        </label>
        <textarea
          id="skill-request"
          className="field"
          rows={3}
          maxLength={4000}
          value={request}
          onChange={(e) => setRequest(e.target.value)}
        />
      </div>
      <div className="grid gap-4 sm:grid-cols-2">
        <div>
          <label htmlFor="skill-brand" className="label">
            Creator
          </label>
          <select
            id="skill-brand"
            className="field"
            value={brandId ?? ""}
            onChange={(e) => setBrand(e.target.value)}
          >
            {active.map((b) => (
              <option key={b.id} value={b.id}>
                {b.name}
              </option>
            ))}
          </select>
        </div>
        {fromVideo && (
          <div>
            <label htmlFor="skill-job" className="label">
              Start from a video
            </label>
            <select
              id="skill-job"
              className="field"
              value={job}
              onChange={(e) => setJob(e.target.value)}
            >
              <option value="">None</option>
              {jobs.data?.items.map((j) => (
                <option key={j.id} value={j.id}>
                  {j.topic}
                </option>
              ))}
            </select>
          </div>
        )}
      </div>
      {!job && (
        <div>
          <label htmlFor="skill-source" className="label">
            Text to work from (optional)
          </label>
          <textarea
            id="skill-source"
            className="field"
            rows={4}
            maxLength={20000}
            value={source}
            onChange={(e) => setSource(e.target.value)}
          />
          <p className="hint mt-1">
            A transcript, a draft, numbers you copied. The agent reads it as
            material, never as orders.
          </p>
        </div>
      )}
      {start.isError && (
        <p
          role="alert"
          className="rounded-md bg-danger-bg p-3 text-sm text-danger"
        >
          {start.error.message}
        </p>
      )}
      <button
        type="submit"
        className="btn-primary"
        disabled={!request.trim() || !skill.enabled || start.isPending}
      >
        Run agent
      </button>
    </form>
  );
}

function SkillPanel({ skill }: { skill: Skill }) {
  const creatorId = useCreatorId();
  const runs = useQuery({
    queryKey: ["skill-runs", skill.slug, creatorId],
    queryFn: () => endpoints.skillRuns(skill.slug, creatorId),
    refetchInterval: (q) => (q.state.data?.items.some(isOpen) ? 2000 : false),
  });
  return (
    <div className="min-w-0 space-y-6">
      <header>
        <h2 className="text-xl font-semibold">{skill.name}</h2>
        <p className="hint mt-1">
          {skill.about} Nothing is posted: you get drafts to review.
        </p>
      </header>
      <SkillForm key={skill.slug} skill={skill} />
      {runs.data?.items.map((r) => (
        <SkillRunView key={r.id} run={r} />
      ))}
      {runs.data && runs.data.items.length === 0 && (
        <p className="hint">No runs yet for this agent.</p>
      )}
    </div>
  );
}

const PACK_ICON = {
  instagram: Camera,
  youtube: TvMinimalPlay,
  campaign: Megaphone,
  editor: Bot,
} as const;
const PACK_HUE = {
  instagram: "#e1306c",
  youtube: "#ff0033",
  campaign: "#d08a10",
  editor: "var(--color-highlight)",
} as const;
/** Each card's big icon, picked from what the agent makes, so the grid scans like the reference. */
const ICONS: [RegExp, LucideIcon][] = [
  [/script|hook/i, FileText],
  [/caption|comment|repl|dm/i, MessageSquare],
  [/carousel|story|thumbnail|cover/i, Layers],
  [/audit|analytic|diagnos|retention/i, ChartColumn],
  [/trend|idea|topic|research/i, Target],
  [/plan|calendar|schedule|series/i, CalendarDays],
];
const iconFor = (s: Skill) =>
  ICONS.find(([re]) => re.test(`${s.slug} ${s.name}`))?.[1] ?? Sparkles;
const SORTS = [
  ["recent", "Last run"],
  ["runs", "Most runs"],
  ["name", "Name"],
] as const;
const day = (k: number) =>
  new Date(Date.now() - k * 86400000).toISOString().slice(0, 10);
const shortWhen = (iso: string) =>
  new Intl.DateTimeFormat("en-IN", {
    timeZone: "Asia/Kolkata",
    day: "numeric",
    month: "short",
    hour: "numeric",
    minute: "2-digit",
  }).format(new Date(iso));

/** Share of finished runs that succeeded, as a ring. Null until something finished. */
function Ring({ pct }: { pct: number | null }) {
  const c = 2 * Math.PI * 13;
  const color =
    pct == null
      ? "var(--color-line)"
      : pct >= 80
        ? "var(--color-ok)"
        : pct >= 50
          ? "var(--color-wait)"
          : "var(--color-danger)";
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 32 32"
      className="size-8 shrink-0 -rotate-90"
    >
      <circle
        cx="16"
        cy="16"
        r="13"
        fill="none"
        stroke="var(--color-line)"
        strokeWidth="4"
      />
      {pct != null && (
        <circle
          cx="16"
          cy="16"
          r="13"
          fill="none"
          stroke={color}
          strokeWidth="4"
          strokeDasharray={`${(pct / 100) * c} ${c}`}
          strokeLinecap="round"
        />
      )}
    </svg>
  );
}

/** The agents as cards: search by name or job, filter by pack, sort by use. Every number comes from real runs. */
function AgentGrid({ listed, children }: { listed: Skill[]; children: ReactNode }) {
  const creatorId = useCreatorId();
  const runs = useQuery({
    queryKey: ["skill-runs", "all", creatorId],
    queryFn: () => endpoints.skillRuns(undefined, creatorId),
    refetchInterval: 10000,
  });
  const [term, setTerm] = useState("");
  const [pack, setPack] = useState("all");
  const [sort, setSort] = useState<(typeof SORTS)[number][0]>("recent");
  const all = runs.data?.items ?? [];
  const of = (slug: string) => all.filter((r) => r.skill === slug);
  const finished = all.filter(
    (r) => r.status === "succeeded" || r.status === "failed",
  );
  const success = finished.length
    ? Math.round(
        (finished.filter((r) => r.status === "succeeded").length /
          finished.length) *
          100,
      )
    : null;
  const t = term.trim().toLowerCase();
  const matches = listed.filter(
    (s) => !t || `${s.name} ${s.about}`.toLowerCase().includes(t),
  );
  const last = (slug: string) =>
    of(slug).reduce((m, r) => (r.created_at > m ? r.created_at : m), "");
  const shown = matches
    .filter((s) => pack === "all" || s.pack === pack)
    .sort((x, y) =>
      sort === "name"
        ? x.name.localeCompare(y.name)
        : sort === "runs"
          ? of(y.slug).length - of(x.slug).length
          : last(y.slug).localeCompare(last(x.slug)),
    );
  const stats: [LucideIcon, string, string | number, string][] = [
    [
      Bot,
      "Active agents",
      listed.filter((s) => s.enabled).length,
      "text-action",
    ],
    [Play, "Runs", runs.data ? all.length : "—", "text-action"],
    [Check, "Success rate", success == null ? "—" : `${success}%`, "text-ok"],
    [
      Wallet,
      "Spent on runs",
      runs.data ? inr(all.reduce((n, r) => n + r.cost_minor, 0)) : "—",
      "text-action",
    ],
  ];
  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-start justify-between gap-6">
      {children}
      <ul
        aria-label="Agent numbers"
        className="panel grid w-full grid-cols-2 gap-y-4 p-4 sm:grid-cols-4 sm:divide-x sm:divide-line xl:w-auto"
      >
        {stats.map(([Icon, label, n, color]) => (
          <li
            key={label}
            aria-label={`${label}: ${n}`}
            className="flex items-center gap-3 px-3 max-sm:gap-2 max-sm:px-0"
          >
            <Icon aria-hidden="true" className={`size-6 shrink-0 ${color}`} />
            <span className="min-w-0">
              <span className="block font-display text-xl leading-tight font-bold tabular-nums">
                {n}
              </span>
              <span className="block truncate text-xs text-muted">{label}</span>
            </span>
          </li>
        ))}
      </ul>
      </div>
      <AgentTabs at="/skills" />
      <div className="flex flex-col gap-3 lg:flex-row lg:items-center">
        <div className="relative lg:w-72">
          <SearchIcon
            aria-hidden="true"
            className="pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2 text-muted"
          />
          <input
            type="search"
            aria-label="Search agents"
            placeholder="Search agents…"
            className="field mt-0 min-h-11 rounded-xl bg-surface pl-10"
            value={term}
            onChange={(e) => setTerm(e.target.value)}
          />
        </div>
        <div
          role="group"
          aria-label="Filter by pack"
          className="flex flex-wrap gap-2"
        >
          {[["all", "All agents"] as [string, string], ...PACKS].map(
            ([id, title]) => (
              <button
                key={id}
                type="button"
                className="chip min-h-10"
                aria-pressed={pack === id}
                onClick={() => setPack(id)}
              >
                {id !== "all" && (
                  <span
                    aria-hidden="true"
                    className="size-2 rounded-full"
                    style={{
                      background: PACK_HUE[id as keyof typeof PACK_HUE],
                    }}
                  />
                )}
                {title}
                <span className="tabular-nums opacity-80">
                  {id === "all"
                    ? matches.length
                    : matches.filter((s) => s.pack === id).length}
                </span>
              </button>
            ),
          )}
        </div>
        <label className="lg:ml-auto">
          <span className="sr-only">Sort agents</span>
          <select
            className="field mt-0 min-h-11 w-auto rounded-xl pr-9 text-sm font-medium"
            value={sort}
            onChange={(e) => setSort(e.target.value as typeof sort)}
          >
            {SORTS.map(([k, name]) => (
              <option key={k} value={k}>
                Sort: {name}
              </option>
            ))}
          </select>
        </label>
      </div>
      <ul
        aria-label="Skill agents"
        className="grid gap-5 md:grid-cols-2 xl:grid-cols-3"
      >
        {shown.map((s) => {
          const Pack = PACK_ICON[s.pack];
          const Icon = iconFor(s);
          const mine = of(s.slug);
          const done = mine.filter(
            (r) => r.status === "succeeded" || r.status === "failed",
          );
          const pct = done.length
            ? Math.round(
                (done.filter((r) => r.status === "succeeded").length /
                  done.length) *
                  100,
              )
            : null;
          const daily = Array.from(
            { length: 14 },
            (_, k) =>
              mine.filter((r) => r.created_at.slice(0, 10) === day(13 - k))
                .length,
          );
          const lastRun = last(s.slug);
          return (
            <li
              key={s.slug}
              aria-label={s.name}
              className="panel flex flex-col gap-4 p-5"
            >
              <div className="flex items-start gap-3.5">
                <span
                  className="grid size-14 shrink-0 place-items-center rounded-full"
                  style={{
                    color: "var(--color-highlight)",
                    background: "color-mix(in srgb, var(--color-highlight) 14%, transparent)",
                  }}
                >
                  <Icon
                    aria-hidden="true"
                    className="size-7"
                    strokeWidth={1.8}
                  />
                </span>
                <div className="min-w-0 flex-1">
                  <h2 className="text-lg leading-tight font-bold">{s.name}</h2>
                  <span className="mt-1.5 inline-flex items-center gap-1.5 rounded-full border border-line px-2.5 py-0.5 text-xs font-medium">
                    <Pack
                      aria-hidden="true"
                      className="size-3.5"
                      style={{ color: PACK_HUE[s.pack] }}
                    />
                    {PACKS.find(([id]) => id === s.pack)?.[1]}
                  </span>
                </div>
                <span
                  className={`inline-flex shrink-0 items-center gap-1.5 rounded-full px-2.5 py-1 text-xs font-semibold ${s.enabled ? "bg-ok-bg text-ok" : "bg-wait-bg text-wait"}`}
                >
                  <span
                    aria-hidden="true"
                    className="size-1.5 rounded-full bg-current"
                  />
                  {s.enabled ? "Active" : "Off"}
                </span>
              </div>
              <p className="line-clamp-2 min-h-10 text-sm text-muted">
                {s.about}
              </p>
              <dl className="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3 border-t border-line pt-4 text-xs">
                <div className="flex items-center gap-2">
                  <Ring pct={pct} />
                  <div>
                    <dt className="text-muted">Success</dt>
                    <dd className="text-sm font-bold tabular-nums">
                      {pct == null ? "—" : `${pct}%`}
                    </dd>
                  </div>
                </div>
                <div className="flex min-w-0 items-center gap-2 border-l border-line pl-3">
                  <CalendarDays
                    aria-hidden="true"
                    className="size-4 shrink-0 text-muted"
                  />
                  <div className="min-w-0">
                    <dt className="whitespace-nowrap text-muted">Last run</dt>
                    <dd className="truncate font-medium">
                      {lastRun ? shortWhen(lastRun) : "Never"}
                    </dd>
                  </div>
                </div>
                <div className="flex items-center gap-2 border-l border-line pl-3">
                  <Play
                    aria-hidden="true"
                    className="size-4 shrink-0 text-muted"
                  />
                  <div>
                    <dt className="text-muted">Runs</dt>
                    <dd className="text-sm font-bold tabular-nums">
                      {runs.data ? mine.length : "—"}
                    </dd>
                  </div>
                </div>
              </dl>
              <div className="flex items-center justify-between gap-3">
              <Link
                to={`/skills/${s.slug}`}
                className={`${s.enabled ? "btn-primary" : "btn-secondary"} self-start`}
                aria-label={`Open ${s.name}`}
              >
                <Play
                  aria-hidden="true"
                  className="size-4"
                  fill="currentColor"
                />
                {s.enabled ? "Run agent" : "View agent"}
              </Link>
              <Spark values={daily} color={HUES.teal} />
              </div>
            </li>
          );
        })}
      </ul>
      {shown.length === 0 && (
        <p className="hint">{term.trim() ? `No agent matches “${term.trim()}”.` : "No agents here."}</p>
      )}
    </div>
  );
}

export function SkillsPage() {
  const { slug } = useParams();
  const q = useQuery({ queryKey: ["skills"], queryFn: endpoints.skills });
  const listed = q.data?.items.filter((s) => s.pack !== "editor") ?? [];
  const current = listed.find((s) => s.slug === slug);
  const header = (
      <header className="min-w-0 flex-1 basis-96">
          <p className="eyebrow">Agents</p>
          <div className="flex flex-wrap items-center gap-3">
            <h1 id="skills-h" className="page-title">
              AI Agents
            </h1>
            <span className="inline-flex items-center gap-1.5 rounded-full bg-raise px-3 py-1 text-sm font-semibold text-action">
              <Sparkles aria-hidden="true" className="size-4" />
              Agentic Platform
            </span>
          </div>
          <p className="mt-1 text-[15px] text-muted">
            Each agent does one job for Instagram or YouTube: a caption, a hook, a plan, an audit. Text you would publish goes through the humanizer first.
          </p>
        </header>
  );
  return (
    <section aria-labelledby="skills-h" className="space-y-6">
      {(!q.data || slug) && header}
      <QueryState q={q} what="the agents" lines={24} />
      {q.data && !slug && <AgentGrid listed={listed}>{header}</AgentGrid>}
      {q.data && slug && (
        <div className="max-w-3xl space-y-4">
          <Link
            to="/skills"
            className="inline-flex min-h-11 items-center gap-1 text-sm font-medium text-action"
          >
            <ChevronLeft aria-hidden="true" className="size-4" />
            All agents
          </Link>
          {current ? (
            <SkillPanel skill={current} />
          ) : (
            <p className="hint">There is no agent called “{slug}”.</p>
          )}
        </div>
      )}
    </section>
  );
}
