import { api } from "./client";
import type { components } from "./schema";

type S = components["schemas"];
export type Source = S["Source"];
export type CreateSourceRequest = S["CreateSourceRequest"];
export type PatchSourceRequest = S["PatchSourceRequest"];
export type IngestionRun = S["IngestionRun"];
export type Opportunity = S["Opportunity"];
export type OpportunityDetail = S["OpportunityDetail"];
export type Outlier = S["Outlier"];
export type EvidenceItem = S["EvidenceItem"];
export type SearchRequest = S["SearchRequest"];
export type Idea = S["Idea"];
export type CreateIdeaRequest = S["CreateIdeaRequest"];
export type PatchIdeaRequest = S["PatchIdeaRequest"];
export type RemixPlan = S["RemixPlan"];
export type VariableName = keyof RemixPlan;
export type IdeaHistory = S["IdeaHistory"];
export type EditIdeaRequest = S["EditIdeaRequest"];
export type Breakdown = S["Breakdown"];
export type QueuedRun = S["QueuedRun"];
export type Alert = S["Alert"];
export type AlertRule = S["AlertRule"];
export type AlertRuleRequest = S["AlertRuleRequest"];
export type ExternalCreator = S["ExternalCreator"];
export type ConnectorHealth = S["ConnectorHealth"];
export type ClusterDetail = S["ClusterDetail"];
export type ContentDetail = S["ContentDetail"];
export type Collection = S["Collection"];
export type CollectionCategory = S["CollectionCategory"];
export type ScoredVideo = S["ScoredVideo"];
export type WeeklyReport = S["WeeklyReport"];
export type Cluster = { id: string; name: string; lifecycle: string; created_at: string; items: number };

const qs = (p: Record<string, string | undefined>) => {
  const q = new URLSearchParams(Object.entries(p).filter((e): e is [string, string] => !!e[1])).toString();
  return q ? `?${q}` : "";
};
const post = <T>(path: string, body?: unknown) =>
  api<T>(path, { method: "POST", body: body === undefined ? undefined : JSON.stringify(body) });

/** The page can be newer than the server: one before migration 0043 sends no plan, research or lists. */
const withPlan = (i: Idea): Idea => ({ ...i, variables: i.variables ?? {}, research: i.research ?? {} });

