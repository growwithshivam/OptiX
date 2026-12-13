import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { setCreator } from "../creator";

const NOW = "2026-11-29T08:00:00Z";
const HAPPY = "22222222-2222-4222-8222-222222222222";

type Call = { url: string; method: string; body: unknown };

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

const version = (n: number, dos: string[], banned: string[] = []) => ({
  id: `g${n}`, version: n, dos, donts: ["Never promise results"], banned_phrases: banned,
  call_to_action: "Comment GUIDE", notes: "", created_at: NOW,
});

function mockApi(items: unknown[]) {
  const calls: Call[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({ url, method, body: init?.body ? JSON.parse(String(init.body)) : undefined });
    if (url.endsWith(`/api/v1/creators/${HAPPY}/guidelines`))
      return method === "POST" ? json(version(3, ["x"]), 201) : json({ items });
    if (url.endsWith("/api/v1/creators"))
      return json({ items: [{ id: HAPPY, name: "Being Happy", status: "active", in_production: 0, awaiting_approval: 0, published: 0 }] });
    if (url.endsWith("/api/v1/me"))
      return json({ workspace_id: "w", user_id: "u", role: "owner", brands: [{ id: HAPPY, name: "Being Happy" }], mock_providers: true });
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

afterEach(() => {
  vi.restoreAllMocks();
  setCreator("");
});

describe("Guidelines", () => {
  it("asks for a creator first", async () => {
    mockApi([]);
    renderApp("/guidelines");
    expect(await screen.findByText(/Pick a creator to see/)).toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Guidelines" })).not.toBeInTheDocument();
  });

  it("shows the current version and lists the earlier ones", async () => {
    mockApi([version(2, ["Open with a question"], ["hustle"]), version(1, ["Open with a number"])]);
    setCreator(HAPPY);
    renderApp("/guidelines");
    expect(await screen.findByRole("heading", { level: 1, name: "Guidelines for Being Happy" })).toBeInTheDocument();
    expect(await screen.findByLabelText("Do")).toHaveValue("Open with a question");
    expect(screen.getByLabelText("Never say")).toHaveValue("hustle");
    expect(screen.getByText(/Current: version 2/)).toBeInTheDocument();
    expect(screen.getByText("Version 1")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save as version 3" })).toBeInTheDocument();
  });

  it("saves the edited rules as the next version, one rule per line", async () => {
    const calls = mockApi([version(2, ["Open with a question"], ["hustle"])]);
    setCreator(HAPPY);
    renderApp("/guidelines");
    const dos = await screen.findByLabelText("Do");
    await userEvent.type(dos, "\nShow the result first\n\n");
    await userEvent.type(screen.getByLabelText("Never say"), "\ngrind");
    await userEvent.click(screen.getByRole("button", { name: "Save as version 3" }));
    await waitFor(() => expect(calls.some((c) => c.method === "POST")).toBe(true));
    expect(calls.find((c) => c.method === "POST")!.body).toEqual({
      dos: ["Open with a question", "Show the result first"], donts: ["Never promise results"],
      banned_phrases: ["hustle", "grind"], call_to_action: "Comment GUIDE", notes: "",
    });
    expect(await screen.findByRole("status")).toHaveTextContent("Saved as version 3");
  });

  it("starts at version 1 for a creator with no guidelines", async () => {
    mockApi([]);
    setCreator(HAPPY);
    renderApp("/guidelines");
    expect(await screen.findByText("No guidelines saved yet.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save version 1" })).toBeInTheDocument();
  });
});
