import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { setCreator } from "../creator";

const NOW = "2026-11-29T08:00:00Z";
const A = "11111111-1111-4111-8111-111111111111";
const B = "22222222-2222-4222-8222-222222222222";

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

const creator = (id: string, name: string, published: number) => ({
  id, name, handle: null, creator_type: "individual", status: "active", niche: "", bio: "", language: "en",
  timezone: "Asia/Kolkata", audience: "", voice: "", style: "", in_production: 1, awaiting_approval: 0, published,
  created_at: NOW, updated_at: NOW,
});
const job = (id: string, status: string, brand = A) => ({
  id, brand_id: brand, topic: `Video ${id}`, format: "short", language: "en", target_seconds: 30, platforms: ["instagram"],
  status, version: 1, budget_minor: 1000, currency: "INR", created_at: NOW, updated_at: NOW,
});
const entry = (id: string, brand: string, title: string, slot_date = "2099-01-05") => ({
  id, brand_id: brand, slot_date, status: "planned", job_id: null, planned_by: "auto", topic_id: id,
  topic_title: title, topic_score: 80,
});

type Opts = { jobs?: unknown[]; calendar?: unknown[]; contracts?: unknown[]; stop?: boolean; activity?: unknown[]; approvals?: unknown[]; providers?: unknown[] | null; statuses?: [string, string]; first?: (url: string) => Response | undefined; topics?: unknown[] };

function mockApi({ jobs = [], calendar = [], contracts = [], stop = false, activity = [], approvals = [], providers = [], statuses = ["active", "active"], first, topics = [] }: Opts = {}) {
  const creators = [{ ...creator(A, "Asha Rao", 2), status: statuses[0] }, { ...creator(B, "Being Happy", 7), status: statuses[1] }];
  const posts: { url: string; body: unknown }[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const early = first?.(url);
    if (early) return early;
    if (init?.method === "POST") {
      posts.push({ url, body: JSON.parse(String(init.body)) });
      return json({ items: [] }, 201);
    }
    if (url.endsWith("/api/v1/creators")) return json({ items: creators });
    if (url.includes("/api/v1/jobs?")) return json({ items: jobs, total: jobs.length, limit: 100, offset: 0 });
    if (url.includes("/api/v1/skill-runs")) return json({ items: [] });
    if (url.includes("/api/v1/calendar?")) return json({ items: calendar });
    if (url.endsWith("/api/v1/results")) return json({ items: contracts });
    if (url.endsWith("/api/v1/me"))
      return json({ workspace_id: "w", user_id: "u", role: "owner", brands: creators.map((c) => ({ id: c.id, name: c.name })), mock_providers: true });
    if (url.endsWith("/api/v1/usage"))
      return json({ month_start_utc: NOW, monthly_cap_minor: 500000, committed_minor: 0, reserved_minor: 0, actual_minor: 0, currency: "INR" });
    if (url.endsWith("/api/v1/controls"))
      return json({ autonomy_level: 2, workspace_stop: stop, workspace_stop_reason: stop ? "Checking a provider" : null, global_stop: false, global_stop_reason: null, policy_version: "p" });
    if (url.includes("/api/v1/activity")) return json({ items: activity });
    if (url.includes("/api/v1/topics")) return json({ items: topics });
    if (url.endsWith("/api/v1/providers"))
      return providers ? json({ items: providers, mock_providers: true }) : json({ error: { code: "forbidden", message: "owner only" } }, 403);
    if (url.endsWith("/api/v1/approvals")) return json({ items: approvals });
    if (url.endsWith("/api/v1/approval-requests")) return json({ items: [] });
    if (url.includes("/api/v1/radar")) return json({ items: [] });
    return json({ error: { code: "not_found", message: "nope" } }, 404);
  });
  return posts;
}

