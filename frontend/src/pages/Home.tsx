import { useQuery } from "@tanstack/react-query";
import { Megaphone,
  Blocks,
  CreditCard,
  Activity,
  Check,
  ChevronRight,
  Flame,
  Gauge,
  Play,
  Bell,
  Bookmark,
  Bot,
  Brush,
  CalendarDays,
  ChartColumn,
  CircleCheck,
  CirclePlus,
  Clapperboard,
  Contact,
  Cpu,
  Lightbulb,
  ListChecks,
  NotebookPen,
  Palette,
  Plug,
  Radar,
  Radio,
  Rss,
  Scale,
  Settings,
  Sparkles,
  SquareKanban,
  Target,
  Users,
  Wallet,
  type LucideIcon,
  UserCog,
} from "lucide-react";
import { useState, type ReactNode } from "react";
import { radar } from "../api/radar";
import { Link } from "react-router-dom";
import { endpoints, inr, statusText, type AccountType } from "../api/client";
import { QueryState } from "../components/QueryState";
import { TrendChart } from "../components/ui/chart";
import { Kpi } from "../components/ui/kpi";
import { isOpen } from "../components/SkillRunView";
import { StageStrip, statesFromStatus } from "../components/StageStrip";
import { useCreatorId } from "../creator";
import { MODULE_NAMES, moduleOf, useModules } from "../modules";

const START_STEPS = [
  ["/creators", "Add a creator", "The channel you make videos for, with its language and rules."],
  ["/jobs/new", "Make a video", "Give a topic. The agents write, voice and cut it."],
  ["/approvals", "Approve it", "Watch the finished video. Nothing goes out without your yes."],
];

/** The navigation, grouped as in the v2 brief. Only destinations that exist are listed. */
export const AREAS: { title: string; links: [string, string, LucideIcon][] }[] =
  [
    {
      title: "Workspace",
      links: [
        ["/dashboards", "Role dashboards", Gauge],
        ["/creators", "Creators", Users],
        ["/directory", "Creator directory", Contact],
        ["/campaigns", "Campaigns", Megaphone],
        ["/payments", "Payments", CreditCard],
        ["/editor", "Creator Studios", Clapperboard],
        ["/jobs/new", "New video", CirclePlus],
        ["/jobs", "Content Pipeline", SquareKanban],
        ["/calendar", "Calendar & Schedule", CalendarDays],
        ["/approvals", "Approvals", CircleCheck],
      ],
    },
    {
      title: "Agents",
      links: [
        ["/skills", "AI Agents", Sparkles],
        ["/runs", "Agent runs", ListChecks],
        ["/agents", "Agent library", Cpu],
      ],
    },
    {
      title: "Intelligence",
      links: [
        ["/radar", "Trend Radar", Radar],
        ["/ideas", "Ideas", NotebookPen],
        ["/alerts", "Alerts & Watchlist", Bell],
        ["/topics", "Topics", Lightbulb],
        ["/swipe", "Swipe file", Bookmark],
        ["/analytics", "Analytics", ChartColumn],
        ["/results", "Results-as-a-Service", Target],
      ],
    },
    {
      title: "Operations",
      links: [
        ["/guidelines", "Brand & Guidelines", Palette],
        ["/style-kits", "Style kits", Brush],
        ["/sources", "Sources", Rss],
      ],
    },
    {
      title: "Administration",
      links: [
        ["/budget", "Usage & Budget", Wallet],
        ["/finance", "Finance", Scale],
        ["/team", "Team", UserCog],
        ["/modules", "Modules", Blocks],
        ["/integrations", "Integrations", Plug],
        ["/settings", "Settings", Settings],
      ],
    },
  ];

/** What each kind of person uses most. The menu shows these first and everything else under "More". */
const START = ["/creators", "/jobs/new", "/jobs", "/approvals", "/campaigns", "/ideas", "/calendar", "/editor"];
const FIRST: Partial<Record<AccountType, string[]>> = {
  creator: ["/editor", "/jobs/new", "/jobs", "/approvals", "/ideas", "/calendar"],
  business: ["/campaigns", "/directory", "/approvals", "/jobs/new", "/jobs", "/results", "/analytics", "/payments"],
  local: ["/campaigns", "/directory", "/approvals", "/jobs/new", "/jobs", "/results", "/analytics", "/payments"],
};
export const firstLinks = (kind?: AccountType | null) => FIRST[kind ?? "agency"] ?? START;

