import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { subscribeJobEvents } from "../api/sse";
import { ErrorBoundary } from "../components/ErrorBoundary";
import { messageOf, notify } from "../lib/notify";
import { makeQueryClient, shouldRetry } from "../query";
import { newVideo } from "../schemas/newVideo";
import { useUi } from "../stores/ui";

afterEach(() => vi.useRealTimers());

describe("error messages", () => {
  it("uses the server's message for an API error and a plain one for anything else", () => {
    expect(messageOf(new ApiError(402, "budget_exceeded", "monthly cap is used up"))).toBe("monthly cap is used up");
    // No stack traces or internals reach a person.
    expect(messageOf(new TypeError("Cannot read properties of undefined (reading 'x')"))).toBe("Something went wrong. Try again.");
    expect(messageOf(new TypeError("Failed to fetch"))).toBe("Can't reach the server. Check your connection and try again.");
  });
});

describe("retry policy", () => {
  it("never retries what the server refused, and retries a network failure once", () => {
    expect(shouldRetry(0, new ApiError(404, "not_found", "nope"))).toBe(false);
    expect(shouldRetry(0, new ApiError(403, "forbidden", "no"))).toBe(false);
    expect(shouldRetry(0, new ApiError(503, "http_error", "down"))).toBe(true);
    expect(shouldRetry(0, new TypeError("Failed to fetch"))).toBe(true);
    expect(shouldRetry(1, new TypeError("Failed to fetch"))).toBe(false);
  });

  it("is what the app's query client uses", () => {
    expect(makeQueryClient().getDefaultOptions().queries?.retry).toBe(shouldRetry);
  });
});

describe("action feedback", () => {
  it("toasts a named success, and a failure only when the page does not show it", async () => {
    const ok = vi.spyOn(notify, "success").mockImplementation(() => "");
    const bad = vi.spyOn(notify, "error").mockImplementation(() => "");
    const run = (mutationFn: () => Promise<unknown>, meta: Record<string, unknown>) =>
      makeQueryClient().getMutationCache().build(makeQueryClient(), { mutationFn, meta }).execute(undefined).catch(() => {});
    await run(async () => 1, { success: "Saved" });
    expect(ok).toHaveBeenCalledWith("Saved");
    await run(async () => Promise.reject(new Error("x")), {});
    expect(bad).not.toHaveBeenCalled();
    await run(async () => Promise.reject(new Error("x")), { toastError: true });
    expect(bad).toHaveBeenCalledTimes(1);
  });
});

describe("ErrorBoundary", () => {
  function Boom({ on }: { on: { broken: boolean } }): never | string {
    if (on.broken) throw new Error("secret internal detail");
    return "Recovered";
  }

  it("keeps the page usable when one part crashes, and lets you try again", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const on = { broken: true };
    render(
      <ErrorBoundary what="this page">
        <Boom on={on} />
      </ErrorBoundary>,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("Something went wrong showing this page.");
    expect(screen.queryByText(/secret internal detail/)).not.toBeInTheDocument();
    on.broken = false;
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(screen.getByText("Recovered")).toBeInTheDocument();
  });
});

describe("job events", () => {
  it("stops reconnecting when the server says the video is not there", async () => {
    vi.useFakeTimers();
    const fetchMock = vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response("", { status: 404 }));
    const stop = subscribeJobEvents("missing", () => {}, () => {});
    await vi.advanceTimersByTimeAsync(60000);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    stop();
  });

  it("keeps reconnecting after a server fault", async () => {
    vi.useFakeTimers();
    const fetchMock = vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response("", { status: 503 }));
    const stop = subscribeJobEvents("j1", () => {}, () => {});
    await vi.advanceTimersByTimeAsync(4000);
    expect(fetchMock.mock.calls.length).toBeGreaterThan(1);
    stop();
  });
});

describe("ui store", () => {
  it("remembers whether the sidebar is collapsed", async () => {
    expect(useUi.getState().railCollapsed).toBe(false);
    useUi.getState().toggleRail();
    expect(useUi.getState().railCollapsed).toBe(true);
    await waitFor(() => expect(localStorage.getItem("optix.ui")).toContain('"railCollapsed":true'));
    useUi.getState().toggleRail();
  });
});

describe("new video schema", () => {
  const ok = { topic: "  Sleep debt myths  ", target_seconds: 45, language: "en", platforms: ["youtube"], style_kit_id: "" };

  it("trims the topic and accepts a valid form", () => {
    expect(newVideo.parse(ok).topic).toBe("Sleep debt myths");
  });

  it("refuses what the API would refuse", () => {
    expect(newVideo.safeParse({ ...ok, topic: " ab " }).success).toBe(false);
    expect(newVideo.safeParse({ ...ok, target_seconds: 14 }).success).toBe(false);
    expect(newVideo.safeParse({ ...ok, target_seconds: 45.5 }).success).toBe(false);
    expect(newVideo.safeParse({ ...ok, platforms: ["tiktok"] }).success).toBe(false);
  });
});
