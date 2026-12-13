import type { components } from "./schema";

export type Job = components["schemas"]["Job"];
export type JobDetail = components["schemas"]["JobDetail"];
export type JobPage = components["schemas"]["JobPage"];
export type JobStatus = components["schemas"]["JobStatus"];
export type Task = components["schemas"]["Task"];
export type Asset = components["schemas"]["Asset"];
export type CreateJobRequest = components["schemas"]["CreateJobRequest"];
export type Usage = components["schemas"]["Usage"];
export type Me = components["schemas"]["Me"];
export type AccountType = components["schemas"]["AccountType"];
export type JobEvent = components["schemas"]["JobEvent"];
export type Controls = components["schemas"]["Controls"];
export type ApprovalRequest = components["schemas"]["ApprovalRequest"];
export type ResultContract = components["schemas"]["ResultContract"];
export type ContractSpec = components["schemas"]["ContractSpec"];
export type OptimizationCycle = components["schemas"]["OptimizationCycle"];
export type Verification = components["schemas"]["Verification"];
export type AgentRun = components["schemas"]["AgentRun"];
export type Agent = components["schemas"]["Agent"];
export type AgentVersion = components["schemas"]["AgentVersion"];
export type Topic = components["schemas"]["Topic"];
export type CalendarEntry = components["schemas"]["CalendarEntry"];
export type LedgerRow = components["schemas"]["LedgerRow"];
export type ChannelAccount = components["schemas"]["ChannelAccount"];
export type PostItem = components["schemas"]["PostItem"];
export type PostAnalytics = components["schemas"]["PostAnalytics"];
export type StyleKit = components["schemas"]["StyleKit"];
export type Creator = components["schemas"]["Creator"];
export type ActivityEvent = components["schemas"]["ActivityEvent"];
export type JobComment = components["schemas"]["JobComment"];
export type ProviderStatus = components["schemas"]["ProviderStatus"];
export type CreatorInput = components["schemas"]["CreatorInput"];
export type Guidelines = components["schemas"]["Guidelines"];
export type GuidelinesInput = components["schemas"]["GuidelinesInput"];
export type Skill = components["schemas"]["Skill"];
export type SkillRun = components["schemas"]["SkillRun"];
export type EditorParams = components["schemas"]["EditorParams"];
export type CreateSkillRunRequest = components["schemas"]["CreateSkillRunRequest"];

export const PLATFORM: Record<string, string> = {
  youtube: "YouTube",
  instagram: "Instagram",
  linkedin: "LinkedIn",
  facebook: "Facebook",
  tiktok: "TikTok",
  web: "Web",
};

export class ApiError extends Error {
  constructor(
    public status: number,
    public code: string,
    message: string,
  ) {
    super(message);
  }
}

/** Requests carry the sign-in cookie, which the browser adds by itself. */
export async function api<T>(path: string, init: RequestInit = {}): Promise<T> {
  const res = await fetch(path, {
    ...init,
    headers: {
      "content-type": "application/json",
      ...(init.headers ?? {}),
    },
  });
  if (!res.ok) {
    let code = "http_error";
    let message = `${res.status} ${res.statusText}`;
    try {
      const body = await res.json();
      code = body?.error?.code ?? code;
      message = body?.error?.message ?? message;
    } catch {
      /* non-JSON error body */
    }
    throw new ApiError(res.status, code, message);
  }
  return (res.status === 204 ? undefined : await res.json()) as T;
}

