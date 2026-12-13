import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";

const BRAND = "00000000-0000-4000-8000-000000000003";
const NOW = "2026-11-29T08:00:00Z";
const JOB = "11111111-1111-4111-8111-111111111111";

type Call = { url: string; method: string; body: unknown };
type Extra = (url: string, method: string) => Response | undefined;

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

const skill = (slug: string, name: string, pack: string, enabled = true) => ({
  slug, name, pack, capability: slug === "tony" ? "media" : "ai", about: `${name} does its job.`,
  agent_id: "a", agent_version: 1, enabled,
});
const SKILLS = [
  skill("ig-caption", "Caption", "instagram"),
  skill("ig-repurpose", "Repurpose", "instagram"),
  skill("ig-dm", "DM flow", "instagram", false),
  skill("yt-hook", "Opening hooks", "youtube"),
  skill("khusha", "Khusha, creative director", "editor"),
  skill("tony", "Tony, video editor", "editor"),
];

const run = (over: Record<string, unknown>) => ({
  id: crypto.randomUUID(), skill: "ig-caption", capability: "ai", status: "succeeded",
  input: { request: "Caption for the proposal reel" }, guard: null, output: null, error: null, attempts: 1,
  cost_minor: 0, created_at: NOW, started_at: NOW, finished_at: NOW, ...over,
});

const SCAN = {
  op: "scan", brain_connected: true,
  creators: [{
    name: "Being Happy", person: "K", memory: "## Standing rules\n- Never cut mid-word.",
    projects: [{
      name: "Nykaa Land", title: "Nykaa haul", brand: "", has_brief: true, raw_clips: 12, parts: ["part2"],
      in_review: ["haul_clean_part2-v4.mp4"], folders: ["Part 1 - PUBLISHED (v6)"],
      versions: [
        { version: "part2-v4", styles: ["clean"], videos: [], qc: "none", published: false },
        { version: "part2-v3", styles: ["clean", "motion"], qc: "failed", published: false,
          videos: [{ file: "haul_motion_part2-v3.mp4", passed: false, failed_checks: ["loudness"] }] },
        { version: "v6", styles: ["clean"], videos: [{ file: "haul_clean_v6.mp4", passed: true, failed_checks: [] }], qc: "passed", published: true },
      ],
      changes: [{ version: "part2-v3", date: "2026-10-24", change: "Tighter hook", reason: "Too slow", source: "creator" }],
    }],
  }],
};

function mockApi(runs: unknown[], extra?: Extra, role = "owner") {
  const calls: Call[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({ url, method, body: init?.body ? JSON.parse(String(init.body)) : undefined });
    const hit = extra?.(url, method);
    if (hit) return hit;
    if (url.endsWith("/api/v1/skills")) return json({ items: SKILLS });
    if (url.includes("/api/v1/skill-runs") && method === "GET") {
      const only = new URL(url, "http://x").searchParams.get("skill");
      return json({ items: (runs as { skill: string }[]).filter((r) => !only || r.skill === only) });
    }
    if (url.endsWith("/api/v1/skill-runs") && method === "POST") return json(run({ status: "queued" }), 202);
    if (url.includes("/api/v1/jobs?"))
      return json({ items: [{ id: JOB, topic: "Automate competitor research", status: "AWAITING_APPROVAL", version: 1, target_seconds: 45, platforms: ["youtube"], created_at: NOW, updated_at: NOW }], total: 1, limit: 20, offset: 0 });
    if (url.endsWith("/api/v1/creators")) return json({ items: [{ id: BRAND, name: "Dev brand", status: "active", in_production: 0, awaiting_approval: 0, published: 0, monthly_budget_minor: null, committed_minor: 0 }] });
    if (url.endsWith("/api/v1/me"))
      return json({ workspace_id: "w", user_id: "u", role, brands: [{ id: BRAND, name: "Dev brand" }], mock_providers: true, local_editor: true });
    if (url.endsWith("/api/v1/usage"))
      return json({ month_start_utc: NOW, monthly_cap_minor: 500000, committed_minor: 0, reserved_minor: 0, actual_minor: 0, currency: "INR" });
    if (url.endsWith("/api/v1/controls"))
      return json({ autonomy_level: 2, workspace_stop: false, workspace_stop_reason: null, global_stop: false, global_stop_reason: null, policy_version: "p" });
    if (url.endsWith("/api/v1/approvals")) return json({ items: [{ id: JOB, topic: "Automate competitor research" }] });
    if (url.endsWith("/api/v1/approval-requests")) return json({ items: [] });
    return json({ error: { code: "not_found", message: "nope" } }, 404);
  });
  return calls;
}

