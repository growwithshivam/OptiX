import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import type { Dashboard, Kpi } from "../api/platform";
import { change, dashboardCsv, onTarget } from "../pages/Dashboards";
import { smooth } from "../components/ui/kpi";
import { makeQueryClient } from "../query";

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const kpi = (k: Partial<Kpi> = {}): Kpi => ({
  key: "published", label: "Posts published", unit: "count", higher_is_better: true, value: 6, previous: 4, demo: false, now: false,
  target: 20, target_for_period: 8, target_is_proposal: true, monthly_target: true, formula: "Posts that went out, in this period", source: "Publishing queue", ...k,
});
const board = (d: Partial<Dashboard> = {}): Dashboard => ({
  role: "founder", name: "Founder", from: "2026-12-01", to: "2026-12-12", previous_from: "2026-11-19", previous_to: "2026-11-30", measured_at: "2026-12-12T06:00:00Z",
  kpis: [kpi(), kpi({ key: "spend", label: "AI and media cost", unit: "inr", higher_is_better: false, value: null, previous: 100, target: null, target_for_period: null })],
  unmeasured: [{ key: "mrr", label: "Monthly recurring revenue", needs: "Paid plans" }],
  series: { label: "Posts published", days: ["2026-12-11", "2026-12-12"], values: [2, 4] },
  attention: [{ kind: "review", title: "Dry skin by 4 pm", since: "2026-12-12T06:00:00Z", link: "/approvals" }], ...d,
});

type Call = { path: string; method: string; body: unknown };
function server(me: object | null, answer: (c: Call) => Response | undefined = () => undefined) {
  const calls: Call[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const c = { path: String(input), method: init?.method ?? "GET", body: init?.body ? JSON.parse(String(init.body)) : undefined };
    calls.push(c);
    const own = answer(c);
    if (own) return own;
    if (!me) return json({ error: { code: "unauthorized", message: "missing or invalid credentials" } }, 401);
    if (c.path === "/api/v1/me") return json({ workspace_id: "w1", user_id: "u1", role: "owner", duties: [], brands: [], mock_providers: true, local_editor: false, demo_inbox: false, person: null, workspaces: [], ...me });
    return json({ items: [] });
  });
  return calls;
}
const open = (path: string) =>
  render(
    <QueryClientProvider client={makeQueryClient()}>
      <MemoryRouter initialEntries={[path]}>
        <App />
      </MemoryRouter>
    </QueryClientProvider>,
  );

beforeEach(() => localStorage.clear());

describe("numbers", () => {
  it("says whether a change and a target are good, in the direction that is better", () => {
    expect(change(kpi())).toEqual({ text: "Up 50% on the period before", good: true });
    expect(change(kpi({ higher_is_better: false }))?.good).toBe(false);
    expect(change(kpi({ unit: "percent", value: 80, previous: 92.5 }))).toEqual({ text: "Down 12.5 points on the period before", good: false });
    // From nothing there is no percentage, and with nothing measured there is no change.
    expect(change(kpi({ previous: 0 }))?.text).toBe("Up 6 on the period before");
    expect(change(kpi({ value: null }))).toBeNull();
    expect([onTarget(kpi()), onTarget(kpi({ higher_is_better: false })), onTarget(kpi({ value: null }))]).toEqual([false, true, null]);
  });

  it("draws no curve below zero beside a spike", () => {
    const ys = [...smooth([[0, 100], [10, 100], [20, 0], [30, 100], [40, 100]]).matchAll(/,(-?[\d.]+)/g)].map((m) => Number(m[1]));
    expect([Math.min(...ys), Math.max(...ys)]).toEqual([0, 100]);
  });

  it("keeps an unmeasured number blank in the file, never zero", () => {
    const rows = dashboardCsv(board()).split("\n");
    expect(rows[1]).toBe('Posts published,2026-12-01,2026-12-12,6,count,4,8,proposed,no,"Posts that went out, in this period",Publishing queue');
    expect(rows[2]).toContain("AI and media cost,2026-12-01,2026-12-12,,rupees,1,,,no");
    expect(rows[3]).toContain("Monthly recurring revenue,2026-12-01,2026-12-12,,,,,,,Not measured yet: Paid plans");
  });
});

