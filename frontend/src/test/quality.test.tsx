import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { makeQueryClient } from "../query";

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const at = "2026-12-13T00:00:00Z";
const check = (passed: number) => ({ id: `c${passed}`, total: 8, finished: 8, passed, simulated: true, cost_minor: 0, created_at: at, finished_at: at });
const version = (v: object) => ({ version: 1, prompt_version: 1, allowed_tools: ["llm.text"], enabled: true, created_at: at, in_use: false, released: true, check: null, not_yet: null, ...v });

function open(path: string, role: string, answers: Record<string, unknown>) {
  const posts: string[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const p = String(input);
    if (init?.method === "POST") {
      posts.push(p);
      return new Response(null, { status: 204 });
    }
    if (p === "/api/v1/me") return json({ workspace_id: "w1", user_id: "u1", role, duties: [], brands: [], mock_providers: true, local_editor: false, demo_inbox: false, person: null, workspaces: [] });
    return json(answers[p] ?? { items: [] });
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
const quality = (versions: object[]) => ({ "/api/v1/agents/a1/quality": { id: "a1", slug: "ig-caption", name: "Caption", prompt_id: "skill-ig-caption", prompts: 2, cases: [{ key: "k", name: "Keeps to five hashtags" }], versions } });

describe("agent quality", () => {
  it("says why a worse version cannot go live, and lets a good one go live after a yes", async () => {
    const posts = open("/agents/a1", "owner", quality([
      version({ version: 3, prompt_version: 2, released: false, check: check(8) }),
      version({ version: 2, prompt_version: 2, allowed_tools: [], released: false, check: check(4), not_yet: "It passed 4 of 8 cases; the version in use passed 8." }),
      version({ version: 1, in_use: true, check: check(8) }),
    ]));
    const bad = await screen.findByRole("listitem", { name: "Version 2" });
    expect(bad).toHaveTextContent("Cannot go live yet. It passed 4 of 8 cases");
    expect(within(bad).queryByRole("button", { name: "Use this version" })).not.toBeInTheDocument();
    const good = screen.getByRole("listitem", { name: "Version 3" });
    expect(good).toHaveTextContent("Placeholder text");
    await userEvent.click(within(good).getByRole("button", { name: "Use this version" }));
    expect(posts).toEqual([]);
    await userEvent.click(await screen.findByRole("button", { name: "Use it" }));
    await waitFor(() => expect(posts).toEqual(["/api/v1/agents/a1/versions/3/use"]));
  });

  it("gives a viewer the scores and no buttons", async () => {
    open("/agents/a1", "viewer", quality([version({ version: 2, released: true, check: check(8) }), version({ in_use: true, prompt_version: 2 })]));
    await screen.findByRole("listitem", { name: "Version 2" });
    expect(screen.queryByRole("button", { name: /Check|Go back|Try prompt/ })).not.toBeInTheDocument();
  });

  it("shows the share of decisions that went against the agent, and none when nothing was decided", async () => {
    open("/approval-log", "viewer", {
      "/api/v1/approval-log?days=30": { days: 30, decided: 4, reversed: 1, override_rate: 25, items: [{ kind: "video", title: "Dry skin, version 2", outcome: "rejected", reason: "Wrong price", decided_by: "Asha", at, link: "/jobs/j1" }] },
      "/api/v1/approval-log?days=90": { days: 90, decided: 0, reversed: 0, override_rate: null, items: [] },
    });
    expect(await screen.findByText(/People went against the agent in 1 of 4 decisions/)).toHaveTextContent("25%");
    expect(screen.getByText("Reason: Wrong price")).toBeInTheDocument();
    await userEvent.selectOptions(screen.getByLabelText("Period"), "90");
    expect(await screen.findByText(/no rate yet/)).toBeInTheDocument();
  });
});
