import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { JobDetailPage } from "../pages/JobDetail";

const BRAND = "00000000-0000-4000-8000-000000000003";
const JOB = "11111111-1111-4111-8111-111111111111";
const CH = "66666666-6666-4666-8666-666666666666";
const NOW = "2026-11-29T08:00:00Z";
type Call = { url: string; method: string; body: unknown };

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

const job = (over: Record<string, unknown> = {}) => ({
  id: JOB, brand_id: BRAND, topic: "Automate competitor research", format: "short", language: "en",
  target_seconds: 45, platforms: ["youtube"], status: "APPROVED", version: 1, artifact_hash: "abc",
  budget_minor: 50000, currency: "INR", error: null, created_at: NOW, updated_at: NOW,
  stages: ["research", "script", "storyboard", "assets", "render", "qc"], tasks: [], assets: [],
  costs: { reserved_minor: 0, actual_minor: 0, currency: "INR" }, ...over,
});
const channel = { id: CH, platform: "youtube", label: "Mock YouTube", mode: "mock", mock_behavior: "ok", created_at: NOW };
const post = (over: Record<string, unknown> = {}) => ({
  id: "p1", job_id: JOB, job_version: 1, platform: "youtube", account_id: CH, scheduled_at: NOW, status: "queued",
  operation_id: "op1", attempts: 0, last_error: null, external_id: null, url: null, synthetic: null, published_at: null,
  ...over,
});

function mockApi(opts: { status?: string; channels?: unknown[]; posts?: unknown[]; role?: string },
                 h: (url: string, method: string) => Response | undefined = () => undefined) {
  const calls: Call[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({ url, method, body: init?.body ? JSON.parse(String(init.body)) : undefined });
    const hit = h(url, method);
    if (hit) return hit;
    if (url.endsWith("/events")) return new Response("", { status: 503 });
    if (url.endsWith("/api/v1/me"))
      return json({ workspace_id: "w", user_id: "u", role: opts.role ?? "owner", brands: [{ id: BRAND, name: "Dev" }], mock_providers: true });
    if (url.endsWith("/api/v1/channels")) return json({ items: opts.channels ?? [] });
    if (url.endsWith(`/jobs/${JOB}/posts`)) return json({ items: opts.posts ?? [] });
    if (url.endsWith(`/api/v1/jobs/${JOB}`)) return json(job({ status: opts.status ?? "APPROVED" }));
    return json({ error: { code: "not_found", message: "nope" } }, 404);
  });
  return calls;
}