describe("role dashboards", () => {
  it("gives an owner all eight, and saves a target in paise for a rupee number", async () => {
    const calls = server({}, (c) => (c.path.startsWith("/api/v1/dashboards/") ? json(board({ kpis: [...board().kpis, kpi({ key: "budget_used", label: "Budget used", unit: "percent", higher_is_better: false, value: 0, target: 100, target_for_period: 100, target_is_proposal: false })] })) : c.path.startsWith("/api/v1/kpi-targets/") ? (c.method === "POST" ? new Response(null, { status: 204 }) : json({ proposed: null, items: [] })) : undefined));
    open("/dashboards");
    expect(await screen.findByRole("heading", { level: 1, name: "Founder" })).toBeInTheDocument();
    expect(within(screen.getByRole("navigation", { name: "View" })).getAllByRole("link")).toHaveLength(8);
    const card = await screen.findByRole("listitem", { name: "Posts published" });
    expect(card).toHaveTextContent("Target 8 (proposed), not reached");
    expect(screen.getByRole("listitem", { name: "Budget used" })).toHaveTextContent("At most 100%, within it");
    expect(document.title).toBe("Founder | Opti X");
    expect(screen.getByRole("listitem", { name: "AI and media cost" })).toHaveTextContent("Nothing to measure in this period");
    expect(screen.getByText("Needs: Paid plans")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: /Dry skin by 4 pm/ })).toHaveAttribute("href", "/approvals");
    await userEvent.click(screen.getByRole("button", { name: "Set the target for AI and media cost" }));
    await userEvent.type(await screen.findByLabelText(/Target in rupees/), "2500");
    await userEvent.click(screen.getByRole("button", { name: "Save target" }));
    await waitFor(() => expect(calls.find((c) => c.method === "POST")).toMatchObject({ path: "/api/v1/kpi-targets/spend", body: { target: 250000 } }));
  });

  it("shows a teammate only the dashboard they hold, without the target buttons", async () => {
    server({ role: "viewer", duties: ["devops"] }, (c) => (c.path.startsWith("/api/v1/dashboards/") ? json(board({ role: "devops", name: "DevOps" })) : undefined));
    open("/dashboards");
    expect(await screen.findByRole("heading", { level: 1, name: "DevOps" })).toBeInTheDocument();
    await screen.findByRole("listitem", { name: "Posts published" });
    expect(screen.queryByRole("navigation", { name: "View" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Set the target/ })).not.toBeInTheDocument();
  });

  it("tells someone without a role how to get one", async () => {
    const calls = server({ role: "editor" });
    open("/dashboards/founder");
    expect(await screen.findByText(/A workspace owner gives you one/)).toBeInTheDocument();
    expect(calls.some((c) => c.path.startsWith("/api/v1/dashboards/"))).toBe(false);
  });
});

describe("the public page", () => {
  it("greets a signed-out visitor and sends a demo request once the form is complete", async () => {
    const calls = server(null, (c) => (c.path === "/api/v1/demo-requests" ? new Response(null, { status: 204 }) : undefined));
    open("/");
    expect(await screen.findByRole("heading", { level: 1, name: "No video goes out until you say yes." })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Sign in" })).toHaveAttribute("href", "/login");
    await userEvent.click(screen.getAllByRole("link", { name: "Ask for a demo" })[0]);
    await userEvent.click(await screen.findByRole("button", { name: "Send request" }));
    expect(await screen.findByText("Choose your industry.")).toBeInTheDocument();
    expect(screen.getByText("Agree to be contacted, or we cannot answer.")).toBeInTheDocument();
    expect(calls.some((c) => c.method === "POST")).toBe(false);
    await userEvent.type(screen.getByLabelText("Your name"), "Asha Rao");
    await userEvent.type(screen.getByLabelText("Work email"), "Asha@Example.com");
    await userEvent.type(screen.getByLabelText("Company or channel"), "Rao Skincare");
    await userEvent.selectOptions(screen.getByLabelText("Industry"), "d2c");
    await userEvent.type(screen.getByLabelText("What do you want to achieve?"), "More first orders");
    await userEvent.click(screen.getByRole("checkbox"));
    await userEvent.click(screen.getByRole("button", { name: "Send request" }));
    expect(await screen.findByRole("heading", { name: "We have your request" })).toBeInTheDocument();
    expect(calls.find((c) => c.method === "POST")?.body).toEqual({ name: "Asha Rao", email: "asha@example.com", company: "Rao Skincare", industry: "d2c", goal: "More first orders", consent: true });
  });

  it("offers the inbox only to the workspace that gets the requests", async () => {
    server({ demo_inbox: true });
    const { unmount } = open("/demo-requests");
    expect(await screen.findByText(/Nobody has asked yet/)).toBeInTheDocument();
    expect(screen.getAllByRole("link", { name: "Demo requests" }).length).toBeGreaterThan(0);
    unmount();
    server({});
    open("/team");
    await screen.findByRole("heading", { level: 1, name: "Team" });
    expect(screen.queryByRole("link", { name: "Demo requests" })).not.toBeInTheDocument();
  });
});
