import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";

const BRAND = "00000000-0000-4000-8000-000000000003";
const NOW = "2026-11-29T08:00:00Z";
type Call = { url: string; method: string; body: unknown };

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function mockApi(h: (url: string, method: string) => Response | undefined) {
  const calls: Call[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({ url, method, body: init?.body ? JSON.parse(String(init.body)) : undefined });
    const hit = h(url, method);
    if (hit) return hit;
    if (url.endsWith("/api/v1/creators")) return json({ items: [{ id: BRAND, name: "Dev brand", status: "active", in_production: 0, awaiting_approval: 0, published: 0, monthly_budget_minor: null, committed_minor: 0 }] });
    if (url.endsWith("/api/v1/me"))
      return json({ workspace_id: "w", user_id: "u", role: "owner", brands: [{ id: BRAND, name: "Dev brand" }], mock_providers: true });
    if (url.endsWith("/api/v1/usage"))
      return json({ month_start_utc: "2026-11-01T00:00:00Z", monthly_cap_minor: 500000, committed_minor: 50000,
        reserved_minor: 20000, actual_minor: 30000, currency: "INR" });
    if (url.endsWith("/api/v1/approvals") || url.endsWith("/api/v1/approval-requests")) return json({ items: [] });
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

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date(NOW)); // Sunday 29 Nov 2026
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const topic = (over: Record<string, unknown> = {}) => ({
  id: "t1", brand_id: BRAND, title: "Pricing experiments small brands can run safely",
  sources: [{ url: "https://example.invalid/a", title: "Mock item", source_name: "mock-feed", published_at: NOW }],
  scores: { relevance: 9, business: 9, momentum: 8, originality: 9, feasibility: 8, monetization: 9 },
  score: 87, rationale: "Fits the audience.", synthetic: true, status: "new",
  discovered_at: NOW, last_seen_at: NOW, ...over,
});

const entry = (over: Record<string, unknown> = {}) => ({
  id: "e1", brand_id: BRAND, slot_date: "2026-11-30", status: "planned", job_id: null, planned_by: "auto",
  topic_id: "t1", topic_title: "Pricing experiments small brands can run safely", topic_score: 87, ...over,
});

describe("Topics", () => {
  it("lists topics best first with their score breakdown and rejects one", async () => {
    const calls = mockApi((url, method) => {
      if (url.endsWith("/topics/t1/reject") && method === "POST") return json(topic({ status: "rejected" }));
      if (url.includes("/api/v1/topics")) return json({ items: [topic()] });
    });
    renderApp("/topics");
    const item = await screen.findByRole("listitem", { name: /^Pricing experiments small brands can run safely/ });
    expect(item).toHaveTextContent("87");
    expect(within(item).getByRole("meter", { name: "Score" })).toHaveAttribute("aria-valuenow", "87");
    expect(item).toHaveTextContent("Relevance 9");
    expect(item).toHaveTextContent("practice data");
    expect(within(item).getByRole("link", { name: "Make a video" })).toHaveAttribute(
      "href",
      `/jobs/new?topic=Pricing+experiments+small+brands+can+run+safely&creator=${BRAND}`,
    );
    await userEvent.click(within(item).getByRole("button", { name: "Reject" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/topics/t1/reject"))).toBe(true));
  });

  it("filters by status", async () => {
    const calls = mockApi((url) => (url.includes("/api/v1/topics") ? json({ items: [] }) : undefined));
    renderApp("/topics");
    await userEvent.click(await screen.findByRole("tab", { name: "Rejected" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/api/v1/topics?status=rejected"))).toBe(true));
    expect(await screen.findByText("No rejected topics.")).toBeInTheDocument();
  });
});

describe("Calendar", () => {
  it("shows this week and next week with entries on their days", async () => {
    const calls = mockApi((url) =>
      url.includes("/api/v1/calendar?")
        ? json({ items: [entry(), entry({ id: "e2", slot_date: "2026-12-02", status: "in_production", job_id: "j9",
            topic_title: "Cohort retention", planned_by: "user:u" })] })
        : undefined);
    renderApp("/calendar");
    const next = await screen.findByRole("region", { name: "Next week, 30 Nov – 6 Dec" });
    const monday = within(next).getByRole("listitem", { name: /Mon 30 Nov/ });
    expect(monday).toHaveTextContent("Pricing experiments small brands can run safely");
    expect(monday).toHaveTextContent("Planned automatically");
    const wednesday = within(next).getByRole("listitem", { name: /Wed 2 Dec/ });
    expect(within(wednesday).getByRole("link", { name: "Open video job" })).toHaveAttribute("href", "/jobs/j9");
    expect(calls.some((c) => c.url.endsWith("/api/v1/calendar?from=2026-11-23&to=2026-12-06"))).toBe(true);
  });

  it("turns a planned entry into a video and removes another", async () => {
    const calls = mockApi((url, method) => {
      if (url.endsWith("/calendar/e1/job") && method === "POST") return json(entry({ status: "in_production", job_id: "j1" }));
      if (url.endsWith("/calendar/e1") && method === "DELETE") return new Response(null, { status: 204 });
      if (url.includes("/api/v1/calendar?")) return json({ items: [entry()] });
    });
    renderApp("/calendar");
    const monday = await screen.findByRole("listitem", { name: /Mon 30 Nov/ });
    await userEvent.click(within(monday).getByRole("button", { name: "Make video" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/calendar/e1/job"))).toBe(true));
    await userEvent.click(within(monday).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(calls.some((c) => c.method === "DELETE")).toBe(true));
  });

  it("plans an empty week from the best topics", async () => {
    const calls = mockApi((url, method) => {
      if (url.endsWith("/calendar/plan") && method === "POST") return json({ items: [entry()] }, 201);
      if (url.includes("/api/v1/calendar?")) return json({ items: [] });
    });
    renderApp("/calendar");
    const next = await screen.findByRole("region", { name: "Next week, 30 Nov – 6 Dec" });
    await userEvent.selectOptions(within(next).getByLabelText("Videos next week"), "3");
    await userEvent.click(within(next).getByRole("button", { name: "Plan next week" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/calendar/plan"))).toBe(true));
    expect(calls.find((c) => c.url.endsWith("/calendar/plan"))!.body).toEqual({
      brand_id: BRAND, week_start: "2026-11-30", slots: 3,
    });
  });
});

describe("Budget", () => {
  it("opens the ledger from the sidebar meter", async () => {
    mockApi((url) =>
      url.endsWith("/api/v1/ledger")
        ? json({ items: [
            { id: "l1", kind: "actual", provider: "mock", amount_minor: 3000, currency: "INR", created_at: NOW,
              job_id: "j1", job_topic: "Automate competitor research", stage: "research" },
            { id: "l2", kind: "reservation", provider: "budget", amount_minor: 50000, currency: "INR", created_at: NOW,
              job_id: "j1", job_topic: "Automate competitor research", stage: null },
          ] })
        : undefined);
    renderApp("/jobs");
    await userEvent.click(await screen.findByRole("link", { name: /Budget this month/ }));
    expect(await screen.findByRole("heading", { name: "Usage & Budget" })).toBeInTheDocument();
    const spent = await screen.findByRole("row", { name: /Spent.*research/ });
    expect(spent).toHaveTextContent("₹30.00");
    expect(spent).toHaveTextContent("Automate competitor research");
    expect(screen.getByRole("row", { name: /Reserved/ })).toHaveTextContent("₹500.00");
  });
});

describe("Topic sources", () => {
  it("links each source by its title, which carries the vidIQ numbers", async () => {
    mockApi((url) => {
      if (url.includes("/api/v1/topics"))
        return json({ items: [topic({ synthetic: false, sources: [{
          url: "https://www.youtube.com/watch?v=abc123", title: "I automated my reports · views: 1200000.",
          source_name: "vidiq", published_at: NOW }] })] });
    });
    renderApp("/topics");
    const link = await screen.findByRole("link", { name: /I automated my reports · views: 1200000\./ });
    expect(link).toHaveAttribute("href", "https://www.youtube.com/watch?v=abc123");
    expect(link.closest("li")).toHaveTextContent("vidiq");
  });
});
