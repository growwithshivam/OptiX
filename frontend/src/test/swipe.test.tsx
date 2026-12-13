import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { NewJobPage } from "../pages/NewJob";
import { SwipePage } from "../pages/Swipe";

const REF = "22222222-2222-4222-8222-222222222222";
const SAVED = {
  id: REF,
  title: "Ad burn reel",
  source_url: "https://instagram.com/reel/abc",
  transcript: "Most founders burn cash on ads.",
  caption: null,
  tags: ["ads"],
  hook_template: null,
  created_at: "2026-11-29T06:00:00Z",
};

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function mockFetch(h: (url: string, init?: RequestInit) => Response | undefined) {
  const calls: { url: string; init?: RequestInit }[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    calls.push({ url, init });
    return h(url, init) ?? json({ error: { code: "not_found", message: "nope" } }, 404);
  });
  return calls;
}

function renderSwipe(path = "/swipe") {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route path="/swipe" element={<SwipePage />} />
          <Route path="/swipe/:id" element={<SwipePage />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

afterEach(() => vi.restoreAllMocks());

describe("Swipe file", () => {
  it("saves a reference and links to remix", async () => {
    let saved = false;
    const calls = mockFetch((url, init) => {
      if (url.endsWith("/api/v1/references") && init?.method === "POST") {
        saved = true;
        return json(SAVED, 201);
      }
      if (url.includes("/api/v1/references")) return json({ items: saved ? [SAVED] : [] });
    });
    renderSwipe();
    const user = userEvent.setup();
    expect(await screen.findByText(/no references yet/i)).toBeInTheDocument();
    await user.type(screen.getByLabelText(/title/i), "Ad burn reel");
    await user.type(screen.getByLabelText(/reel link/i), "https://instagram.com/reel/abc");
    await user.type(screen.getByLabelText(/transcript/i), "Most founders burn cash on ads.");
    await user.click(screen.getByRole("button", { name: /save reference/i }));
    const remix = await screen.findByRole("link", { name: /remix ad burn reel/i });
    expect(remix).toHaveAttribute("href", `/jobs/new?reference_id=${REF}`);
    const post = calls.find((c) => c.init?.method === "POST")!;
    expect(JSON.parse(String(post.init!.body))).toEqual({
      title: "Ad burn reel",
      transcript: "Most founders burn cash on ads.",
      source_url: "https://instagram.com/reel/abc",
    });
  });

  it("opens on a server that does not send tags yet", async () => {
    const old = { ...SAVED, tags: undefined, hook_template: undefined };
    mockFetch((url) => (url.includes("/api/v1/references") ? json({ items: [old] }) : undefined));
    renderSwipe();
    expect(await screen.findByRole("link", { name: /remix ad burn reel/i })).toBeInTheDocument();
  });

  it("shows the server validation error", async () => {
    mockFetch((url, init) => {
      if (init?.method === "POST")
        return json({ error: { code: "validation_error", message: "transcript must be 1–5000 characters" } }, 422);
      if (url.includes("/api/v1/references")) return json({ items: [] });
    });
    renderSwipe();
    const user = userEvent.setup();
    await user.type(screen.getByLabelText(/title/i), "T");
    await user.type(screen.getByLabelText(/transcript/i), "x");
    await user.click(screen.getByRole("button", { name: /save reference/i }));
    expect(await screen.findByRole("alert")).toHaveTextContent("transcript must be 1–5000 characters");
  });

  it("shows the breakdown once a remix has analysed the reel", async () => {
    mockFetch((url) => {
      if (url.endsWith(`/api/v1/references/${REF}`))
        return json({
          ...SAVED,
          jobs: ["11111111-1111-4111-8111-111111111111"],
          breakdown: {
            hook_type: "enemy",
            hook_seconds: 1.2,
            beats: ["Name the enemy", "Give the fix"],
            why_it_works: ["Hook lands before the scroll"],
            cta_type: "comment",
          },
        });
      if (url.includes("/api/v1/references")) return json({ items: [SAVED] });
    });
    renderSwipe(`/swipe/${REF}`);
    expect(await screen.findByText("Name the enemy")).toBeInTheDocument();
    expect(screen.getByText("Hook lands before the scroll")).toBeInTheDocument();
  });

  it("explains that the breakdown arrives after the first remix", async () => {
    mockFetch((url) => {
      if (url.endsWith(`/api/v1/references/${REF}`)) return json({ ...SAVED, jobs: [], breakdown: null });
      if (url.includes("/api/v1/references")) return json({ items: [SAVED] });
    });
    renderSwipe(`/swipe/${REF}`);
    await waitFor(() => expect(screen.getByText(/breakdown appears after the first remix/i)).toBeInTheDocument());
  });
});

const BRAND = "00000000-0000-4000-8000-000000000003";
const JOB = "11111111-1111-4111-8111-111111111111";

function shellFetch(url: string) {
  if (url.endsWith("/api/v1/creators")) return json({ items: [{ id: BRAND, name: "Dev brand", status: "active", in_production: 0, awaiting_approval: 0, published: 0, monthly_budget_minor: null, committed_minor: 0 }] });
  if (url.endsWith("/api/v1/me"))
    return json({ workspace_id: "w", user_id: "u", role: "owner", brands: [{ id: BRAND, name: "Dev brand" }], mock_providers: true });
  if (url.endsWith("/api/v1/usage"))
    return json({ month_start_utc: "2026-11-01T00:00:00Z", monthly_cap_minor: 500000, committed_minor: 0,
      reserved_minor: 0, actual_minor: 0, currency: "INR" });
  if (url.endsWith("/api/v1/approvals")) return json({ items: [] });
  if (url.endsWith("/events")) return new Response("", { status: 503 });
}

describe("Swipe file wiring", () => {
  it("is reachable from the main navigation", async () => {
    mockFetch((url) => shellFetch(url) ?? (url.includes("/api/v1/references") ? json({ items: [] }) : undefined));
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={qc}>
        <MemoryRouter initialEntries={["/jobs/new"]}>
          <App />
        </MemoryRouter>
      </QueryClientProvider>,
    );
    const nav = await screen.findByRole("navigation", { name: "Main" });
    await userEvent.click(within(nav).getByRole("button", { name: "More" }));
    const link = Array.from(nav.querySelectorAll("a")).find((a) => a.textContent === "Swipe file")!;
    expect(link).toHaveAttribute("href", "/swipe");
    await userEvent.setup().click(link);
    expect(await screen.findByRole("heading", { name: "Swipe file" })).toBeInTheDocument();
  });

  it("sends reference_id when creating a video from a remix link", async () => {
    const calls = mockFetch((url, init) => {
      if (url === "/api/v1/jobs" && init?.method === "POST") return json({ job_id: JOB, status: "RESEARCH", job: {} }, 202);
      if (url.endsWith(`/api/v1/references/${REF}`)) return json({ ...SAVED, jobs: [], breakdown: null });
      return shellFetch(url);
    });
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={qc}>
        <MemoryRouter initialEntries={[`/jobs/new?reference_id=${REF}`]}>
          <Routes>
            <Route path="/jobs/new" element={<NewJobPage />} />
            <Route path="/jobs/:id" element={<p>job page</p>} />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    );
    const user = userEvent.setup();
    expect(await screen.findByText(/remixing “ad burn reel”/i)).toBeInTheDocument();
    await screen.findByRole("option", { name: "Dev brand" });
    await user.type(screen.getByLabelText("Topic"), "Stop burning ad money");
    await user.click(screen.getByRole("button", { name: "Create video" }));
    await screen.findByText("job page");
    const post = calls.find((c) => c.init?.method === "POST")!;
    expect(JSON.parse(String(post.init!.body)).reference_id).toBe(REF);
  });
});
