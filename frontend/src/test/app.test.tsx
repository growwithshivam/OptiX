import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { JobDetailPage } from "../pages/JobDetail";
import { NewJobPage } from "../pages/NewJob";

const BRAND = "00000000-0000-4000-8000-000000000003";
const JOB = "11111111-1111-4111-8111-111111111111";

type Handler = (url: string, init?: RequestInit) => Response | undefined;

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function mockFetch(h: Handler) {
  const calls: { url: string; init?: RequestInit }[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    calls.push({ url, init });
    if (url.endsWith("/events")) return new Response("", { status: 503 });
    if (url.endsWith("/api/v1/usage"))
      return json({ month_start_utc: "2026-11-01T00:00:00Z", monthly_cap_minor: 500000, committed_minor: 125000,
        reserved_minor: 0, actual_minor: 0, currency: "INR" });
    if (url.endsWith("/api/v1/creators")) return json({ items: [{ id: BRAND, name: "Dev brand", status: "active", in_production: 0, awaiting_approval: 0, published: 0, monthly_budget_minor: null, committed_minor: 0 }] });
    if (url.endsWith("/api/v1/me"))
      return json({ workspace_id: "w", user_id: "u", role: "owner", brands: [{ id: BRAND, name: "Dev brand" }], mock_providers: true });
    return h(url, init) ?? json({ error: { code: "not_found", message: "nope" } }, 404);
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

function renderAt(path: string) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route path="/jobs/new" element={<NewJobPage />} />
          <Route path="/jobs/:id" element={<JobDetailPage />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const detail = (over: Record<string, unknown> = {}) => ({
  id: JOB, brand_id: BRAND, topic: "Automate competitor research", format: "short", language: "en",
  target_seconds: 45, platforms: ["youtube"], status: "AWAITING_APPROVAL", version: 1,
  artifact_hash: "abc123", budget_minor: 50000, currency: "INR", error: null,
  created_at: "2026-11-26T08:00:00Z", updated_at: "2026-11-26T08:01:00Z",
  stages: ["research", "script", "storyboard", "assets", "render", "qc"],
  tasks: [], assets: [], costs: { reserved_minor: 0, actual_minor: 0, currency: "INR" }, ...over,
});

describe("NewJobPage", () => {
  it("submits a valid job and navigates to its detail page", async () => {
    const calls = mockFetch((url, init) => {
      if (url === "/api/v1/jobs" && init?.method === "POST")
        return json({ job_id: JOB, status: "RESEARCH", job: detail({ status: "RESEARCH" }) }, 202);
      if (url === `/api/v1/jobs/${JOB}`) return json(detail({ status: "RESEARCH" }));
    });
    renderAt("/jobs/new");
    const submit = await screen.findByRole("button", { name: "Create video" });
    expect(submit).toBeDisabled();
    await screen.findByRole("option", { name: "Dev brand" });
    await userEvent.type(screen.getByLabelText("Topic"), "Automate competitor research");
    await userEvent.click(screen.getByRole("button", { name: "Create video" }));
    await screen.findByRole("heading", { name: "Automate competitor research" });
    const post = calls.find((c) => c.init?.method === "POST")!;
    expect(JSON.parse(String(post.init!.body))).toEqual({
      brand_id: BRAND, topic: "Automate competitor research", format: "short", language: "en",
      target_seconds: 45, platforms: ["youtube"],
    });
  });

  it("starts with the topic the link carries", async () => {
    mockFetch(() => undefined);
    renderAt("/jobs/new?topic=Dry%20skin%20by%204%20pm");
    expect(await screen.findByLabelText("Topic")).toHaveValue("Dry skin by 4 pm");
  });

  it("explains a bad field beside it and sends nothing", async () => {
    const calls = mockFetch(() => undefined);
    renderAt("/jobs/new");
    await screen.findByRole("option", { name: "Dev brand" });
    await userEvent.type(screen.getByLabelText("Topic"), "ab");
    expect(await screen.findByText("A topic needs at least 3 characters.")).toBeInTheDocument();
    expect(screen.getByLabelText("Topic")).toHaveAttribute("aria-invalid", "true");
    await userEvent.type(screen.getByLabelText("Topic"), "c is long enough");
    await userEvent.clear(screen.getByLabelText("Target seconds"));
    await userEvent.type(screen.getByLabelText("Target seconds"), "500");
    expect(await screen.findByText("Between 15 and 180 seconds.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Create video" })).toBeDisabled();
    expect(calls.some((c) => c.init?.method === "POST")).toBe(false);
  });

  it("shows the server error when the budget cap is hit", async () => {
    mockFetch((url, init) => {
      if (url === "/api/v1/jobs" && init?.method === "POST")
        return json({ error: { code: "budget_exceeded", message: "monthly cap would be exceeded" } }, 402);
    });
    renderAt("/jobs/new");
    await screen.findByRole("option", { name: "Dev brand" });
    await userEvent.type(screen.getByLabelText("Topic"), "Some topic");
    await userEvent.click(screen.getByRole("button", { name: "Create video" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("monthly cap would be exceeded");
  });
});

describe("JobDetailPage", () => {
  it("approves the exact version and artifact hash shown", async () => {
    let approved = false;
    const calls = mockFetch((url, init) => {
      if (url === `/api/v1/jobs/${JOB}/approve`) {
        approved = true;
        return json(detail({ status: "APPROVED" }));
      }
      if (url === `/api/v1/jobs/${JOB}`) return json(detail(approved ? { status: "APPROVED" } : {}));
      void init;
    });
    renderAt(`/jobs/${JOB}`);
    await userEvent.click(await screen.findByRole("button", { name: "Approve v1" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Approve v1" })).not.toBeInTheDocument());
    const post = calls.find((c) => c.url.endsWith("/approve"))!;
    expect(JSON.parse(String(post.init!.body))).toEqual({ version: 1, artifact_hash: "abc123" });
    expect(screen.getAllByText("Approved").length).toBeGreaterThan(0);
  });

  it("asks before cancelling a video", async () => {
    const calls = mockFetch((url, init) => {
      if (url === `/api/v1/jobs/${JOB}/cancel` && init?.method === "POST") return json(detail({ status: "CANCELLED" }));
      if (url === `/api/v1/jobs/${JOB}`) return json(detail({ status: "SCRIPT" }));
    });
    renderAt(`/jobs/${JOB}`);
    await userEvent.click(await screen.findByRole("button", { name: "Cancel job" }));
    const ask = await screen.findByRole("alertdialog", { name: "Cancel this video?" });
    expect(calls.some((c) => c.url.endsWith("/cancel"))).toBe(false);
    await userEvent.click(within(ask).getByRole("button", { name: "Cancel the video" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/cancel"))).toBe(true));
  });

  it("shows review comments with their version and posts a new one", async () => {
    const said = [{ id: "c1", job_version: 1, author: "Asha", body: "The hook is too slow.", created_at: "2026-11-29T08:00:00Z" }];
    const calls = mockFetch((url, init) => {
      if (url === `/api/v1/jobs/${JOB}/comments` && init?.method === "POST") {
        said.push({ id: "c2", job_version: 1, author: "Dev", body: "Fixed in the next cut", created_at: "2026-11-29T09:00:00Z" });
        return json(said[1], 201);
      }
      if (url === `/api/v1/jobs/${JOB}/comments`) return json({ items: said });
      if (url === `/api/v1/jobs/${JOB}`) return json(detail());
    });
    renderAt(`/jobs/${JOB}`);
    const panel = await screen.findByRole("region", { name: "Comments" });
    expect(await within(panel).findByText("The hook is too slow.")).toBeInTheDocument();
    expect(within(panel).getByText(/Asha, on version 1/)).toBeInTheDocument();
    await userEvent.type(within(panel).getByLabelText("Add a comment"), "Fixed in the next cut");
    await userEvent.click(within(panel).getByRole("button", { name: "Comment" }));
    expect(await within(panel).findByText("Fixed in the next cut")).toBeInTheDocument();
    const post = calls.find((c) => c.url.endsWith("/comments") && c.init?.method === "POST")!;
    expect(JSON.parse(String(post.init!.body))).toEqual({ body: "Fixed in the next cut" });
    expect(within(panel).getByLabelText("Add a comment")).toHaveValue("");
  });

  it("lists scene assets with measured durations and synthetic labels", async () => {
    mockFetch((url) => {
      if (url === `/api/v1/jobs/${JOB}`)
        return json(detail({ assets: [{ id: "a1", job_version: 1, scene_id: "s1", kind: "audio",
          object_key: `jobs/${JOB}/assets/s1/voice.wav`, checksum: "sha256:" + "a".repeat(64), mime: "audio/wav",
          bytes: 20480, duration_seconds: 3.456, width: null, height: null,
          provenance: { provider: "local-espeak", synthetic: true }, created_at: "2026-11-26T08:00:00Z" }] }));
    });
    renderAt(`/jobs/${JOB}`);
    expect(await screen.findByText("Scene assets (1)")).toBeInTheDocument();
    expect(screen.getByText("3.46s")).toBeInTheDocument();
    expect(screen.getByText("local-espeak (practice)")).toBeInTheDocument();
  });

  it("plays the rendered video through a signed preview URL", async () => {
    const video = { id: "v1", job_version: 1, scene_id: null, kind: "video", object_key: `jobs/${JOB}/render/video.mp4`,
      checksum: "sha256:" + "b".repeat(64), mime: "video/mp4", bytes: 900000, duration_seconds: 34.2, width: 1080,
      height: 1920, provenance: { provider: "ffmpeg-template", synthetic_inputs: true }, created_at: "2026-11-26T08:00:00Z" };
    mockFetch((url) => {
      if (url === `/api/v1/jobs/${JOB}`) return json(detail({ assets: [video] }));
      if (url === `/api/v1/jobs/${JOB}/assets/v1/url`)
        return json({ asset_id: "v1", kind: "video", mime: "video/mp4", url: "http://s3.test/signed.mp4?sig=1",
          expires_at: "2026-11-26T08:05:00Z" });
    });
    renderAt(`/jobs/${JOB}`);
    const player = await screen.findByLabelText("Rendered video preview");
    expect(player).toHaveAttribute("src", "http://s3.test/signed.mp4?sig=1");
    expect(screen.getByText("practice voice and pictures")).toBeInTheDocument();
  });

  it("offers retry for failed jobs and explains which stage failed", async () => {
    mockFetch((url) => {
      if (url === `/api/v1/jobs/${JOB}`) return json(detail({ status: "FAILED", artifact_hash: null, error: { stage: "script" } }));
    });
    renderAt(`/jobs/${JOB}`);
    expect(await screen.findByRole("button", { name: "Retry failed stage" })).toBeInTheDocument();
    expect(screen.getByText("Script", { selector: "strong" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Approve/ })).not.toBeInTheDocument();
  });

  it("says why a video failed and what to do, and hides a retry that cannot work", async () => {
    let error: unknown = { stage: "research", detail: { code: "budget_exhausted", message: "vidIQ keyword: no credits" } };
    mockFetch((url) => {
      if (url === `/api/v1/jobs/${JOB}`) return json(detail({ status: "FAILED", artifact_hash: null, error: error as never }));
    });
    const page = renderAt(`/jobs/${JOB}`);
    expect(await screen.findByText(/research service has no credits left/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Open Integrations" })).toHaveAttribute("href", "/integrations");
    expect(screen.getByRole("button", { name: "Retry failed stage" })).toBeInTheDocument();
    page.unmount();

    error = { code: "budget_exhausted", stage: "script" };
    renderAt(`/jobs/${JOB}`);
    expect(await screen.findByText(/spent its whole budget/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry failed stage" })).not.toBeInTheDocument();
  });

  it("shows a load error", async () => {
    mockFetch(() => undefined);
    renderAt(`/jobs/${JOB}`);
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load job");
  });
});

const pending = (over: Record<string, unknown> = {}) => ({ ...detail(), stages: undefined, tasks: undefined,
  assets: undefined, costs: undefined, ...over });

describe("App shell", () => {
  it("navigates by section and shows how many videos wait for review", async () => {
    mockFetch((url) => {
      if (url === "/api/v1/approvals") return json({ items: [pending(), pending({ id: "j2", topic: "Second" })] });
      if (url.startsWith("/api/v1/jobs?")) return json({ items: [], total: 0, limit: 20, offset: 0 });
    });
    renderApp("/jobs");
    const nav = await screen.findByRole("navigation", { name: "Main" });
    expect(nav).toHaveTextContent("Content Pipeline");
    await userEvent.click(within(nav).getByRole("button", { name: "More" }));
    expect(await within(nav).findByRole("link", { name: "Approvals, 2 waiting" })).toBeInTheDocument();
    // Phones get the count on the bottom bar too.
    expect(within(screen.getByRole("navigation", { name: "Quick" })).getByRole("link", { name: "Approvals, 2 waiting" })).toHaveAttribute("href", "/approvals");
    expect(screen.getByRole("link", { name: "Settings" })).toBeInTheDocument();
    expect(screen.getByRole("meter", { name: "Budget used this month" })).toHaveAttribute("aria-valuenow", "25");
  });

  it("has no API token box on the settings page", async () => {
    mockFetch(() => undefined);
    renderApp("/settings");
    expect(await screen.findByRole("heading", { name: "Workspace & Access" })).toBeInTheDocument();
    expect(screen.queryByLabelText("API token")).not.toBeInTheDocument();
  });
});

describe("ApprovalsPage", () => {
  it("lists videos waiting for review with a link to each", async () => {
    mockFetch((url) => {
      if (url === "/api/v1/approvals") return json({ items: [pending()] });
    });
    renderApp("/approvals");
    expect(await screen.findByRole("heading", { name: "Approvals" })).toBeInTheDocument();
    expect(await screen.findByRole("link", { name: "Review Automate competitor research" })).toHaveAttribute(
      "href", `/jobs/${JOB}`);
  });

  it("says so when nothing is waiting", async () => {
    mockFetch((url) => {
      if (url === "/api/v1/approvals") return json({ items: [] });
    });
    renderApp("/approvals");
    expect(await screen.findByText("Nothing is waiting for review.")).toBeInTheDocument();
  });
});

describe("JobDetailPage decisions", () => {
  it("shows each pipeline stage with its state", async () => {
    mockFetch((url) => {
      if (url === `/api/v1/jobs/${JOB}`)
        return json(detail({ status: "STORYBOARD", artifact_hash: null, tasks: [
          { id: "t1", stage: "research", capability: "ai", status: "succeeded", attempt: 1, max_attempts: 3,
            run_after: "2026-11-26T08:00:00Z", output: {}, error: null, created_at: "2026-11-26T08:00:00Z",
            updated_at: "2026-11-26T08:00:00Z", completed_at: "2026-11-26T08:00:00Z" },
          { id: "t2", stage: "storyboard", capability: "ai", status: "running", attempt: 1, max_attempts: 3,
            run_after: "2026-11-26T08:00:00Z", output: null, error: null, created_at: "2026-11-26T08:00:00Z",
            updated_at: "2026-11-26T08:00:00Z", completed_at: null },
        ] }));
    });
    renderAt(`/jobs/${JOB}`);
    const strip = await screen.findByRole("list", { name: "Pipeline stages" });
    expect(strip).toHaveTextContent("Research");
    expect(screen.getByRole("listitem", { name: "Research: done" })).toBeInTheDocument();
    expect(screen.getByRole("listitem", { name: "Storyboard: in progress" })).toBeInTheDocument();
    expect(screen.getByRole("listitem", { name: "Render: not started" })).toBeInTheDocument();
  });

  it("sends a video back with a reason, bound to the version and hash shown", async () => {
    let rejected = false;
    const calls = mockFetch((url) => {
      if (url === `/api/v1/jobs/${JOB}/reject`) {
        rejected = true;
        return json(detail({ status: "REVISION_REQUIRED" }));
      }
      if (url === `/api/v1/jobs/${JOB}`) return json(detail(rejected ? { status: "REVISION_REQUIRED" } : {}));
    });
    renderAt(`/jobs/${JOB}`);
    await userEvent.click(await screen.findByRole("button", { name: "Request changes" }));
    const send = screen.getByRole("button", { name: "Send back for changes" });
    expect(send).toBeDisabled();
    await userEvent.type(screen.getByLabelText("What should change?"), "Hook is too slow");
    await userEvent.click(send);
    await screen.findByRole("button", { name: /Re-run from/ });
    const post = calls.find((c) => c.url.endsWith("/reject"))!;
    expect(JSON.parse(String(post.init!.body))).toEqual({ version: 1, artifact_hash: "abc123", reason: "Hook is too slow" });
  });

  it("re-runs a job from the chosen stage when changes were requested", async () => {
    const calls = mockFetch((url) => {
      if (url === `/api/v1/jobs/${JOB}/revise`) return json(detail({ status: "SCRIPT", version: 2, artifact_hash: null }));
      if (url === `/api/v1/jobs/${JOB}`) return json(detail({ status: "REVISION_REQUIRED" }));
    });
    renderAt(`/jobs/${JOB}`);
    await userEvent.selectOptions(await screen.findByLabelText("Start again from"), "script");
    await userEvent.click(screen.getByRole("button", { name: "Re-run from Script" }));
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/revise"))).toBe(true));
    const post = calls.find((c) => c.url.endsWith("/revise"))!;
    expect(JSON.parse(String(post.init!.body))).toEqual({ from_stage: "script" });
  });
});

describe("JobDetailPage research sources", () => {
  it("lists where the research came from, with the vidIQ numbers and the platform", async () => {
    mockFetch((url) => {
      if (url === `/api/v1/jobs/${JOB}`)
        return json(detail({ tasks: [
          { id: "t1", stage: "research", capability: "ai", status: "succeeded", attempt: 1, max_attempts: 3,
            run_after: "2026-11-26T08:00:00Z", error: null, created_at: "2026-11-26T08:00:00Z",
            updated_at: "2026-11-26T08:00:00Z", completed_at: "2026-11-26T08:00:00Z",
            output: { sources: [{ source_id: "src-1", url: "https://www.youtube.com/watch?v=abc123",
              title: "I automated my reports", license: "vidiq:instagram", synthetic: false,
              retrieved_at: "2026-11-26T08:00:00Z", excerpt: "It took a weekend. views: 1200000." }] } },
        ] }));
    });
    renderAt(`/jobs/${JOB}`);
    const section = await screen.findByRole("region", { name: "Research sources" });
    expect(within(section).getByRole("link", { name: "I automated my reports" })).toHaveAttribute(
      "href", "https://www.youtube.com/watch?v=abc123");
    expect(section).toHaveTextContent("views: 1200000.");
    expect(section).toHaveTextContent("vidIQ, Instagram Reels");
  });
});