export const endpoints = {
  me: () => api<Me>("/api/v1/me"),
  saveAccountType: (account_type: AccountType) =>
    api<{ account_type: AccountType }>("/api/v1/account", { method: "PUT", body: JSON.stringify({ account_type }) }),
  claimWorkspace: (token: string) =>
    api<{ workspace_id: string }>("/api/v1/workspaces/claim", { method: "POST", body: JSON.stringify({ token }) }),
  switchWorkspace: (id: string) => api<{ workspace_id: string }>(`/api/v1/workspaces/${id}/activate`, { method: "POST" }),
  usage: () => api<Usage>("/api/v1/usage"),
  assetUrl: (jobId: string, assetId: string) =>
    api<{ asset_id: string; kind: string; mime: string; url: string; expires_at: string }>(
      `/api/v1/jobs/${jobId}/assets/${assetId}/url`,
    ),
  listJobs: (limit = 20, offset = 0, creatorId = "") =>
    api<JobPage>(`/api/v1/jobs?limit=${limit}&offset=${offset}${creatorId ? `&creator_id=${creatorId}` : ""}`),
  getJob: (id: string) => api<JobDetail>(`/api/v1/jobs/${id}`),
  createJob: (body: CreateJobRequest) =>
    api<{ job_id: string; status: JobStatus; job: Job }>("/api/v1/jobs", { method: "POST", body: JSON.stringify(body) }),
  cancel: (id: string) => api<Job>(`/api/v1/jobs/${id}/cancel`, { method: "POST" }),
  retry: (id: string) => api<Job>(`/api/v1/jobs/${id}/retry`, { method: "POST" }),
  approve: (id: string, version: number, artifact_hash: string) =>
    api<Job>(`/api/v1/jobs/${id}/approve`, { method: "POST", body: JSON.stringify({ version, artifact_hash }) }),
  reject: (id: string, version: number, artifact_hash: string, reason: string) =>
    api<Job>(`/api/v1/jobs/${id}/reject`, {
      method: "POST",
      body: JSON.stringify({ version, artifact_hash, reason }),
    }),
  revise: (id: string, from_stage: string) =>
    api<Job>(`/api/v1/jobs/${id}/revise`, { method: "POST", body: JSON.stringify({ from_stage }) }),
  approvals: () => api<{ items: Job[] }>("/api/v1/approvals"),
  // Governance (ADR 0004)
  controls: () => api<Controls>("/api/v1/controls"),
  setStop: (stop: boolean, reason: string) =>
    api<Controls>("/api/v1/controls/emergency-stop", { method: "POST", body: JSON.stringify({ stop, reason }) }),
  setAutonomy: (autonomy_level: number) =>
    api<Controls>("/api/v1/controls/autonomy", { method: "PUT", body: JSON.stringify({ autonomy_level }) }),
  approvalRequests: () => api<{ items: ApprovalRequest[] }>("/api/v1/approval-requests"),
  resolveRequest: (id: string, decision: "approved" | "rejected", action_digest: string, reason?: string) =>
    api<ApprovalRequest>(`/api/v1/approval-requests/${id}/resolve`, {
      method: "POST",
      body: JSON.stringify({ decision, action_digest, reason }),
    }),
  // Result contracts (ADR 0005)
  contracts: () => api<{ items: ResultContract[] }>("/api/v1/results"),
  contract: (id: string) => api<ResultContract>(`/api/v1/results/${id}`),
  createContract: (title: string, spec: ContractSpec) =>
    api<ResultContract>("/api/v1/results", { method: "POST", body: JSON.stringify({ title, spec }) }),
  approveContract: (id: string, version: number) =>
    api<ResultContract>(`/api/v1/results/${id}/approve`, { method: "POST", body: JSON.stringify({ version }) }),
  contractAction: (id: string, action: "start" | "pause" | "resume" | "cancel") =>
    api<ResultContract>(`/api/v1/results/${id}/${action}`, { method: "POST" }),
  verifyContract: (id: string) => api<Verification>(`/api/v1/results/${id}/verification`, { method: "POST" }),
  optimizations: (id: string) => api<{ items: OptimizationCycle[] }>(`/api/v1/results/${id}/optimizations`),
  optimize: (id: string) => api<OptimizationCycle>(`/api/v1/results/${id}/optimize`, { method: "POST" }),
  // Supervisor and agents (ADR 0002/0003)
  runs: () => api<{ items: AgentRun[] }>("/api/v1/agent-runs"),
  run: (id: string) => api<AgentRun>(`/api/v1/agent-runs/${id}`),
  cancelRun: (id: string) => api<AgentRun>(`/api/v1/agent-runs/${id}/cancel`, { method: "POST" }),
  agents: () => api<{ items: Agent[] }>("/api/v1/agents"),
  // Discovery, calendar and budget (ADR 0006)
  topics: (status?: string) => api<{ items: Topic[] }>(`/api/v1/topics${status ? `?status=${status}` : ""}`),
  setTopic: (id: string, action: "reject" | "restore") => api<Topic>(`/api/v1/topics/${id}/${action}`, { method: "POST" }),
  calendar: (from: string, to: string) => api<{ items: CalendarEntry[] }>(`/api/v1/calendar?from=${from}&to=${to}`),
  planWeek: (brand_id: string, week_start: string, slots: number) =>
    api<{ items: CalendarEntry[] }>("/api/v1/calendar/plan", {
      method: "POST",
      body: JSON.stringify({ brand_id, week_start, slots }),
    }),
  removeEntry: (id: string) => api<void>(`/api/v1/calendar/${id}`, { method: "DELETE" }),
  entryToJob: (id: string) => api<CalendarEntry>(`/api/v1/calendar/${id}/job`, { method: "POST" }),
  ledger: () => api<{ items: LedgerRow[] }>("/api/v1/ledger"),
  // Publishing (ADR 0007): mock channels only until live OAuth is approved
  channels: () => api<{ items: ChannelAccount[] }>("/api/v1/channels"),
  createChannel: (platform: string, label: string) =>
    api<ChannelAccount>("/api/v1/channels", { method: "POST", body: JSON.stringify({ platform, label, mode: "mock" }) }),
  posts: (jobId: string) => api<{ items: PostItem[] }>(`/api/v1/jobs/${jobId}/posts`),
  schedulePost: (jobId: string, account_id: string, scheduled_at: string, trial = false) =>
    api<PostItem>(`/api/v1/jobs/${jobId}/posts`, {
      method: "POST",
      body: JSON.stringify({ account_id, scheduled_at, trial }),
    }),
  cancelPost: (id: string) => api<PostItem>(`/api/v1/posts/${id}/cancel`, { method: "POST" }),
  // Analytics (ADR 0008): mock metrics only until live OAuth is approved
  analytics: (creatorId = "") => api<{ items: PostAnalytics[] }>(`/api/v1/analytics${creatorId ? `?creator_id=${creatorId}` : ""}`),
  // Style kits (slice R3)
  styleKits: () => api<{ items: StyleKit[] }>("/api/v1/style-kits"),
  saveStyleKit: (body: { name: string; theme: string; pace: number; text_density: string; elements: string[] }) =>
    api<StyleKit>("/api/v1/style-kits", { method: "POST", body: JSON.stringify(body) }),
  // Creators (ADR 0013)
  comments: (jobId: string) => api<{ items: JobComment[] }>(`/api/v1/jobs/${jobId}/comments`),
  addComment: (jobId: string, body: string) =>
    api<JobComment>(`/api/v1/jobs/${jobId}/comments`, { method: "POST", body: JSON.stringify({ body }) }),
  providers: () => api<{ items: ProviderStatus[]; mock_providers: boolean }>("/api/v1/providers"),
  activity: (limit = 20) => api<{ items: ActivityEvent[] }>(`/api/v1/activity?limit=${limit}`),
  creators: () => api<{ items: Creator[] }>("/api/v1/creators"),
  createCreator: (body: CreatorInput) => api<Creator>("/api/v1/creators", { method: "POST", body: JSON.stringify(body) }),
  updateCreator: (id: string, body: CreatorInput) =>
    api<Creator>(`/api/v1/creators/${id}`, { method: "PATCH", body: JSON.stringify(body) }),
  setCreatorBudget: (id: string, monthly_budget_minor: number | null) =>
    api<Creator>(`/api/v1/creators/${id}/budget`, { method: "PUT", body: JSON.stringify({ monthly_budget_minor }) }),
  guidelines: (creatorId: string) => api<{ items: Guidelines[] }>(`/api/v1/creators/${creatorId}/guidelines`),
  saveGuidelines: (creatorId: string, body: GuidelinesInput) =>
    api<Guidelines>(`/api/v1/creators/${creatorId}/guidelines`, { method: "POST", body: JSON.stringify(body) }),
  // Skill agents, Creator Editor and Opti Brain (ADR 0012)
  skills: () => api<{ items: Skill[] }>("/api/v1/skills"),
  /** A review render as a blob, so a refusal can be explained instead of showing an empty player. */
  editorPreview: async (creator: string, project: string, file: string) => {
    const res = await fetch(`/api/v1/editor/preview?${new URLSearchParams({ creator, project, file })}`);
    if (!res.ok) throw new Error(res.status === 404 ? "That file is no longer in review. Scan again." : `Could not load the video (${res.status}).`);
    return res.blob();
  },
  skillRuns: (skill?: string, creatorId = "") => {
    const q = new URLSearchParams();
    if (skill) q.set("skill", skill);
    if (creatorId) q.set("creator_id", creatorId);
    const qs = q.toString();
    return api<{ items: SkillRun[] }>(`/api/v1/skill-runs${qs ? `?${qs}` : ""}`);
  },
  runSkill: (body: CreateSkillRunRequest) =>
    api<SkillRun>("/api/v1/skill-runs", { method: "POST", body: JSON.stringify(body) }),
  versionAgent: (id: string, spec: Omit<AgentVersion, "id" | "version" | "capability" | "released" | "created_at">) =>
    api<Agent>(`/api/v1/agents/${id}`, { method: "PATCH", body: JSON.stringify(spec) }),
};

