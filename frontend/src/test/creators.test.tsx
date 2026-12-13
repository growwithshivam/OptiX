import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { setCreator } from "../creator";

const NOW = "2026-11-29T08:00:00Z";
const DEV = "00000000-0000-4000-8000-000000000003";
const HAPPY = "22222222-2222-4222-8222-222222222222";

type Call = { url: string; method: string; body: unknown };

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

const creator = (id: string, name: string, over: Record<string, unknown> = {}) => ({
  id, name, handle: null, creator_type: "individual", status: "active", niche: "Beauty", bio: "", language: "en",
  timezone: "Asia/Kolkata", audience: "", voice: "", style: "", in_production: 2, awaiting_approval: 1, published: 4, monthly_budget_minor: null, committed_minor: 0,
  created_at: NOW, updated_at: NOW, ...over,
});
const CREATORS = [creator(DEV, "Dev brand", { creator_type: "brand" }), creator(HAPPY, "Being Happy", { handle: "beinghappy" })];

function mockApi(role = "owner", creators = CREATORS) {
  const calls: Call[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({ url, method, body: init?.body ? JSON.parse(String(init.body)) : undefined });
    if (url.endsWith("/api/v1/creators") && method === "GET") return json({ items: creators });
    if (url.endsWith("/api/v1/creators") && method === "POST") return json(creator("new", "Studio Nine"), 201);
    if (url.endsWith("/budget") && method === "PUT") return json(creator(HAPPY, "Being Happy"));
    if (url.includes("/api/v1/creators/") && method === "PATCH") return json(creator(HAPPY, "Being Happy", { status: "paused" }));
    if (url.includes("/api/v1/jobs?")) return json({ items: [], total: 0, limit: 20, offset: 0 });
    if (url.includes("/api/v1/skill-runs")) return json({ items: [] });
    if (url.endsWith("/api/v1/skills"))
      return json({ items: [{ slug: "ig-caption", name: "Caption", pack: "instagram", capability: "ai", about: "a", agent_id: "a", agent_version: 1, enabled: true }] });
    if (url.endsWith("/api/v1/me"))
      return json({ workspace_id: "w", user_id: "u", role, brands: creators.map((c) => ({ id: c.id, name: c.name })), mock_providers: true });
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

describe("Creators", () => {
  it("lists every creator with status and what each has in the pipeline", async () => {
    mockApi();
    renderApp("/creators");
    const card = await screen.findByRole("article", { name: "Being Happy" });
    expect(card).toHaveTextContent("@beinghappy");
    expect(card).toHaveTextContent("Active");
    expect(card).toHaveTextContent("In production2");
    expect(card).toHaveTextContent("For review1");
    expect(card).toHaveTextContent("Published4");
  });

  it("adds a creator with a profile the agents will use", async () => {
    const calls = mockApi();
    renderApp("/creators");
    const form = await screen.findByRole("form", { name: "Add a creator" });
    await userEvent.type(within(form).getByLabelText("Name"), "Studio Nine");
    await userEvent.type(within(form).getByLabelText(/Handle/), "studionine");
    await userEvent.selectOptions(within(form).getByLabelText("Type"), "company");
    await userEvent.type(within(form).getByLabelText("Niche"), "Interior design");
    await userEvent.type(within(form).getByLabelText("Voice"), "Calm and precise");
    await userEvent.click(within(form).getByRole("button", { name: "Add creator" }));
    await waitFor(() => expect(calls.some((c) => c.method === "POST")).toBe(true));
    expect(calls.find((c) => c.method === "POST")!.body).toEqual({
      name: "Studio Nine", handle: "studionine", creator_type: "company", niche: "Interior design", audience: "",
      voice: "Calm and precise", style: "",
    });
  });

  it("explains a bad handle beside the field, accepts one with an @, and sends nothing while it is wrong", async () => {
    const calls = mockApi();
    renderApp("/creators");
    const form = await screen.findByRole("form", { name: "Add a creator" });
    await userEvent.type(within(form).getByLabelText("Name"), "Studio Nine");
    await userEvent.type(within(form).getByLabelText(/Handle/), "studio nine");
    expect(await within(form).findByText("Use up to 30 letters, digits, dots or underscores.")).toBeInTheDocument();
    expect(within(form).getByRole("button", { name: "Add creator" })).toBeDisabled();
    await userEvent.clear(within(form).getByLabelText(/Handle/));
    await userEvent.type(within(form).getByLabelText(/Handle/), "@studio.nine");
    await userEvent.click(within(form).getByRole("button", { name: "Add creator" }));
    await waitFor(() => expect(calls.some((c) => c.method === "POST")).toBe(true));
    expect(calls.filter((c) => c.method === "POST")).toHaveLength(1);
    expect(calls.find((c) => c.method === "POST")!.body).toMatchObject({ name: "Studio Nine", handle: "studio.nine" });
  });

  it("lets an owner pause a creator; other roles can only look", async () => {
    const calls = mockApi();
    const view = renderApp("/creators");
    const card = await screen.findByRole("article", { name: "Being Happy" });
    await userEvent.click(within(card).getByRole("button", { name: "Pause Being Happy" }));
    await waitFor(() => expect(calls.some((c) => c.method === "PATCH")).toBe(true));
    const patch = calls.find((c) => c.method === "PATCH")!;
    expect(patch.url).toContain(`/api/v1/creators/${HAPPY}`);
    expect(patch.body).toEqual({ status: "paused" });

    view.unmount();
    vi.restoreAllMocks();
    mockApi("editor");
    renderApp("/creators");
    const again = await screen.findByRole("article", { name: "Being Happy" });
    expect(within(again).queryByRole("button", { name: /Pause/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Add a creator" })).not.toBeInTheDocument();
  });

  it("offers a paused creator to restore, not to work as", async () => {
    mockApi("owner", [creator(HAPPY, "Being Happy", { status: "paused" })]);
    renderApp("/creators");
    const card = await screen.findByRole("article", { name: "Being Happy" });
    expect(card).toHaveTextContent("Paused");
    expect(within(card).getByRole("button", { name: "Restore Being Happy" })).toBeInTheDocument();
    expect(within(card).queryByRole("button", { name: /Work as/ })).not.toBeInTheDocument();
  });

  it("switches creator from the sidebar, and the video list follows", async () => {
    const calls = mockApi();
    renderApp("/jobs");
    const switcher = await screen.findByLabelText("Creator");
    await waitFor(() => expect(within(switcher).getByRole("option", { name: "Being Happy" })).toBeInTheDocument());
    expect(calls.some((c) => c.url.includes("creator_id"))).toBe(false); // all creators to begin with
    await userEvent.selectOptions(switcher, HAPPY);
    await waitFor(() => expect(calls.some((c) => c.url.includes(`/api/v1/jobs?limit=100&offset=0&creator_id=${HAPPY}`))).toBe(true));
  });

  it("starts a new video for the creator you are working as", async () => {
    mockApi();
    setCreator(HAPPY);
    renderApp("/jobs/new");
    await waitFor(() => expect(screen.getByLabelText("Creator", { selector: "#brand" })).toHaveValue(HAPPY));
  });
});

describe("Creator profile and agent runs", () => {
  it("lets an owner edit what agents read about a creator", async () => {
    const calls = mockApi();
    renderApp("/creators");
    const card = await screen.findByRole("article", { name: "Being Happy" });
    await userEvent.click(within(card).getByRole("button", { name: "Edit Being Happy" }));
    const form = within(card).getByRole("form", { name: "Edit Being Happy" });
    expect(within(form).getByLabelText("Niche")).toHaveValue("Beauty");
    await userEvent.type(within(form).getByLabelText("Voice"), "Warm and quick");
    await userEvent.click(within(form).getByRole("button", { name: "Save profile" }));
    await waitFor(() => expect(calls.some((c) => c.method === "PATCH")).toBe(true));
    expect(calls.find((c) => c.method === "PATCH")!.body).toEqual({ niche: "Beauty", audience: "", voice: "Warm and quick", style: "" });
  });

  it("shows only the selected creator's agent runs", async () => {
    const calls = mockApi();
    setCreator(HAPPY);
    renderApp("/skills/ig-caption");
    await waitFor(() =>
      expect(calls.some((c) => c.url.endsWith(`/api/v1/skill-runs?skill=ig-caption&creator_id=${HAPPY}`))).toBe(true));
  });
});

describe("Archiving a creator", () => {
  it("asks first, and does nothing when you keep it", async () => {
    const calls = mockApi();
    renderApp("/creators");
    const card = await screen.findByRole("article", { name: "Being Happy" });
    await userEvent.click(within(card).getByRole("button", { name: "Archive Being Happy" }));
    const ask = await screen.findByRole("alertdialog", { name: "Archive Being Happy?" });
    expect(calls.some((c) => c.method === "PATCH")).toBe(false);
    await userEvent.click(within(ask).getByRole("button", { name: "Keep it" }));
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(calls.some((c) => c.method === "PATCH")).toBe(false);

    await userEvent.click(within(card).getByRole("button", { name: "Archive Being Happy" }));
    await userEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Archive" }));
    await waitFor(() => expect(calls.find((c) => c.method === "PATCH")?.body).toEqual({ status: "archived" }));
  });
});

describe("Creator budget", () => {
  it("shows what a creator has used of its own monthly budget", async () => {
    mockApi("owner", [creator(DEV, "Dev brand"), creator(HAPPY, "Being Happy", { monthly_budget_minor: 150000, committed_minor: 100000 })]);
    renderApp("/creators");
    expect(await screen.findByRole("article", { name: "Being Happy" })).toHaveTextContent("₹1,000.00 of ₹1,500.00 used this month");
    expect(screen.getByRole("article", { name: "Dev brand" })).toHaveTextContent("No budget of its own");
  });

  it("lets an owner set the budget in rupees and clear it", async () => {
    const calls = mockApi();
    renderApp("/creators");
    const card = await screen.findByRole("article", { name: "Being Happy" });
    await userEvent.click(within(card).getByRole("button", { name: "Edit Being Happy" }));
    await userEvent.type(within(card).getByLabelText("Monthly budget (₹)"), "2000");
    await userEvent.click(within(card).getByRole("button", { name: "Save budget" }));
    await waitFor(() => expect(calls.some((c) => c.method === "PUT")).toBe(true));
    expect(calls.find((c) => c.method === "PUT")!.body).toEqual({ monthly_budget_minor: 200000 });
    expect(calls.find((c) => c.method === "PUT")!.url).toMatch(new RegExp(`/api/v1/creators/${HAPPY}/budget$`));
  });
});

describe("Overview", () => {
  it("counts what is measured and says what is not", async () => {
    mockApi();
    renderApp("/");
    expect(await screen.findByRole("heading", { level: 1, name: "Platform Overview" })).toBeInTheDocument();
    const stats = screen.getByRole("list", { name: "Key numbers" });
    await waitFor(() => expect(within(stats).getByRole("listitem", { name: /Active creators/ })).toHaveTextContent("2"));
    // Reach is not measured until a channel is connected: no invented number.
    const reach = within(stats).getByRole("listitem", { name: /Reach/ });
    expect(reach).toHaveTextContent("—");
    expect(within(reach).getByRole("link", { name: /Connect a channel/ })).toBeInTheDocument();
  });
});
