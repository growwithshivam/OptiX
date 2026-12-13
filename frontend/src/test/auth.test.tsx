import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { safeNext } from "../api/auth";
import { makeQueryClient } from "../query";

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const ME = {
  workspace_id: "w1", user_id: "u", role: "owner", brands: [], mock_providers: true, local_editor: false,
  person: { name: "Asha Rao", email: "asha@example.com", account_type: "agency" },
  workspaces: [{ id: "w1", name: "Asha Rao workspace", role: "owner" }, { id: "w2", name: "Dev Workspace", role: "owner" }],
};

/** A small stand-in for the two servers: the session exists once someone signs in. */
function server({ signedIn = false, verified = true } = {}) {
  const calls: { path: string; body: unknown; init?: RequestInit }[] = [];
  let session = signedIn;
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const path = String(input);
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    calls.push({ path, body, init });
    if (path === "/api/auth/sign-in/email") {
      if (body.password !== "right-password") return json({ code: "INVALID_EMAIL_OR_PASSWORD", message: "x" }, 401);
      if (!verified) return json({ code: "EMAIL_NOT_VERIFIED", message: "x" }, 403);
      session = true;
      return json({});
    }
    if (path === "/api/auth/email-otp/verify-email") {
      if (body.otp !== "123456") return json({ code: "INVALID_OTP", message: "x" }, 400);
      session = true;
      return json({});
    }
    if (path === "/api/auth/get-session") return json(session ? { session: { token: "t1" } } : null);
    if (path === "/api/auth/sign-out") session = false;
    if (path.startsWith("/api/auth/")) return json({});
    if (!session) return json({ error: { code: "unauthorized", message: "missing or invalid credentials" } }, 401);
    if (path === "/api/v1/me") return json(ME);
    if (path.startsWith("/api/v1/workspaces/")) return json({ workspace_id: "w2" });
    return json({ items: [] });
  });
  return { calls, end: () => (session = false) };
}

function Where() {
  const { pathname, search } = useLocation();
  return <output data-testid="where">{pathname + search}</output>;
}
function open(path: string) {
  const qc = makeQueryClient();
  render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={[path]}>
        <App />
        <Where />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return qc;
}
const where = () => screen.getByTestId("where").textContent;

beforeEach(() => localStorage.clear());

