import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { MODULE_NAMES, moduleOf } from "../modules";
import { AREAS, firstLinks } from "../pages/Home";
import { makeQueryClient } from "../query";

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const mod = (key: string, v: object = {}) => ({ key, name: MODULE_NAMES[key], about: `About ${key}`, needs: [], on: true, works: true, off_since: null, locked: false, ...v });

function open(path: string, o: { off?: string[]; role?: string; items?: object[]; workspaces?: object[]; payments?: object } = {}) {
  const calls: [string, string, unknown][] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const p = String(input);
    calls.push([init?.method ?? "GET", p, init?.body ? JSON.parse(String(init.body)) : null]);
    if (init?.method && init.method !== "GET") return p === "/api/v1/payments" ? json({ id: "p9" }, 201) : new Response(null, { status: 204 });
    if (p === "/api/v1/me")
      return json({ workspace_id: "w1", user_id: "u1", role: o.role ?? "owner", duties: [], brands: [], mock_providers: true, local_editor: false, demo_inbox: false, person: null, workspaces: [], modules_off: o.off ?? [] });
    if (p.endsWith("/modules")) return json({ items: o.items ?? [], can_change: (o.role ?? "owner") === "owner", workspaces: o.workspaces ?? [] });
    if (p === "/api/v1/payments") return json(o.payments);
    return json({ items: [] });
  });
  render(
    <QueryClientProvider client={makeQueryClient()}>
      <MemoryRouter initialEntries={[path]}>
        <App />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return calls;
}

const row = (name: string) => screen.findByRole("listitem", { name });

describe("modules", () => {
  it("knows the name of every module a menu page belongs to", () => {
    for (const [to] of AREAS.flatMap((a) => a.links)) expect(moduleOf(to) === "" || MODULE_NAMES[moduleOf(to)]).toBeTruthy();
    // A short list that names a page the menu does not have would lose it without a word.
    const all = AREAS.flatMap((a) => a.links.map(([to]) => to));
    for (const kind of [null, "creator", "business", "agency", "freelancer", "local"] as const)
      expect(firstLinks(kind).filter((to) => !all.includes(to))).toEqual([]);
    expect(["/", "/team", "/modules", "/approvals", "/settings"].map(moduleOf).join("")).toBe("");
  });

  it("hides a module that is off, asks nothing for it, and says so at its old address", async () => {
    const calls = open("/radar", { off: ["radar", "agents", "videos", "calendar", "results"] });
    expect(await screen.findByRole("heading", { name: "Trend Radar is switched off" })).toBeInTheDocument();
    const main = screen.getByRole("navigation", { name: "Main" });
    for (const name of ["Trend Radar", "AI Agents", "Content Pipeline"]) expect(within(main).queryByRole("link", { name })).not.toBeInTheDocument();
    await userEvent.click(within(main).getByRole("link", { name: "Overview" }));
    expect(await screen.findByRole("heading", { name: "Platform Overview" })).toBeInTheDocument();
    expect(await screen.findByText("All clear, nothing is waiting on you")).toBeInTheDocument();
    for (const name of ["Agent Activity", "From the Radar", "Production Workflow", "Coming up", "Results"]) expect(screen.queryByRole("heading", { name })).not.toBeInTheDocument();
    expect(calls.filter(([, p]) => /\/(jobs|radar|skills|skill-runs|calendar|results)\b/.test(p))).toEqual([]);
  });

  it("switches a module, shows what waits for it and respects the administrator's lock", async () => {
    const calls = open("/modules", {
      items: [
        mod("videos", { on: false, works: false, off_since: "2026-12-13T00:00:00Z" }),
        mod("calendar", { needs: ["videos"], works: false }),
        mod("radar", { on: false, works: false, off_since: "2026-12-13T00:00:00Z", locked: true }),
      ],
    });
    expect(within(await row("Calendar & Schedule")).getByText(/because Videos is off/)).toBeInTheDocument();
    expect(within(await row("Trend Radar")).getByRole("switch")).toBeDisabled();
    const s = within(await row("Videos")).getByRole("switch", { name: "Videos" });
    expect(s).toHaveAttribute("aria-checked", "false");
    await userEvent.click(s);
    await waitFor(() => expect(calls).toContainEqual(["PUT", "/api/v1/workspaces/w1/modules/videos", { on: true }]));
  });

  it("lets the administrator pick another workspace, and an editor only look", async () => {
    const calls = open("/modules", { items: [mod("radar")], workspaces: [{ id: "w1", name: "Home" }, { id: "w2", name: "Rao" }] });
    await userEvent.selectOptions(await screen.findByLabelText("Workspace"), "Rao");
    expect(await screen.findByText(/You are changing another workspace/)).toBeInTheDocument();
    await userEvent.click(await screen.findByRole("switch", { name: "Trend Radar" }));
    await waitFor(() => expect(calls).toContainEqual(["PUT", "/api/v1/workspaces/w2/modules/radar", { on: false }]));
  });

  it("is read only for an editor", async () => {
    open("/modules", { role: "editor", items: [mod("radar")] });
    expect(await screen.findByRole("switch", { name: "Trend Radar" })).toBeDisabled();
    expect(screen.getByText("Only an owner can change this.")).toBeInTheDocument();
  });
});

