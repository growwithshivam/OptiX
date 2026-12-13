import { useQuery } from "@tanstack/react-query";
import { endpoints } from "./api/client";

/** The module each page belongs to, by the first part of its address. A page not listed is always on. */
const PAGES: Record<string, string> = {
  dashboards: "dashboards",
  directory: "directory",
  campaigns: "campaigns",
  finance: "campaigns",
  payments: "payments",
  editor: "studio",
  jobs: "videos",
  "style-kits": "videos",
  calendar: "calendar",
  skills: "agents",
  runs: "runs",
  radar: "radar",
  ideas: "radar",
  alerts: "radar",
  sources: "radar",
  topics: "research",
  swipe: "swipe",
  analytics: "analytics",
  results: "results",
};
/** For the page that says a module is off. The server has the full list (modules.rs). */
export const MODULE_NAMES: Record<string, string> = {
  dashboards: "Role dashboards",
  directory: "Creator directory",
  campaigns: "Campaigns",
  payments: "Payments",
  studio: "Creator Studios",
  videos: "Videos",
  calendar: "Calendar & Schedule",
  agents: "AI Agents",
  runs: "Agent runs",
  radar: "Trend Radar",
  research: "Topics",
  swipe: "Swipe file",
  analytics: "Analytics",
  results: "Results-as-a-Service",
};

/** "" for a page that can not be switched off. */
export const moduleOf = (path: string) => PAGES[path.split("/")[1]] ?? "";

/** `on("radar")`. This only hides things; the server refuses a switched-off module by itself. */
export function useModules(): (module: string) => boolean {
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const off = me.data?.modules_off ?? [];
  return (module) => !off.includes(module);
}