function renderApp(path = "/") {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={[path]}>
        <App />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

afterEach(() => {
  vi.restoreAllMocks();
  setCreator("");
});

describe("Opti X shell", () => {
  it("carries the Opti X name and groups the navigation by job to be done", async () => {
    mockApi();
    renderApp();
    const nav = await screen.findByRole("navigation", { name: "Main" });
    // One in the desktop rail, one in the phone header; CSS shows only one at a time.
    for (const home of screen.getAllByRole("link", { name: "Opti X home" })) expect(home).toHaveAttribute("href", "/");
    // The first links are the ones used most; the rest wait under More.
    expect(within(nav).getByRole("link", { name: "Creators" })).toBeInTheDocument();
    expect(within(nav).queryByRole("link", { name: "Agent library" })).not.toBeInTheDocument();
    await userEvent.click(within(nav).getByRole("button", { name: "More" }));
    for (const group of ["Workspace", "Intelligence", "Operations", "Administration"])
      expect(within(nav).getByText(group)).toBeInTheDocument();
    for (const [name, href] of [["Creator Studios", "/editor"], ["Content Pipeline", "/jobs"], ["AI Agents", "/skills"], ["Brand & Guidelines", "/guidelines"], ["Usage & Budget", "/budget"]])
      expect(within(nav).getByRole("link", { name })).toHaveAttribute("href", href);
  });

  it("offers everything you can create from one menu", async () => {
    mockApi();
    renderApp("/creators");
    await userEvent.click(await screen.findByRole("button", { name: "Create new" }));
    const menu = await screen.findByRole("menu", { name: "Create new" });
    expect(within(menu).getByRole("menuitem", { name: /Faceless video/ })).toHaveAttribute("href", "/jobs/new");
    expect(within(menu).getByRole("menuitem", { name: /Edit a video/ })).toHaveAttribute("href", "/editor");
    expect(within(menu).getByRole("menuitem", { name: /Run an AI agent/ })).toHaveAttribute("href", "/skills");
    // Escape closes it and gives focus back to the button.
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Create new" })).toHaveFocus();
  });

  it("keeps the phone menu closed until asked, and closes it after a choice", async () => {
    mockApi();
    renderApp();
    const toggle = await screen.findByRole("button", { name: "Menu" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    await userEvent.click(within(screen.getByRole("navigation", { name: "Main" })).getByRole("link", { name: "Creators" }));
    expect(screen.getByRole("button", { name: "Menu" })).toHaveAttribute("aria-expanded", "false");
  });

  it("closes the phone menu with Escape and puts focus back on its button", async () => {
    mockApi();
    renderApp();
    const toggle = await screen.findByRole("button", { name: "Menu" });
    await userEvent.click(toggle);
    expect(await screen.findByRole("dialog", { name: "Menu" })).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Menu" })).not.toBeInTheDocument();
    expect(toggle).toHaveFocus();
  });

  it("searches full screen on a phone: focus starts in the box, Escape clears then closes", async () => {
    mockApi();
    renderApp("/creators");
    await userEvent.click(await screen.findByRole("button", { name: "Search" }));
    const sheet = await screen.findByRole("dialog", { name: "Search" });
    const box = within(sheet).getByRole("searchbox", { name: "Search creators, videos and pages" });
    expect(box).toHaveFocus();
    await userEvent.type(box, "calend");
    await userEvent.keyboard("{Escape}");
    expect(box).toHaveValue("");
    expect(screen.getByRole("dialog", { name: "Search" })).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Search" })).not.toBeInTheDocument();
  });

  it("collapses the desktop sidebar to icons and remembers it", async () => {
    mockApi();
    renderApp();
    const nav = await screen.findByRole("navigation", { name: "Main" });
    await userEvent.click(screen.getByRole("button", { name: "Collapse sidebar" }));
    expect(screen.getByRole("button", { name: "Expand sidebar" })).toBeInTheDocument();
    // Links keep their names for screen readers and as tooltips.
    expect(within(nav).getByRole("link", { name: "Creators" })).toHaveAttribute("title", "Creators");
    expect(localStorage.getItem("optix.ui")).toContain('"railCollapsed":true');
    await userEvent.click(screen.getByRole("button", { name: "Expand sidebar" }));
    expect(within(nav).getByRole("link", { name: "Creators" })).not.toHaveAttribute("title");
  });

  it("starts dark, switches to the light theme and back, and remembers it", async () => {
    mockApi();
    renderApp();
    await userEvent.click(await screen.findByRole("button", { name: "Use light theme" }));
    expect(document.documentElement).not.toHaveClass("dark-scope");
    expect(localStorage.getItem("optix.ui")).toContain('"theme":"light"');
    await userEvent.click(screen.getByRole("button", { name: "Use dark theme" }));
    expect(document.documentElement).toHaveClass("dark-scope");
  });

  it("contains a crashing page and keeps the navigation working", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    // A post without its snapshots makes the Analytics page throw while rendering.
    mockApi({ first: (url) => (url.includes("/api/v1/analytics") ? json({ items: [{ post_id: "p1", platform: "x" }] }) : undefined) });
    renderApp("/analytics");
    expect(await screen.findByRole("alert")).toHaveTextContent("Something went wrong showing this page.");
    expect(screen.getByRole("navigation", { name: "Main" })).toBeInTheDocument();
  });

  it("says plainly when the system is simulated or stopped", async () => {
    mockApi();
    const first = renderApp();
    expect(await screen.findByText("Mock mode")).toBeInTheDocument();
    first.unmount();
    vi.restoreAllMocks();
    mockApi({ stop: true });
    renderApp();
    expect(await screen.findByText("Emergency stop on")).toBeInTheDocument();
  });
});

describe("Overview v2", () => {
  it("puts what is waiting on you first, oldest first, with one way to review it", async () => {
    mockApi({ jobs: [{ ...job("1", "AWAITING_APPROVAL"), topic: "Newer", updated_at: "2026-05-02T00:00:00Z" }, { ...job("2", "AWAITING_APPROVAL"), topic: "Older", updated_at: "2026-05-01T00:00:00Z" }] });
    renderApp();
    const needs = await screen.findByRole("region", { name: "Needs you" });
    const rows = await within(needs).findAllByRole("link", { name: /ready for review/ });
    expect(rows[0]).toHaveTextContent("Older");
    expect(rows[0]).toHaveAttribute("href", "/jobs/2");
    expect(screen.getByRole("link", { name: "Review 2 videos" })).toHaveAttribute("href", "/approvals");
  });

  it("says all clear when nothing is waiting", async () => {
    mockApi();
    renderApp();
    const needs = await screen.findByRole("region", { name: "Needs you" });
    expect(await within(needs).findByText(/All clear/)).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: /^Review \d/ })).not.toBeInTheDocument();
  });

  it("counts real videos at each pipeline stage", async () => {
    mockApi({ jobs: [job("1", "SCRIPT"), job("2", "SCRIPT"), job("3", "RENDER"), job("4", "AWAITING_APPROVAL"), job("5", "SCHEDULED")] });
    renderApp();
    const pipe = await screen.findByRole("list", { name: "Videos at each stage" });
    await waitFor(() => expect(within(pipe).getByRole("listitem", { name: /Script/ })).toHaveTextContent("2"));
    expect(within(pipe).getByRole("listitem", { name: /Render/ })).toHaveTextContent("1");
    expect(within(pipe).getByRole("listitem", { name: /Research/ })).toHaveTextContent("0");
    expect(within(pipe).getByRole("listitem", { name: /Scheduled/ })).toHaveTextContent("1");
  });

  it("lists what is planned next, for the selected creator only", async () => {
    mockApi({ calendar: [entry("e1", A, "Morning routine myths"), entry("e2", B, "Five minute meals")] });
    setCreator(B);
    renderApp();
    const up = await screen.findByRole("region", { name: "Coming up" });
    expect(await within(up).findByText("Five minute meals")).toBeInTheDocument();
    expect(within(up).queryByText("Morning routine myths")).not.toBeInTheDocument();
  });

  it("says nothing is planned instead of inventing a schedule", async () => {
    mockApi();
    renderApp();
    const up = await screen.findByRole("region", { name: "Coming up" });
    expect(await within(up).findByText("Nothing is planned for the next two weeks")).toBeInTheDocument();
  });

  it("ranks creators by what they have published", async () => {
    mockApi();
    renderApp();
    const board = await screen.findByRole("region", { name: "Creators" });
    const rows = await within(board).findAllByRole("listitem");
    expect(rows[0]).toHaveTextContent("Being Happy");
    expect(rows[0]).toHaveTextContent("7 published");
  });

  it("shows outcome contracts, and claims no results without one", async () => {
    mockApi();
    renderApp();
    const raas = await screen.findByRole("region", { name: "Results" });
    expect(await within(raas).findByText(/No outcome contract yet/)).toBeInTheDocument();
    expect(within(raas).getByRole("link", { name: "Set a target" })).toHaveAttribute("href", "/results/new");
  });
});