/** The stages a video passes through, in order, with the names people use for them. */
const PIPELINE: [string, string][] = [
  ["RESEARCH", "Research"],
  ["SCRIPT", "Script"],
  ["STORYBOARD", "Storyboard"],
  ["ASSETS", "Voice & Visuals"],
  ["RENDER", "Render"],
  ["QC", "QC"],
  ["AWAITING_APPROVAL", "Approval"],
  ["SCHEDULED", "Scheduled"],
  ["PUBLISHED", "Published"],
];

const day = (offset: number) =>
  new Date(Date.now() + offset * 86400000).toISOString().slice(0, 10);
const dayLabel = (d: string) =>
  new Date(`${d}T00:00:00`).toLocaleDateString("en-IN", {
    weekday: "short",
    day: "numeric",
    month: "short",
  });

/** Audit actions in the words people use. An action not listed is shown in its own words. */
const HAPPENED: Record<string, string> = {
  "job.create": "Video created",
  "job.cancel": "Video cancelled",
  "job.approve": "Video approved",
  "job.reject": "Video rejected",
  "job.revise": "Video sent back for changes",
  "skill_run.created": "AI agent run started",
  "editor_guard.paused": "Editor Guard paused a run",
  "creator.created": "Creator added",
  "creator.updated": "Creator updated",
  "run.create": "Agent plan started",
  "run.replan": "Agent plan changed",
  "contract.create": "Outcome contract drafted",
  "contract.approve": "Outcome contract approved",
  "contract.start": "Outcome contract started",
  "contract.cancel": "Outcome contract cancelled",
  "contract.verified": "Outcome contract verified",
  "approval.approved": "Request approved",
  "approval.rejected": "Request rejected",
  "agent.version": "Agent updated",
  "reference.create": "Reference saved",
  "module.on": "Module switched on",
  "module.off": "Module switched off",
  "emergency_stop.on": "Emergency stop turned on",
  "emergency_stop.off": "Emergency stop turned off",
};
const happened = (action: string) =>
  HAPPENED[action] ??
  action.replace(/[._]/g, " ").replace(/^./, (c) => c.toUpperCase());
const WHERE: Record<string, (id: string | null) => string> = {
  content_job: (id) => (id ? `/jobs/${id}` : "/jobs"),
  agent_run: (id) => (id ? `/runs/${id}` : "/runs"),
  result_contract: (id) => (id ? `/results/${id}` : "/results"),
  swipe_ref: (id) => (id ? `/swipe/${id}` : "/swipe"),
  skill_run: () => "/skills",
  creator: () => "/creators",
  approval_request: () => "/approvals",
  agent: () => "/agents",
  workspace: () => "/settings",
  module: () => "/modules",
  payment: () => "/payments",
};

const PROCESSING = [
  "DRAFT",
  "RESEARCH",
  "SCRIPT",
  "STORYBOARD",
  "ASSETS",
  "RENDER",
  "QC",
];

/** Day, month and minute in IST: seconds are noise on a dashboard. */
const when = (iso: string) =>
  new Intl.DateTimeFormat("en-IN", {
    timeZone: "Asia/Kolkata",
    day: "numeric",
    month: "short",
    hour: "numeric",
    minute: "2-digit",
  }).format(new Date(iso));
const age = (iso: string) => {
  const h = Math.max(
    0,
    Math.floor((Date.now() - new Date(iso).getTime()) / 3600000),
  );
  return h < 1
    ? "under an hour"
    : h < 48
      ? `${h} h`
      : `${Math.floor(h / 24)} days`;
};
const quiet =
  "text-sm text-action hover:text-action-hover hover:underline underline-offset-4";

const sum = (xs: number[]) => xs.reduce((a, b) => a + b, 0);
type Series = "started" | "published" | "runs";
const SERIES: [Series, string, string][] = [
  ["started", "Videos", "Videos started"],
  ["published", "Published", "Videos published"],
  ["runs", "Runs", "Agent runs"],
];
/** A run's state as a dot and a word: [word, "dot-colour text-colour"]. */
const RUN: Record<string, [string, string]> = {
  queued: ["Queued", "bg-muted text-muted"],
  running: ["Running", "bg-ok text-ok"],
  succeeded: ["Done", "bg-action text-action"],
  failed: ["Failed", "bg-danger text-danger"],
};
const ago = (iso: string) => {
  const m = Math.max(
    0,
    Math.floor((Date.now() - new Date(iso).getTime()) / 60000),
  );
  return m < 1
    ? "just now"
    : m < 60
      ? `${m}m ago`
      : m < 2880
        ? `${Math.floor(m / 60)}h ago`
        : `${Math.floor(m / 1440)}d ago`;
};

