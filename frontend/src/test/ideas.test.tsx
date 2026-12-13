import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Idea } from "../api/radar";
import { editorBrief, ideaRows, patterns, spoken } from "../ideas/variables";
import { IdeasPage } from "../pages/Ideas";
import { RadarPage } from "../pages/Radar";
import { SwipePage } from "../pages/Swipe";
import { useUi } from "../stores/ui";

const BRAND = "00000000-0000-4000-8000-000000000003";
const ID = "44444444-4444-4444-8444-444444444444";
const ITEM = "55555555-5555-4555-8555-555555555555";
const REF = "22222222-2222-4222-8222-222222222222";
const ME = { workspace_id: "w", user_id: "u1", role: "owner", brands: [{ id: BRAND, name: "Demo creator" }], mock_providers: true };
const idea: Idea = {
  id: ID, brand_id: BRAND, topic_id: null, title: "First hire lessons", platform: "youtube", angle: "Hire slowly", hooks: ["Hook A", "Hook B"],
  outline: ["Problem"], script: "Keep me. Change me.", status: "scripted", evidence: [], originality: null, job_id: null, version: 3, synthetic: true,
  created_at: "2026-12-09T00:00:00Z", updated_at: "2026-12-09T00:00:00Z", content_item_id: ITEM, source_url: "https://youtu.be/x",
  variables: { topic: { mode: "keep", value: "Hiring" }, visual_format: { mode: "keep", value: "Talking head" } },
  research: {}, hook_template: null, style_ref_id: null, pitch: null, pitch_note: "",
};
const ref = { id: REF, title: "Calm teacher", source_url: null, transcript: "Sit down. Breathe. Here is the plan. And more.", caption: null, tags: ["calm"], hook_template: "The [noun] nobody tells you", created_at: "2026-12-09T00:00:00Z" };

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

function mockFetch(h: (url: string, init?: RequestInit) => Response | undefined) {
  const calls: { url: string; method: string; body: unknown }[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    calls.push({ url, method: init?.method ?? "GET", body: init?.body ? JSON.parse(String(init.body)) : undefined });
    if (url.endsWith("/api/v1/me")) return json(ME);
    return h(url, init) ?? json({ error: { code: "not_found", message: "nope" } }, 404);
  });
  return calls;
}

