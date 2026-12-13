import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { RetentionCard, type Retention } from "../components/RetentionCard";

const R: Retention = {
  model: "heuristic-v1",
  calibrated: false,
  score: 72,
  avg_watch_seconds: 9.4,
  duration_seconds: 13.2,
  curve: [100, 98.5, 97, 90.2, 84, 80],
  fixes: [
    { at_seconds: 0, issue: "Hook lands at 4.1s, after 3s", fix: "Shorten the first line" },
    { at_seconds: 8.4, issue: "Long scene (9.0s) without a visual change", fix: "Add a cut" },
  ],
  warn_below: 60,
  below_threshold: false,
};

describe("RetentionCard", () => {
  it("shows the score, the uncalibrated label and the curve's summary", () => {
    render(<RetentionCard retention={R} />);
    expect(screen.getByText("72")).toBeInTheDocument();
    expect(screen.getByText(/estimate, uncalibrated/i)).toBeInTheDocument();
    expect(screen.getByRole("img", { name: /average watch 9\.4s of 13\.2s/i })).toBeInTheDocument();
  });

  it("lists fixes pinned to the second they apply", () => {
    render(<RetentionCard retention={R} />);
    expect(screen.getByText("0:00").closest("li")).toHaveTextContent("Hook lands at 4.1s");
    expect(screen.getByText("0:08").closest("li")).toHaveTextContent("Add a cut");
  });

  it("flags a score below the threshold as a warning", () => {
    render(<RetentionCard retention={{ ...R, score: 41, below_threshold: true }} />);
    expect(screen.getByText(/below 60/i)).toBeInTheDocument();
  });

  it("says when there is nothing to fix", () => {
    render(<RetentionCard retention={{ ...R, fixes: [] }} />);
    expect(screen.getByText(/no pacing fixes/i)).toBeInTheDocument();
  });
});
