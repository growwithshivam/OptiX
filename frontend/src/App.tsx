import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Bot, ChevronDown, ChevronsLeft, ChevronsRight, CircleCheck, Ellipsis, Handshake, Inbox, LayoutDashboard, LogOut, Menu, Moon, Plus, SquareKanban, Sun, UserRound, Wallet, X, type LucideIcon } from "lucide-react";
import { MotionConfig, motion } from "motion/react";
import { lazy, Suspense, useEffect, useId, useState, type ComponentType } from "react";
import { Toaster } from "sonner";
import { Navigate, NavLink, Route, Routes, useLocation, useNavigate, useNavigationType } from "react-router-dom";
import { authApi, forgetOldToken, oldToken } from "./api/auth";
import { ApiError, endpoints, inr } from "./api/client";
import { Brand } from "./components/Brand";
import { AREAS, firstLinks, HomePage } from "./pages/Home";
import { setCreator, useCreatorId } from "./creator";
import { MODULE_NAMES, moduleOf, useModules } from "./modules";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { NeedsYou, Search, SearchSheet } from "./components/HeaderTools";
import { Sheet, SheetClose, SheetContent, SheetTrigger, useOpenHere } from "./components/ui/sheet";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "./components/ui/dropdown-menu";
import { useUi } from "./stores/ui";

/** Each page is its own chunk, loaded when first opened. Overview ships with the shell. */
const page = <K extends string>(load: () => Promise<Record<K, ComponentType>>, name: K) =>
  lazy(() => load().then((m) => ({ default: m[name] })));
const ApprovalsPage = page(() => import("./pages/Approvals"), "ApprovalsPage");
const JobDetailPage = page(() => import("./pages/JobDetail"), "JobDetailPage");
const JobsPage = page(() => import("./pages/Jobs"), "JobsPage");
const NewJobPage = page(() => import("./pages/NewJob"), "NewJobPage");
const SettingsPage = page(() => import("./pages/Settings"), "SettingsPage");
const AccountPage = page(() => import("./pages/Account"), "AccountPage");
const LoginPage = page(() => import("./pages/SignIn"), "LoginPage");
const RegisterPage = page(() => import("./pages/SignIn"), "RegisterPage");
const ForgotPasswordPage = page(() => import("./pages/SignIn"), "ForgotPasswordPage");
const SwipePage = page(() => import("./pages/Swipe"), "SwipePage");
const AgentsPage = page(() => import("./pages/Agents"), "AgentsPage");
const BudgetPage = page(() => import("./pages/Budget"), "BudgetPage");
const AnalyticsPage = page(() => import("./pages/Analytics"), "AnalyticsPage");
const StyleKitsPage = page(() => import("./pages/StyleKits"), "StyleKitsPage");
const SkillsPage = page(() => import("./pages/Skills"), "SkillsPage");
const StudioPage = page(() => import("./pages/Studio"), "StudioPage");
const StudioProjectPage = page(() => import("./pages/StudioProject"), "StudioProjectPage");
const EditorPage = page(() => import("./pages/Editor"), "EditorPage");
const DirectoryPage = page(() => import("./pages/Directory"), "DirectoryPage");
const DirectoryImportPage = page(() => import("./pages/DirectoryImport"), "DirectoryImportPage");
const TeamPage = page(() => import("./pages/Team"), "TeamPage");
const ModulesPage = page(() => import("./pages/Modules"), "ModulesPage");
const PaymentsPage = page(() => import("./pages/Payments"), "PaymentsPage");
const FinancePage = page(() => import("./pages/Finance"), "FinancePage");
const MyOffersPage = page(() => import("./pages/MyOffers"), "MyOffersPage");
const CampaignsPage = page(() => import("./pages/Campaigns"), "CampaignsPage");
const NewCampaignPage = page(() => import("./pages/Campaigns"), "NewCampaignPage");
const CampaignPage = page(() => import("./pages/Campaign"), "CampaignPage");
const AgentQualityPage = page(() => import("./pages/AgentQuality"), "AgentQualityPage");
const ApprovalLogPage = page(() => import("./pages/ApprovalLog"), "ApprovalLogPage");
const DashboardsPage = page(() => import("./pages/Dashboards"), "DashboardsPage");
const DemoRequestsPage = page(() => import("./pages/DemoRequests"), "DemoRequestsPage");
const LandingPage = page(() => import("./pages/Landing"), "LandingPage");
const DemoPage = page(() => import("./pages/Landing"), "DemoPage");
const JoinPage = page(() => import("./pages/Team"), "JoinPage");
const CreatorsPage = page(() => import("./pages/Creators"), "CreatorsPage");
const GuidelinesPage = page(() => import("./pages/Guidelines"), "GuidelinesPage");
const IntegrationsPage = page(() => import("./pages/Integrations"), "IntegrationsPage");
const CalendarPage = page(() => import("./pages/Calendar"), "CalendarPage");
const TopicsPage = page(() => import("./pages/Topics"), "TopicsPage");
const RadarPage = page(() => import("./pages/Radar"), "RadarPage");
const IdeasPage = page(() => import("./pages/Ideas"), "IdeasPage");
const SourcesPage = page(() => import("./pages/Sources"), "SourcesPage");
const AlertsPage = page(() => import("./pages/Alerts"), "AlertsPage");
const ContractDetailPage = page(() => import("./pages/Contracts"), "ContractDetailPage");
const ContractsPage = page(() => import("./pages/Contracts"), "ContractsPage");
const NewContractPage = page(() => import("./pages/Contracts"), "NewContractPage");
const RunDetailPage = page(() => import("./pages/Runs"), "RunDetailPage");
const RunsPage = page(() => import("./pages/Runs"), "RunsPage");