describe("Content Pipeline board", () => {
  it("groups real videos into a column per stage, with failures called out", async () => {
    mockApi({ jobs: [job("1", "SCRIPT"), job("2", "RENDER"), job("3", "AWAITING_APPROVAL"), { ...job("4", "FAILED"), error: { stage: "script", message: "banned phrase" } }] });
    renderApp("/jobs?view=board");
    const col = (name: string) => screen.findByRole("region", { name });
    expect(within(await col("Script")).getByRole("link", { name: /Video 1/ })).toHaveAttribute("href", "/jobs/1");
    expect(within(await col("Production")).getByRole("link", { name: /Video 2/ })).toBeInTheDocument();
    expect(within(await col("Approval")).getByRole("link", { name: /Video 3/ })).toBeInTheDocument();
    const stuck = await col("Needs attention");
    expect(within(stuck).getByRole("link", { name: /Video 4/ })).toHaveTextContent("Failed at script");
    expect(within(await col("Research")).getByText("None")).toBeInTheDocument();
  });

  it("switches between the list and the board", async () => {
    mockApi({ jobs: [job("1", "SCRIPT")] });
    renderApp("/jobs");
    await userEvent.click(await screen.findByRole("link", { name: "Board" }));
    expect(await screen.findByRole("region", { name: "Script" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "List" })).toHaveAttribute("href", "/jobs");
  });
});

