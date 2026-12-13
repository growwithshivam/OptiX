import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";

const BRAND = "00000000-0000-4000-8000-000000000003";
const RUN = "22222222-2222-4222-8222-222222222222";
const CONTRACT = "33333333-3333-4333-8333-333333333333";
const REQ = "44444444-4444-4444-8444-444444444444";
const AGENT = "55555555-5555-4555-8555-555555555555";
const DIGEST = "d".repeat(64);
const NOW = "2026-11-29T08:00:00Z";

type Call = { url: string; method: string; body: unknown };
type Handler = (url: string, method: string) => Response | undefined;

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

const controls = (over: Record<string, unknown> = {}) => ({
  autonomy_level: 2, workspace_stop: false, workspace_stop_reason: null, global_stop: false,
  global_stop_reason: null, policy_version: "policy-v1", ...over,
});

function mockApi(h: Handler, role = "owner", ctl = controls()) {
  const calls: Call[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({ url, method, body: init?.body ? JSON.parse(String(init.body)) : undefined });
    const hit = h(url, method);
    if (hit) return hit;
    if (url.endsWith("/events")) return new Response("", { status: 503 });
    if (url.endsWith("/api/v1/me"))
      return json({ workspace_id: "w", user_id: "u", role, brands: [{ id: BRAND, name: "Dev brand" }], mock_providers: true });
    if (url.endsWith("/api/v1/usage"))
      return json({ month_start_utc: NOW, monthly_cap_minor: 500000, committed_minor: 0, reserved_minor: 0,
        actual_minor: 0, currency: "INR" });
    if (url.endsWith("/api/v1/controls")) return json(ctl);
    if (url.endsWith("/api/v1/approvals")) return json({ items: [] });
    if (url.endsWith("/api/v1/approval-requests")) return json({ items: [] });
    return json({ error: { code: "not_found", message: "nope" } }, 404);
  });
  return calls;
}

function renderApp(path: string) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={[path]}>
        <App />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

afterEach(() => vi.restoreAllMocks());

const spec = {
  objective: "Publish a two-part competitor research series", brand_id: BRAND,
  topics: ["Why competitor research matters", "Automating price tracking"], duration_days: 30,
  approved_videos: 2, targets: [{ metric: "views", target: 1000, unit: "views", baseline: 0, source: "youtube_analytics" }],
  budget_limit_minor: 200000, platforms: ["youtube"], max_parallel: 2,
};
const contract = (over: Record<string, unknown> = {}) => ({
  id: CONTRACT, title: "Competitor research series", status: "draft", current_version: 1, approved_version: null,
  run_id: null, started_at: null, ends_at: null, created_at: NOW,
  versions: [{ version: 1, spec, reason: "initial contract", created_at: NOW, approved_at: null }], ...over,
});

