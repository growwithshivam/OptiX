import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AlertsPage } from "../pages/Alerts";
import { IdeasPage } from "../pages/Ideas";
import { RadarPage } from "../pages/Radar";
import { SourcesPage } from "../pages/Sources";

const BRAND = "00000000-0000-4000-8000-000000000003";
const OPP = "33333333-3333-4333-8333-333333333333";
const IDEA = "44444444-4444-4444-8444-444444444444";
const ME = { workspace_id: "w", user_id: "u", role: "owner", brands: [{ id: BRAND, name: "Demo creator" }], mock_providers: true };
const opp = {
  id: OPP, brand_id: BRAND, cluster_id: "c1", title: "Claude code agents", platform: "youtube", status: "new",
  opportunity_score: 72.4, editorial_score: 0, confidence: 0.5, confidence_label: "medium", lifecycle: "emerging",
  components: { outlier_strength: 0.6, velocity: 0.8, acceleration: null, niche_relevance: 0.7, cross_source: 0.4, freshness: 0.9 },
  scoring_version: "opp-v1", evidence_count: 3, explanation: "3 creators beat their usual by 8× on this.", angle: null,
  sources: [], rationale: "", synthetic: true, last_collected_at: "2026-12-09T00:00:00Z", measured_at: "2026-12-09T00:00:00Z",
  discovered_at: "2026-12-08T00:00:00Z", stale: false,
};
const idea = {
  id: IDEA, brand_id: BRAND, topic_id: OPP, title: "Claude code agents", platform: "youtube", angle: "", hooks: [],
  outline: [], script: null, status: "saved", evidence: [], originality: null, job_id: null, version: 1, synthetic: true,
  content_item_id: null, source_url: null, variables: {}, research: {}, hook_template: null, style_ref_id: null, pitch: null, pitch_note: "",
  created_at: "2026-12-09T00:00:00Z", updated_at: "2026-12-09T00:00:00Z",
};

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function mockFetch(h: (url: string, init?: RequestInit) => Response | undefined) {
  const calls: { url: string; init?: RequestInit }[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    calls.push({ url, init });
    if (url.endsWith("/api/v1/me")) return json(ME);
    return h(url, init) ?? json({ error: { code: "not_found", message: "nope" } }, 404);
  });
  return calls;
}