describe("Calendar views", () => {
  // Calendar days are plain UTC dates, as on the page.
  const today = new Date().toISOString().slice(0, 10);
  const plus = (n: number) => new Date(Date.now() + n * 86400000).toISOString().slice(0, 10);

  it("shows the month with each day's videos and warns when a creator has two on one day", async () => {
    mockApi({ calendar: [entry("e1", A, "Morning routine myths", today), entry("e2", A, "Sleep debt", today), entry("e3", B, "Five minute meals", today)] });
    renderApp("/calendar?view=month");
    const cell = await screen.findByRole("listitem", { name: new RegExp(`^${today}`) });
    expect(within(cell).getByText("Morning routine myths")).toBeInTheDocument();
    expect(within(cell).getByText("Asha Rao has 2 videos on this day")).toBeInTheDocument();
    expect(within(cell).queryByText(/Being Happy has/)).not.toBeInTheDocument();
    expect(within(cell).getByRole("link", { name: `Open ${today}` })).toHaveAttribute("href", `/calendar?view=day&date=${today}`);
  });

  it("lists the next 30 days as an agenda, for the selected creator only", async () => {
    mockApi({ calendar: [entry("e2", B, "Five minute meals", plus(3)), entry("e1", A, "Morning routine myths", plus(1)), entry("e3", B, "Batch cooking", plus(1))] });
    setCreator(B);
    renderApp("/calendar?view=agenda");
    const agenda = await screen.findByRole("list", { name: "Agenda" });
    const rows = await within(agenda).findAllByRole("listitem");
    expect(rows.map((r) => r.textContent)).toEqual([expect.stringContaining("Batch cooking"), expect.stringContaining("Five minute meals")]);
    expect(rows[0]).toHaveTextContent("Being Happy");
  });

  it("shows one day on its own", async () => {
    mockApi({ calendar: [entry("e1", A, "Morning routine myths", today), entry("e2", A, "Sleep debt", plus(1))] });
    renderApp(`/calendar?view=day&date=${today}`);
    expect(await screen.findByText("Morning routine myths")).toBeInTheDocument();
    expect(screen.queryByText("Sleep debt")).not.toBeInTheDocument();
  });

  it("plans a week for the creator you are working as", async () => {
    const posts = mockApi();
    setCreator(B);
    renderApp("/calendar");
    await userEvent.click(await screen.findByRole("button", { name: "Plan next week" }));
    await waitFor(() => expect(posts.some((c) => c.url.endsWith("/calendar/plan"))).toBe(true));
    expect(posts.find((c) => c.url.endsWith("/calendar/plan"))!.body).toMatchObject({ brand_id: B });
  });
});