/** A panel with a title and, optionally, one link to the page that owns it. */
function Panel({
  id,
  title,
  to,
  link,
  className = "",
  children,
}: {
  id: string;
  title: string;
  to?: string;
  link?: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <section
      aria-labelledby={id}
      className={`panel min-w-0 space-y-4 p-5 ${className}`}
    >
      <div className="flex items-baseline justify-between gap-3">
        <h2 id={id} className="text-lg font-bold">
          {title}
        </h2>
        {to && (
          <Link
            to={to}
            className={`${quiet} inline-flex shrink-0 items-center gap-1`}
          >
            {link} <ChevronRight aria-hidden="true" className="size-4" />
          </Link>
        )}
      </div>
      {children}
    </section>
  );
}

/** One figure. An unmeasured number shows a dash and what would fill it, never a made-up zero. */
function Figure({
  label,
  value,
  to,
  icon: Icon,
  children,
}: {
  label: string;
  value: number | null;
  to?: string;
  icon: LucideIcon;
  children?: ReactNode;
}) {
  const n = (
    <span
      className={`block font-display text-2xl leading-none font-bold tabular-nums ${value ? "" : "text-muted"}`}
    >
      {value ?? "—"}
    </span>
  );
  return (
    <li aria-label={label} className="flex min-w-0 items-start gap-3 rounded-xl border border-line bg-well p-4">
      <Icon aria-hidden="true" className="mt-0.5 size-5 shrink-0 text-action" />
      <span className="flex min-w-0 flex-col gap-1.5">
        <span className="text-sm text-muted">{label}</span>
        {to ? (
          <Link to={to} className="hover:text-action">
            {n}
          </Link>
        ) : (
          n
        )}
        {children}
      </span>
    </li>
  );
}