function renderAt(path: string) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route path="/radar" element={<RadarPage />} />
          <Route path="/radar/outliers" element={<RadarPage />} />
          <Route path="/radar/collections" element={<RadarPage />} />
          <Route path="/radar/collections/:id" element={<RadarPage />} />
          <Route path="/radar/weekly" element={<RadarPage />} />
          <Route path="/radar/topics" element={<RadarPage />} />
          <Route path="/radar/topics/:id" element={<RadarPage />} />
          <Route path="/radar/content/:id" element={<RadarPage />} />
          <Route path="/radar/:id" element={<RadarPage />} />
          <Route path="/alerts" element={<AlertsPage />} />
          <Route path="/ideas" element={<IdeasPage />} />
          <Route path="/ideas/:id" element={<IdeasPage />} />
          <Route path="/sources" element={<SourcesPage />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

afterEach(() => vi.restoreAllMocks());

describe("Trend Radar", () => {
  it("lists measured opportunities with stage, confidence and a synthetic label", async () => {
    mockFetch((url) => (url.includes("/api/v1/radar") ? json({ items: [opp] }) : undefined));
    renderAt("/radar");
    expect(await screen.findByRole("link", { name: "Claude code agents" })).toHaveAttribute("href", `/radar/${OPP}`);
    expect(screen.getByRole("meter", { name: /opportunity score/i })).toHaveAttribute("aria-valuenow", "72");
    const row = within(screen.getByRole("list"));
    expect(row.getByText("Emerging")).toBeInTheDocument();
    expect(row.getByText(/medium confidence/i)).toBeInTheDocument();
    expect(row.getByText("practice data")).toBeInTheDocument();
  });

  it("shows unknown numbers as unknown and saves an opportunity as an idea", async () => {
    const calls = mockFetch((url, init) => {
      if (url.endsWith(`/api/v1/radar/${OPP}`)) return json({ opportunity: opp, history: [], briefs: [] });
      if (url.endsWith("/discovery/search")) return json({ items: [] });
      if (url.endsWith("/api/v1/ideas") && init?.method === "POST") return json(idea, 201);
      if (url.endsWith(`/api/v1/ideas/${IDEA}`)) return json(idea);
    });
    renderAt(`/radar/${OPP}`);
    expect(await screen.findByText(/speeding up/i, undefined, { timeout: 5000 })).toBeInTheDocument();
    expect(screen.getByText("unknown")).toBeInTheDocument(); // acceleration: null, never 0
    await userEvent.setup().click(screen.getByRole("button", { name: /save as idea/i }));
    // Both pages carry the topic as a heading, so wait for something only the idea page has.
    expect(await screen.findByRole("link", { name: /all ideas/i }, { timeout: 5000 })).toBeInTheDocument();
    const post = calls.find((c) => c.url.endsWith("/api/v1/ideas") && c.init?.method === "POST")!;
    expect(JSON.parse(String(post.init!.body))).toEqual({ topic_id: OPP, platform: "youtube" });
  }, 15000);

  it("says 'not enough data' once, and copes with one view, no title and no readings", async () => {
    const url = `https://www.example.com/blog/${"how-we-automated-a-shop-".repeat(4)}?utm_source=x`;
    const row = { id: "ci:a", content_item_id: "a", title: null, url, platform: "web", creator: null, published_at: null, views: 1, ratio: null, outlier: false, synthetic: false, excerpt: "", rank: 0 };
    mockFetch((u) => {
      if (u.endsWith(`/api/v1/radar/${OPP}`)) return json({ opportunity: { ...opp, lifecycle: null, confidence_label: null }, history: [], briefs: [] });
      if (u.endsWith("/discovery/search")) return json({ items: [row] });
      if (u.includes("/api/v1/outliers")) return json({ items: [{ ...row, engagement_rate: null, score: { latest_views: null, ratio: 2, matched_age_h: null }, series: [] }] });
    });
    const first = renderAt(`/radar/${OPP}`);
    expect(await screen.findByText(/^1 view ·/)).toBeInTheDocument();
    expect(screen.getAllByText("Not enough data")).toHaveLength(1);
    const link = screen.getByRole("link", { name: /^example\.com\/blog.*…$/ });
    expect(link).toHaveAttribute("href", url);
    first.unmount();
    renderAt("/radar/outliers");
    expect(await screen.findByText("No readings yet")).toBeInTheDocument();
  });

  it("explains an empty outlier list", async () => {
    mockFetch((url) => (url.includes("/api/v1/outliers") ? json({ items: [] }) : undefined));
    renderAt("/radar/outliers");
    expect(await screen.findByText(/at least 5 earlier videos/i)).toBeInTheDocument();
  });
});

describe("Collections and the weekly report", () => {
  const SET = "66666666-6666-4666-8666-666666666666";
  const video = (id: string, title: string, over: object = {}) => ({
    content_item_id: id, title, url: `https://youtu.be/${id}`, platform: "youtube", published_at: "2026-12-08T00:00:00Z", creator_id: `cr-${id}`,
    creator: `Creator ${id}`, watched: false, views: 1000, ratio: 2, outlier: true, variables: {}, synthetic: true, ...over,
  });
  const set = { id: SET, name: "Split screen", category: "formats", created_at: "2026-12-08T00:00:00Z", content_item_ids: ["a", "b"] };

  it("creates a collection, orders and searches its videos, and takes one out", async () => {
    let videos = [video("a", "Budget video", { ratio: 9, views: 10 }), video("b", "Salon video", { ratio: null, views: 500 })];
    const calls = mockFetch((url, init) => {
      if (init?.method === "DELETE") {
        videos = videos.filter((v) => !url.endsWith(v.content_item_id));
        return new Response(null, { status: 204 });
      }
      if (url.endsWith("/api/v1/collections")) return init?.method === "POST" ? json(set, 201) : json({ items: [] });
      if (url.endsWith(`/api/v1/collections/${SET}`)) return json({ collection: set, videos });
    });
    renderAt("/radar/collections");
    const user = userEvent.setup();
    await user.type(await screen.findByLabelText(/new collection/i), " Split screen ");
    await user.click(screen.getByRole("button", { name: "Create" }));
    expect(await screen.findByRole("heading", { name: "Split screen" })).toBeInTheDocument();
    expect(JSON.parse(String(calls.find((c) => c.init?.method === "POST")!.init!.body))).toEqual({ name: "Split screen", category: "formats" });

    const titles = () => screen.getAllByRole("link", { name: /video$/i }).map((l) => l.textContent);
    expect(titles()).toEqual(["Budget video", "Salon video"]);
    await user.selectOptions(screen.getByLabelText("Order"), "views");
    expect(titles()).toEqual(["Salon video", "Budget video"]);
    await user.type(screen.getByLabelText(/find a video/i), "creator a");
    expect(titles()).toEqual(["Budget video"]);
    await user.click(screen.getByRole("button", { name: /take budget video out/i }));
    expect(await screen.findByText(/nothing matches/i)).toBeInTheDocument();
  });

  it("shows a week, moves between weeks and watches a suggested creator", async () => {
    const report = {
      week: "2026-12-07", complete: true, watchlist_only: true, outliers: [], outliers_total: 1,
      patterns: { hook_format: [{ value: "Result first", videos: 2 }], story_format: [], visual_format: [] },
      creators: [{ id: "cr-a", name: "Chan", platform: "youtube", outliers: 1, best: video("a", "Budget video") }],
      own_posts: [{ job_id: "j1", topic: "My post", platform: "youtube", published_at: "2026-12-08T00:00:00Z", views: 900, vs_usual: null, window: null, hook_template: "Stop [action]", hook: null, synthetic: true }],
      hook_templates: [{ hook_template: "Nobody warns you about [cost]", posts: 3, vs_usual: 1.4 }], synthetic: true,
    };
    const calls = mockFetch((url, init) => {
      if (url.includes("/api/v1/weekly-report")) return json(url.includes("2026-12-14") ? { ...report, week: "2026-12-14", complete: false } : report);
      if (init?.method === "PATCH") return json({ id: "cr-a", tracked: true, lists: [] });
    });
    renderAt("/radar/weekly");
    expect(await screen.findByRole("heading", { name: /7 December 2026 to 13 December 2026/ })).toBeInTheDocument();
    expect(screen.getByText(/nobody you watch beat their usual/i)).toBeInTheDocument();
    expect(screen.getByText("Result first")).toBeInTheDocument();
    expect(screen.getByText(/not enough posts to compare/i)).toBeInTheDocument();
    expect(screen.getByText(/1.4× usual · 3 posts/)).toBeInTheDocument();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Watch Chan" }));
    expect(JSON.parse(String(calls.find((c) => c.init?.method === "PATCH")!.init!.body))).toEqual({ tracked: true });
    await user.click(screen.getByRole("button", { name: /week after/i }));
    expect(await screen.findByText(/not over yet/i)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /week after/i })).toBeDisabled();
  });
});