describe("Header search and what needs you", () => {
  it("finds creators, videos and pages as you type", async () => {
    mockApi({ jobs: [job("1", "SCRIPT")] });
    renderApp("/creators");
    const box = await screen.findByRole("searchbox", { name: "Search creators, videos and pages" });
    await userEvent.type(box, "happy");
    const results = await screen.findByRole("list", { name: "Search results" });
    expect(await within(results).findByRole("link", { name: /Being Happy/ })).toHaveAttribute("href", "/creators");
    await userEvent.clear(box);
    await userEvent.type(box, "video 1");
    expect(await within(screen.getByRole("list", { name: "Search results" })).findByRole("link", { name: /Video 1/ })).toHaveAttribute("href", "/jobs/1");
    await userEvent.clear(box);
    await userEvent.type(box, "calend");
    expect(within(screen.getByRole("list", { name: "Search results" })).getByRole("link", { name: /Calendar & Schedule/ })).toHaveAttribute("href", "/calendar");
    await userEvent.clear(box);
    await userEvent.type(box, "zzzz");
    expect(screen.getByText("Nothing matches.")).toBeInTheDocument();
  });

  it("counts what needs you and links to each", async () => {
    mockApi({ jobs: [job("1", "FAILED"), job("2", "SCRIPT")], approvals: [job("3", "AWAITING_APPROVAL"), job("4", "AWAITING_APPROVAL")] });
    renderApp("/creators");
    await userEvent.click(await screen.findByRole("button", { name: "Needs you, 3" }));
    const list = await screen.findByRole("menu", { name: "Needs you, 3" });
    expect(within(list).getByRole("menuitem", { name: "2 waiting for your review" })).toHaveAttribute("href", "/approvals");
    expect(within(list).getByRole("menuitem", { name: "1 failed video" })).toHaveAttribute("href", "/jobs?view=board");
  });

  it("tells the site owner about new demo requests on every page", async () => {
    mockApi({
      first: (url) => {
        if (url.endsWith("/api/v1/me")) return json({ workspace_id: "w", user_id: "u", role: "owner", brands: [], mock_providers: true, demo_inbox: true });
        if (url.endsWith("/api/v1/demo-requests")) return json({ items: [{ id: "d1", status: "new" }, { id: "d2", status: "answered" }] });
      },
    });
    renderApp("/creators");
    await userEvent.click(await screen.findByRole("button", { name: "Needs you, 1" }));
    expect(await screen.findByRole("menuitem", { name: "1 new demo request" })).toHaveAttribute("href", "/demo-requests");
  });

  it("says so when nothing needs you", async () => {
    mockApi();
    renderApp("/creators");
    await userEvent.click(await screen.findByRole("button", { name: "Needs you, 0" }));
    expect(await screen.findByText("Nothing needs you right now.")).toBeInTheDocument();
  });
});

describe("Recent activity", () => {
  const ev = (id: string, action: string, entity: string, entity_id: string | null) => ({ id, actor: "u", action, entity, entity_id, created_at: NOW });

  it("says what happened in plain words and links to the thing", async () => {
    mockApi({ activity: [ev("1", "job.create", "content_job", "j9"), ev("2", "emergency_stop.on", "workspace", null), ev("3", "optimization.cycle", "result_contract", "c1")] });
    renderApp();
    const feed = await screen.findByRole("region", { name: "Recent Activity" });
    expect(await within(feed).findByRole("link", { name: /Video created/ })).toHaveAttribute("href", "/jobs/j9");
    expect(within(feed).getByRole("link", { name: /Emergency stop turned on/ })).toHaveAttribute("href", "/settings");
    // An action without its own wording is still shown, in its own words.
    expect(within(feed).getByRole("link", { name: /Optimization cycle/ })).toHaveAttribute("href", "/results/c1");
  });

  it("says so when nothing has happened", async () => {
    mockApi();
    renderApp();
    const feed = await screen.findByRole("region", { name: "Recent Activity" });
    expect(await within(feed).findByText("Nothing has happened yet")).toBeInTheDocument();
  });
});

