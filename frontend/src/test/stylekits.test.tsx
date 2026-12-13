import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";

const BRAND = "00000000-0000-4000-8000-000000000003";
const NOW = "2026-11-29T08:00:00Z";
const KIT2 = "77777777-7777-4777-8777-777777777772";

type Call = { url: string; method: string; body: unknown };

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

const kit = (version: number, theme: string, id = `77777777-7777-4777-8777-77777777777${version}`) => ({
  id, name: "Bold explainer", version, theme, pace: 70, text_density: "minimal", elements: ["big_type"], created_at: NOW,
});

function mockApi(kits: unknown[], extra?: (url: string, method: string) => Response | undefined) {
  const calls: Call[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({ url, method, body: init?.body ? JSON.parse(String(init.body)) : undefined });
    const hit = extra?.(url, method);
    if (hit) return hit;
    if (url.endsWith("/api/v1/style-kits") && method === "GET") return json({ items: kits });
    if (url.endsWith("/api/v1/creators")) return json({ items: [{ id: BRAND, name: "Dev brand", status: "active", in_production: 0, awaiting_approval: 0, published: 0, monthly_budget_minor: null, committed_minor: 0 }] });
    if (url.endsWith("/api/v1/me"))
      return json({ workspace_id: "w", user_id: "u", role: "owner", brands: [{ id: BRAND, name: "Dev brand" }], mock_providers: true });
    if (url.endsWith("/api/v1/usage"))
      return json({ month_start_utc: NOW, monthly_cap_minor: 500000, committed_minor: 0, reserved_minor: 0, actual_minor: 0, currency: "INR" });
    if (url.endsWith("/api/v1/controls"))
      return json({ autonomy_level: 2, workspace_stop: false, workspace_stop_reason: null, global_stop: false, global_stop_reason: null, policy_version: "p" });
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

afterEach(() => vi.restoreAllMocks());

describe("Style kits", () => {
  it("shows each kit with its latest version and keeps older versions listed", async () => {
    mockApi([kit(2, "paper", KIT2), kit(1, "neon")]);
    renderApp("/style-kits");
    const card = await screen.findByRole("article", { name: "Bold explainer" });
    expect(card).toHaveTextContent("Version 2");
    expect(card).toHaveTextContent("Paper");
    expect(card).toHaveTextContent("Minimal text");
    expect(within(card).getByText(/Earlier: version 1/)).toBeInTheDocument();
  });

  it("saves a kit with the chosen settings", async () => {
    const calls = mockApi([], (url, method) =>
      url.endsWith("/api/v1/style-kits") && method === "POST" ? json(kit(1, "neon"), 201) : undefined);
    renderApp("/style-kits");
    await userEvent.type(await screen.findByLabelText("Name"), "Bold explainer");
    await userEvent.selectOptions(screen.getByLabelText("Theme"), "neon");
    await userEvent.selectOptions(screen.getByLabelText("On-screen text"), "minimal");
    await userEvent.click(screen.getByLabelText("Big type"));
    await userEvent.click(screen.getByRole("button", { name: "Save kit" }));
    await waitFor(() => expect(calls.some((c) => c.method === "POST")).toBe(true));
    expect(calls.find((c) => c.method === "POST")!.body).toEqual({
      name: "Bold explainer", theme: "neon", pace: 50, text_density: "minimal", elements: ["big_type"],
    });
  });

  it("lets a new video use the latest version of a kit", async () => {
    const calls = mockApi([kit(2, "paper", KIT2), kit(1, "neon")], (url, method) =>
      url.endsWith("/api/v1/jobs") && method === "POST" ? json({ job_id: "j1", status: "DRAFT", job: {} }, 202) : undefined);
    renderApp("/jobs/new");
    await userEvent.type(await screen.findByLabelText(/Topic/), "Automate competitor research");
    await userEvent.selectOptions(await screen.findByLabelText("Style kit"), KIT2);
    await userEvent.click(screen.getByRole("button", { name: "Create video" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/api/v1/jobs") && c.method === "POST")).toBe(true));
    expect(calls.find((c) => c.url.endsWith("/api/v1/jobs") && c.method === "POST")!.body).toMatchObject({ style_kit_id: KIT2 });
  });
});
