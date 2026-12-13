import { cn } from "../../lib/utils";

/** A grey block that holds the place of content still loading. Hidden from screen readers; pair it with a status. */
export function Skeleton({ className }: { className?: string }) {
  return <div aria-hidden="true" className={cn("animate-pulse rounded-md bg-raise", className)} />;
}
