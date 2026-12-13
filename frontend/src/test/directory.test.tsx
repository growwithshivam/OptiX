import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { keepInvite, takeInvite } from "../lib/invite";
import { makeQueryClient } from "../query";

const json = (body: unknown, status = 200) => new Response(status === 204 ? null : JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const CREATOR = {
  id: "c1", display_name: "Asha Rao", city: "Pune", state: "Maharashtra", languages: ["hi"], niches: ["food"], followers: 12500, tier: "micro",
  rate_min_minor: 500000, rate_max_minor: 800000, status: "pending_review", consent_basis: null, consent_at: null, demo: false,
  accounts: [{ platform: "instagram", handle: "asha.cooks", followers: 12500 }], has_phone: true, has_email: false, created_at: "2026-12-13T00:00:00Z", updated_at: "2026-12-13T00:00:00Z",
};

type Call = { method: string; path: string; body: any }; // eslint-disable-line @typescript-eslint/no-explicit-any
function open(path: string, me: object, answer: (c: Call) => Response | undefined) {
  const calls: Call[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const c = { method: init?.method ?? "GET", path: String(input), body: init?.body ? JSON.parse(String(init.body)) : undefined };
    calls.push(c);
    if (c.path === "/api/v1/me")
      return json({ workspace_id: "w1", user_id: "u1", role: "owner", duties: [], brands: [], mock_providers: true, local_editor: false, person: null, workspaces: [], ...me });
    return answer(c) ?? json({ items: [] });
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
const page = { items: [CREATOR], total: 1, limit: 50, offset: 0, all: 1, waiting: 1, demo: 0, cities: ["Pune"], languages: ["hi"], niches: ["food"] };
const listed = (c: Call) => (c.method === "GET" && c.path.startsWith("/api/v1/creator-directory?") ? json(page) : undefined);

beforeEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});

describe("creator directory", () => {
  it("shows contact details only when asked, and approves only with consent", async () => {
    const user = userEvent.setup();
    const calls = open("/directory", {}, (c) => {
      if (c.path.endsWith("/contact")) return json({ phone: "+919876543210", email: null });
      if (c.method === "PATCH") return json({ ...CREATOR, status: "active" });
      return listed(c);
    });
    await user.click(await screen.findByRole("button", { name: "Open Asha Rao" }));
    const panel = await screen.findByRole("dialog", { name: "Asha Rao" });
    expect(calls.some((c) => c.path.endsWith("/contact"))).toBe(false);
    await user.click(within(panel).getByRole("button", { name: "Show contact details" }));
    expect(await within(panel).findByRole("link", { name: "+919876543210" })).toHaveAttribute("href", "tel:+919876543210");
    const approve = within(panel).getByRole("button", { name: "Approve for campaigns" });
    expect(approve).toBeDisabled();
    await user.type(within(panel).getByLabelText("How did they agree to be contacted?"), "Signed form");
    await user.click(approve);
    await waitFor(() => expect(calls.find((c) => c.method === "PATCH")?.body).toEqual({ status: "active", consent_basis: "Signed form" }));
  });

  it("offers an editor without the duty nothing the server would refuse", async () => {
    const user = userEvent.setup();
    open("/directory", { role: "editor" }, listed);
    await user.click(await screen.findByRole("button", { name: "Open Asha Rao" }));
    expect(await screen.findByText(/need the Creator Ops duty/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Show contact details" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Import creators" })).toBeNull();
    // Closing puts the keyboard back on the row it came from.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.getByRole("button", { name: "Open Asha Rao" })).toHaveFocus());
  });

  it("imports a file with the columns the person chose", async () => {
    const user = userEvent.setup();
    const calls = open("/directory/import", {}, (c) => {
      if (c.path.endsWith("/preview")) {
        const m = c.body.mapping ?? { 0: "name", 1: "instagram" };
        return json({ rows: 2, usable: 2, repeated: 0, notes: [], columns: ["Name", "Insta", "Reach"].map((name, index) => ({ index, name, filled: 2, field: m[index] ?? null })) });
      }
      if (c.method === "POST") return json({ id: "i1", filename: "list.csv", inserted: 1, merged: 0, rejected: 1, problems: [{ row: 2, rejected: true, notes: ["no name"] }] }, 201);
      return undefined;
    });
    await user.upload(await screen.findByLabelText("Creator list"), new File(["Name,Insta,Reach\nA,a,1\n,b,2"], "list.csv", { type: "text/csv" }));
    await user.selectOptions(await screen.findByLabelText("Reach is saved as"), "instagram_followers");
    await user.click(await screen.findByRole("button", { name: "Import 2 rows" }));
    expect(await screen.findByText(/1 new, 0 already here, 1 left out/)).toBeInTheDocument();
    expect(calls.find((c) => c.method === "POST" && c.path.endsWith("/imports"))?.body).toMatchObject({
      filename: "list.csv", demo: false, consent_basis: null, mapping: { 0: "name", 1: "instagram", 2: "instagram_followers" },
    });
  });
});

describe("team", () => {
  it("shows an invitation link once, with its secret after the #", async () => {
    const user = userEvent.setup();
    const calls = open("/team", {}, (c) => {
      if (c.path === "/api/v1/team") return json({ members: [{ user_id: "u1", name: "Asha", email: null, role: "owner", duties: [], created_at: "2026-12-13T00:00:00Z" }], invitations: [] });
      if (c.method === "POST") return json({ id: "i", token: "s3cret", expires_at: "2026-12-20T00:00:00Z" }, 201);
      return undefined;
    });
    await user.type(await screen.findByLabelText("Who is it for?"), "Meera");
    await user.click(screen.getByRole("checkbox", { name: /Creator Ops/ }));
    await user.click(screen.getByRole("button", { name: "Make an invitation link" }));
    expect(await screen.findByLabelText("Invitation link")).toHaveValue(`${location.origin}/join#s3cret`);
    expect(calls.find((c) => c.method === "POST")?.body).toEqual({ note: "Meera", role: "editor", duties: ["creator_ops"] });
  });

  it("keeps the invitation through sign-in and joins only after a yes", async () => {
    history.replaceState(null, "", "/join#s3cret");
    keepInvite();
    expect([location.hash, takeInvite()]).toEqual(["", "s3cret"]);
    history.replaceState(null, "", "/");
    const user = userEvent.setup();
    const calls = open("/join", {}, (c) => {
      if (c.path.endsWith("/join/preview")) return json({ workspace: "Dev Workspace", role: "editor", duties: [] });
      if (c.path.endsWith("/join")) return json({ workspace_id: "w2" });
      return undefined;
    });
    const yes = await screen.findByRole("button", { name: "Join Dev Workspace" });
    expect(calls.some((c) => c.path.endsWith("/team/join"))).toBe(false);
    await user.click(yes);
    await waitFor(() => expect(takeInvite()).toBe(""));
    expect(calls.find((c) => c.path.endsWith("/team/join"))?.body).toEqual({ token: "s3cret" });
  });
});