describe("Radar actions and detail views", () => {
  const ITEM = "55555555-5555-4555-8555-555555555555";
  it("shows an outlier's view trend and opens its detail with the analysis", async () => {
    const outlier = {
      content_item_id: ITEM, title: "My budget video", url: "https://youtu.be/x", platform: "youtube", format: "short",
      published_at: "2026-12-05T00:00:00Z", creator: "Chan", creator_handle: null, synthetic: true,
      score: { latest_views: 50000, ratio: 6.2, matched_age_h: 48 },
      series: [["2026-12-05T00:00:00Z", 1000], ["2026-12-06T00:00:00Z", 20000], ["2026-12-07T00:00:00Z", 50000]],
    };
    const detail = {
      id: ITEM, platform: "youtube", title: "My budget video", url: "https://youtu.be/x", published_at: null, connector: "mock",
      first_seen_at: "2026-12-05T00:00:00Z", synthetic: true, score: null, scoring_version: "opp-v1", topics: [],
      metrics: [{ captured_at: "2026-12-05T00:00:00Z", views: 1000, likes: null, comments: null, corrected: false }],
      analysis: { prompt_version: 1, synthetic: true, result: { format: "voiceover_broll", hook: "Opens on the bill", promise: "Save money",
        structure: ["hook", "steps"], why_it_may_work: [{ point: "A concrete number up front", evidence_ids: [`ci:${ITEM}`] }] } },
    };
    const calls = mockFetch((url, init) => {
      if (url.includes("/api/v1/outliers")) return json({ items: [outlier] });
      if (url.endsWith(`/api/v1/content/${ITEM}/report`) && init?.method === "POST") return json({ id: "r", status: "received" }, 201);
      if (url.endsWith(`/api/v1/content/${ITEM}`)) return json(detail);
    });
    renderAt("/radar/outliers");
    expect(await screen.findByRole("img", { name: /views over time for my budget video/i })).toBeInTheDocument();
    const user = userEvent.setup();
    await user.click(screen.getByRole("link", { name: "My budget video" }));
    expect(await screen.findByText("A concrete number up front")).toBeInTheDocument();
    expect(screen.getByText(/voiceover broll/)).toBeInTheDocument();
    expect(screen.getAllByText("unknown", { selector: "td" })).toHaveLength(2); // likes, comments: null
    await user.click(screen.getByRole("button", { name: /report bad data/i }));
    await user.type(screen.getByLabelText(/what looks wrong/i), "views look doubled");
    await user.click(screen.getByRole("button", { name: /send report/i }));
    expect(await screen.findByText(/a person will review/i)).toBeInTheDocument();
    const rep = calls.find((c) => c.url.endsWith("/report"))!;
    expect(JSON.parse(String(rep.init!.body))).toEqual({ reason: "views look doubled" });
  });

  it("plans a new opportunity on a date and shows a slot conflict", async () => {
    let n = 0;
    const calls = mockFetch((url, init) => {
      if (url.endsWith(`/api/v1/radar/${OPP}/plan`) && init?.method === "POST")
        return n++ === 0
          ? json({ error: { code: "slot_taken", message: "that day already has a planned video for this creator" } }, 409)
          : json({ calendar_entry_id: "e", slot_date: "2026-12-20" }, 201);
      if (url.endsWith(`/api/v1/radar/${OPP}`)) return json({ opportunity: opp, history: [], briefs: [] });
      if (url.endsWith("/discovery/search")) return json({ items: [] });
    });
    renderAt(`/radar/${OPP}`);
    const user = userEvent.setup();
    await user.type(await screen.findByLabelText(/calendar date/i), "2026-12-20");
    await user.click(screen.getByRole("button", { name: /plan it/i }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/already has a planned video/i);
    await user.click(screen.getByRole("button", { name: /plan it/i }));
    expect(await screen.findByText(/on the calendar for 2026-12-20/i)).toBeInTheDocument();
    expect(JSON.parse(String(calls.find((c) => c.url.endsWith("/plan"))!.init!.body))).toEqual({ slot_date: "2026-12-20" });
  });

  it("lists topics and opens one with its score history", async () => {
    const C = "66666666-6666-4666-8666-666666666666";
    mockFetch((url) => {
      if (url.endsWith("/api/v1/clusters")) return json({ items: [{ id: C, name: "budget meal prep", lifecycle: "emerging", created_at: "2026-12-01T00:00:00Z", items: 9 }] });
      if (url.endsWith(`/api/v1/clusters/${C}`))
        return json({ id: C, name: "budget meal prep", lifecycle: "emerging", created_at: "2026-12-01T00:00:00Z", items: 9,
          history: [{ computed_at: "2026-12-09T00:00:00Z", brand_id: BRAND, platform: "youtube", score: 46.2, confidence_label: "high", lifecycle: "emerging", n_items: 9 }],
          opportunities: [{ id: OPP, brand_id: BRAND, status: "new" }] });
    });
    renderAt("/radar/topics");
    await userEvent.setup().click(await screen.findByRole("link", { name: "budget meal prep" }));
    expect(await screen.findByRole("heading", { name: "budget meal prep" })).toBeInTheDocument();
    expect(screen.getByText("46")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: /opportunity \(new\)/i })).toHaveAttribute("href", `/radar/${OPP}`);
  });
});