function renderAt(path: string) {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route path="/ideas" element={<IdeasPage />} />
          <Route path="/ideas/pitch" element={<IdeasPage />} />
          <Route path="/ideas/patterns" element={<IdeasPage />} />
          <Route path="/ideas/:id" element={<IdeasPage />} />
          <Route path="/radar/outliers" element={<RadarPage />} />
          <Route path="/radar/content/:id" element={<RadarPage />} />
          <Route path="/swipe" element={<SwipePage />} />
          <Route path="/swipe/:id" element={<SwipePage />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return userEvent.setup();
}

beforeEach(() => useUi.setState({ feeds: {} }));
afterEach(() => vi.restoreAllMocks());

describe("Outlier feed", () => {
  it("filters on the server, and a saved recipe comes back in one click", async () => {
    const calls = mockFetch((url) => {
      if (url.includes("/outliers")) return json({ items: [] });
      if (url.includes("/external-creators")) return json({ items: [{ id: "x", display_name: "Chan", lists: ["Competitors"] }] });
    });
    const user = renderAt("/radar/outliers");
    await screen.findByRole("option", { name: "Competitors" });
    await user.selectOptions(screen.getByLabelText("Creators"), "Competitors");
    await user.selectOptions(screen.getByLabelText(/published in the last/i), "30");
    await user.selectOptions(screen.getByLabelText("Engagement"), "0.005");
    const feed = () => new URL(calls.filter((c) => c.url.includes("/outliers")).at(-1)!.url, "http://x").searchParams;
    const recipe = { window_days: "30", list: "Competitors", min_engagement: "0.005" };
    await waitFor(() => expect(Object.fromEntries(feed())).toEqual(recipe));
    await user.type(screen.getByLabelText(/name for these filters/i), "Weekly review");
    await user.click(screen.getByRole("button", { name: /save filters/i }));
    await user.selectOptions(screen.getByLabelText("Engagement"), "");
    await waitFor(() => expect(feed().has("min_engagement")).toBe(false));
    await user.click(screen.getByRole("button", { name: "Weekly review" }));
    expect(screen.getByLabelText("Engagement")).toHaveValue("0.005");
    expect(screen.getByRole("button", { name: "Weekly review" })).toHaveAttribute("aria-pressed", "true");
    expect(useUi.getState().feeds.u1).toHaveLength(1);
  });
});

describe("Video breakdown", () => {
  it("offers the AI reading as unconfirmed, saves what the person wrote, and starts an idea", async () => {
    const detail = {
      id: ITEM, platform: "instagram", title: "My budget video", url: "https://youtu.be/x", published_at: null, synthetic: true, score: null,
      scoring_version: "opp-v1", topics: [{ id: "c", name: "Budgeting", confidence: 1 }], metrics: [], breakdown: null,
      analysis: { prompt_version: 1, synthetic: true, result: { format: "talking_head", hook: "Opens on the bill", structure: ["Hook", "Steps"], why_it_may_work: [] } },
    };
    const calls = mockFetch((url, init) => {
      if (url.endsWith("/breakdown")) return json(JSON.parse(String(init!.body)));
      if (url.endsWith(`/content/${ITEM}`)) return json(detail);
      if (url.endsWith("/api/v1/ideas") && init?.method === "POST") return json(idea, 201);
      if (url.endsWith(`/ideas/${ID}`)) return json(idea);
    });
    const user = renderAt(`/radar/content/${ITEM}`);
    expect(await screen.findByText(/filled in by AI and not confirmed/i)).toBeInTheDocument();
    expect(screen.getByLabelText("Topic")).toHaveValue("Budgeting");
    expect(screen.getByLabelText("Story format")).toHaveValue("Hook → Steps");
    await user.type(screen.getByLabelText("Audio"), "Voice only");
    await user.click(screen.getByRole("button", { name: /save breakdown/i }));
    expect(await screen.findByText(/confirmed by a person/i)).toBeInTheDocument();
    expect(calls.find((c) => c.method === "PUT")!.body).toMatchObject({ variables: { audio: "Voice only", visual_format: "talking head" } });
    expect(screen.getByRole("link", { name: /save to swipe file/i })).toHaveAttribute("href", expect.stringContaining("/swipe?title=My+budget+video"));
    await user.click(screen.getByRole("button", { name: /save as idea/i }));
    expect(await screen.findByRole("heading", { name: "Remix plan" })).toBeInTheDocument();
    expect(calls.find((c) => c.method === "POST")!.body).toEqual({ content_item_id: ITEM, platform: "instagram" });
  });
});

describe("Idea workspace", () => {
  it("saves the plan, warns about a copy, and edits only the selected text", async () => {
    let now = idea;
    const calls = mockFetch((url, init) => {
      if (url.endsWith("/edit")) return json({ run_id: "r", status: "queued" }, 202);
      if (url.endsWith("/history"))
        return json({ briefs: [], versions: [{ version: 2, angle: "Old", hooks: ["Old hook"], outline: [], script: "Old script.", created_at: "2026-12-09T00:00:00Z" }] });
      if (url.includes("/references")) return json({ items: [ref] });
      if (url.endsWith(`/ideas/${ID}`)) {
        if (init?.method === "PATCH") now = { ...now, ...JSON.parse(String(init.body)) };
        return json(now);
      }
    });
    const user = renderAt(`/ideas/${ID}`);
    const last = () => calls.filter((c) => c.method === "PATCH").at(-1)!.body;
    expect(await screen.findByText(/so the video is your own and not a copy/i)).toBeInTheDocument();
    await user.selectOptions(screen.getByLabelText("Keep or change: Topic"), "change");
    expect(screen.queryByText(/so the video is your own/i)).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Save plan" }));
    await waitFor(() => expect(last()).toMatchObject({ variables: { topic: { mode: "change", value: "Hiring" } } }));

    await user.type(screen.getByLabelText(/key points/i), "One{enter}Two");
    await user.click(screen.getByRole("button", { name: "Save research" }));
    await waitFor(() => expect(last()).toEqual({ research: { points: ["One", "Two"] } }));

    await user.selectOptions(screen.getByLabelText(/start from a hook template/i), await screen.findByRole("option", { name: ref.hook_template }));
    expect(screen.getByText("noun", { selector: "mark" })).toBeInTheDocument();
    await user.selectOptions(screen.getByLabelText(/in the style of/i), "Calm teacher");
    await user.click(screen.getByRole("button", { name: "Save hook and style" }));
    await waitFor(() => expect(last()).toEqual({ hook_template: ref.hook_template, style_ref_id: REF }));
    await user.click(screen.getByRole("button", { name: "Open with: Hook B" }));
    await waitFor(() => expect(last()).toEqual({ hooks: ["Hook B", "Hook A"] }));

    const script = screen.getByLabelText<HTMLTextAreaElement>("Script draft");
    script.setSelectionRange(9, 19);
    fireEvent.select(script);
    await user.click(screen.getByRole("button", { name: "Make it shorter" }));
    await user.click(screen.getByRole("button", { name: "Rewrite selection" }));
    await waitFor(() => expect(calls.find((c) => c.url.endsWith("/edit"))!.body).toEqual({ target: "script", instruction: "Make it shorter", selection: "Change me." }));

    await user.click(screen.getByText(/version 2, replaced/i));
    await user.click(screen.getByRole("button", { name: "Restore version 2" }));
    await waitFor(() => expect(last()).toEqual({ angle: "Old", hooks: ["Old hook"], outline: [], script: "Old script." }));
    await user.click(screen.getByRole("button", { name: "Teleprompter" }));
    expect(within(screen.getByRole("dialog")).getByText("Old script.")).toBeInTheDocument();
  }, 20000);

  it("pitches one idea at a time and archives a no-go", async () => {
    let items: Idea[] = [idea, { ...idea, id: "i2", title: "Second idea" }];
    const calls = mockFetch((url, init) => {
      if (init?.method === "PATCH") {
        const id = url.split("/").at(-1);
        items = items.map((i) => (i.id === id ? { ...i, ...JSON.parse(String(init.body)) } : i));
        return json(items.find((i) => i.id === id));
      }
      if (url.includes("/api/v1/ideas")) return json({ items: items.filter((i) => i.status !== "archived") });
    });
    const user = renderAt("/ideas/pitch");
    expect(await screen.findByText(/2 ideas to decide/)).toBeInTheDocument();
    await user.type(screen.getByLabelText(/note/i), "Too close to last week");
    await user.click(screen.getByRole("button", { name: "No-go" }));
    expect(await screen.findByRole("heading", { name: "Second idea" })).toBeInTheDocument();
    expect(calls.find((c) => c.method === "PATCH")!.body).toEqual({ pitch: "no_go", pitch_note: "Too close to last week", status: "archived" });
    await user.click(screen.getByRole("button", { name: "Later" }));
    expect(await screen.findByRole("button", { name: "Pitch Second idea again" })).toBeInTheDocument();
    expect(calls.filter((c) => c.method === "PATCH").at(-1)!.body).toEqual({ pitch: "later" });
  });
});

describe("Swipe file vault", () => {
  it("turns the opening lines into a template and filters by tag", async () => {
    const plain = { ...ref, id: "r2", title: "Plain one", hook_template: null, tags: [] };
    const calls = mockFetch((url, init) => {
      if (init?.method === "PATCH") return json(plain);
      if (url.endsWith("/references/r2")) return json({ ...plain, breakdown: null, jobs: [] });
      if (url.includes("/references")) return json({ items: [ref, plain] });
    });
    const user = renderAt("/swipe/r2");
    await user.click(await screen.findByRole("button", { name: /start from the opening lines/i }));
    expect(screen.getByLabelText(/hook template, with/i)).toHaveValue("Sit down. Breathe. Here is the plan.");
    await user.type(screen.getByLabelText(/tags, separated/i), "calm, short , calm");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(calls.find((c) => c.method === "PATCH")!.body).toEqual({ hook_template: "Sit down. Breathe. Here is the plan.", tags: ["calm", "short"] }));
    expect(screen.getByRole("link", { name: "Plain one" })).toBeInTheDocument();
    await user.selectOptions(screen.getByLabelText("Show"), "Tagged calm");
    expect(screen.queryByRole("link", { name: "Plain one" })).not.toBeInTheDocument();
  });
});

describe("Idea exports", () => {
  it("counts choices without regard to case, and exports all seven variables", () => {
    const v = (value: string) => ({ visual_format: { mode: "keep" as const, value } });
    expect(patterns([v("Talking head"), v("talking head "), v("B-roll"), {}], "visual_format")).toEqual([["Talking head", 2], ["B-roll", 1]]);
    const [head, row] = ideaRows([idea]);
    expect(head).toHaveLength(20);
    expect(row).toHaveLength(20);
    expect(spoken("one two three four five")).toBe("5 words, about 2 seconds aloud");
    expect(editorBrief(idea)).toContain("Visual format: Talking head (keep)");
  });
});
