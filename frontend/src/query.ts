import { MutationCache, QueryCache, QueryClient } from "@tanstack/react-query";
import { ApiError } from "./api/client";
import { notify } from "./lib/notify";

/** A refusal (4xx) will be refused again, so it is not retried. Anything else gets one more try. */
export function shouldRetry(failures: number, error: unknown): boolean {
  if (error instanceof ApiError && error.status < 500) return false;
  return failures < 1;
}

declare module "@tanstack/react-query" {
  interface Register {
    mutationMeta: {
      /** Shown as a toast when the mutation succeeds. */
      success?: string;
      /** Also toast a failure. Leave it off when the page shows the error beside the action, as most do. */
      toastError?: boolean;
    };
  }
}

export function makeQueryClient(): QueryClient {
  const client = new QueryClient({
    // The session ended while a page was open: ask who is signed in, and the app shows the sign-in page.
    queryCache: new QueryCache({
      onError: (error, query) => {
        if (error instanceof ApiError && error.status === 401 && query.queryKey[0] !== "me") void client.invalidateQueries({ queryKey: ["me"] });
      },
    }),
    defaultOptions: { queries: { retry: shouldRetry, refetchOnWindowFocus: true } },
    // A mutation that names a success message gets a toast. Failures are shown beside the action by
    // the page, so they are toasted only when the mutation asks (no doubled error messages).
    mutationCache: new MutationCache({
      onSuccess: (_data, _vars, _ctx, mutation) => {
        if (mutation.meta?.success) notify.success(mutation.meta.success);
      },
      onError: (error, _vars, _ctx, mutation) => {
        if (mutation.meta?.toastError) notify.error(error);
      },
    }),
  });
  return client;
}
