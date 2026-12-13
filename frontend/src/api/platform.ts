import { api, type Me } from "./client";
import type { components } from "./schema";

type S = components["schemas"];
export type DashboardRole = S["DashboardRole"];
export type Dashboard = S["Dashboard"];
export type Kpi = S["Kpi"];
export type DemoAsk = S["DemoAsk"];
export type DemoRequest = S["DemoRequest"];
export type DemoStatus = S["DemoStatus"];
export type AgentQuality = S["AgentQuality"];
export type AgentCheckDetail = S["AgentCheckDetail"];
export type ApprovalLog = S["ApprovalLog"];

const send = (method: string, path: string, body?: unknown) => api<void>(`/api/v1${path}`, { method, body: body === undefined ? undefined : JSON.stringify(body) });

/** The roles of Optivon AIx, and what each one's dashboard is for. */
export const ROLES: Record<DashboardRole, [name: string, about: string]> = {
  founder: ["Founder", "The whole business: output, cost, quality and what waits for you"],
  brand: ["Brand", "What a client gets: delivery, reach, leads and budget"],
  creator: ["Creator", "Your output: posts, deadlines, approvals and how people react"],
  creator_ops: ["Creator Ops", "Imports and reviews outside creators, and sees their contact details"],
  brand_growth: ["Brand Growth", "Client work: contracts, deliveries and decisions that are late"],
  marketer: ["Performance Marketer", "Leads, their cost, reach and experiments"],
  fde: ["Forward Deployed Engineer", "Getting clients to their first result, and keeping it running"],
  devops: ["DevOps", "Whether the pipeline works: failures, retries, waiting times and cost"],
};

/** The dashboards this person may open. The server decides; this only hides what it would refuse. */
export const rolesOf = (me: Me | undefined): DashboardRole[] => (!me ? [] : me.role === "owner" ? (Object.keys(ROLES) as DashboardRole[]) : me.duties);

export const platform = {
  dashboard: (role: DashboardRole, from: string, to: string, brand: string) =>
    api<Dashboard>(`/api/v1/dashboards/${role}?${new URLSearchParams({ from, to, ...(brand && { brand_id: brand }) })}`),
  targets: (metric: string) => api<S["KpiTargets"]>(`/api/v1/kpi-targets/${metric}`),
  setTarget: (metric: string, target: number, effective_from: string) => send("POST", `/kpi-targets/${metric}`, { target, effective_from }),
  quality: (agent: string) => api<AgentQuality>(`/api/v1/agents/${agent}/quality`),
  check: (agent: string, version: number) => send("POST", `/agents/${agent}/versions/${version}/check`),
  useVersion: (agent: string, version: number) => send("POST", `/agents/${agent}/versions/${version}/use`),
  checkDetail: (id: string) => api<AgentCheckDetail>(`/api/v1/agent-checks/${id}`),
  approvalLog: (days: number) => api<ApprovalLog>(`/api/v1/approval-log?days=${days}`),
  askDemo: (a: DemoAsk) => send("POST", "/demo-requests", a),
  demoRequests: () => api<{ items: DemoRequest[] }>("/api/v1/demo-requests"),
  moveDemo: (id: string, status: DemoStatus) => send("PATCH", `/demo-requests/${id}`, { status }),
  removeDemo: (id: string) => send("DELETE", `/demo-requests/${id}`),
};
