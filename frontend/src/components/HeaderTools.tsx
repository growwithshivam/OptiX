import { useQuery } from "@tanstack/react-query";
import { Bell, Search as SearchIcon, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { endpoints } from "../api/client";
import { platform } from "../api/platform";
import { moduleOf, useModules } from "../modules";
import { AREAS } from "../pages/Home";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "./ui/dropdown-menu";
import { Sheet, SheetClose, SheetContent, SheetTrigger, useOpenHere } from "./ui/sheet";

// shortcut: search and the failed count read the newest 100 videos in the browser,
// add a server-side search when a workspace has more.
const useRecentJobs = () =>
  useQuery({ queryKey: ["jobs", "recent100"], queryFn: () => endpoints.listJobs(100, 0), refetchInterval: 30000, enabled: useModules()("videos") });

const PAGES: [string, string][] = [["/", "Overview"], ...AREAS.flatMap((a) => a.links.map(([to, name]): [string, string] => [to, name]))];

/** Find a creator, a video or a page by name. Mount with a key that changes on navigation so it clears. */
export function Search({ autoFocus = false, shortcut = false }: { autoFocus?: boolean; shortcut?: boolean }) {
  const [q, setQ] = useState("");
  const box = useRef<HTMLInputElement>(null);
  // Ctrl+K or Cmd+K jumps to search from anywhere (the desktop header instance owns the shortcut).
  useEffect(() => {
    if (!shortcut) return;
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        box.current?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [shortcut]);
  const term = q.trim().toLowerCase();
  const creators = useQuery({ queryKey: ["creators"], queryFn: endpoints.creators });
  const jobs = useRecentJobs();
  const on = useModules();
  const has = (text: string) => text.toLowerCase().includes(term);
  const results: [string, string, string][] =
    term.length < 2
      ? []
      : [
          ...PAGES.filter(([to, name]) => has(name) && on(moduleOf(to))).map(([to, name]): [string, string, string] => [to, name, "Page"]),
          ...(creators.data?.items ?? []).filter((c) => has(c.name)).map((c): [string, string, string] => ["/creators", c.name, "Creator"]),
          ...(jobs.data?.items ?? []).filter((j) => has(j.topic)).map((j): [string, string, string] => [`/jobs/${j.id}`, j.topic, "Video"]),
        ].slice(0, 8);
  return (
    <div className="relative w-full min-w-0">
      <SearchIcon aria-hidden="true" className="pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2 text-muted" />
      <input
        ref={box}
        type="search"
        aria-label="Search creators, videos and pages"
        placeholder="Search creators, videos and pages"
        aria-keyshortcuts={shortcut ? "Control+K Meta+K" : undefined}
        className="field mt-0 rounded-xl bg-surface pl-10 lg:min-h-11 lg:pr-14"
        autoFocus={autoFocus}
        enterKeyHint="search"
        value={q}
        onChange={(e) => setQ(e.target.value)}
        onKeyDown={(e) => {
          // Escape clears the search first; a second Escape closes the phone search sheet.
          if (e.key === "Escape" && q) {
            e.stopPropagation();
            setQ("");
          }
        }}
      />
      {shortcut && (
        <kbd aria-hidden="true" className="pointer-events-none absolute top-1/2 right-3 hidden -translate-y-1/2 rounded-md border border-line bg-well px-1.5 py-0.5 font-sans text-[11px] font-semibold text-muted lg:block">
          Ctrl K
        </kbd>
      )}
      {term.length >= 2 && (
        <div className="panel absolute inset-x-0 z-10 mt-2 p-2 shadow-lg">
          <ul aria-label="Search results" className="space-y-1">
            {results.map(([to, name, kind]) => (
              <li key={`${kind}${to}${name}`}>
                <Link to={to} className="flex items-center justify-between gap-3 rounded-md px-3 py-2 hover:bg-raise">
                  <span className="min-w-0 truncate text-sm font-medium">{name}</span>
                  <span className="hint shrink-0 text-xs">{kind}</span>
                </Link>
              </li>
            ))}
          </ul>
          {results.length === 0 && !jobs.isLoading && <p className="hint px-3 py-2">Nothing matches.</p>}
        </div>
      )}
    </div>
  );
}

/** Everything waiting on a person: reviews, failed videos and, for the site owner, demo requests. */
export function NeedsYou() {
  const approvals = useQuery({ queryKey: ["approvals"], queryFn: endpoints.approvals, refetchInterval: 10000 });
  const requests = useQuery({ queryKey: ["approval-requests"], queryFn: endpoints.approvalRequests, refetchInterval: 10000 });
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const demos = useQuery({ queryKey: ["demo-requests"], queryFn: platform.demoRequests, enabled: !!me.data?.demo_inbox, refetchInterval: 60000 });
  const jobs = useRecentJobs();
  const asked = demos.data?.items.filter((d) => d.status === "new").length ?? 0;
  const waiting = (approvals.data?.items.length ?? 0) + (requests.data?.items.length ?? 0);
  const failed = jobs.data?.items.filter((j) => j.status === "FAILED").length ?? 0;
  const total = waiting + failed + asked;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger className="btn-secondary btn-sm" aria-label={`Needs you, ${total}`}>
        <Bell aria-hidden="true" className="size-4" />
        <span className="whitespace-nowrap max-xl:hidden">Needs you</span>
        <span className="rounded-full bg-raise px-2 py-0.5 text-xs font-bold tabular-nums text-action">{total}</span>
      </DropdownMenuTrigger>
      <DropdownMenuContent className="w-64">
        {waiting > 0 && (
          <DropdownMenuItem asChild>
            <Link to="/approvals" className="text-sm font-medium">
              {waiting} waiting for your review
            </Link>
          </DropdownMenuItem>
        )}
        {failed > 0 && (
          <DropdownMenuItem asChild>
            <Link to="/jobs?view=board" className="text-sm font-medium">
              {failed} failed {failed === 1 ? "video" : "videos"}
            </Link>
          </DropdownMenuItem>
        )}
        {asked > 0 && (
          <DropdownMenuItem asChild>
            <Link to="/demo-requests" className="text-sm font-medium">
              {asked} new demo {asked === 1 ? "request" : "requests"}
            </Link>
          </DropdownMenuItem>
        )}
        {total === 0 && <p className="hint px-3 py-2">Nothing needs you right now.</p>}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** Phones: search opens full screen, so results have room above the keyboard. */
export function SearchSheet() {
  const [open, setOpen] = useOpenHere();
  return (
    <Sheet open={open} onOpenChange={setOpen}>
      <SheetTrigger className="btn-secondary btn-icon" aria-label="Search">
        <SearchIcon aria-hidden="true" className="size-4" />
      </SheetTrigger>
      <SheetContent
        title="Search"
        // Escape with words in the box clears them (Search handles it); only an empty box closes the sheet.
        onEscapeKeyDown={(e) => {
          if (e.target instanceof HTMLInputElement && e.target.type === "search" && e.target.value) e.preventDefault();
        }}
        className="inset-0 gap-3 bg-paper p-4 pt-[max(1rem,env(safe-area-inset-top))]">
        <div className="flex items-center gap-2">
          <div className="min-w-0 flex-1">
            <Search autoFocus />
          </div>
          <SheetClose className="btn-secondary btn-icon" aria-label="Close search">
            <X aria-hidden="true" className="size-4" />
          </SheetClose>
        </div>
      </SheetContent>
    </Sheet>
  );
}