export const radar = {
  sources: () => api<{ items: Source[] }>("/api/v1/sources"),
  createSource: (b: CreateSourceRequest) => post<Source>("/api/v1/sources", b),
  patchSource: (id: string, b: PatchSourceRequest) =>
    api<Source>(`/api/v1/sources/${id}`, { method: "PATCH", body: JSON.stringify(b) }),
  runSource: (id: string) => post<Source>(`/api/v1/sources/${id}/run`),
  runs: (sourceId?: string) => api<{ items: IngestionRun[] }>(`/api/v1/ingestion/runs${qs({ source_id: sourceId })}`),
  list: (p: { brand_id?: string; lifecycle?: string; min_confidence?: string; status?: string }) =>
    api<{ items: Opportunity[] }>(`/api/v1/radar${qs(p)}`),
  get: (id: string) => api<OpportunityDetail>(`/api/v1/radar/${id}`),
  brief: (id: string) => post<QueuedRun>(`/api/v1/radar/${id}/brief`),
  outliers: (p: Record<string, string | undefined>) => api<{ items: Outlier[] }>(`/api/v1/outliers${qs(p)}`),
  search: (b: SearchRequest) => post<{ items: EvidenceItem[] }>("/api/v1/discovery/search", b),
  ideas: (brandId?: string, status?: string) => api<{ items: Idea[] }>(`/api/v1/ideas${qs({ brand_id: brandId, status })}`).then((p) => ({ ...p, items: p.items.map(withPlan) })),
  idea: (id: string) => api<Idea>(`/api/v1/ideas/${id}`).then(withPlan),
  createIdea: (b: CreateIdeaRequest) => post<Idea>("/api/v1/ideas", b),
  patchIdea: (id: string, b: PatchIdeaRequest) =>
    api<Idea>(`/api/v1/ideas/${id}`, { method: "PATCH", body: JSON.stringify(b) }),
  ideaBrief: (id: string) => post<QueuedRun>(`/api/v1/ideas/${id}/brief`),
  editIdea: (id: string, b: EditIdeaRequest) => post<QueuedRun>(`/api/v1/ideas/${id}/edit`, b),
  ideaHistory: (id: string) => api<IdeaHistory>(`/api/v1/ideas/${id}/history`),
  generate: (id: string) => post<QueuedRun>(`/api/v1/ideas/${id}/generate`),
  reject: (id: string) => post<unknown>(`/api/v1/topics/${id}/reject`),
  plan: (id: string, slot_date: string) => post<{ calendar_entry_id: string; slot_date: string }>(`/api/v1/radar/${id}/plan`, { slot_date }),
  report: (kind: "radar" | "content", id: string, reason: string) => post<{ id: string }>(`/api/v1/${kind}/${id}/report`, { reason }),
  content: (id: string) => api<ContentDetail>(`/api/v1/content/${id}`),
  saveBreakdown: (id: string, b: Breakdown) =>
    api<Breakdown>(`/api/v1/content/${id}/breakdown`, { method: "PUT", body: JSON.stringify(b) }),
  collections: () => api<{ items: Collection[] }>("/api/v1/collections"),
  collection: (id: string) => api<{ collection: Collection; videos: ScoredVideo[] }>(`/api/v1/collections/${id}`),
  createCollection: (b: S["CollectionRequest"]) => post<Collection>("/api/v1/collections", b),
  deleteCollection: (id: string) => api<void>(`/api/v1/collections/${id}`, { method: "DELETE" }),
  inCollection: (id: string, item: string, on: boolean) => api<void>(`/api/v1/collections/${id}/videos/${item}`, { method: on ? "PUT" : "DELETE" }),
  weekly: (week?: string) => api<WeeklyReport>(`/api/v1/weekly-report${qs({ week })}`),
  clusters: () => api<{ items: Cluster[] }>("/api/v1/clusters"),
  cluster: (id: string) => api<ClusterDetail>(`/api/v1/clusters/${id}`),
  health: () => api<{ connectors: ConnectorHealth[] }>("/api/v1/ingestion/health"),
  alerts: (unread?: boolean) => api<{ items: Alert[] }>(`/api/v1/alerts${qs({ unread: unread ? "true" : undefined })}`),
  readAlert: (id: string) => post<{ updated: number }>(`/api/v1/alerts/${id}/read`),
  readAll: () => post<{ updated: number }>("/api/v1/alerts/read-all"),
  rules: () => api<{ items: AlertRule[] }>("/api/v1/alert-rules"),
  createRule: (b: AlertRuleRequest) => post<AlertRule>("/api/v1/alert-rules", b),
  updateRule: (id: string, b: AlertRuleRequest) => api<AlertRule>(`/api/v1/alert-rules/${id}`, { method: "PUT", body: JSON.stringify(b) }),
  deleteRule: (id: string) => api<void>(`/api/v1/alert-rules/${id}`, { method: "DELETE" }),
  creators: (tracked?: boolean) =>
    api<{ items: ExternalCreator[] }>(`/api/v1/external-creators${qs({ tracked: tracked === undefined ? undefined : String(tracked) })}`).then((p) => ({
      ...p,
      items: p.items.map((c) => ({ ...c, lists: c.lists ?? [] })),
    })),
  watch: (id: string, b: { tracked?: boolean; lists?: string[] }) =>
    api<{ id: string; tracked: boolean; lists: string[] }>(`/api/v1/external-creators/${id}`, { method: "PATCH", body: JSON.stringify(b) }),
  toJob: (id: string) => post<{ job_id: string; idea_id: string }>(`/api/v1/ideas/${id}/job`, {}),
};

/** Plain-language names for scores the server computed. */
export const LIFECYCLE: Record<string, string> = {
  insufficient: "Not enough data",
  emerging: "Emerging",
  accelerating: "Accelerating",
  peaking: "Peaking",
  declining: "Declining",
  evergreen: "Evergreen",
};

export const fmtViews = (n: number | null | undefined) =>
  n == null ? "unknown" : new Intl.NumberFormat("en-IN", { notation: "compact" }).format(n);
/** "1 view", "12K views", "unknown views". */
export const viewCount = (n: number | null | undefined) => `${fmtViews(n)} ${n === 1 ? "view" : "views"}`;
export const fmtRatio = (r: number | null | undefined) => (r == null ? "no baseline yet" : `${r.toFixed(1)}× usual`);
export const fmtShare = (r: number | null | undefined) => (r == null ? "unknown" : `${(r * 100).toFixed(1)}%`);