const navLink = ({ isActive }: { isActive: boolean }) =>
  `flex min-h-9 items-center gap-3 rounded-[10px] px-3 text-[15px] font-medium transition-colors ${
    isActive ? "nav-active" : "text-ink/85 hover:bg-white/5 hover:text-ink"
  }`;

function BudgetMeter() {
  const usage = useQuery({ queryKey: ["usage"], queryFn: endpoints.usage, refetchInterval: 10000 });
  if (!usage.data) return null;
  const { committed_minor: used, monthly_cap_minor: cap } = usage.data;
  const pct = cap > 0 ? Math.min(100, Math.round((used / cap) * 100)) : 0;
  return (
    <div className="space-y-2.5 rounded-2xl border border-white/10 bg-white/[0.04] p-4">
      <p className="text-base font-bold text-ink">Budget this month</p>
      <div className="flex items-center gap-3">
      <div
        role="meter"
        aria-label="Budget used this month"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={pct}
        aria-valuetext={`${inr(used)} of ${inr(cap)}`}
        className="h-2 flex-1 overflow-hidden rounded-full bg-white/10"
      >
        <div className={`h-full rounded-full ${pct >= 90 ? "bg-danger" : "bg-highlight"}`} style={{ width: `${Math.max(pct, 2)}%` }} />
      </div>
        <span className="text-sm font-semibold tabular-nums text-ink">{pct}%</span>
      </div>
      <p className="text-xs tabular-nums text-muted">
        {inr(used)} of {inr(cap)}/month
      </p>
      <NavLink to="/budget" aria-label="Budget this month: view usage" className="flex min-h-10 items-center justify-center gap-2 rounded-xl bg-action text-sm font-semibold text-on-action hover:bg-action-hover">
        <Wallet aria-hidden="true" className="size-4" />
        View usage
      </NavLink>
    </div>
  );
}

/** Choose whose work you are looking at. Paused and archived creators are managed on the Creators page. */
function CreatorSwitcher({ pill = false }: { pill?: boolean }) {
  const creators = useQuery({ queryKey: ["creators"], queryFn: endpoints.creators });
  const id = useCreatorId();
  const fieldId = useId();
  const active = creators.data?.items.filter((c) => c.status === "active") ?? [];
  return (
    <div>
      <label htmlFor={fieldId} className={pill ? "sr-only" : "section-label"}>
        Creator
      </label>
      <select id={fieldId} className={pill ? "field mt-0 min-h-10 w-auto max-w-44 rounded-xl py-0 text-sm font-medium" : "field"} value={active.some((c) => c.id === id) ? id : ""} onChange={(e) => setCreator(e.target.value)}>
        <option value="">All creators</option>
        {active.map((c) => (
          <option key={c.id} value={c.id}>
            {c.name}
          </option>
        ))}
      </select>
    </div>
  );
}

const useWaiting = () => {
  const approvals = useQuery({ queryKey: ["approvals"], queryFn: endpoints.approvals, refetchInterval: 10000 });
  const requests = useQuery({ queryKey: ["approval-requests"], queryFn: endpoints.approvalRequests, refetchInterval: 10000 });
  return (approvals.data?.items.length ?? 0) + (requests.data?.items.length ?? 0);
};

