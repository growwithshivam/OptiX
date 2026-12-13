import type { JobEvent } from "./client";

/**
 * Minimal SSE reader over fetch (EventSource hides why a
 * connection was refused). Reconnects with Last-Event-ID; callers refetch state on (re)connect.
 */
export function subscribeJobEvents(
  jobId: string,
  onEvent: (e: JobEvent) => void,
  onConnect: () => void,
): () => void {
  const ctrl = new AbortController();
  let lastId = "";
  let stopped = false;

  async function loop() {
    let delay = 1000;
    while (!stopped) {
      try {
        const res = await fetch(`/api/v1/jobs/${jobId}/events`, {
          headers: lastId ? { "last-event-id": lastId } : {},
          signal: ctrl.signal,
        });
        // A refusal (bad token, no such video) will not change by asking again.
        if (res.status >= 400 && res.status < 500) return;
        if (!res.ok || !res.body) throw new Error(`sse ${res.status}`);
        onConnect();
        delay = 1000;
        const reader = res.body.pipeThrough(new TextDecoderStream()).getReader();
        let buf = "";
        for (;;) {
          const { value, done } = await reader.read();
          if (done) break;
          buf += value;
          let idx;
          while ((idx = buf.indexOf("\n\n")) >= 0) {
            const frame = buf.slice(0, idx);
            buf = buf.slice(idx + 2);
            const data = frame
              .split("\n")
              .filter((l) => l.startsWith("data:"))
              .map((l) => l.slice(5).trimStart())
              .join("\n");
            const id = frame.split("\n").find((l) => l.startsWith("id:"));
            if (id) lastId = id.slice(3).trim();
            if (data) {
              try {
                onEvent(JSON.parse(data) as JobEvent);
              } catch {
                /* ignore malformed frame */
              }
            }
          }
        }
      } catch {
        if (stopped) return;
      }
      await new Promise((r) => setTimeout(r, delay));
      delay = Math.min(delay * 2, 15000);
    }
  }
  void loop();
  return () => {
    stopped = true;
    ctrl.abort();
  };
}
