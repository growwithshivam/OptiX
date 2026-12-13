import { api } from "./client";
import type { components } from "./schema";

type S = components["schemas"];
export type Campaign = S["Campaign"];
export type CampaignItem = S["CampaignItem"];
export type CampaignStatus = S["CampaignStatus"];
export type CampaignCreator = S["CampaignCreator"];
export type CampaignRequest = S["CampaignRequest"];
export type CampaignStep = S["CampaignStep"];
export type NewCampaign = S["NewCampaign"];
export type MyOffer = S["MyOffer"];
export type MyOfferStep = S["MyOfferStep"];

export const PLATFORM: Record<MyOffer["platform"], string> = { instagram: "Instagram", youtube: "YouTube", facebook: "Facebook" };

const post = <T = void>(path: string, body: unknown = {}) => api<T>(`/api/v1${path}`, { method: "POST", body: JSON.stringify(body) });

export const campaigns = {
  list: () => api<{ items: CampaignItem[] }>("/api/v1/campaigns"),
  get: (id: string) => api<Campaign>(`/api/v1/campaigns/${id}`),
  create: (c: NewCampaign) => post<{ id: string }>("/campaigns", c),
  contract: (id: string, b: S["CampaignContract"]) => post(`/campaigns/${id}/contract`, b),
  plan: (id: string, b: S["CampaignPlanIn"]) => post(`/campaigns/${id}/plan`, b),
  shortlist: (id: string) => post(`/campaigns/${id}/shortlist`),
  draftBrief: (id: string) => post(`/campaigns/${id}/brief-draft`),
  brief: (id: string, b: S["CampaignBrief"]) => post(`/campaigns/${id}/brief`, b),
  offer: (id: string) => post(`/campaigns/${id}/offers`),
  move: (id: string, b: S["CampaignMove"]) => post(`/campaigns/${id}/state`, b),
  finance: () => api<{ items: S["FinanceItem"][] }>("/api/v1/finance"),
  mine: () => api<{ items: MyOffer[] }>("/api/v1/my-offers"),
  myStep: (id: string, b: MyOfferStep) => post(`/my-offers/${id}/steps`, b),
  rates: () => api<S["RateCard"]>("/api/v1/rate-card"),
  setRate: (unit_price_minor: number, effective_from: string) => post("/rate-card", { unit_price_minor, effective_from }),
  step: (creator: string, b: CampaignStep) => post(`/campaign-creators/${creator}/steps`, b),
};

/** The decisions only a person can make, as the approval pages name them. */
export const GATES: Record<string, string> = {
  "campaign.contract": "Sign the campaign contract",
  "campaign.plan": "Approve the plan and hold the money",
  "campaign.brief": "Approve the brief for creators",
  "campaign.draft": "Approve a creator's draft",
};

export const CAMPAIGN_STATUS: Record<CampaignStatus, [text: string, tone: string]> = {
  draft_intent: ["Needs a contract", "bg-raise text-muted"],
  contract_pending: ["Contract waits for signing", "bg-wait-bg text-wait"],
  planning: ["Needs a plan", "bg-raise text-muted"],
  plan_pending: ["Plan waits for approval", "bg-wait-bg text-wait"],
  matching: ["Needs a shortlist", "bg-raise text-muted"],
  briefing: ["Needs a brief", "bg-raise text-muted"],
  brief_pending: ["Brief waits for approval", "bg-wait-bg text-wait"],
  outreach: ["Finding creators", "bg-raise text-ink"],
  in_production: ["Drafts in progress", "bg-raise text-ink"],
  review_pending: ["A draft waits for approval", "bg-wait-bg text-wait"],
  live: ["Ready to post", "bg-raise text-ink"],
  measuring: ["Posts are out", "bg-raise text-ink"],
  settling: ["Ready to close", "bg-wait-bg text-wait"],
  closed: ["Closed", "bg-ok-bg text-ok"],
  paused: ["Paused", "bg-raise text-muted"],
  cancelled: ["Cancelled", "bg-danger-bg text-danger"],
};