const provider = (id: string, keys: string) => ({ id, name: id === "razorpay" ? "Razorpay" : "Cashfree", keys, messages: false });
const pay = (v: object) => ({ id: "p1", campaign_id: null, campaign: null, purpose: "DEMO hold", amount_minor: 199998, status: "waiting", provider: "razorpay", url: "https://rzp.io/i/x", note: null, created_at: "2026-12-13T00:00:00Z", paid_at: null, ...v });

describe("payments", () => {
  it("says what is missing and that the rest works without it", async () => {
    open("/payments", { payments: { items: [], campaigns: [], providers: [provider("razorpay", "missing"), provider("cashfree", "live_refused")], connected: false, can_change: true } });
    expect(await screen.findByText("Everything else works without payments.")).toBeInTheDocument();
    expect(screen.getByText("Not connected")).toBeInTheDocument();
    expect(screen.getByText(/Live keys are refused/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Make the link" })).not.toBeInTheDocument();
  });

  it("asks for rupees, sends paise, and takes a campaign's amount from its plan", async () => {
    const calls = open("/payments", {
      payments: { items: [], campaigns: [{ id: "c1", name: "DEMO serum", hold_minor: 199998 }], providers: [provider("razorpay", "test"), provider("cashfree", "missing")], connected: true, can_change: true },
    });
    const sent = () => calls.filter(([m]) => m === "POST").map(([, , b]) => b);
    await userEvent.type(await screen.findByLabelText("What it is for"), "DEMO test");
    await userEvent.type(screen.getByLabelText("Amount (₹)"), "0.50");
    await userEvent.click(screen.getByRole("button", { name: "Make the link" }));
    expect(await screen.findByText(/between ₹1 and/)).toBeInTheDocument();
    expect(sent()).toEqual([]);
    await userEvent.clear(screen.getByLabelText("Amount (₹)"));
    await userEvent.type(screen.getByLabelText("Amount (₹)"), "1,999.98");
    await userEvent.click(screen.getByRole("button", { name: "Make the link" }));
    await waitFor(() => expect(sent()).toEqual([{ purpose: "DEMO test", amount_minor: 199998 }]));
    await userEvent.selectOptions(screen.getByLabelText("For"), "c1");
    await userEvent.type(screen.getByLabelText("What it is for"), "DEMO hold");
    await userEvent.click(screen.getByRole("button", { name: "Make the link" }));
    await waitFor(() => expect(sent()[1]).toEqual({ purpose: "DEMO hold", campaign_id: "c1" }));
  });

  it("opens only a web link and asks before cancelling", async () => {
    const calls = open("/payments", {
      payments: { items: [pay({}), pay({ id: "p2", purpose: "Bad", url: "javascript:alert(1)" }), pay({ id: "p3", purpose: "Done", status: "paid", url: null, paid_at: "2026-12-13T01:00:00Z" })], campaigns: [], providers: [provider("razorpay", "test"), provider("cashfree", "test")], connected: true, can_change: true },
    });
    const good = await row("DEMO hold");
    expect(within(good).getByRole("link", { name: /Open the test page/ })).toHaveAttribute("href", "https://rzp.io/i/x");
    expect(within(await row("Bad")).queryByRole("link")).not.toBeInTheDocument();
    expect(within(await row("Done")).queryByRole("button")).not.toBeInTheDocument();
    await userEvent.click(within(good).getByRole("button", { name: "Cancel" }));
    expect(calls.some(([m]) => m === "POST")).toBe(false);
    await userEvent.click(await screen.findByRole("button", { name: "Cancel payment" }));
    await waitFor(() => expect(calls).toContainEqual(["POST", "/api/v1/payments/p1/cancel", {}]));
  });
});