describe("Alerts & Watchlist", () => {
  it("marks alerts read, adds a rule and watches a creator", async () => {
    const alert = { id: "a1", kind: "opportunity", rule_id: "r1", subject_id: OPP, title: "Claude code agents reached 72",
      body: "Medium confidence", link: `/radar/${OPP}`, synthetic: true, created_at: "2026-12-09T00:00:00Z", read_at: null };
    const creator = { id: "x1", platform: "youtube", external_id: "UC1", handle: "@chan", display_name: "Chan", profile_url: null,
      followers: null, tracked: false, lists: [], synthetic: true, items: 12 };
    const calls = mockFetch((url, init) => {
      const m = init?.method ?? "GET";
      if (url.endsWith("/alerts/a1/read")) return json({ updated: 1 });
      if (url.includes("/api/v1/alerts")) return json({ items: [alert] });
      if (url.endsWith("/api/v1/alert-rules") && m === "POST") return json({ id: "r2", brand_id: null, name: "Big ones", min_score: 60, min_confidence: "medium", enabled: true, created_at: "2026-12-09T00:00:00Z" }, 201);
      if (url.endsWith("/api/v1/alert-rules")) return json({ items: [] });
      if (url.endsWith("/external-creators/x1") && m === "PATCH") return json({ id: "x1", tracked: true });
      if (url.includes("/api/v1/external-creators")) return json({ items: [creator] });
    });
    renderAt("/alerts");
    const user = userEvent.setup();
    expect(await screen.findByRole("link", { name: /reached 72/i })).toHaveAttribute("href", `/radar/${OPP}`);
    await user.click(screen.getByRole("button", { name: /^mark read$/i }));
    await user.type(screen.getByLabelText(/rule name/i), "Big ones");
    await user.click(screen.getByRole("button", { name: /add rule/i }));
    await user.click(screen.getByRole("checkbox", { name: /every collected creator/i }));
    await user.click(await screen.findByRole("button", { name: "Watch" }));
    const rule = calls.find((c) => c.url.endsWith("/alert-rules") && c.init?.method === "POST")!;
    expect(JSON.parse(String(rule.init!.body))).toMatchObject({ name: "Big ones", min_score: 60, min_confidence: "medium" });
    expect(calls.some((c) => c.url.endsWith("/alerts/a1/read"))).toBe(true);
    const track = calls.find((c) => c.init?.method === "PATCH")!;
    expect(JSON.parse(String(track.init!.body))).toEqual({ tracked: true });
  });
});

