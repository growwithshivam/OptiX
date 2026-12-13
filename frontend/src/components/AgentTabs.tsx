import { Link } from "react-router-dom";

const TABS = [
  ["/skills", "AI Agents"],
  ["/runs", "Agent runs"],
  ["/agents", "Agent library"],
  ["/approval-log", "Approval log"],
] as const;

/** The underline tabs shared by the agent pages; `at` is the page being shown. */
export function AgentTabs({ at }: { at: (typeof TABS)[number][0] }) {
  return (
    <nav aria-label="Agent pages" className="flex gap-1 overflow-x-auto border-b border-line">
      {TABS.map(([to, name]) => (
        <Link
          key={to}
          to={to}
          aria-current={to === at ? "page" : undefined}
          className={`-mb-px border-b-2 px-5 py-3 text-[15px] font-medium whitespace-nowrap ${to === at ? "border-action text-action" : "border-transparent text-muted hover:text-ink"}`}
        >
          {name}
        </Link>
      ))}
    </nav>
  );
}