describe("Integrations", () => {
  const prov = (over: Record<string, unknown>) => ({
    id: "openrouter", name: "OpenRouter", purpose: "Research, scripts and agent text", env_var: "OPENROUTER_API_KEY",
    configured: false, key_hint: null, in_use: false, spent_minor: 0, ...over,
  });

  it("shows which provider keys are set without showing a key", async () => {
    mockApi({ providers: [prov({ configured: true, key_hint: "ends in 6789", spent_minor: 150000 }), prov({ id: "vidiq", name: "vidIQ", env_var: "VIDIQ_API_KEY" })] });
    renderApp("/integrations");
    expect(await screen.findByRole("heading", { level: 1, name: "Integrations" })).toBeInTheDocument();
    const or = await screen.findByRole("listitem", { name: "OpenRouter" });
    expect(or).toHaveTextContent("Key set, ends in 6789");
    expect(or).toHaveTextContent("Not used while mock mode is on");
    expect(or).toHaveTextContent("₹1,500.00");
    const vid = screen.getByRole("listitem", { name: "vidIQ" });
    expect(vid).toHaveTextContent("No key");
    expect(vid).toHaveTextContent("VIDIQ_API_KEY");
    expect(within(screen.getByRole("navigation", { name: "Main" })).getByRole("link", { name: "Integrations" })).toHaveAttribute("href", "/integrations");
  });

  it("tells a non-owner why the list is hidden", async () => {
    mockApi({ providers: null });
    renderApp("/integrations");
    expect(await screen.findByText("Only an owner can see provider settings.")).toBeInTheDocument();
  });
});