function renderJob() {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={[`/jobs/${JOB}`]}>
        <Routes>
          <Route path="/jobs/:id" element={<JobDetailPage />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

afterEach(() => vi.restoreAllMocks());

describe("Publish panel", () => {
  it("lets an owner connect a mock channel when there is none", async () => {
    const calls = mockApi({ channels: [] }, (url, method) =>
      url.endsWith("/api/v1/channels") && method === "POST" ? json(channel, 201) : undefined);
    renderJob();
    const panel = await screen.findByRole("region", { name: "Publish" });
    expect(panel).toHaveTextContent("Real YouTube and Instagram need your approval to connect");
    await userEvent.click(await within(panel).findByRole("button", { name: "Connect a mock YouTube channel" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/channels") && c.method === "POST")).toBe(true));
    expect(calls.find((c) => c.method === "POST")!.body).toEqual({ platform: "youtube", label: "Mock YouTube", mode: "mock" });
  });

  it("publishes now to the chosen channel", async () => {
    const calls = mockApi({ channels: [channel] }, (url, method) =>
      url.endsWith(`/jobs/${JOB}/posts`) && method === "POST" ? json(post(), 201) : undefined);
    renderJob();
    const panel = await screen.findByRole("region", { name: "Publish" });
    await userEvent.selectOptions(await within(panel).findByLabelText("Channel"), CH);
    await userEvent.click(within(panel).getByRole("button", { name: "Publish now" }));
    await waitFor(() => expect(calls.some((c) => c.method === "POST")).toBe(true));
    const body = calls.find((c) => c.method === "POST")!.body as { account_id: string; scheduled_at: string };
    expect(body.account_id).toBe(CH);
    expect(Math.abs(Date.parse(body.scheduled_at) - Date.now())).toBeLessThan(60_000);
  });

  it("schedules for a later time entered in IST", async () => {
    const calls = mockApi({ channels: [channel] }, (url, method) =>
      url.endsWith(`/jobs/${JOB}/posts`) && method === "POST" ? json(post(), 201) : undefined);
    renderJob();
    const panel = await screen.findByRole("region", { name: "Publish" });
    await userEvent.selectOptions(await within(panel).findByLabelText("Channel"), CH);
    await userEvent.type(within(panel).getByLabelText("Publish at (IST)"), "2026-12-01T11:00");
    await userEvent.click(within(panel).getByRole("button", { name: "Schedule" }));
    await waitFor(() => expect(calls.some((c) => c.method === "POST")).toBe(true));
    expect((calls.find((c) => c.method === "POST")!.body as { scheduled_at: string }).scheduled_at).toBe(
      "2026-12-01T05:30:00.000Z",
    );
  });

  it("shows each post's state honestly and lets a queued one be cancelled", async () => {
    const calls = mockApi(
      {
        status: "PUBLISH_UNKNOWN",
        channels: [channel],
        posts: [
          post({ id: "p1", status: "queued" }),
          post({ id: "p2", platform: "instagram", status: "unknown", attempts: 1 }),
          post({ id: "p3", platform: "linkedin", status: "published", attempts: 1, external_id: "mock-1",
            url: "mock://linkedin/mock-1", synthetic: true, published_at: NOW }),
        ],
      },
      (url, method) => (url.endsWith("/posts/p1/cancel") && method === "POST" ? json(post({ status: "cancelled" })) : undefined),
    );
    renderJob();
    const list = await screen.findByRole("list", { name: "Posts" });
    expect(within(list).getByRole("listitem", { name: /Instagram/ })).toHaveTextContent(
      "Checking with the platform before trying again",
    );
    const published = within(list).getByRole("listitem", { name: /LinkedIn/ });
    expect(published).toHaveTextContent("Published");
    expect(published).toHaveTextContent("mock://linkedin/mock-1");
    expect(published).toHaveTextContent("test post, not on LinkedIn");
    const queued = within(list).getByRole("listitem", { name: /YouTube/ });
    await userEvent.click(within(queued).getByRole("button", { name: "Cancel post" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/posts/p1/cancel"))).toBe(true));
  });

  it("is not offered before a person approves the video", async () => {
    mockApi({ status: "AWAITING_APPROVAL", channels: [channel] });
    renderJob();
    await screen.findByRole("button", { name: "Approve v1" });
    expect(screen.queryByRole("region", { name: "Publish" })).not.toBeInTheDocument();
  });
});

describe("Trial reels (R4)", () => {
  it("offers a trial reel only for Instagram and sends the flag", async () => {
    const ig = { ...channel, id: "ig1", platform: "instagram", label: "Mock Instagram" };
    const calls = mockApi({ channels: [channel, ig] }, (url, method) =>
      url.endsWith(`/jobs/${JOB}/posts`) && method === "POST" ? json(post({ platform: "instagram", trial: true }), 201) : undefined);
    renderJob();
    const panel = await screen.findByRole("region", { name: "Publish" });
    await userEvent.selectOptions(await within(panel).findByLabelText("Channel"), CH);
    expect(within(panel).queryByLabelText(/Trial reel/)).not.toBeInTheDocument();
    await userEvent.selectOptions(within(panel).getByLabelText("Channel"), "ig1");
    await userEvent.click(within(panel).getByLabelText(/Trial reel/));
    await userEvent.click(within(panel).getByRole("button", { name: "Publish now" }));
    await waitFor(() => expect(calls.some((c) => c.method === "POST")).toBe(true));
    expect(calls.find((c) => c.method === "POST")!.body).toMatchObject({ account_id: "ig1", trial: true });
  });
});