/** A job's own page belongs to Jobs; the new-video form has its own entry. */
const inJobs = (pathname: string) => pathname.startsWith("/jobs") && pathname !== "/jobs/new";

/** Only the workspace that runs this site gets the requests from its public page. */
const DEMO_INBOX: [string, string, LucideIcon] = ["/demo-requests", "Demo requests", Inbox];

/** What the sidebar holds: the creator, every destination and the budget. Shared by the desktop rail and the phone menu. */
function NavBody({ collapsed = false, switcher = false }: { collapsed?: boolean; switcher?: boolean }) {
  const { pathname } = useLocation();
  const waiting = useWaiting();
  const on = useModules();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const hide = collapsed ? "hidden" : "";
  const label = collapsed ? "sr-only" : "";
  const areas = AREAS.map((a) => ({
    ...a,
    links: (a.title === "Administration" && me.data?.demo_inbox ? [...a.links, DEMO_INBOX] : a.links).filter(([to]) => on(moduleOf(to))),
  }));
  const top = firstLinks(me.data?.person?.account_type);
  const first = top.flatMap((to) => areas.flatMap((a) => a.links).filter((l) => l[0] === to));
  const more = areas.map((a) => ({ ...a, links: a.links.filter(([to]) => !top.includes(to)) })).filter((a) => a.links.length);
  // Open on a page that is listed there, so the menu always shows where you are.
  const here = !!me.data && more.some((a) => a.links.some(([to]) => pathname === to || pathname.startsWith(`${to}/`)));
  const [chosen, setChosen] = useState<{ at: string; open: boolean }>(); // holds until you go to another page
  const open = chosen?.at === pathname ? chosen.open : here;
  const item = ([to, name, Icon]: [string, string, LucideIcon]) =>
    to === "/approvals" ? (
      <NavLink key={to} to={to} className={navLink} aria-label={`Approvals, ${waiting} waiting`} title={collapsed ? "Approvals" : undefined}>
        <Icon aria-hidden="true" className="size-[18px] shrink-0" />
        <span className={label}>Approvals</span>
        {waiting > 0 && (
          <span aria-hidden="true" className={`ml-auto rounded-full bg-wait-bg px-2 text-xs font-semibold tabular-nums text-wait ${hide}`}>
            {waiting}
          </span>
        )}
      </NavLink>
    ) : (
      <NavLink
        key={to}
        to={to}
        end={to === "/jobs/new"}
        title={collapsed ? name : undefined}
        className={to === "/jobs" ? () => navLink({ isActive: inJobs(pathname) }) : navLink}
      >
        <Icon aria-hidden="true" className="size-[18px] shrink-0" />
        <span className={label}>{name}</span>
      </NavLink>
    );
  return (
    <>
      {switcher && <CreatorSwitcher />}
      <nav aria-label="Main" className="-mx-1 flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto px-1 pb-6 [mask-image:linear-gradient(to_bottom,black_calc(100%-28px),transparent)]">
        <NavLink to="/" end className={navLink} title={collapsed ? "Overview" : undefined}>
          <LayoutDashboard aria-hidden="true" className="size-[18px] shrink-0" />
          <span className={label}>Overview</span>
        </NavLink>
        {me.data?.creator && (
          <NavLink to="/my-offers" className={navLink} title={collapsed ? "My offers" : undefined}>
            <Handshake aria-hidden="true" className="size-[18px] shrink-0" />
            <span className={label}>My offers</span>
          </NavLink>
        )}
        {first.map(item)}
        {more.length > 0 && (
          <button
            type="button"
            aria-expanded={open}
            aria-controls="more-pages"
            title={collapsed ? "More" : undefined}
            className={`${navLink({ isActive: false })} mt-2 w-full`}
            onClick={() => setChosen({ at: pathname, open: !open })}
          >
            <Ellipsis aria-hidden="true" className="size-[18px] shrink-0" />
            <span className={label}>More</span>
            <ChevronDown aria-hidden="true" className={`ml-auto size-4 transition-transform ${open ? "rotate-180" : ""} ${hide}`} />
          </button>
        )}
        {open && (
          <div id="more-pages">
            {more.map((area) => (
              <div key={area.title}>
                <p className={`px-3 pt-4 pb-1.5 text-[11px] font-semibold tracking-wider text-ink/70 uppercase ${collapsed ? "invisible h-3 p-0" : ""}`}>{area.title}</p>
                {area.links.map(item)}
              </div>
            ))}
          </div>
        )}
      </nav>
      {/* The workspace's cap for video jobs. A creator pays under their own plan, on the Creator Studios page. */}
      {me.data && !me.data.creator && (
        <div className={`shrink-0 ${hide}`}>
          <BudgetMeter />
        </div>
      )}
    </>
  );
}

