import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { makeQueryClient } from "../query";

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const offer = (v: object) => ({
  id: "o1", campaign: "DEMO serum launch", brand: "DEMO Rao", product: "DEMO serum", platform: "instagram", status: "offered", demo: true, open: true,
  offer_expires_at: "2999-01-01T00:00:00Z", post_url: null, published_at: null, pay_minor: 69999, window_days: 7, draft: null, note: null,
  brief: { text: "अपनी शाम की दिनचर्या दिखाएँ", disclosure: "#ad", must_say: ["DEMO serum"], must_avoid: ["cures"] }, ...v,
});

function open(items: object[], path = "/my-offers", creator: string | null = null) {
  const sent: [string, unknown][] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const p = String(input);
    if (p === "/api/v1/team/join/preview") return json({ workspace: "DEMO Agency", role: creator ? null : "editor", duties: [], creator });
    if (init?.method === "POST") {
      sent.push([p, JSON.parse(String(init.body))]);
      return p === "/api/v1/team/join" ? json({ workspace_id: "w2" }) : new Response(null, { status: 204 });
    }
    if (p === "/api/v1/me") return json({ workspace_id: "w1", user_id: "u1", role: "owner", duties: [], brands: [], mock_providers: true, local_editor: false, demo_inbox: false, creator: true, person: null, workspaces: [], modules_off: [] });
    if (p === "/api/v1/my-offers") return json({ items });
    return json({ items: [] });
  });
  render(
    <QueryClientProvider client={makeQueryClient()}>
      <MemoryRouter initialEntries={[path]}>
        <App />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return sent;
}

const card = async () => within(await screen.findByRole("listitem", { name: "DEMO serum launch" }));

describe("my offers", () => {
  it("does not show a creator the workspace's monthly budget", async () => {
    open([offer({})]);
    await card();
    expect(screen.getAllByRole("link", { name: "My offers" }).length).toBeGreaterThan(0);
    expect(screen.queryByText("Budget this month")).toBeNull();
    expect(vi.mocked(fetch).mock.calls.some(([u]) => String(u).endsWith("/usage"))).toBe(false);
  });

  it("shows an offer with its pay and brief, and says yes at once but no only after a question", async () => {
    const sent = open([offer({})]);
    const c = await card();
    expect(c.getByText("₹699.99")).toBeInTheDocument();
    expect(c.getByText("अपनी शाम की दिनचर्या दिखाएँ")).toBeInTheDocument();
    await userEvent.click(c.getByRole("button", { name: "No, thanks" }));
    expect(sent).toEqual([]);
    await userEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Say no" }));
    await waitFor(() => expect(sent).toEqual([["/api/v1/my-offers/o1/steps", { action: "answer", accepted: false }]]));
  });

  it("says why a draft came back and sends the next one", async () => {
    const sent = open([offer({ status: "changes_requested", note: "Draft 1: the label is missing", draft: { caption: "My evening", media_url: null } })]);
    const c = await card();
    expect(c.getByText("Draft 1: the label is missing")).toBeInTheDocument();
    const box = c.getByLabelText("Your caption");
    expect(box).toHaveValue("My evening");
    await userEvent.clear(box);
    await userEvent.type(box, "#ad My evening");
    await userEvent.click(c.getByRole("button", { name: "Send my draft" }));
    await waitFor(() => expect(sent).toEqual([["/api/v1/my-offers/o1/steps", { action: "draft", caption: "#ad My evening", media_url: null }]]));
  });

  it("offers no buttons when the time is over or the campaign stands still, and adds up the money", async () => {
    open([offer({ offer_expires_at: "2020-01-01T00:00:00Z" }), offer({ id: "o2", campaign: "Paused one", status: "approved", open: false, pay_minor: 10000 }), offer({ id: "o3", campaign: "Done one", status: "paid", pay_minor: 20000 }), offer({ id: "o4", campaign: "Busy one", status: "submitted", pay_minor: 5000 })]);
    expect((await card()).queryByRole("button", { name: /Yes/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Send the link" })).not.toBeInTheDocument();
    expect(screen.getByText(/paused or has ended/)).toBeInTheDocument();
    expect(screen.getByText("Earned").nextSibling).toHaveTextContent("₹200.00");
    expect(screen.getByText("Not earned yet").nextSibling).toHaveTextContent("₹50.00");
  });

  it("connects a creator's account from the link and opens their offers", async () => {
    sessionStorage.setItem("invitation", "t".repeat(64));
    const sent = open([], "/join", "DEMO Asha");
    expect(await screen.findByRole("heading", { name: "Are you DEMO Asha?" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Yes, connect my account" }));
    expect(await screen.findByText(/No offers yet/)).toBeInTheDocument();
    expect(sent).toEqual([["/api/v1/team/join", { token: "t".repeat(64) }]]);
  });
});
