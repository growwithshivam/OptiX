import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { setCreator } from "../creator";
import { reportCsv } from "../pages/Analytics";

const BRAND = "00000000-0000-4000-8000-000000000003";
const JOB = "66666666-6666-4666-8666-666666666666";
const NOW = "2026-11-29T08:00:00Z";

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function mockApi(items: unknown[]) {
  const urls: string[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
    const url = String(input);
    urls.push(url);
    if (url.includes("/api/v1/analytics")) return json({ items });
    if (url.endsWith("/api/v1/me"))
      return json({ workspace_id: "w", user_id: "u", role: "owner", brands: [{ id: BRAND, name: "Dev brand" }], mock_providers: true });
    if (url.endsWith("/api/v1/usage"))
      return json({ month_start_utc: NOW, monthly_cap_minor: 500000, committed_minor: 0, reserved_minor: 0, actual_minor: 0, currency: "INR" });
    if (url.endsWith("/api/v1/controls"))
      return json({ autonomy_level: 2, workspace_stop: false, workspace_stop_reason: null, global_stop: false, global_stop_reason: null, policy_version: "p" });
    if (url.endsWith("/api/v1/approvals") || url.endsWith("/api/v1/approval-requests")) return json({ items: [] });
    return json({ error: { code: "not_found", message: "nope" } }, 404);
  });
  return urls;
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

afterEach(() => {
  vi.restoreAllMocks();
  setCreator("");
});

const snap = (window: string, metrics: Record<string, number>) => ({
  window, observed_at: NOW, metrics, source: "mock-analytics", evidence_ref: `mock://analytics/x/${window}`, synthetic: true,
});
const post = (over: Record<string, unknown> = {}) => ({
  post_id: "p1", job_id: JOB, topic: "Automating price tracking", platform: "linkedin", url: "mock://linkedin/x",
  published_at: "2026-11-20T05:30:00Z", synthetic: true,
  utm: { utm_source: "linkedin", utm_medium: "short_video", utm_campaign: `job-${JOB}` },
  snapshots: [snap("d1", { views: 1000, likes: 40 }), snap("d3", { views: 1700, likes: 70 })],
  baselines: [
    { window: "d1", median_views: 500, sample: 3, vs_typical: 2 },
    { window: "d3", median_views: null, sample: 2, vs_typical: null },
    { window: "d7", median_views: null, sample: 0, vs_typical: null },
    { window: "d30", median_views: null, sample: 0, vs_typical: null },
  ],
  leads: 3, ...over,
});

describe("Analytics", () => {
  it("shows each window's metrics, marks test posts and links the video", async () => {
    mockApi([post()]);
    renderApp("/analytics");
    const card = await screen.findByRole("article", { name: /Automating price tracking/ });
    expect(within(card).getByRole("link", { name: "Automating price tracking" })).toHaveAttribute("href", `/jobs/${JOB}`);
    expect(within(card).getByText(/test numbers, not from LinkedIn/)).toBeInTheDocument();
    const day1 = within(card).getByRole("row", { name: /Day 1/ });
    expect(within(day1).getByText("1,000")).toBeInTheDocument();
    expect(within(card).getByText("3 leads")).toBeInTheDocument();
    expect(within(card).getByText(`job-${JOB}`)).toBeInTheDocument();
  });

  it("shows a metric the platform doesn't report as not reported, never zero", async () => {
    mockApi([post()]);
    renderApp("/analytics");
    const card = await screen.findByRole("article", { name: /Automating price tracking/ });
    const day1 = within(card).getByRole("row", { name: /Day 1/ });
    expect(within(day1).getAllByText("not reported").length).toBeGreaterThan(0);
    expect(within(day1).queryByText(/^0$/)).toBeNull();
    // A window that hasn't come due yet says so.
    expect(within(card).getByRole("row", { name: /Day 7/ })).toHaveTextContent(/Not yet/);
  });

  it("compares with the brand's typical reel only when there is enough history", async () => {
    mockApi([post()]);
    renderApp("/analytics");
    const card = await screen.findByRole("article", { name: /Automating price tracking/ });
    expect(within(card).getByRole("row", { name: /Day 1/ })).toHaveTextContent("2.0× your typical reel");
    expect(within(card).getByRole("row", { name: /^Day 3\b/ })).toHaveTextContent(/Needs 3 other posts/);
  });

  it("explains an empty page", async () => {
    mockApi([]);
    renderApp("/analytics");
    expect(await screen.findByText(/Numbers appear here a day after a video is published/)).toBeInTheDocument();
  });
});

describe("Analytics per creator and report", () => {
  it("asks for the selected creator's posts only", async () => {
    const urls = mockApi([post()]);
    setCreator(BRAND);
    renderApp("/analytics");
    expect(await screen.findByText(/Showing Dev brand/)).toBeInTheDocument();
    expect(urls.some((u) => u.endsWith(`/api/v1/analytics?creator_id=${BRAND}`))).toBe(true);
    expect(await screen.findByRole("button", { name: "Download report (CSV)" })).toBeInTheDocument();
  });

  it("writes one report row per measured window, leaving unreported numbers blank", () => {
    const csv = reportCsv([post({ topic: 'Prices, "tracked"' })] as never);
    const [head, d1, d3, ...rest] = csv.trim().split("\n");
    expect(head).toBe("Video,Platform,Published (UTC),After,Views,Likes,Comments,Shares,Saves,Avg. watch (s),Leads,Numbers");
    expect(d1).toBe('"Prices, ""tracked""",linkedin,2026-11-20T05:30:00Z,Day 1,1000,40,,,,,3,test');
    expect(d3).toContain("Day 3,1700,70");
    expect(rest).toHaveLength(0);
  });
});