/** Desktop: the dark rail, collapsible to icons. Hidden below lg, where the bottom bar and menu sheet take over. */
function Sidebar() {
  const collapsed = useUi((s) => s.railCollapsed);
  const toggleRail = useUi((s) => s.toggleRail);
  return (
    <aside
      className={`dark-scope sticky top-0 hidden h-screen h-dvh shrink-0 border-r border-line bg-rail transition-[width] duration-200 lg:block ${
        collapsed ? "w-[68px]" : "w-60"
      }`}
    >
      <div className={`flex h-full flex-col gap-4 ${collapsed ? "px-3 py-5" : "px-3 py-5"}`}>
        <Brand collapsed={collapsed} tagline />
        <NavBody collapsed={collapsed} />
        <button
          type="button"
          onClick={toggleRail}
          aria-label={collapsed ? "Expand sidebar" : "Collapse sidebar"}
          className="flex min-h-9 shrink-0 items-center gap-2.5 rounded-md px-3 text-sm text-muted hover:bg-raise hover:text-ink"
        >
          {collapsed ? <ChevronsRight aria-hidden="true" className="size-4" /> : <ChevronsLeft aria-hidden="true" className="size-4" />}
          <span className={collapsed ? "hidden" : ""}>Collapse</span>
        </button>
      </div>
    </aside>
  );
}

function ThemeToggle({ withLabel = false }: { withLabel?: boolean }) {
  const dark = useUi((s) => s.theme === "dark");
  const toggleTheme = useUi((s) => s.toggleTheme);
  const name = dark ? "Use light theme" : "Use dark theme";
  return (
    <button type="button" className={withLabel ? "btn-secondary w-full" : "btn-secondary btn-icon"} aria-label={withLabel ? undefined : name} onClick={toggleTheme}>
      {dark ? <Sun aria-hidden="true" className="size-4" /> : <Moon aria-hidden="true" className="size-4" />}
      {withLabel && name}
    </button>
  );
}

/** Phones and tablets: the whole sidebar as a sheet from the left. */
function MenuSheet() {
  const [open, setOpen] = useOpenHere();
  return (
    <Sheet open={open} onOpenChange={setOpen}>
      <SheetTrigger className={bottomItem(false)}>
        <Menu aria-hidden="true" className="size-5" />
        Menu
      </SheetTrigger>
      <SheetContent
        title="Menu"
        className="dark-scope inset-y-0 left-0 w-[min(86vw,20rem)] gap-5 border-r border-line bg-rail p-5 pt-[max(1.25rem,env(safe-area-inset-top))] pb-[max(1.25rem,env(safe-area-inset-bottom))]"
      >
        <div className="flex items-center justify-between gap-3">
          <Brand />
          <SheetClose className="btn-secondary btn-icon" aria-label="Close menu">
            <X aria-hidden="true" className="size-4" />
          </SheetClose>
        </div>
        <NavBody switcher />
        <ThemeToggle withLabel />
      </SheetContent>
    </Sheet>
  );
}

const bottomItem = (active: boolean) =>
  `relative flex min-h-14 flex-1 flex-col items-center justify-center gap-1 rounded-md text-[11px] font-medium ${
    active ? "text-action" : "text-muted hover:text-ink"
  }`;