export function HomePage() {
  const [range, setRange] = useState(30);
  const [picked, setSeries] = useState<Series>();
  const creatorId = useCreatorId();
  const on = useModules();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const creators = useQuery({
    queryKey: ["creators"],
    queryFn: endpoints.creators,
  });
  // shortcut: stage counts are taken from the newest 100 videos, add a server-side count when a workspace has more.
  const jobs = useQuery({
    queryKey: ["jobs", "overview", creatorId],
    queryFn: () => endpoints.listJobs(100, 0, creatorId),
    refetchInterval: 10000,
    enabled: on("videos"),
  });
  const plan = useQuery({
    queryKey: ["calendar", "overview"],
    queryFn: () => endpoints.calendar(day(0), day(13)),
    enabled: on("calendar"),
  });
  const contracts = useQuery({
    queryKey: ["contracts"],
    queryFn: endpoints.contracts,
    enabled: on("results"),
  });
  const activity = useQuery({
    queryKey: ["activity"],
    queryFn: () => endpoints.activity(8),
    refetchInterval: 15000,
  });
  const runs = useQuery({
    queryKey: ["skill-runs", "all", creatorId],
    queryFn: () => endpoints.skillRuns(undefined, creatorId),
    refetchInterval: 10000,
    enabled: on("agents"),
  });
  const requests = useQuery({
    queryKey: ["approval-requests"],
    queryFn: endpoints.approvalRequests,
  });
  const skills = useQuery({ queryKey: ["skills"], queryFn: endpoints.skills, enabled: on("agents") });
  const opps = useQuery({
    queryKey: ["radar", "overview", creatorId],
    queryFn: () =>
      radar.list({ brand_id: creatorId || undefined, status: "new" }),
    enabled: on("radar"),
  });

  const all = creators.data?.items ?? [];
  const mine = creators.data?.items.filter(
    (c) => !creatorId || c.id === creatorId,
  );
  const who = creatorId ? all.find((c) => c.id === creatorId)?.name : undefined;
  const nameOf = (id: string) => all.find((c) => c.id === id)?.name;
  const items = jobs.data?.items ?? [];
  const at = (status: string) =>
    jobs.data ? items.filter((j) => j.status === status).length : null;
  // One source for every count on this page: the creator-scoped job list.
  const awaiting = items
    .filter((j) => j.status === "AWAITING_APPROVAL")
    .sort((x, y) => x.updated_at.localeCompare(y.updated_at));
  const failed = items.filter((j) => j.status === "FAILED").length;
  const failedRuns =
    runs.data?.items.filter((r) => r.status === "failed").length ?? 0;
  const asks = requests.data?.items.length ?? 0;
  const live = items.filter((j) => PROCESSING.includes(j.status));
  const working = runs.data ? runs.data.items.filter(isOpen).length : null;
  const counts = PIPELINE.map(([s]) => at(s) ?? 0);
  const onLine = counts.reduce((a, b) => a + b, 0);
  const upcoming = plan.data?.items
    .filter((e) => !creatorId || e.brand_id === creatorId)
    .sort((x, y) => x.slot_date.localeCompare(y.slot_date))
    .slice(0, 5);
  const ranked = mine
    ? [...mine].sort((x, y) => y.published - x.published).slice(0, 5)
    : [];
  const best = [...(opps.data?.items ?? [])]
    .sort((x, y) => (y.opportunity_score ?? -1) - (x.opportunity_score ?? -1))
    .slice(0, 4);
  // Daily series for the chosen period, oldest first, from the same newest-100 lists as every other count here.
  const days = Array.from({ length: range }, (_, k) => day(k - range + 1));
  const perDay = <T,>(list: T[], at: (x: T) => string) =>
    days.map((d) => list.filter((x) => at(x).slice(0, 10) === d).length);
  const started = perDay(items, (j) => j.created_at);
  // A published video's last update is when it went out.
  const published = perDay(
    items.filter((j) => j.status === "PUBLISHED"),
    (j) => j.updated_at,
  );
  const asked = perDay(awaiting, (j) => j.updated_at);
  const ran = perDay(runs.data?.items ?? [], (r) => r.created_at);
  const shown = SERIES.filter(([k]) => on(k === "runs" ? "agents" : "videos"));
  const series = shown.some(([k]) => k === picked) ? picked! : (shown[0]?.[0] ?? "started");
  const chart = { started, published, runs: ran }[series];
  const skillName = (slug: string) =>
    skills.data?.items.find((x) => x.slug === slug)?.name ??
    slug.replace(/[-_]/g, " ");
  const nothing =
    (jobs.data || !on("videos")) && awaiting.length + failed + failedRuns + asks === 0;

  return (
    <section aria-labelledby="home-h" className="space-y-6">
      <header className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <p className="eyebrow">Dashboard</p>
          <h1 id="home-h" className="page-title">
            Platform Overview
          </h1>
          <p className="mt-1 text-[15px] text-muted">
            Your content operating system: plan, create, review and publish with
            AI agents.{" "}
            <span className="font-medium text-ink">
              {who ?? "All creators"}
            </span>
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-3">
          <label className="relative">
            <span className="sr-only">Period</span>
            <CalendarDays
              aria-hidden="true"
              className="pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2 text-muted"
            />
            <select
              className="field mt-0 min-h-11 w-auto rounded-xl pr-9 pl-10 text-sm font-semibold"
              value={range}
              onChange={(e) => setRange(Number(e.target.value))}
            >
              {[7, 14, 30].map((n) => (
                <option key={n} value={n}>
                  Last {n} days
                </option>
              ))}
            </select>
          </label>
          {awaiting.length > 0 && (
            <Link to="/approvals" className="btn-primary">
              Review {awaiting.length}{" "}
              {awaiting.length === 1 ? "video" : "videos"}
            </Link>
          )}
        </div>
      </header>

      {jobs.data?.items.length === 0 && !creatorId && me.data && me.data.role !== "viewer" && (
        <section aria-labelledby="start-h" className="panel p-5">
          <h2 id="start-h" className="text-lg font-semibold">
            Start here
          </h2>
          <ol className="mt-3 grid gap-3 sm:grid-cols-3">
            {START_STEPS.filter(([to]) => on(moduleOf(to))).map(([to, title, about], i) => (
              <li key={to}>
                <Link to={to} className="press block h-full rounded-md border border-line p-4 hover:border-action">
                  <span className="block font-semibold">
                    {i + 1}. {title}
                  </span>
                  <span className="hint block">{about}</span>
                </Link>
              </li>
            ))}
          </ol>
        </section>
      )}

      {me.data?.creator && (
        <Link to="/my-offers" className="panel press [--press:0.985] flex min-h-11 flex-wrap items-center justify-between gap-3 p-4 hover:border-action">
          <span>
            <strong className="block">Your campaign offers</strong>
            <span className="hint">Answer offers, send drafts and see what you earned.</span>
          </span>
          <span className="font-semibold">Open My offers</span>
        </Link>
      )}

      <ul
        aria-label="Headline numbers"
        className="grid grid-cols-2 gap-3 empty:hidden sm:gap-4 xl:grid-cols-4"
      >
        {on("videos") && <><Kpi
          icon={Play}
          hue="blue"
          label="Videos in production"
          value={jobs.data ? live.length : null}
          to="/jobs"
          spark={jobs.data ? started : undefined}
          note={jobs.data ? `${sum(started)} started` : undefined}
        />
        <Kpi
          icon={CircleCheck}
          hue="lime"
          label="Videos published"
          value={at("PUBLISHED")}
          to={on("analytics") ? "/analytics" : "/jobs"}
          spark={jobs.data ? published : undefined}
          note={jobs.data ? `${sum(published)} in ${range} days` : undefined}
        /></>}
        {on("agents") && <Kpi
          icon={Users}
          hue="action"
          label="Agent runs"
          value={runs.data ? sum(ran) : null}
          to="/skills"
          spark={runs.data ? ran : undefined}
          note={
            working
              ? `${working} working now`
              : runs.data
                ? "none running"
                : undefined
          }
        />}
        {on("videos") && <Kpi
          icon={ChartColumn}
          hue="teal"
          label="Waiting for your approval"
          value={jobs.data ? awaiting.length : null}
          of={jobs.data ? String(onLine) : undefined}
          to="/approvals"
          spark={jobs.data ? asked : undefined}
          note={
            awaiting[0] ? `oldest ${age(awaiting[0].updated_at)}` : undefined
          }
        />}
      </ul>

          {on("videos") && <section aria-labelledby="home-line" className="panel p-5 lg:p-6">
            <div className="flex flex-wrap items-baseline justify-between gap-3">
              <h2 id="home-line" className="text-lg font-bold">
                Production Workflow
              </h2>
              <Link
                to="/jobs"
                className={`${quiet} inline-flex items-center gap-1`}
              >
                Open pipeline{" "}
                <ChevronRight aria-hidden="true" className="size-4" />
              </Link>
            </div>
            <p className="hint mt-1">
              {!jobs.data
                ? "Counting videos"
                : onLine === 0
                  ? "No video is on the line yet"
                  : `${onLine} ${onLine === 1 ? "video" : "videos"} on the line${
                      awaiting.length
                        ? `, ${awaiting.length} waiting for your approval`
                        : live.length
                          ? `, ${live.length} being made now`
                          : ""
                    }`}
            </p>
            <div className="mt-4">
              <QueryState q={jobs} what="the pipeline" />
            </div>
            <ol
              aria-label="Videos at each stage"
              className="mt-5 grid grid-cols-3 gap-y-6 sm:grid-cols-9"
            >
              {PIPELINE.map(([status, label], i) => {
                const n = at(status);
                const ask = status === "AWAITING_APPROVAL";
                const done = !!n && !ask;
                const prev = i > 0 && !!at(PIPELINE[i - 1][0]);
                return (
                  <li
                    key={status}
                    aria-label={label}
                    className="relative flex min-w-0 flex-col items-center text-center"
                  >
                    {/* The rail to the previous station; phones wrap every third, so those rows start fresh. */}
                    {i > 0 && (
                      <span
                        aria-hidden="true"
                        className={`absolute top-5 right-[calc(50%+20px)] h-0.5 w-[calc(100%-40px)] ${prev && done ? "bg-ok" : ask && n ? "bg-highlight" : "bg-line"} ${i % 3 === 0 ? "max-sm:hidden" : ""}`}
                      />
                    )}
                    <span
                      aria-hidden="true"
                      className={`relative grid size-10 place-items-center rounded-full border-2 ${
                        ask && n
                          ? "border-highlight bg-raise ring-4 ring-highlight/15"
                          : done
                            ? "border-ok/40 bg-ok-bg text-ok"
                            : "border-line bg-well"
                      }`}
                    >
                      {done && <Check className="size-5" strokeWidth={2.5} />}
                      {ask && !!n && (
                        <span className="size-3.5 rounded-full bg-highlight" />
                      )}
                    </span>
                    <span
                      className={`mt-2.5 block text-[13px] leading-snug font-semibold ${ask && n ? "text-action" : "text-ink"}`}
                    >
                      {label}
                    </span>
                    <span
                      className={`mt-0.5 block font-display leading-tight font-bold tabular-nums ${ask && n ? "text-xl text-action" : "text-base text-ink"}`}
                    >
                      {n ?? "—"}
                    </span>
                  </li>
                );
              })}
            </ol>
            {jobs.data && jobs.data.total > items.length && (
              <p className="hint mt-4">
                Counts cover the newest {items.length} videos only
              </p>
            )}
          </section>}

      <div className="grid gap-6 xl:grid-cols-12">
        <section aria-labelledby="home-key" className="panel p-5 lg:p-6 xl:col-span-4">
          <h2 id="home-key" className="text-lg font-bold">
            Key numbers
          </h2>
          <div className="mt-4">
          <ul
            aria-label="Key numbers"
            className="grid grid-cols-2 gap-3"
          >
            <Figure
              icon={Users}
              label="Active creators"
              value={
                creators.data
                  ? all.filter((c) => c.status === "active").length
                  : null
              }
              to="/creators"
            />
            {on("videos") && <Figure
              icon={Play}
              label="Published"
              value={at("PUBLISHED")}
              to={on("analytics") ? "/analytics" : "/jobs"}
            />}
            {on("agents") && <Figure
              icon={Sparkles}
              label="Agents working"
              value={working}
              to="/skills"
            />}
            <Figure icon={Radio} label="Reach" value={null}>
              <Link
                to="/integrations"
                className="text-xs text-action hover:underline underline-offset-4"
              >
                Connect a channel
              </Link>
            </Figure>
          </ul>
          </div>
        </section>
        {on("agents") && <Panel
          id="home-agents"
          title="Agent Activity"
          to="/skills"
          link="View all agents"
          className="xl:col-span-8"
        >
          <QueryState q={runs} what="agent activity" />
          {runs.data && runs.data.items.length === 0 && (
            <p className="hint">
              No agent has run yet. Run one from AI Agents.
            </p>
          )}
          <ul className="divide-y divide-line">
            {runs.data?.items.slice(0, 6).map((r) => {
              const [word, dot] = RUN[r.status] ?? [
                r.status,
                "bg-line text-muted",
              ];
              return (
                <li
                  key={r.id}
                  className="grid grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3 py-2.5 sm:grid-cols-[auto_minmax(0,11rem)_6.5rem_minmax(0,1fr)_5rem_4.5rem]"
                >
                  <span className="icon-chip size-9 rounded-lg">
                    <Bot aria-hidden="true" className="size-4" />
                  </span>
                  <span className="truncate text-sm font-semibold">
                    {skillName(r.skill)}
                  </span>
                  <span
                    className={`inline-flex items-center gap-1.5 text-xs font-medium ${dot.split(" ")[1]}`}
                  >
                    <span
                      aria-hidden="true"
                      className={`size-1.5 rounded-full ${dot.split(" ")[0]}`}
                    />
                    {word}
                  </span>
                  <span className="hint col-span-2 col-start-2 truncate text-xs sm:col-span-1 sm:col-start-auto">
                    {r.input.request}
                  </span>
                  <span className="hidden text-right text-sm font-semibold tabular-nums sm:block">{inr(r.cost_minor)}</span>
                  <span className="hint hidden text-right text-xs whitespace-nowrap sm:block">{ago(r.created_at)}</span>
                </li>
              );
            })}
          </ul>
        </Panel>}
      </div>

      <div className="grid gap-6 lg:grid-cols-2 xl:grid-cols-[1.3fr_1fr_1fr]">
        {(on("videos") || on("agents")) && <section
          aria-labelledby="home-perf"
          className="panel min-w-0 space-y-4 p-5 lg:col-span-2 xl:col-span-1"
        >
          <div className="flex flex-wrap items-center justify-between gap-3">
            <h2 id="home-perf" className="text-lg font-bold">
              Usage &amp; Performance
            </h2>
            <div
              role="group"
              aria-label="Chart series"
              className="flex gap-1 rounded-xl border border-line p-1"
            >
              {shown.map(([k, name]) => (
                <button
                  key={k}
                  type="button"
                  aria-pressed={series === k}
                  onClick={() => setSeries(k)}
                  className={`min-h-8 rounded-lg px-2.5 text-[13px] font-medium ${series === k ? "bg-raise text-action" : "text-muted hover:text-ink"}`}
                >
                  {name}
                </button>
              ))}
            </div>
          </div>
          <p className="flex items-baseline gap-2">
            <span className="font-display text-[32px] leading-none font-bold tabular-nums">
              {sum(chart)}
            </span>
            <span className="text-muted">
              {SERIES.find(([k]) => k === series)?.[2]} in the last {range} days
            </span>
          </p>
          <TrendChart
            values={chart}
            days={days}
            label={`${SERIES.find(([k]) => k === series)?.[2]} per day: ${chart.join(", ")}`}
          />
        </section>}

        {on("radar") && <Panel
          id="home-radar"
          title="From the Radar"
          to="/radar"
          link="Open Trend Radar"
        >
          <QueryState q={opps} what="opportunities" />
          {opps.data && best.length === 0 && (
            <p className="hint">
              No new opportunities yet.{" "}
              <Link to="/sources" className={quiet}>
                Add a source
              </Link>
            </p>
          )}
          <ul className="divide-y divide-line">
            {best.map((o) => (
              <li key={o.id}>
                <Link
                  to={`/radar/${o.id}`}
                  className="flex items-center gap-3 py-3 hover:text-action"
                >
                  <Flame
                    aria-hidden="true"
                    className="size-5 shrink-0 text-[#f26b1d]"
                  />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-sm font-medium">
                      {o.title}
                    </span>
                    <span className="hint block truncate text-xs">
                      {[
                        o.lifecycle === "insufficient"
                          ? "not enough data yet"
                          : o.lifecycle,
                        o.platform,
                        `${o.evidence_count} ${o.evidence_count === 1 ? "source" : "sources"}`,
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    </span>
                  </span>
                  <span
                    className="shrink-0 font-display text-lg font-medium tabular-nums"
                    title="Opportunity score, 0 to 100"
                  >
                    {o.opportunity_score === null
                      ? "—"
                      : Math.round(o.opportunity_score)}
                  </span>
                </Link>
              </li>
            ))}
          </ul>
        </Panel>}
        <Panel id="home-activity" title="Recent Activity">
          <QueryState q={activity} what="recent activity" />
          {activity.data && activity.data.items.length === 0 && (
            <p className="hint">Nothing has happened yet</p>
          )}
          <ul className="divide-y divide-line">
            {activity.data?.items.map((e) => (
              <li key={e.id}>
                <Link
                  to={(WHERE[e.entity] ?? (() => "/"))(e.entity_id)}
                  className="flex items-center gap-3 py-2.5 hover:text-action"
                >
                  <span className="grid size-8 shrink-0 place-items-center rounded-full bg-raise text-action">
                    <Activity aria-hidden="true" className="size-4" />
                  </span>
                  <span className="min-w-0 flex-1 truncate text-sm font-medium">
                    {happened(e.action)}
                    {e.module && `: ${MODULE_NAMES[e.module] ?? e.module}`}
                  </span>
                  <span
                    className="hint shrink-0 text-xs tabular-nums"
                    title={when(e.created_at)}
                  >
                    {ago(e.created_at)}
                  </span>
                </Link>
              </li>
            ))}
          </ul>
        </Panel>
      </div>

      <div className="grid gap-6 lg:grid-cols-12">
        <Panel
          id="home-needs"
          title="Needs you"
          to={awaiting.length ? "/approvals" : undefined}
          link={`Review all ${awaiting.length}`}
          className="lg:col-span-7"
        >
          {on("videos") && <QueryState q={jobs} what="what needs you" />}
          {nothing && (
            <p className="hint">All clear, nothing is waiting on you</p>
          )}
          {awaiting.length > 0 && (
            <ul className="divide-y divide-line">
              {awaiting.slice(0, 5).map((j) => (
                <li key={j.id}>
                  <Link
                    to={`/jobs/${j.id}`}
                    className="flex items-center justify-between gap-4 py-2.5 hover:text-action"
                  >
                    <span className="min-w-0">
                      <span className="block truncate text-sm font-medium">
                        {j.topic}
                      </span>
                      <span className="hint block truncate text-xs">
                        {nameOf(j.brand_id) ?? "Creator"} · ready for review
                      </span>
                    </span>
                    <span className="shrink-0 text-xs text-wait tabular-nums">
                      waiting {age(j.updated_at)}
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          )}
          {(failed > 0 || failedRuns > 0 || asks > 0) && (
            <ul className="space-y-1.5 border-t border-line pt-3 text-sm">
              {failed > 0 && (
                <li>
                  <Link
                    to="/jobs?view=board"
                    className="text-danger hover:underline underline-offset-4"
                  >
                    {failed} {failed === 1 ? "video" : "videos"} failed
                  </Link>
                </li>
              )}
              {failedRuns > 0 && (
                <li>
                  <Link
                    to="/skills"
                    className="text-danger hover:underline underline-offset-4"
                  >
                    {failedRuns} agent {failedRuns === 1 ? "run" : "runs"}{" "}
                    failed
                  </Link>
                </li>
              )}
              {asks > 0 && (
                <li>
                  <Link to="/approvals" className="hover:text-action">
                    {asks} agent {asks === 1 ? "request" : "requests"} to
                    approve
                  </Link>
                </li>
              )}
            </ul>
          )}
        </Panel>
        <div className="space-y-6 lg:col-span-5">
          {on("calendar") && <Panel
            id="home-up"
            title="Coming up"
            to="/calendar"
            link={upcoming?.length === 0 ? "Plan the week" : "Calendar"}
          >
            <QueryState q={plan} what="the schedule" />
            {upcoming && upcoming.length === 0 && (
              <p className="hint">Nothing is planned for the next two weeks</p>
            )}
            <ul className="divide-y divide-line">
              {upcoming?.map((e) => (
                <li
                  key={e.id}
                  className="flex items-center justify-between gap-4 py-2.5"
                >
                  <span className="min-w-0">
                    <span className="block truncate text-sm font-medium">
                      {e.topic_title}
                    </span>
                    <span className="hint block text-xs">
                      {dayLabel(e.slot_date)}
                    </span>
                  </span>
                  <span className="hint shrink-0 text-xs">
                    {e.status === "planned" ? "Planned" : "In production"}
                  </span>
                </li>
              ))}
            </ul>
          </Panel>}
        </div>
      </div>

      <div className="grid gap-6 md:grid-cols-2">
        {on("videos") && <Panel
          id="home-now"
          title="In production now"
          to="/jobs/new"
          link="New video"
          className={live.length ? "live-edge" : ""}
        >
          <QueryState q={jobs} what="videos in production" />
          {jobs.data && live.length === 0 && (
            <p className="hint">Nothing is being made right now</p>
          )}
          {live.slice(0, 4).map((j) => (
            <div key={j.id} className="space-y-2">
              <Link
                to={`/jobs/${j.id}`}
                className="block truncate text-sm font-medium hover:text-action"
              >
                {j.topic}
              </Link>
              <p className="hint text-xs">
                {statusText(j.status)} · {j.target_seconds}s ·{" "}
                {j.platforms.join(", ") || "no platforms"}
              </p>
              <StageStrip states={statesFromStatus(j.status)} compact />
            </div>
          ))}
        </Panel>}
        <div className="space-y-6">
          {all.length > 1 && (
            <Panel
              id="home-creators"
              title="Creators"
              to="/creators"
              link="Manage"
            >
              <QueryState q={creators} what="creators" />
              <ol className="divide-y divide-line">
                {ranked.map((c) => (
                  <li
                    key={c.id}
                    className="flex items-center justify-between gap-4 py-2.5"
                  >
                    <span className="min-w-0 truncate text-sm font-medium">
                      {c.name}
                    </span>
                    <span className="hint shrink-0 text-xs tabular-nums">
                      {c.published} published, {c.in_production} in production
                    </span>
                  </li>
                ))}
              </ol>
            </Panel>
          )}
          {on("results") && <Panel
            id="home-results"
            title="Results"
            to="/results/new"
            link="Set a target"
          >
            <QueryState q={contracts} what="results" />
            {contracts.data && contracts.data.items.length === 0 && (
              <p className="hint">
                No outcome contract yet. Reach, leads and revenue appear here
                only once a contract measures them.
              </p>
            )}
            <ul className="divide-y divide-line">
              {contracts.data?.items.slice(0, 4).map((c) => (
                <li key={c.id}>
                  <Link
                    to={`/results/${c.id}`}
                    className="flex items-center justify-between gap-4 py-2.5 hover:text-action"
                  >
                    <span className="min-w-0 truncate text-sm font-medium">
                      {c.title}
                    </span>
                    <span className="hint shrink-0 text-xs">
                      {c.status.replace("_", " ")}
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          </Panel>}
        </div>
      </div>
    </section>
  );
}
