import type { UseQueryResult } from "@tanstack/react-query";
import { messageOf } from "../lib/notify";
import { Skeleton } from "./ui/skeleton";

/**
 * The loading and failed states of one widget, so a widget that cannot load says so
 * and offers a retry instead of looking empty. Renders nothing once data is there.
 */
export function QueryState({ q, what, lines = 3 }: { q: UseQueryResult<unknown, Error>; what: string; lines?: number }) {
  if (q.isPending)
    return (
      <div className="space-y-2.5">
        <p role="status" className="sr-only">
          Loading {what}
        </p>
        {Array.from({ length: lines }, (_, i) => (
          <Skeleton key={i} className="h-4" />
        ))}
      </div>
    );
  if (q.isError)
    return (
      <div role="alert" className="space-y-2 rounded-md bg-danger-bg p-3 text-sm text-danger">
        <p>
          Couldn't load {what}. {messageOf(q.error)}
        </p>
        <button type="button" className="btn-secondary btn-sm" disabled={q.isFetching} onClick={() => void q.refetch()}>
          Retry
        </button>
      </div>
    );
  return null;
}
