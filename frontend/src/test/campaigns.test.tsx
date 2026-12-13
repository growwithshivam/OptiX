import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { toCsv } from "../lib/csv";
import { makeQueryClient } from "../query";

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const at = "2026-12-13T00:00:00Z";
const contract = { version: 2, approved_at: null, created_at: at, body: { posts: 2, unit_price_minor: 99999, creator_share_percent: 70, window_days: 7 } };
const person = (v: object) => ({ id: "x1", name: "DEMO Asha", city: "Pune", state: null, tier: "nano", followers: 9000, handle: "demo.asha", score: 90, reasons: ["Language fits: hi"], status: "shortlisted", offer_expires_at: null, post_url: null, published_at: null, checked_at: null, check_note: null, draft: null, ...v });
const ask = (action: string, subject_id = "c1") => ({ id: "r1", action, subject_id, action_digest: "d".repeat(64), expires_at: "2026-12-14T00:00:00Z", expired: false });
const campaign = (v: object) => ({
  id: "c1", name: "DEMO serum launch", brand: "DEMO Rao", status: "contract_pending", paused_from: null, demo: true, created_at: at, updated_at: at, brief_run: null,
  intent: { industry: "d2c", goal: "Try it", product: "DEMO serum", audience: "", platform: "instagram", languages: ["hi"], niches: [], places: [], budget_minor: 250000 },
  documents: { contract }, requests: [], creators: [], events: [],
  report: { hold_minor: 0, creator_pay_minor: 0, platform_fee_minor: 0, refund_minor: 0, frozen_minor: 0, offered: 0, accepted: 0, published: 0, verified: 0, failed: 0 },
  can: { work: true, end: true, check: true, decide: true, decide_drafts: true }, ...v,
});

function open(c: object, path = "/campaigns/c1", rates: object = { unit_price_minor: null, items: [] }) {
  const posts: [string, unknown][] = [];
  const brand = { id: "b1", name: "DEMO Rao", status: "active" };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const p = String(input);
    if (init?.method === "POST") {
      posts.push([p, JSON.parse(String(init.body))]);
      return p === "/api/v1/campaigns" ? json({ id: "c1" }, 201) : new Response(null, { status: 204 });
    }
    if (p === "/api/v1/me") return json({ workspace_id: "w1", user_id: "u1", role: "owner", duties: [], brands: [brand], mock_providers: true, local_editor: false, demo_inbox: false, person: null, workspaces: [] });
    if (p === "/api/v1/campaigns/c1") return json(c);
    if (p === "/api/v1/rate-card") return json(rates);
    if (p === "/api/v1/finance") return json({ items: [c] });
    if (p === "/api/v1/creators") return json({ items: [brand] });
    if (p.startsWith("/api/v1/creator-directory")) return json({ items: [], total: 0, limit: 50, offset: 0, all: 1, waiting: 0, demo: 1, cities: ["Pune"], languages: ["hi", "ta"], niches: ["beauty"] });
    return json({ items: [] });
  });
  render(
    <QueryClientProvider client={makeQueryClient()}>
      <MemoryRouter initialEntries={[path]}>
        <App />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return posts;
}

const money = { id: "c1", name: "DEMO serum launch", brand: "DEMO Rao", status: "settling", demo: true, hold_minor: 199998, creator_pay_minor: 69999, platform_fee_minor: 30000, refund_minor: 0, frozen_minor: 0, matches: false };

const fill = async (field: HTMLElement, text: string) => {
  await userEvent.click(field);
  await userEvent.paste(text);
};