describe("Ideas", () => {
  it("shows originality warnings from the writer", async () => {
    mockFetch((url) =>
      url.endsWith(`/api/v1/ideas/${IDEA}`)
        ? json({ ...idea, status: "scripted", originality: { max_shared_run: 9, limit: 8, warnings: ["hook 1 shares 9 words in a row with ci:abc"] } })
        : undefined,
    );
    renderAt(`/ideas/${IDEA}`);
    expect(await screen.findByText(/shares 9 words in a row/)).toBeInTheDocument();
  });

  it("queues a grounded draft and shows the server's refusal", async () => {
    mockFetch((url, init) => {
      if (url.endsWith(`/api/v1/ideas/${IDEA}/generate`) && init?.method === "POST")
        return json({ error: { code: "no_evidence", message: "no collected evidence matches this idea yet" } }, 409);
      if (url.endsWith(`/api/v1/ideas/${IDEA}`)) return json(idea);
    });
    renderAt(`/ideas/${IDEA}`);
    await userEvent.setup().click(await screen.findByRole("button", { name: /write from evidence/i }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/no collected evidence/i);
  });
});

describe("Sources", () => {
  it("needs a terms review before the owner can turn a source on", async () => {
    const src = {
      id: "s1", brand_id: BRAND, connector: "web", source_type: "page", source_key: "https://example.com/blog",
      display_name: "Example blog", canonical_url: null, configuration: {}, permitted_use: "", reliability: 0.7,
      enabled: false, interval_minutes: 360, next_run_at: "2026-12-09T00:00:00Z", backoff_until: null,
      consecutive_failures: 0, last_run_at: null, created_at: "2026-12-09T00:00:00Z", last_status: null,
      last_success_at: null, items: 0,
    };
    const calls = mockFetch((url, init) => {
      if (url.endsWith("/api/v1/sources/s1") && init?.method === "PATCH") return json({ ...src, enabled: true });
      if (url.endsWith("/api/v1/sources")) return json({ items: [src] });
      if (url.endsWith("/ingestion/health"))
        return json({ connectors: [{ connector: "vidiq", sources_enabled: 1, runs_24h: 2, succeeded_24h: 2, degraded_24h: 0,
          success_rate_24h: 1, last_success_at: null, stale_sources: 0, quota_used_today: 3, quota_cap: 60 }] });
    });
    renderAt("/sources");
    const on = await screen.findByRole("button", { name: /turn on/i });
    expect(await screen.findByText("3 / 60")).toBeInTheDocument();
    expect(on).toBeDisabled();
    const user = userEvent.setup();
    await user.type(screen.getByLabelText(/terms review/i), "Robots allow /blog; reviewed 2026-12-09");
    await user.click(on);
    const patch = calls.find((c) => c.init?.method === "PATCH")!;
    expect(JSON.parse(String(patch.init!.body))).toEqual({ enabled: true, permitted_use: "Robots allow /blog; reviewed 2026-12-09" });
  });
});
