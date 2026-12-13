import { stageName } from "../api/client";

export type Failure = {
  why: string;
  next: string;
  /** False when the server cannot run the failed stage again. */
  retry: boolean;
  /** Where the next step happens. */
  link?: { to: string; label: string };
  code?: string;
  message?: string;
};

const INTEGRATIONS = { to: "/integrations", label: "Open Integrations" };
const AGENTS = { to: "/agents", label: "Open AI Agents" };

const TEMPORARY = {
  why: "A service we depend on was slow or did not answer.",
  next: "Wait a minute, then retry.",
};
const CONNECTION = {
  why: "The connection to an outside service is missing or was refused.",
  next: "Ask the workspace owner to check it, then retry.",
  link: INTEGRATIONS,
};
const BAD_ANSWER = {
  why: "The AI gave an answer we could not use.",
  next: "Retry once. If it fails again, make a new video with a simpler topic.",
};
const FILES = {
  why: "A picture, voice or video file for this video is missing or damaged.",
  next: "Retry once. If it fails again, make the video again.",
};

type Known = Omit<Failure, "retry" | "code" | "message">;

const KNOWN: Record<string, Known> = {
  budget_exhausted: {
    why: "The research service has no credits left.",
    next: "Ask the workspace owner to add credits or use practice research, then retry.",
    link: INTEGRATIONS,
  },
  insufficient_credits: {
    why: "The AI service has no credits left.",
    next: "Ask the workspace owner to add credits, then retry.",
    link: INTEGRATIONS,
  },
  no_evidence: {
    why: "Research found nothing useful about this topic.",
    next: "Make a new video with a wider or more common topic.",
  },
  tool_not_permitted: {
    why: "The agent for this step is not allowed to use a tool it needs.",
    next: "Allow the tool for that agent, then retry.",
    link: AGENTS,
  },
  qc_failed: {
    why: "The finished video did not pass the quality checks.",
    next: "Retry once. If it fails again, the technical details list what was wrong.",
  },
  lease_expired: {
    why: "The program doing this step stopped before it finished.",
    next: "Retry. If it happens again, ask the workspace owner to check that the workers are running.",
  },
  invalid_request: {
    why: "The AI service refused this request.",
    next: "Make a new video with a different topic or wording.",
  },
  ...Object.fromEntries(
    ["timeout", "network_error", "upstream_error", "rate_limited", "malformed_response", "vidiq_network", "vidiq_upstream", "subprocess_timeout"].map(
      (c) => [c, TEMPORARY],
    ),
  ),
  ...Object.fromEntries(["auth_error", "vidiq_auth", "not_implemented"].map((c) => [c, CONNECTION])),
  ...Object.fromEntries(["invalid_llm_output", "output_truncated", "invalid_output"].map((c) => [c, BAD_ANSWER])),
  ...Object.fromEntries(["missing_upstream", "missing_asset", "asset_corrupt", "bad_media"].map((c) => [c, FILES])),
};

/** What went wrong with a failed video, in plain words, and what to do about it. */
export function explainFailure(error: unknown): Failure {
  const e = (error ?? {}) as {
    code?: string;
    stage?: string;
    message?: string;
    detail?: { code?: string; message?: string };
  };
  const step = e.stage ? stageName(e.stage) : "a step";
  // A code at the top means the server stopped the video itself: no stage failed, so there is none to retry.
  if (e.code === "budget_exhausted")
    return {
      why: "This video spent its whole budget and was stopped before the next stage.",
      next: "Make it again with a higher budget.",
      retry: false,
      code: e.code,
    };
  if (e.code === "agent_cost_limit")
    return {
      why: `The ${step} step cost more than its agent may spend.`,
      next: "Raise that agent's limit, then make the video again.",
      link: AGENTS,
      retry: false,
      code: e.code,
    };
  if (e.code === "no_agent")
    return {
      why: `No agent is switched on for the ${step} step.`,
      next: "Switch one on, then retry.",
      link: AGENTS,
      retry: true,
      code: e.code,
    };
  const code = e.detail?.code ?? e.code;
  const known = code && Object.hasOwn(KNOWN, code) ? KNOWN[code] : undefined;
  return {
    ...(known ?? {
      why: "Something went wrong on our side.",
      next: "Retry once. If it fails again, send the technical details to the workspace owner.",
    }),
    retry: true,
    code,
    message: e.detail?.message ?? e.message,
  };
}