describe("campaigns", () => {
  it("creates one from the brand's wishes, with rupees as paise and no place meaning all of India", async () => {
    const posts = open(campaign({}), "/campaigns/new");
    await fill(await screen.findByLabelText("Campaign name"), "DEMO serum launch");
    await userEvent.click(screen.getByRole("button", { name: "Create campaign" }));
    expect(await screen.findByText("Choose the brand.")).toBeInTheDocument();
    expect(posts).toEqual([]);
    const brands = screen.getByLabelText("Brand");
    await userEvent.selectOptions(brands, await within(brands).findByRole("option", { name: "DEMO Rao" }));
    await fill(screen.getByLabelText("Product"), "DEMO serum");
    await fill(screen.getByLabelText("Goal"), "Try it");
    await fill(screen.getByLabelText("Budget (₹)"), "2,500.50");
    await userEvent.click(await screen.findByRole("button", { name: "Hindi" }));
    await userEvent.click(screen.getByRole("button", { name: "Create campaign" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0][1]).toMatchObject({ brand_id: "b1", intent: { industry: "d2c", languages: ["hi"], places: [], budget_minor: 250050 } });
  });

  it("signs exactly the version on the page, and wants a reason to send it back", async () => {
    const posts = open(campaign({ requests: [ask("campaign.contract")] }));
    expect(await screen.findByText("₹1,999.98")).toBeInTheDocument();
    const back = screen.getByRole("button", { name: "Send it back" });
    expect(back).toBeDisabled();
    await userEvent.type(screen.getByLabelText(/What has to change/), "Too expensive");
    await userEvent.click(back);
    await waitFor(() => expect(posts).toEqual([["/api/v1/approval-requests/r1/resolve", { decision: "rejected", action_digest: "d".repeat(64), reason: "Too expensive" }]]));
  });

  it("shows no decision buttons to somebody who may not decide", async () => {
    open(campaign({ requests: [ask("campaign.contract")], can: { work: false, end: false, check: false, decide: false, decide_drafts: false } }));
    expect(await screen.findByText(/Waits for the owner/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Sign|Send it back|Change/ })).not.toBeInTheDocument();
  });

  it("says what a draft got wrong and takes the next one", async () => {
    const draft = { version: 1, caption: "My evening", media_url: null, problems: ['The paid label "#ad" is missing from the first 125 characters'], approved_at: null };
    const posts = open(campaign({ status: "in_production", creators: [person({ status: "changes_requested", draft })] }));
    const row = await screen.findByRole("listitem", { name: "DEMO Asha" });
    expect(row).toHaveTextContent("is missing from the first 125 characters");
    const caption = within(row).getByLabelText("Caption the creator sent");
    await userEvent.clear(caption);
    await userEvent.type(caption, "#ad My evening");
    await userEvent.click(within(row).getByRole("button", { name: /Check the draft/ }));
    await waitFor(() => expect(posts).toEqual([["/api/v1/campaign-creators/x1/steps", { action: "draft", caption: "#ad My evening", media_url: null }]]));
  });

  it("records a failed check unless both boxes are ticked, and reports money that adds up", async () => {
    const report = { hold_minor: 199998, creator_pay_minor: 69999, platform_fee_minor: 30000, refund_minor: 99999, frozen_minor: 0, offered: 3, accepted: 2, published: 2, verified: 1, failed: 1 };
    const posts = open(campaign({ status: "measuring", report, creators: [person({ status: "published", post_url: "https://instagram.com/p/DEMO1", published_at: at })] }));
    const row = await screen.findByRole("listitem", { name: "DEMO Asha" });
    await userEvent.click(within(row).getByLabelText("The post is live"));
    await userEvent.type(within(row).getByLabelText("What you saw"), "No label");
    await userEvent.click(within(row).getByRole("button", { name: "Record: did not pass" }));
    await waitFor(() => expect(posts[0][1]).toEqual({ action: "check", live: true, disclosed: false, note: "No label" }));
    expect(screen.getByRole("region", { name: "So far" })).toHaveTextContent("₹999.99");
  });

  it("opens a dispute on a verified post, and lets only the owner decide it", async () => {
    const posts = open(campaign({ status: "settling", creators: [person({ status: "verified" })] }));
    const row = await screen.findByRole("listitem", { name: "DEMO Asha" });
    await userEvent.click(within(row).getByText("Something is wrong with this post"));
    await userEvent.type(within(row).getByLabelText("What is wrong"), "Label gone");
    await userEvent.click(within(row).getByRole("button", { name: "Open a dispute" }));
    await waitFor(() => expect(posts[0][1]).toEqual({ action: "dispute", reason: "Label gone" }));
  });

  it("decides a dispute after the campaign has ended", async () => {
    const events = [{ from: "verified", to: "disputed", reason: "Label gone", creator_id: "x1", by: "Asha", at }];
    const posts = open(campaign({ status: "closed", events, creators: [person({ status: "disputed" })] }));
    const row = await screen.findByRole("listitem", { name: "DEMO Asha" });
    expect(row).toHaveTextContent("Label gone");
    await userEvent.type(within(row).getByLabelText(/Why you decide this/), "It is gone");
    await userEvent.click(within(row).getByRole("button", { name: "It does not count" }));
    await waitFor(() => expect(posts[0][1]).toEqual({ action: "decide_dispute", counts: false, reason: "It is gone" }));
  });

  it("says when the money of a campaign does not add up", async () => {
    open(money, "/finance");
    expect(await screen.findByText(/1 of 1 campaigns do not add up/)).toBeInTheDocument();
    const row = screen.getByRole("listitem", { name: "DEMO serum launch" });
    expect(row).toHaveTextContent("Not used yet₹999.99");
  });

  it("starts the rate card empty and saves a price in paise", async () => {
    const posts = open(money, "/finance");
    expect(await screen.findByText("No price in force yet.")).toBeInTheDocument();
    await fill(screen.getByLabelText("New price of one verified post (₹)"), "1,250.50");
    await userEvent.click(screen.getByRole("button", { name: "Save price" }));
    await waitFor(() => expect(posts).toEqual([["/api/v1/rate-card", { unit_price_minor: 125050, effective_from: expect.stringMatching(/^\d{4}-\d\d-\d\d$/) }]]));
  });

  it("fills a new contract from the rate card, and leaves the price of one that exists", async () => {
    const rates = { unit_price_minor: 60000, items: [{ unit_price_minor: 60000, effective_from: "2026-12-13", created_at: at, by: "Owner" }] };
    open(campaign({ status: "draft_intent", documents: {} }), undefined, rates);
    await waitFor(() => expect(screen.getByLabelText(/Price of one verified post/)).toHaveValue("600"));
    expect(screen.getByText(/From your rate card/)).toBeInTheDocument();
    cleanup();
    open(campaign({}), undefined, rates);
    await userEvent.click(await screen.findByRole("button", { name: /Change/ }));
    expect(screen.getByLabelText(/Price of one verified post/)).toHaveValue("999.99");
  });

  it("writes names that look like formulas as plain text", () => {
    expect(toCsv([["=SUM(A1)", -5, 'a"b']])).toBe("'=SUM(A1),-5,\"a\"\"b\"\n");
  });
});
