import { Link } from "react-router-dom";

/** Switch between views of one page. Each view is a link, so it can be bookmarked and the back button works. */
export function ViewTabs({ views, current }: { views: [to: string, name: string][]; current: string }) {
  return (
    <nav aria-label="View" className="flex max-w-full overflow-x-auto rounded-md border border-line bg-surface p-0.5 text-sm">
      {views.map(([to, name]) => (
        <Link key={to} to={to} aria-current={to === current ? "page" : undefined} className={`flex min-h-9 shrink-0 items-center whitespace-nowrap rounded px-3 ${to === current ? "is-active" : "text-muted hover:text-ink"}`}>
          {name}
        </Link>
      ))}
    </nav>
  );
}