describe("Controls", () => {
  it("lets an owner change the autonomy level", async () => {
    const calls = mockApi((url, method) =>
      url.endsWith("/controls/autonomy") && method === "PUT" ? json(controls({ autonomy_level: 3 })) : undefined);
    renderApp("/settings");
    const l2 = await screen.findByRole("radio", { name: /Approved plans/ });
    expect(l2).toBeChecked();
    await userEvent.click(screen.getByRole("radio", { name: /Autonomous within policy/ }));
    await userEvent.click(screen.getByRole("button", { name: "Save autonomy level" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/controls/autonomy"))).toBe(true));
    expect(calls.find((c) => c.url.endsWith("/controls/autonomy"))!.body).toEqual({ autonomy_level: 3 });
  });

  it("shows editors the level but only owners can change it", async () => {
    mockApi(() => undefined, "editor");
    renderApp("/settings");
    expect(await screen.findByRole("radio", { name: /Approved plans/ })).toBeDisabled();
    expect(screen.queryByRole("button", { name: "Save autonomy level" })).not.toBeInTheDocument();
  });

  it("stops all work with a reason", async () => {
    const calls = mockApi((url, method) =>
      url.endsWith("/controls/emergency-stop") && method === "POST"
        ? json(controls({ workspace_stop: true, workspace_stop_reason: "Bad captions" }))
        : undefined);
    renderApp("/settings");
    const stop = await screen.findByRole("button", { name: "Stop all work" });
    expect(stop).toBeDisabled();
    await userEvent.type(screen.getByLabelText("Why are you stopping?"), "Bad captions");
    await userEvent.click(stop);
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/emergency-stop"))).toBe(true));
    expect(calls.find((c) => c.url.endsWith("/emergency-stop"))!.body).toEqual({ stop: true, reason: "Bad captions" });
  });

  it("warns on every page while stopped and offers owners a resume", async () => {
    mockApi(() => undefined, "owner", controls({ workspace_stop: true, workspace_stop_reason: "Bad captions" }));
    renderApp("/jobs");
    const banner = await screen.findByRole("alert");
    expect(banner).toHaveTextContent("Emergency stop is on");
    expect(banner).toHaveTextContent("Bad captions");
    expect(within(banner).getByRole("link", { name: "Review in Settings" })).toHaveAttribute("href", "/settings");
  });
});

describe("Action approvals", () => {
  it("approves a run dispatch with the digest it was shown", async () => {
    const calls = mockApi((url, method) => {
      if (url.endsWith("/api/v1/approval-requests"))
        return json({ items: [{ id: REQ, action: "run.dispatch", link: "/runs/22222222-2222-4222-8222-222222222222", subject_id: RUN, action_digest: DIGEST,
          policy_version: "policy-v1", summary: "Two-part series", status: "pending",
          expires_at: "2026-11-30T08:00:00Z", created_at: NOW }] });
      if (url.endsWith(`/approval-requests/${REQ}/resolve`) && method === "POST")
        return json({ id: REQ, status: "approved" });
    });
    renderApp("/approvals");
    const item = await screen.findByRole("listitem", { name: "Start a supervised run: Two-part series" });
    expect(within(item).getByRole("link", { name: "View the plan" })).toHaveAttribute("href", `/runs/${RUN}`);
    await userEvent.click(within(item).getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/resolve"))).toBe(true));
    expect(calls.find((c) => c.url.endsWith("/resolve"))!.body).toEqual({ decision: "approved", action_digest: DIGEST });
  });
});

describe("Result contracts", () => {
  it("creates a contract from plain fields", async () => {
    const calls = mockApi((url, method) => {
      if (url.endsWith("/api/v1/results") && method === "POST") return json(contract(), 201);
      if (url.endsWith(`/api/v1/results/${CONTRACT}`)) return json(contract());
    });
    renderApp("/results/new");
    await userEvent.type(await screen.findByLabelText("Title"), "Competitor research series");
    await userEvent.type(screen.getByLabelText("Objective"), "Publish a two-part competitor research series");
    await userEvent.type(screen.getByLabelText("Topics, one per line"), "Why competitor research matters{enter}Automating price tracking");
    await userEvent.clear(screen.getByLabelText("Budget (₹)"));
    await userEvent.type(screen.getByLabelText("Budget (₹)"), "2000");
    await userEvent.type(screen.getByLabelText("Views target (optional)"), "1000");
    await userEvent.click(screen.getByRole("button", { name: "Create draft contract" }));
    await screen.findByRole("heading", { name: "Competitor research series" });
    const body = calls.find((c) => c.url.endsWith("/api/v1/results") && c.method === "POST")!.body as {
      title: string; spec: typeof spec };
    expect(body.title).toBe("Competitor research series");
    expect(body.spec.topics).toEqual(["Why competitor research matters", "Automating price tracking"]);
    expect(body.spec.budget_limit_minor).toBe(200000);
    expect(body.spec.approved_videos).toBe(2);
    expect(body.spec.targets).toEqual([{ metric: "views", target: 1000, unit: "views", baseline: 0, source: "youtube_analytics" }]);
  });

  it("approves the exact current version", async () => {
    const calls = mockApi((url, method) => {
      if (url.endsWith(`/results/${CONTRACT}/approve`) && method === "POST")
        return json(contract({ status: "approved", approved_version: 1 }));
      if (url.endsWith(`/api/v1/results/${CONTRACT}`)) return json(contract());
    });
    renderApp(`/results/${CONTRACT}`);
    await userEvent.click(await screen.findByRole("button", { name: "Approve version 1" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/approve"))).toBe(true));
    expect(calls.find((c) => c.url.endsWith("/approve"))!.body).toEqual({ version: 1 });
  });

  it("shows delivery and targets separately, with unknown and synthetic data called out", async () => {
    mockApi((url, method) => {
      if (url.endsWith(`/results/${CONTRACT}/verification`) && method === "POST")
        return json({
          delivery: { check_id: "delivery.approved_videos", outcome: "pass",
            evidence: { approved: 2, required: 2, window_ended: false } },
          targets: [{ check_id: "target.views", outcome: "unknown",
            evidence: { observed: null, detail: { metric: "views", target: 1000 } } },
          ],
          status: "active",
        });
      if (url.endsWith(`/api/v1/results/${CONTRACT}`))
        return json(contract({ status: "active", approved_version: 1, run_id: RUN, started_at: NOW, ends_at: "2026-12-29T08:00:00Z" }));
    });
    renderApp(`/results/${CONTRACT}`);
    await userEvent.click(await screen.findByRole("button", { name: "Check results now" }));
    const delivery = await screen.findByRole("group", { name: "Delivery" });
    expect(delivery).toHaveTextContent("Met");
    expect(delivery).toHaveTextContent("2 of 2 videos approved");
    const views = screen.getByRole("group", { name: "Views target" });
    expect(views).toHaveTextContent("Not known yet");
    expect(views).toHaveTextContent("No data yet");
  });
});

describe("Runs and agents", () => {
  it("shows a run's plan with node states and links to jobs", async () => {
    mockApi((url) => {
      if (url.endsWith(`/api/v1/agent-runs/${RUN}`))
        return json({ id: RUN, objective: "Two-part series", brand_id: BRAND, status: "active", plan_version: 2,
          max_parallel: 2, last_error: null, created_at: NOW, updated_at: NOW,
          nodes: [
            { key: "intro", topic: "Why it matters", target_seconds: 45, depends_on: [], status: "succeeded", job_id: "j1" },
            { key: "how", topic: "How to automate", target_seconds: 45, depends_on: ["intro"], status: "pending", job_id: null },
          ],
          versions: [{ version: 1, reason: "initial plan", created_at: NOW }, { version: 2, reason: "narrow topic", created_at: NOW }] });
    });
    renderApp(`/runs/${RUN}`);
    expect(await screen.findByRole("heading", { name: "Two-part series" })).toBeInTheDocument();
    const intro = screen.getByRole("listitem", { name: "intro: done" });
    expect(within(intro).getByRole("link", { name: "Open video job" })).toHaveAttribute("href", "/jobs/j1");
    expect(screen.getByRole("listitem", { name: "how: waiting" })).toHaveTextContent("after intro");
    expect(screen.getByText("narrow topic")).toBeInTheDocument();
  });

  it("lists agents and lets an owner disable one as a new version", async () => {
    const current = { id: "v1", version: 1, stages: ["research"], capability: "ai", allowed_tools: ["llm.text", "web.fetch"],
      prompt_versions: {}, timeout_seconds: 300, cost_limit_minor: 50000, concurrency_limit: 4, enabled: true, created_at: NOW };
    const calls = mockApi((url, method) => {
      if (url.endsWith("/api/v1/agents") && method === "GET")
        return json({ items: [{ id: AGENT, slug: "research-agent", name: "Research", created_at: NOW, current }] });
      if (url.endsWith(`/api/v1/agents/${AGENT}`) && method === "PATCH")
        return json({ id: AGENT, slug: "research-agent", name: "Research", created_at: NOW,
          current: { ...current, version: 2, enabled: false } });
    });
    renderApp("/agents");
    const row = await screen.findByRole("listitem", { name: "Research" });
    expect(row).toHaveTextContent("llm.text");
    expect(row).toHaveTextContent("Version 1");
    await userEvent.click(within(row).getByRole("button", { name: "Disable" }));
    await waitFor(() => expect(calls.some((c) => c.method === "PATCH")).toBe(true));
    expect(calls.find((c) => c.method === "PATCH")!.body).toEqual({
      stages: ["research"], allowed_tools: ["llm.text", "web.fetch"], prompt_versions: {}, timeout_seconds: 300,
      cost_limit_minor: 50000, concurrency_limit: 4, enabled: false,
    });
  });
});

describe("Optimization", () => {
  const active = () =>
    contract({ status: "active", approved_version: 1, run_id: RUN, started_at: NOW, ends_at: "2026-12-29T08:00:00Z" });
  const cycle = (over: Record<string, unknown> = {}) => ({
    id: "c1", contract_id: CONTRACT, cycle: 1, status: "running", stop_reason: null,
    hypothesis: "A new hook on \"Why competitor research matters\" lifts views from 400 toward 1000.",
    plan_version: 2, experiment_key: "x1", created_at: NOW, evaluated_at: null,
    evaluation: { metric: "views", observed: 400, target: 1000, gap: 600, remaining_budget_minor: 150000, cost_estimate_minor: 50000 },
    ...over,
  });

  it("runs one optimization step and shows the experiment it added", async () => {
    let done = false;
    const calls = mockApi((url, method) => {
      if (url.endsWith(`/results/${CONTRACT}/optimize`) && method === "POST") {
        done = true;
        return json(cycle());
      }
      if (url.endsWith(`/results/${CONTRACT}/optimizations`)) return json({ items: done ? [cycle()] : [] });
      if (url.endsWith(`/api/v1/results/${CONTRACT}`)) return json(active());
    });
    renderApp(`/results/${CONTRACT}`);
    await userEvent.click(await screen.findByRole("button", { name: "Try one experiment" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/optimize"))).toBe(true));
    const exp = await screen.findByRole("listitem", { name: "Experiment 1" });
    expect(exp).toHaveTextContent("Running");
    expect(exp).toHaveTextContent("lifts views from 400 toward 1000");
    expect(exp).toHaveTextContent("views 400 of 1,000");
    // The next step measures the running experiment before anything else.
    expect(screen.getByRole("button", { name: "Measure experiment 1" })).toBeInTheDocument();
  });

  it("explains why optimization stopped and offers no more experiments", async () => {
    mockApi((url) => {
      if (url.endsWith(`/results/${CONTRACT}/optimizations`))
        return json({ items: [
          cycle({ status: "evaluated", evaluated_at: NOW,
            evaluation: { ...cycle().evaluation, result: { outcome: "measured", observed: 410, improvement: 0.025 } } }),
          cycle({ id: "c2", cycle: 2, status: "stopped", stop_reason: "insufficient_improvement", hypothesis: null,
            plan_version: null, experiment_key: null, evaluation: { improvement: 0.025, min_improvement: 0.05 } }),
        ] });
      if (url.endsWith(`/api/v1/results/${CONTRACT}`)) return json(active());
    });
    renderApp(`/results/${CONTRACT}`);
    expect(await screen.findByRole("listitem", { name: "Experiment 1" })).toHaveTextContent("views went from 400 to 410 (+2.5%)");
    expect(screen.getByText(/Stopped: the last experiment didn't improve results enough/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Try one experiment" })).toBeNull();
  });
});
