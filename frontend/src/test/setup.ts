import "@testing-library/jest-dom/vitest";
import { cleanup, configure } from "@testing-library/react";
import { afterEach, vi } from "vitest";

// Pages load as separate chunks, so the first render of a page waits for an import.
configure({ asyncUtilTimeout: 10000 });
// jsdom has no layout, so scrolling is a no-op rather than a "not implemented" error.
window.scrollTo = () => {};

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  localStorage.clear();
});