const posted = (calls: Call[]) => calls.filter((c) => c.url.endsWith("/api/v1/skill-runs") && c.method === "POST").map((c) => c.body);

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

describe("Skill agents", () => {
  it("lists the Instagram and YouTube agents by pack and opens one", async () => {
    mockApi([]);
    renderApp("/skills");
    const list = await screen.findByRole("list", { name: "Skill agents" });
    expect(within(list).queryByText(/Tony/)).not.toBeInTheDocument(); // the editor crew lives on its own page
    const packs = screen.getByRole("group", { name: "Filter by pack" });
    await userEvent.click(within(packs).getByRole("button", { name: /YouTube/ }));
    expect(within(list).queryAllByText("Instagram")).toHaveLength(0);
    await userEvent.click(within(packs).getByRole("button", { name: /All/ }));
    await userEvent.type(screen.getByLabelText("Search agents"), "hooks");
    await userEvent.click(within(list).getByRole("link", { name: /Opening hooks/ }));
    expect(await screen.findByRole("heading", { level: 2, name: "Opening hooks" })).toBeInTheDocument();
  });

  it("runs an agent with the request, brand and source", async () => {
    const calls = mockApi([]);
    renderApp("/skills/ig-caption");
    await userEvent.type(await screen.findByLabelText("What do you need?"), "Caption for the proposal reel");
    await userEvent.type(screen.getByLabelText(/Text to work from/), "Hook: stop writing proposals from scratch");
    await userEvent.click(screen.getByRole("button", { name: "Run agent" }));
    await waitFor(() => expect(posted(calls)).toHaveLength(1));
    expect(posted(calls)[0]).toEqual({
      skill: "ig-caption", brand_id: BRAND, request: "Caption for the proposal reel",
      source: "Hook: stop writing proposals from scratch",
    });
  });

  it("shows a finished run with its copyable text and says when it is mock output", async () => {
    mockApi([run({
      output: {
        title: "[MOCK] ig-caption: Caption", summary: "Mock output for the ig-caption agent.", mock: true,
        sections: [{ heading: "What was asked", body: "Caption for the proposal reel" }],
        deliverables: [{ label: "Caption", text: "Stop writing proposals from scratch." }],
        next_steps: ["Connect an AI provider."], humanizer: { invisible: 0, typographic: 2, lexical: 1, structures: 0 },
      },
    })]);
    renderApp("/skills/ig-caption");
    const result = await screen.findByRole("article", { name: /Caption for the proposal reel/ });
    expect(within(result).getByText("Stop writing proposals from scratch.")).toBeInTheDocument();
    expect(within(result).getByRole("button", { name: "Copy Caption" })).toBeInTheDocument();
    expect(within(result).getByText(/No AI provider is connected/)).toBeInTheDocument();
    expect(within(result).getByText(/Humanizer made 3 fixes/)).toBeInTheDocument();
  });

  it("repurposes from a video by sending its job", async () => {
    const calls = mockApi([]);
    renderApp("/skills/ig-repurpose");
    await userEvent.type(await screen.findByLabelText("What do you need?"), "Make a carousel");
    await userEvent.selectOptions(await screen.findByLabelText("Start from a video"), JOB);
    await userEvent.click(screen.getByRole("button", { name: "Run agent" }));
    await waitFor(() => expect(posted(calls)).toHaveLength(1));
    expect(posted(calls)[0]).toEqual({ skill: "ig-repurpose", brand_id: BRAND, request: "Make a carousel", job_id: JOB });
  });

  it("does not run an agent that is turned off, and shows why a run failed", async () => {
    mockApi([run({ skill: "ig-dm", status: "failed", error: { code: "invalid_llm_output", message: "The output did not match the schema" } })]);
    renderApp("/skills/ig-dm");
    expect(await screen.findByText(/This agent is turned off/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Run agent" })).toBeDisabled();
    expect(await screen.findByText(/The output did not match the schema/)).toBeInTheDocument();
  });
});

describe("Creator editor", () => {
  const scanRun = run({ skill: "tony", capability: "media", input: { request: "Scan", params: { op: "scan" } }, output: SCAN });

  it("asks for a first scan when nothing has been scanned", async () => {
    const calls = mockApi([]);
    renderApp("/editor/local");
    await userEvent.click(await screen.findByRole("button", { name: "Scan the editor folder" }));
    await waitFor(() => expect(posted(calls)).toHaveLength(1));
    expect(posted(calls)[0]).toEqual({ skill: "tony", request: "Scan the editor folder", params: { op: "scan" } });
  });

  it("shows no controls to a workspace that does not own the folder", async () => {
    const calls = mockApi([], (url) =>
      url.endsWith("/api/v1/me") ? json({ workspace_id: "w2", user_id: "u", role: "owner", brands: [], mock_providers: true, local_editor: false }) : undefined);
    renderApp("/editor/local");
    expect(await screen.findByRole("link", { name: "Open Creator Studios" })).toHaveAttribute("href", "/editor");
    expect(screen.queryByRole("button", { name: "Scan the editor folder" })).not.toBeInTheDocument();
    expect(posted(calls)).toHaveLength(0);
  });

  it("shows creators, projects, versions with their QC state, and the creator's memory", async () => {
    mockApi([scanRun]);
    renderApp("/editor/local");
    expect(await screen.findByRole("heading", { level: 2, name: "Being Happy" })).toBeInTheDocument();
    const project = screen.getByRole("article", { name: "Nykaa haul" });
    expect(within(project).getByText(/12 raw clips/)).toBeInTheDocument();
    const v3 = within(project).getByRole("row", { name: /part2-v3/ });
    expect(v3).toHaveTextContent("QC failed");
    expect(v3).toHaveTextContent("loudness");
    expect(within(project).getByRole("row", { name: /^v6/ })).toHaveTextContent("Published");
    expect(within(project).getByRole("row", { name: /part2-v4/ })).toHaveTextContent("No QC yet");
    expect(screen.getByText(/Never cut mid-word/)).toBeInTheDocument();
  });

  it("renders a new version with the change and who asked, and shows an Editor Guard pause", async () => {
    const calls = mockApi([scanRun], (url, method) =>
      url.endsWith("/api/v1/skill-runs") && method === "POST"
        ? json({ error: { code: "guard_paused", message: "Editor Guard paused this: no feedback source" } }, 409)
        : undefined);
    renderApp("/editor/local");
    const project = await screen.findByRole("article", { name: "Nykaa haul" });
    await userEvent.type(within(project).getByLabelText("Version name"), "part2-v5");
    await userEvent.clear(within(project).getByLabelText("Part"));
    await userEvent.type(within(project).getByLabelText("Part"), "2");
    await userEvent.type(within(project).getByLabelText(/Want changes/), "Shorter hook, creator asked");
    await userEvent.selectOptions(within(project).getByLabelText("Who asked"), "creator");
    await userEvent.click(within(project).getByRole("button", { name: "Render new version" }));
    await waitFor(() => expect(posted(calls)).toHaveLength(1));
    expect(posted(calls)[0]).toEqual({
      skill: "tony", request: "Render part2-v5 of Nykaa Land",
      params: { op: "render", creator: "Being Happy", project: "Nykaa Land", part: 2, version: "part2-v5",
                note: "Shorter hook, creator asked", feedback_source: "creator" },
    });
    expect(await within(project).findByRole("alert")).toHaveTextContent("Editor Guard paused this");
  });

  it("lets an owner run QC and promote a version; other roles cannot promote", async () => {
    const calls = mockApi([scanRun]);
    const view = renderApp("/editor/local");
    const row = await screen.findByRole("row", { name: /part2-v4/ });
    await userEvent.click(within(row).getByRole("button", { name: "Run QC on part2-v4" }));
    await userEvent.click(within(row).getByRole("button", { name: "Promote part2-v4" }));
    await userEvent.click(within(row).getByRole("button", { name: "Promote part2-v4 and lock it as published" }));
    await userEvent.click(within(row).getByRole("button", { name: "Audit cuts of part2-v4" }));
    await waitFor(() => expect(posted(calls)).toHaveLength(4));
    const target = { creator: "Being Happy", project: "Nykaa Land", version: "part2-v4" };
    expect(posted(calls).map((b) => (b as { params: unknown }).params)).toEqual([
      { op: "qc", ...target }, { op: "promote", ...target }, { op: "promote", ...target, published: true },
      { op: "audit", ...target },
    ]);
    // A published version is locked: nothing to run on it.
    expect(within(screen.getByRole("row", { name: /^v6/ })).queryByRole("button")).not.toBeInTheDocument();

    view.unmount();
    vi.restoreAllMocks();
    mockApi([scanRun], undefined, "editor");
    renderApp("/editor/local");
    const again = await screen.findByRole("row", { name: /part2-v4/ });
    expect(within(again).getByRole("button", { name: "Run QC on part2-v4" })).toBeInTheDocument();
    expect(within(again).queryByRole("button", { name: /Promote/ })).not.toBeInTheDocument();
  });

  it("loads a draft that is in review and can show the areas Instagram covers", async () => {
    URL.createObjectURL = () => "blob:draft";
    URL.revokeObjectURL = () => undefined;
    const calls = mockApi([scanRun], (url) =>
      url.includes("/api/v1/editor/preview") ? new Response("x", { headers: { "content-type": "video/mp4" } }) : undefined);
    renderApp("/editor/local");
    const project = await screen.findByRole("article", { name: "Nykaa haul" });
    await userEvent.click(within(project).getByRole("button", { name: "Load haul_clean_part2-v4.mp4" }));
    expect(await within(project).findByLabelText("Draft haul_clean_part2-v4.mp4")).toHaveAttribute("src", "blob:draft");
    expect(calls.some((c) => c.url.endsWith("/api/v1/editor/preview?creator=Being+Happy&project=Nykaa+Land&file=haul_clean_part2-v4.mp4"))).toBe(true);
    await userEvent.click(within(project).getByLabelText("Show where Instagram covers a reel"));
    expect(within(project).getByLabelText("Show where Instagram covers a reel")).toBeChecked();
  });

  it("asks Khusha for direction with the creator's memory", async () => {
    const calls = mockApi([scanRun]);
    renderApp("/editor/local");
    const khusha = await screen.findByRole("region", { name: "Ask Khusha" });
    await userEvent.type(within(khusha).getByLabelText("What do you need?"), "Brief for the Dhanteras reel");
    await userEvent.click(within(khusha).getByRole("button", { name: "Ask Khusha" }));
    await waitFor(() => expect(posted(calls)).toHaveLength(1));
    expect(posted(calls)[0]).toEqual({ skill: "khusha", creator: "Being Happy", request: "Brief for the Dhanteras reel" });
  });
});

describe("Home", () => {
  it("shows what needs you and links to every part of the dashboard", async () => {
    mockApi([run({ output: { title: "Caption draft", summary: "s" } })]);
    renderApp("/");
    expect(await screen.findByRole("heading", { level: 1, name: "Platform Overview" })).toBeInTheDocument();
    expect(await screen.findByRole("link", { name: "Review 1 video" })).toHaveAttribute("href", "/approvals");
    const map = screen.getByRole("navigation", { name: "Main" });
    await userEvent.click(within(map).getByRole("button", { name: "More" }));
    for (const name of ["New video", "AI Agents", "Creator Studios", "Calendar & Schedule", "Analytics", "Agent library", "Usage & Budget"])
      expect(within(map).getByRole("link", { name })).toBeInTheDocument();
    const needs = screen.getByRole("region", { name: "Needs you" });
    expect(within(needs).getByRole("link", { name: /Automate competitor research/ })).toHaveAttribute("href", `/jobs/${JOB}`);
  });
});
