import { describe, expect, it } from "vitest";
import { safeHref } from "../lib/utils";

describe("safeHref", () => {
  it("keeps http(s) links and drops script or odd schemes", () => {
    expect(safeHref("https://example.com/a")).toBe("https://example.com/a");
    expect(safeHref("HTTP://example.com")).toBe("HTTP://example.com");
    expect(safeHref("javascript:alert(1)")).toBeUndefined();
    expect(safeHref(" javascript:alert(1)")).toBeUndefined();
    expect(safeHref("data:text/html,x")).toBeUndefined();
    expect(safeHref(undefined)).toBeUndefined();
  });
});