describe("signing in", () => {
  it("sends a signed-out visitor to sign in, then back to the page they wanted", async () => {
    const { calls } = server();
    open("/topics?status=new");
    expect(await screen.findByRole("heading", { name: "Welcome back" })).toBeInTheDocument();
    expect(where()).toBe("/login?next=%2Ftopics%3Fstatus%3Dnew");
    await userEvent.type(screen.getByLabelText("Email"), "asha@example.com");
    await userEvent.type(screen.getByLabelText("Password"), "wrong-password");
    await userEvent.click(screen.getByRole("button", { name: "Sign in to dashboard" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("do not match an account");
    // A refused password is cleared, ready to type again; the email stays.
    expect(screen.getByLabelText("Password")).toHaveValue("");
    expect(screen.getByLabelText("Email")).toHaveValue("asha@example.com");
    await userEvent.type(screen.getByLabelText("Password"), "right-password");
    await userEvent.click(screen.getByRole("button", { name: "Sign in to dashboard" }));
    expect(await screen.findByRole("button", { name: "Account: Asha Rao" })).toBeInTheDocument();
    expect(where()).toBe("/topics?status=new");
    // The session is a cookie: no page script ever sends a token.
    expect(calls.every((c) => !new Headers(c.init?.headers).has("authorization"))).toBe(true);
  });

  it("creates an account and asks for the emailed code before letting anyone in", async () => {
    const { calls } = server();
    open("/register");
    await userEvent.type(await screen.findByLabelText("Full name"), "Asha Rao");
    // Nothing is chosen for them.
    expect(screen.getAllByRole("radio").map((r) => (r as HTMLInputElement).checked)).toEqual([false, false, false, false, false]);
    await userEvent.type(screen.getByLabelText("Email"), "Asha@Example.com");
    await userEvent.type(screen.getByLabelText("Password"), "short");
    await userEvent.click(screen.getByRole("button", { name: "Sign up free" }));
    expect(await screen.findByText("Use at least 8 characters.")).toBeInTheDocument();
    expect(screen.getByText("Choose one.")).toBeInTheDocument();
    expect(calls.filter((c) => c.path.includes("sign-up"))).toHaveLength(0);
    await userEvent.click(screen.getByRole("radio", { name: /Creator/ }));
    await userEvent.type(screen.getByLabelText("Password"), "-but-longer");
    await userEvent.click(screen.getByRole("button", { name: "Sign up free" }));
    await userEvent.type(await screen.findByLabelText("Code"), "000000");
    expect(calls.find((c) => c.path.includes("sign-up"))?.body).toMatchObject({ email: "asha@example.com" });
    await userEvent.click(screen.getByRole("button", { name: "Verify and continue" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("code is not right");
    await userEvent.clear(screen.getByLabelText("Code"));
    await userEvent.type(screen.getByLabelText("Code"), "123456");
    await userEvent.click(screen.getByRole("button", { name: "Verify and continue" }));
    expect(await screen.findByRole("button", { name: "Account: Asha Rao" })).toBeInTheDocument();
    expect(calls.find((c) => c.path === "/api/v1/account")?.body).toEqual({ account_type: "creator" });
  });

  it("tells an invited person about the invitation", async () => {
    sessionStorage.setItem("invitation", "s3cret");
    server();
    open("/login?next=%2Fjoin");
    expect(await screen.findByRole("heading", { level: 1, name: "You have an invitation" })).toBeInTheDocument();
    sessionStorage.clear();
  });

  it("sends a fresh code when the email was never verified", async () => {
    const { calls } = server({ verified: false });
    open("/login");
    await userEvent.type(await screen.findByLabelText("Email"), "asha@example.com");
    await userEvent.type(screen.getByLabelText("Password"), "right-password");
    await userEvent.click(screen.getByRole("button", { name: "Sign in to dashboard" }));
    expect(await screen.findByRole("heading", { name: "Check your email" })).toBeInTheDocument();
    expect(calls.some((c) => c.path.endsWith("/send-verification-otp"))).toBe(true);
  });

  it("resets a password with a code, without saying whether the account exists", async () => {
    const { calls } = server();
    open("/forgot-password");
    await userEvent.type(await screen.findByLabelText("Email"), "asha@example.com");
    await userEvent.click(screen.getByRole("button", { name: "Send the code" }));
    expect(await screen.findByText(/has an account, a code is on its way/)).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText("Code"), "123456");
    await userEvent.type(screen.getByLabelText("New password"), "brand-new-password");
    await userEvent.click(screen.getByRole("button", { name: "Change password" }));
    expect(await screen.findByRole("heading", { name: "Password changed" })).toBeInTheDocument();
    expect(calls.at(-1)?.body).toEqual({ email: "asha@example.com", otp: "123456", password: "brand-new-password" });
  });

  it("signs out, and shows the sign-in page when a session ends elsewhere", async () => {
    const srv = server({ signedIn: true });
    const qc = open("/topics");
    await screen.findByRole("button", { name: "Account: Asha Rao" });
    srv.end();
    await qc.invalidateQueries({ queryKey: ["controls"] });
    expect(await screen.findByRole("heading", { name: "Welcome back" })).toBeInTheDocument();
  });

  it("offers to connect the workspace this browser used before, then forgets its token", async () => {
    localStorage.setItem("contentos.apiToken", "old-token");
    const { calls } = server({ signedIn: true });
    open("/topics");
    await userEvent.click(await screen.findByRole("button", { name: "Connect it" }));
    await waitFor(() => expect(localStorage.getItem("contentos.apiToken")).toBeNull());
    expect(calls.find((c) => c.path.endsWith("/workspaces/claim"))?.body).toEqual({ token: "old-token" });
    await userEvent.click(await screen.findByRole("button", { name: "Account: Asha Rao" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: "Sign out" }));
    expect(await screen.findByRole("heading", { name: "Welcome back" })).toBeInTheDocument();
  });

  it("only returns to pages of this app", () => {
    expect(safeNext("/jobs?x=1")).toBe("/jobs?x=1");
    for (const bad of [null, "", "//evil.example", "/\\evil.example", "https://evil.example", "/login?next=/login"]) expect(safeNext(bad)).toBe("/");
  });
});
