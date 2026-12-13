import { api, type Me } from "./client";
import type { components } from "./schema";

type S = components["schemas"];
export type Role = S["Role"];
export type Duty = S["Duty"];
export type Access = S["Access"];
export type TeamMember = S["TeamMember"];
export type DirectoryCreator = S["DirectoryCreator"];
export type DirectoryStatus = S["DirectoryStatus"];
export type CreatorField = S["CreatorField"];
export type CreatorFile = S["CreatorFile"];
export type CreatorFilePreview = S["CreatorFilePreview"];
export type CreatorImportReport = S["CreatorImportReport"];

const send = <T>(method: string, path: string, body: unknown = {}) => api<T>(`/api/v1${path}`, { method, body: JSON.stringify(body) });

/** Teammates and invitations (Optivon AIx slice S1). */
export const team = {
  list: () => api<S["Team"]>("/api/v1/team"),
  change: (id: string, a: Access) => send<void>("PUT", `/team/members/${id}`, a),
  remove: (id: string) => send<void>("DELETE", `/team/members/${id}`),
  invite: (i: S["Invite"]) => send<{ id: string; token: string; expires_at: string }>("POST", "/team/invitations", i),
  withdraw: (id: string) => send<void>("DELETE", `/team/invitations/${id}`),
  look: (token: string) => send<{ workspace: string; role: Role | null; duties: Duty[]; creator: string | null }>("POST", "/team/join/preview", { token }),
  join: (token: string) => send<{ workspace_id: string }>("POST", "/team/join", { token }),
};

export type Filters = Partial<Record<"q" | "platform" | "city" | "language" | "niche" | "tier" | "status", string>>;

/** Outside creators, for campaigns (slice S2). */
export const directory = {
  list: (f: Filters, offset: number) => {
    const q = new URLSearchParams(Object.entries(f).filter(([, v]) => v));
    q.set("offset", String(offset));
    return api<S["DirectoryPage"]>(`/api/v1/creator-directory?${q}`);
  },
  review: (id: string, body: { status?: DirectoryStatus; consent_basis?: string }) => send<DirectoryCreator>("PATCH", `/creator-directory/${id}`, body),
  remove: (id: string) => send<void>("DELETE", `/creator-directory/${id}`),
  removeDemo: () => send<{ removed: number }>("DELETE", "/creator-directory/demo"),
  contact: (id: string) => send<{ phone: string | null; email: string | null }>("POST", `/creator-directory/${id}/contact`),
  makeLogin: (id: string) => send<{ token: string; expires_at: string }>("POST", `/creator-directory/${id}/login`),
  removeLogin: (id: string) => send<void>("DELETE", `/creator-directory/${id}/login`),
  preview: (f: CreatorFile) => send<CreatorFilePreview>("POST", "/creator-directory/imports/preview", f),
  import: (f: CreatorFile) => send<CreatorImportReport>("POST", "/creator-directory/imports", f),
  imports: () => api<{ items: S["CreatorImport"][] }>("/api/v1/creator-directory/imports"),
};

/** The server decides; this only hides what it would refuse. */
export const isCreatorOps = (me: Me | undefined) => me?.role === "owner" || (me?.role === "editor" && me.duties.includes("creator_ops"));