describe("Design audit fixes", () => {
  it("offers only active creators for a new video, under the word Creator", async () => {
    mockApi({ statuses: ["paused", "active"] });
    renderApp("/jobs/new");
    const pick = await screen.findByLabelText("Creator", { selector: "#brand" });
    await waitFor(() => expect(pick).toHaveValue(B));
    expect(within(pick).queryByRole("option", { name: "Asha Rao" })).not.toBeInTheDocument();
    expect(screen.getByLabelText("YouTube")).toBeInTheDocument();
    expect(screen.getByLabelText("LinkedIn")).toBeInTheDocument();
  });

  it("explains why no video can start when every creator is paused", async () => {
    mockApi({ statuses: ["paused", "archived"] });
    renderApp("/jobs/new");
    expect(await screen.findByText(/No active creator/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Restore a creator" })).toHaveAttribute("href", "/creators");
    expect(screen.getByRole("button", { name: "Create video" })).toBeDisabled();
  });

  it("lets you pick a creator on the guidelines page itself", async () => {
    mockApi();
    renderApp("/guidelines");
    await userEvent.click(await screen.findByRole("button", { name: "Being Happy" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Guidelines for Being Happy" })).toBeInTheDocument();
  });

  it("keeps archived creators out of the way until asked", async () => {
    mockApi({ statuses: ["active", "archived"] });
    renderApp("/creators");
    expect(await screen.findByRole("article", { name: "Asha Rao" })).toBeInTheDocument();
    expect(screen.queryByRole("article", { name: "Being Happy" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Archived (1)" }));
    expect(screen.getByRole("article", { name: "Being Happy" })).toBeInTheDocument();
  });

  it("names each page the way the navigation does", async () => {
    mockApi();
    for (const [path, name] of [["/topics", "Topics"], ["/budget", "Usage & Budget"], ["/agents", "Agent library"], ["/calendar", "Calendar & Schedule"], ["/guidelines", "Brand & Guidelines"]]) {
      const view = renderApp(path);
      expect(await screen.findByRole("heading", { level: 1, name })).toBeInTheDocument();
      view.unmount();
    }
  });
});

describe("Overview widgets fail on their own", () => {
  it("says which widget could not load, keeps the others, and retries", async () => {
    let down = true;
    mockApi({
      calendar: [entry("e1", A, "Morning routine myths")],
      first: (url) =>
        down && url.includes("/api/v1/calendar?") ? json({ error: { code: "http_error", message: "The schedule service is restarting." } }, 503) : undefined,
    });
    renderApp();
    const up = await screen.findByRole("region", { name: "Coming up" });
    const alert = await within(up).findByRole("alert");
    expect(alert).toHaveTextContent("Couldn't load the schedule. The schedule service is restarting.");
    // It does not pretend the schedule is empty, and the other widgets still work.
    expect(within(up).queryByText(/Nothing is planned/)).not.toBeInTheDocument();
    expect(await within(await screen.findByRole("region", { name: "Creators" })).findByText("Being Happy")).toBeInTheDocument();
    down = false;
    await userEvent.click(within(up).getByRole("button", { name: "Retry" }));
    expect(await within(up).findByText("Morning routine myths")).toBeInTheDocument();
    expect(within(up).queryByRole("alert")).not.toBeInTheDocument();
  });
});

describe("Topics per creator", () => {
  const topic = (id: string, brand: string) => ({
    id, brand_id: brand, title: "Using AI agents to triage support", sources: [], score: 63, rationale: "Fits.", synthetic: true, status: "new",
    scores: { relevance: 9, business: 4, momentum: 8, originality: 4, feasibility: 6, monetization: 4 }, discovered_at: NOW, last_seen_at: NOW,
  });

  it("says whose topic each one is, and follows the selected creator", async () => {
    mockApi({ topics: [topic("t1", A), topic("t2", B)] });
    const all = renderApp("/topics");
    // The same idea found for two creators is two topics; each row names its creator.
    expect(await screen.findByRole("listitem", { name: "Using AI agents to triage support, for Asha Rao" })).toBeInTheDocument();
    expect(screen.getByRole("listitem", { name: "Using AI agents to triage support, for Being Happy" })).toHaveTextContent("Being Happy");
    all.unmount();
    setCreator(B);
    renderApp("/topics");
    expect(await screen.findByRole("listitem", { name: /for Being Happy/ })).toBeInTheDocument();
    expect(screen.queryByRole("listitem", { name: /for Asha Rao/ })).not.toBeInTheDocument();
    expect(screen.getByText(/Showing Being Happy/)).toBeInTheDocument();
  });
});

describe("Keyboard use", () => {
  it("opens the Needs you menu from the keyboard, moves with arrows and closes with Escape", async () => {
    mockApi({ jobs: [job("1", "FAILED")], approvals: [job("3", "AWAITING_APPROVAL")] });
    renderApp("/creators");
    const trigger = await screen.findByRole("button", { name: "Needs you, 2" });
    trigger.focus();
    await userEvent.keyboard("{Enter}");
    const menu = await screen.findByRole("menu");
    await userEvent.keyboard("{ArrowDown}");
    expect(within(menu).getByRole("menuitem", { name: "1 failed video" })).toHaveFocus();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
  });

  it("closes a confirm dialog with Escape without acting, and returns focus to its button", async () => {
    mockApi();
    renderApp("/creators");
    const card = await screen.findByRole("article", { name: "Being Happy" });
    const archive = within(card).getByRole("button", { name: "Archive Being Happy" });
    await userEvent.click(archive);
    const ask = await screen.findByRole("alertdialog");
    // Focus starts on the safe choice.
    expect(within(ask).getByRole("button", { name: "Keep it" })).toHaveFocus();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(archive).toHaveFocus();
    expect(vi.mocked(globalThis.fetch).mock.calls.some(([, init]) => init?.method === "PATCH")).toBe(false);
  });

  it("focuses search with Ctrl+K", async () => {
    mockApi();
    renderApp();
    await screen.findByText("Mock mode");
    const boxes = screen.getAllByRole("searchbox", { name: "Search creators, videos and pages" });
    await userEvent.keyboard("{Control>}k{/Control}");
    expect(boxes.some((b) => b === document.activeElement)).toBe(true);
  });
});