/** Pipeline stages in order, with the words an operator uses for them. */
export const STAGES = [
  { id: "research", name: "Research", doing: "Researching" },
  { id: "script", name: "Script", doing: "Writing the script" },
  { id: "storyboard", name: "Storyboard", doing: "Storyboarding" },
  { id: "assets", name: "Voice and visuals", doing: "Making voice and visuals" },
  { id: "render", name: "Render", doing: "Rendering" },
  { id: "qc", name: "Quality check", doing: "Checking quality" },
] as const;

export function stageName(id: string): string {
  if (id.startsWith("skill:")) return "on request";
  return STAGES.find((s) => s.id === id)?.name ?? id;
}

const STATUS_TEXT: Record<string, string> = {
  DRAFT: "Draft",
  AWAITING_APPROVAL: "Waiting for review",
  APPROVED: "Approved",
  SCHEDULED: "Scheduled",
  PUBLISHED: "Published",
  FAILED: "Failed",
  CANCELLED: "Cancelled",
  REVISION_REQUIRED: "Changes requested",
  PUBLISH_UNKNOWN: "Publish result unknown",
};

/** Human label for a job status ("SCRIPT" -> "Writing the script"). */
export function statusText(status: string): string {
  return STATUS_TEXT[status] ?? STAGES.find((s) => s.id === status.toLowerCase())?.doing ?? status;
}

/** Format minor units (paise) as INR. */
export function inr(minor: number): string {
  return new Intl.NumberFormat("en-IN", { style: "currency", currency: "INR" }).format(minor / 100);
}

/** Store UTC, display IST. */
export function ist(iso: string): string {
  return new Intl.DateTimeFormat("en-IN", {
    timeZone: "Asia/Kolkata",
    dateStyle: "medium",
    timeStyle: "medium",
  }).format(new Date(iso));
}
