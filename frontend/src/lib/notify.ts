import { toast } from "sonner";
import { ApiError } from "../api/client";

/** What to tell a person about a failure. Server messages are written for people; anything else is not shown. */
export function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message;
  if (e instanceof TypeError && /fetch|network/i.test(e.message)) return "Can't reach the server. Check your connection and try again.";
  return "Something went wrong. Try again.";
}

/** The one place toasts come from. A message used as the id means the same toast is never stacked twice. */
export const notify = {
  success: (message: string) => toast.success(message, { id: message }),
  info: (message: string) => toast.info(message, { id: message }),
  warning: (message: string) => toast.warning(message, { id: message }),
  loading: (message: string) => toast.loading(message, { id: message }),
  error: (e: unknown) => {
    const message = typeof e === "string" ? e : messageOf(e);
    return toast.error(message, { id: message });
  },
  promise: <T,>(work: Promise<T>, text: { loading: string; success: string }) =>
    toast.promise(work, { ...text, error: messageOf }),
};
