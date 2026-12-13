import { api } from "./client";
import type { components } from "./schema";

export type Reference = components["schemas"]["Reference"];
export type ReferenceDetail = components["schemas"]["ReferenceDetail"];
export type CreateReferenceRequest = components["schemas"]["CreateReferenceRequest"];

export type PatchReferenceRequest = components["schemas"]["PatchReferenceRequest"];

/** The page can be newer than the server: a server before migration 0043 sends no tags. */
const withTags = <T extends Reference>(r: T): T => ({ ...r, tags: r.tags ?? [] });

export const references = {
  list: () => api<{ items: Reference[] }>("/api/v1/references?limit=100").then((p) => ({ ...p, items: p.items.map(withTags) })),
  get: (id: string) => api<ReferenceDetail>(`/api/v1/references/${id}`).then(withTags),
  create: (body: CreateReferenceRequest) =>
    api<Reference>("/api/v1/references", { method: "POST", body: JSON.stringify(body) }),
  patch: (id: string, body: PatchReferenceRequest) =>
    api<Reference>(`/api/v1/references/${id}`, { method: "PATCH", body: JSON.stringify(body) }),
};