/** Phones and tablets: the four places people go most, one thumb away. Everything else is under Menu. */
function BottomNav() {
  const { pathname } = useLocation();
  const waiting = useWaiting();
  const on = useModules();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const items: [string, string, LucideIcon, boolean][] = [
    ["/", "Overview", LayoutDashboard, pathname === "/"],
    ["/jobs", "Pipeline", SquareKanban, inJobs(pathname)],
    ["/approvals", "Approvals", CircleCheck, pathname.startsWith("/approvals")],
    me.data?.creator ? ["/my-offers", "Offers", Handshake, pathname === "/my-offers"] : ["/skills", "Agents", Bot, pathname.startsWith("/skills")],
  ];
  return (
    <nav
      aria-label="Quick"
      className="fixed inset-x-0 bottom-0 z-30 flex gap-1 border-t border-line bg-surface px-2 pb-[env(safe-area-inset-bottom)] lg:hidden"
    >
      {items.filter(([to]) => on(moduleOf(to))).map(([to, name, Icon, active]) => (
        <NavLink key={to} to={to} aria-current={active ? "page" : undefined} className={bottomItem(active)}>
          {active && <span aria-hidden="true" className="absolute inset-x-4 top-0 h-[3px] rounded-full bg-highlight" />}
          <span className="relative">
            <Icon aria-hidden="true" className="size-5" />
            {to === "/approvals" && waiting > 0 && (
              <span aria-hidden="true" className="absolute -top-1.5 left-3 rounded-full bg-wait-bg px-1.5 text-[10px] font-semibold leading-4 tabular-nums text-wait">
                {waiting}
              </span>
            )}
          </span>
          <span>{to === "/approvals" ? <>Approvals<span className="sr-only">, {waiting} waiting</span></> : name}</span>
        </NavLink>
      ))}
      <MenuSheet />
    </nav>
  );
}

const CREATE: [string, string, string][] = [
  ["/jobs/new", "Faceless video", "From a topic to a finished vertical video."],
  ["/editor", "Edit a video", "Cut, caption and export your footage."],
  ["/skills", "Run an AI agent", "Captions, hooks, plans and audits."],
  ["/calendar", "Plan a week", "Fill the calendar from the best topics."],
];

/**
 * The bar above every page: whether the system is live, and one place to start anything.
 * Phones get a sticky 56px bar with the brand and icon buttons; desktop keeps the full search.
 */
function TopBar() {
  const { pathname } = useLocation();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const c = useQuery({ queryKey: ["controls"], queryFn: endpoints.controls, refetchInterval: 10000 });
  const on = useModules();
  const create = CREATE.filter(([to]) => on(moduleOf(to)));
  const stopped = c.data?.workspace_stop || c.data?.global_stop;
  const [text, tone, title] = stopped
    ? ["Emergency stop on", "bg-danger", "No new work starts until someone resumes."]
    : me.isError
      ? ["Server not reachable", "bg-danger", "The app could not load your account. It keeps trying."]
      : me.data?.mock_providers
        ? ["Mock mode", "bg-wait", "All providers are simulated. Nothing is published."]
        : me.data
          ? ["Live mode", "bg-highlight", "Live providers are in use."]
          : ["Checking", "bg-muted", ""];
  // On a phone the routine states shrink to a dot; problems keep their words.
  const quiet = !stopped && !me.isError;
  return (
    <header className="sticky top-0 z-30 -mx-4 mb-5 flex min-h-14 items-center gap-2 border-b border-line bg-paper px-4 max-[359px]:gap-1 pt-[env(safe-area-inset-top)] sm:-mx-8 sm:px-8 lg:static lg:mx-0 lg:mb-6 lg:gap-3 lg:border-0 lg:bg-transparent lg:px-0 lg:pt-0">
      <span className="lg:hidden">
        <Brand />
      </span>
      <div className="hidden w-full max-w-xl lg:mr-auto lg:block">
        <Search key={pathname} shortcut />
      </div>
      <span className="flex-1 lg:hidden" />
      <span className="lg:hidden">
        <SearchSheet />
      </span>
      <p title={title} className={`flex min-h-9 items-center gap-2 rounded-full border border-line bg-surface text-xs font-medium ${quiet ? "shrink-0 px-2.5 min-[430px]:px-3" : "min-w-0 px-3"}`}>
        <span aria-hidden="true" className={`size-2 shrink-0 rounded-full ${tone}`} />
        {/* Problems keep their words, cut short on a narrow phone; the full text stays in the title. */}
        <span className={quiet ? "max-[429px]:sr-only" : "truncate"}>{text}</span>
      </p>
      <span className="hidden lg:block">
        <CreatorSwitcher pill />
      </span>
      <NeedsYou />
      <span className="hidden lg:inline-flex">
        <ThemeToggle />
      </span>
      {create.length > 0 && <DropdownMenu>
        <DropdownMenuTrigger className="btn-primary btn-sm shrink-0 max-sm:w-11 max-sm:px-0" aria-label="Create new">
          <Plus aria-hidden="true" className="size-4" />
          <span className="max-sm:sr-only">Create new</span>
        </DropdownMenuTrigger>
        <DropdownMenuContent className="max-w-[calc(100vw-2rem)]">
          {create.map(([to, name, about]) => (
            <DropdownMenuItem key={to} asChild>
              <NavLink to={to}>
                <span className="block text-sm font-semibold">{name}</span>
                <span className="hint block text-xs">{about}</span>
              </NavLink>
            </DropdownMenuItem>
          ))}
        </DropdownMenuContent>
      </DropdownMenu>}
      <UserMenu />
    </header>
  );
}

