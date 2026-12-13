import type { Composition, Kind, Language, Settings, Transcript } from "../studio/model";
import { api } from "./client";
import type { components } from "./schema";

type S = components["schemas"];
export type StudioOverview = S["StudioOverview"];
export type StudioProject = S["StudioProject"];
export type StudioAsset = S["StudioAsset"];
export type StudioRun = S["StudioRun"];
/** The contract describes the part of the edit the server reads; the page knows all of it. */
export type StudioProjectDetail = Omit<S["StudioProjectDetail"], "composition"> & { composition: Composition };

const at = "/api/v1/studio";
const send = <T,>(method: string, path: string, body: unknown = {}) => api<T>(`${at}${path}`, { method, body: JSON.stringify(body) });

/** Creator Studios calls (ADR 0019). */
export const studio = {
  overview: () => api<StudioOverview>(`${at}/overview`),
  saveSettings: (s: Settings) => send<Settings>("PUT", "/settings", s),
  savePlan: (p: S["StudioPlanInput"]) => send<S["StudioPlan"]>("PUT", "/plan", p),
  projects: () => api<{ items: StudioProject[] }>(`${at}/projects`),
  create: (title: string, kind: Kind, composition: Composition) => send<{ id: string }>("POST", "/projects", { title, kind, composition }),
  project: (id: string) => api<StudioProjectDetail>(`${at}/projects/${id}`),
  rename: (id: string, title: string) => send<{ rev: number }>("PUT", `/projects/${id}`, { title }),
  save: (id: string, composition: Composition, rev: number) => send<{ rev: number }>("PUT", `/projects/${id}`, { composition, rev }),
  duplicate: (id: string) => send<{ id: string }>("POST", `/projects/${id}/duplicate`),
  remove: (id: string) => send<void>("DELETE", `/projects/${id}`),
  addAsset: (id: string, filename: string, mime: string, bytes: number) =>
    send<{ id: string; upload_url: string; content_type: string }>("POST", `/projects/${id}/assets`, { filename, mime, bytes }),
  uploaded: (asset: string) => send<{ run_id: string }>("POST", `/assets/${asset}/uploaded`),
  removeAsset: (asset: string) => send<void>("DELETE", `/assets/${asset}`),
  transcript: (asset: string) => api<Transcript>(`${at}/assets/${asset}/transcript`),
  transcribe: (asset: string, language: Language) => send<{ run_id: string }>("POST", `/assets/${asset}/transcript`, { language }),
  export: (id: string, body: { rev: number; long_side: number; fps: number; ass: string }) => send<{ run_id: string }>("POST", `/projects/${id}/exports`, body),
  speak: (id: string, body: { text: string; voice: string; style: string }) =>
    send<{ run_id: string; asset_id: string; estimate_minor: number }>("POST", `/projects/${id}/voice`, body),
  cancel: (run: string) => send<{ status: string }>("POST", `/runs/${run}/cancel`),
  download: (run: string) => api<{ url: string; play_url: string }>(`${at}/runs/${run}/download`),
};