/** Who is signed in, their account page and the way out. An API token has no person, so no menu. */
function UserMenu() {
  const qc = useQueryClient();
  const go = useNavigate();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const out = useMutation({
    meta: { toastError: true },
    mutationFn: authApi.signOut,
    onSuccess: () => {
      void go("/login");
      qc.clear();
    },
  });
  const person = me.data?.person;
  if (!person) return null;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger className="grid size-11 shrink-0 place-items-center rounded-full bg-action text-sm font-bold text-on-action lg:size-10" aria-label={`Account: ${person.name}`}>
        {person.name.trim().slice(0, 1).toUpperCase() || <UserRound aria-hidden="true" className="size-4" />}
      </DropdownMenuTrigger>
      <DropdownMenuContent className="max-w-[calc(100vw-2rem)]">
        <div className="border-b border-line px-3 pt-1 pb-3">
          <p className="truncate font-semibold">{person.name}</p>
          <p className="hint truncate">{person.email}</p>
          <p className="hint truncate">{me.data?.workspaces.find((w) => w.id === me.data.workspace_id)?.name}</p>
        </div>
        <DropdownMenuItem asChild>
          <NavLink to="/account" className="flex items-center gap-2.5 text-sm font-medium">
            <UserRound aria-hidden="true" className="size-4" /> Account and workspaces
          </NavLink>
        </DropdownMenuItem>
        <DropdownMenuItem className="flex items-center gap-2.5 text-sm font-medium" disabled={out.isPending} onSelect={() => out.mutate()}>
          <LogOut aria-hidden="true" className="size-4" /> Sign out
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** For browsers that used a workspace before accounts existed: one press brings its videos and creators along. */
function ConnectOldWorkspace() {
  const qc = useQueryClient();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const [token, setToken] = useState(oldToken);
  const drop = () => {
    forgetOldToken();
    setToken("");
  };
  const connect = useMutation({
    meta: { success: "Workspace connected", toastError: true },
    mutationFn: () => endpoints.claimWorkspace(token),
    onSuccess: () => {
      drop();
      return qc.resetQueries();
    },
  });
  if (!token || !me.data?.person) return null;
  return (
    <section aria-label="Existing workspace" className="panel mb-6 flex flex-wrap items-center gap-3 p-4">
      <p className="min-w-0 flex-1 basis-72">
        <strong className="block">This browser already has a workspace</strong>
        <span className="hint">Connect it to your account to keep its videos, creators and settings.</span>
      </p>
      <button type="button" className="btn-primary" disabled={connect.isPending} onClick={() => connect.mutate()}>
        Connect it
      </button>
      <button type="button" className="btn-secondary" disabled={connect.isPending} onClick={drop}>
        Start fresh
      </button>
    </section>
  );
}

/** Shown on every page while an emergency stop is on (ADR 0004). */
function StopBanner() {
  const c = useQuery({ queryKey: ["controls"], queryFn: endpoints.controls, refetchInterval: 10000 });
  if (!c.data || !(c.data.workspace_stop || c.data.global_stop)) return null;
  const reason = c.data.global_stop ? c.data.global_stop_reason : c.data.workspace_stop_reason;
  return (
    <div role="alert" className="mb-6 rounded-lg border border-danger bg-danger-bg p-4 text-danger">
      <p className="font-semibold">
        Emergency stop is on{c.data.global_stop ? " for every workspace" : ""}.
      </p>
      <p className="mt-1 text-sm">
        {reason ? `Reason: ${reason}. ` : ""}No new videos start and queued work waits until someone resumes.{" "}
        <NavLink to="/settings" className="font-semibold underline">
          Review in Settings
        </NavLink>
      </p>
    </div>
  );
}

function NotFound() {
  return (
    <section aria-labelledby="nf-h" className="panel max-w-xl space-y-3 p-6">
      <h1 id="nf-h" className="text-2xl font-semibold">
        This page does not exist
      </h1>
      <p className="hint">The link may be old, or the address has a typo.</p>
      <div className="flex flex-wrap gap-2">
        <NavLink to="/" className="btn-primary">
          Go to Overview
        </NavLink>
        <NavLink to="/jobs" className="btn-secondary">
          Open the pipeline
        </NavLink>
      </div>
    </section>
  );
}

/** An address inside a switched-off module, for example from a bookmark. The server refuses its data too. */
function ModuleOff({ module }: { module: string }) {
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  return (
    <section aria-labelledby="off-h" className="panel max-w-xl space-y-3 p-6">
      <h1 id="off-h" className="text-2xl font-semibold">
        {MODULE_NAMES[module]} is switched off
      </h1>
      <p className="hint">Its work is kept and comes back when an owner switches it on.</p>
      <div className="flex flex-wrap gap-2">
        {me.data?.role === "owner" && (
          <NavLink to="/modules" className="btn-primary">
            Open Modules
          </NavLink>
        )}
        <NavLink to="/" className="btn-secondary">
          Go to Overview
        </NavLink>
      </div>
    </section>
  );
}

const PUBLIC = ["/login", "/register", "/forgot-password", "/demo"];

/** The public pages stand alone; everything else needs a session. The server enforces both. */
export function App() {
  const { pathname } = useLocation();
  const dark = useUi((s) => s.theme === "dark");
  // The dark tokens already exist for the sidebar (.dark-scope); on the root they theme the whole app.
  useEffect(() => {
    document.documentElement.classList.toggle("dark-scope", dark);
  }, [dark]);
  if (!PUBLIC.includes(pathname)) return <SignedIn />;
  return (
    <ErrorBoundary what="this page">
      <Suspense fallback={<Loading />}>
        <Routes>
          <Route path="/demo" element={<DemoPage />} />
          <Route path="/login" element={<LoginPage />} />
          <Route path="/register" element={<RegisterPage />} />
          <Route path="/forgot-password" element={<ForgotPasswordPage />} />
        </Routes>
      </Suspense>
    </ErrorBoundary>
  );
}

const Loading = () => (
  <p role="status" className="hint grid min-h-dvh place-items-center">
    Loading…
  </p>
);

function SignedIn() {
  const { pathname, search } = useLocation();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  if (me.error instanceof ApiError && me.error.status === 401)
    return pathname === "/" ? (
      <Suspense fallback={<Loading />}>
        <LandingPage />
      </Suspense>
    ) : (
      <Navigate to={`/login?next=${encodeURIComponent(pathname + search)}`} replace />
    );
  if (me.isPending) return <Loading />;
  return <Shell />;
}

function Shell() {
  const { pathname } = useLocation();
  const theme = useUi((s) => s.theme);
  const on = useModules();
  const module = moduleOf(pathname);
  const navType = useNavigationType();
  // A new page starts at the top; Back and Forward keep the browser's own position.
  useEffect(() => {
    if (navType !== "POP") window.scrollTo(0, 0);
  }, [pathname, navType]);
  // The browser tab, history and screen readers get the name on the page, also when it loads later.
  useEffect(() => {
    const main = document.getElementById("main");
    if (!main) return;
    const name = () => {
      const h1 = main.querySelector("h1")?.textContent?.trim();
      document.title = h1 ? `${h1} | Opti X` : "Opti X";
    };
    name();
    const watch = new MutationObserver(name);
    watch.observe(main, { childList: true, subtree: true, characterData: true });
    return () => {
      watch.disconnect();
      document.title = "Opti X";
    };
  }, []);
  return (
    // "user": people who ask their system for less motion get none.
    <MotionConfig reducedMotion="user">
    <div className="min-h-screen min-h-dvh lg:flex">
      <a href="#main" className="sr-only focus:not-sr-only focus:absolute focus:left-4 focus:top-4 focus:z-10 btn-secondary">
        Skip to content
      </a>
      <ErrorBoundary what="the navigation">
        <Sidebar />
        <BottomNav />
      </ErrorBoundary>
      {/* Bottom padding keeps the last row clear of the phone bar. */}
      <main id="main" tabIndex={-1} className="min-w-0 flex-1 px-4 pb-[calc(6rem+env(safe-area-inset-bottom))] outline-none sm:px-8 lg:px-7 lg:pt-4 lg:pb-10">
        <div className="mx-auto max-w-[1360px]">
          <TopBar />
          <StopBanner />
          <ConnectOldWorkspace />
          {/* Keyed by page: a crash is contained to the page, and moving to another page clears it. */}
          <ErrorBoundary key={pathname} what="this page">
          <motion.div key={pathname} initial={{ opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} transition={{ duration: 0.18, ease: "easeOut" }}>
          <Suspense fallback={<p role="status" className="hint">Loading…</p>}>
          {!on(module) ? <ModuleOff module={module} /> : <Routes>
            <Route path="/" element={<HomePage />} />
            <Route path="/dashboard" element={<Navigate to="/" replace />} />
            <Route path="/dashboards" element={<DashboardsPage />} />
            <Route path="/dashboards/:role" element={<DashboardsPage />} />
            <Route path="/demo-requests" element={<DemoRequestsPage />} />
            <Route path="/skills" element={<SkillsPage />} />
            <Route path="/skills/:slug" element={<SkillsPage />} />
            <Route path="/editor" element={<StudioPage />} />
            <Route path="/editor/local" element={<EditorPage />} />
            <Route path="/editor/:id" element={<StudioProjectPage />} />
            <Route path="/creators" element={<CreatorsPage />} />
            <Route path="/directory" element={<DirectoryPage />} />
            <Route path="/directory/import" element={<DirectoryImportPage />} />
            <Route path="/my-offers" element={<MyOffersPage />} />
            <Route path="/campaigns" element={<CampaignsPage />} />
            <Route path="/campaigns/new" element={<NewCampaignPage />} />
            <Route path="/campaigns/:id" element={<CampaignPage />} />
            <Route path="/team" element={<TeamPage />} />
            <Route path="/modules" element={<ModulesPage />} />
            <Route path="/payments" element={<PaymentsPage />} />
            <Route path="/finance" element={<FinancePage />} />
            <Route path="/join" element={<JoinPage />} />
            <Route path="/guidelines" element={<GuidelinesPage />} />
            <Route path="/jobs" element={<JobsPage />} />
            <Route path="/jobs/new" element={<NewJobPage />} />
            <Route path="/jobs/:id" element={<JobDetailPage />} />
            <Route path="/approvals" element={<ApprovalsPage />} />
            <Route path="/swipe" element={<SwipePage />} />
            <Route path="/swipe/:id" element={<SwipePage />} />
            <Route path="/results" element={<ContractsPage />} />
            <Route path="/results/new" element={<NewContractPage />} />
            <Route path="/results/:id" element={<ContractDetailPage />} />
            <Route path="/runs" element={<RunsPage />} />
            <Route path="/runs/:id" element={<RunDetailPage />} />
            <Route path="/agents" element={<AgentsPage />} />
            <Route path="/agents/:id" element={<AgentQualityPage />} />
            <Route path="/approval-log" element={<ApprovalLogPage />} />
            <Route path="/topics" element={<TopicsPage />} />
            <Route path="/radar" element={<RadarPage />} />
            <Route path="/radar/outliers" element={<RadarPage />} />
            <Route path="/radar/discover" element={<RadarPage />} />
            <Route path="/radar/collections" element={<RadarPage />} />
            <Route path="/radar/collections/:id" element={<RadarPage />} />
            <Route path="/radar/weekly" element={<RadarPage />} />
            <Route path="/radar/topics" element={<RadarPage />} />
            <Route path="/radar/topics/:id" element={<RadarPage />} />
            <Route path="/radar/content/:id" element={<RadarPage />} />
            <Route path="/radar/:id" element={<RadarPage />} />
            <Route path="/alerts" element={<AlertsPage />} />
            <Route path="/ideas" element={<IdeasPage />} />
            <Route path="/ideas/pitch" element={<IdeasPage />} />
            <Route path="/ideas/patterns" element={<IdeasPage />} />
            <Route path="/ideas/:id" element={<IdeasPage />} />
            <Route path="/sources" element={<SourcesPage />} />
            <Route path="/calendar" element={<CalendarPage />} />
            <Route path="/budget" element={<BudgetPage />} />
            <Route path="/analytics" element={<AnalyticsPage />} />
            <Route path="/style-kits" element={<StyleKitsPage />} />
            <Route path="/integrations" element={<IntegrationsPage />} />
            <Route path="/account" element={<AccountPage />} />
            <Route path="/settings" element={<SettingsPage />} />
            <Route path="*" element={<NotFound />} />
          </Routes>}
          </Suspense>
          </motion.div>
          </ErrorBoundary>
        </div>
      </main>
      <Toaster theme={theme} position="bottom-right" richColors closeButton mobileOffset={{ bottom: "calc(5rem + env(safe-area-inset-bottom))" }} />
    </div>
    </MotionConfig>
  );
}
