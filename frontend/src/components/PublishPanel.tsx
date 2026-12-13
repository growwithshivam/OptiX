import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { endpoints, ist, PLATFORM, type JobDetail, type PostItem } from "../api/client";

/** "2026-12-01T11:00" typed as IST → UTC ISO string. */
const istToUtc = (local: string) => new Date(`${local}:00+05:30`).toISOString();

function PostRow({ p, onChange }: { p: PostItem; onChange: () => void }) {
  const cancel = useMutation({ mutationFn: () => endpoints.cancelPost(p.id), onSuccess: onChange });
  const name = PLATFORM[p.platform] ?? p.platform;
  const state: Record<string, string> = {
    queued: `Scheduled for ${ist(p.scheduled_at)} IST`,
    publishing: "Posting now…",
    unknown: "No confirmation yet. Checking with the platform before trying again.",
    published: "Published",
    failed: `Didn't publish: ${p.last_error ?? "unknown reason"}`,
    cancelled: `Cancelled${p.last_error ? `: ${p.last_error}` : ""}`,
  };
  return (
    <li aria-label={`${name}: ${p.status}`} className="flex flex-wrap items-start justify-between gap-3 p-4">
      <div className="min-w-0 space-y-1">
        <p className="font-semibold">
          {name}
          {p.trial && <span className="ml-2 text-sm font-normal text-muted">· Trial reel</span>}
        </p>
        <p className="text-sm">{state[p.status] ?? p.status}</p>
        {p.status === "published" && (
          <p className="hint break-all">
            {p.url}
            {p.synthetic && (
              <span className="ml-2 rounded-full bg-wait-bg px-2 text-xs text-wait">test post, not on {name}</span>
            )}
            {p.published_at ? ` · ${ist(p.published_at)} IST` : ""}
          </p>
        )}
        {cancel.isError && (
          <p role="alert" className="text-sm text-danger">
            {cancel.error.message}
          </p>
        )}
      </div>
      {p.status === "queued" && (
        <button className="btn-secondary" disabled={cancel.isPending} onClick={() => cancel.mutate()}>
          Cancel post
        </button>
      )}
    </li>
  );
}

/** Shown once a person has approved the video (ADR 0007). */
export function PublishPanel({ job, onDone }: { job: JobDetail; onDone: () => void }) {
  const qc = useQueryClient();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const channels = useQuery({ queryKey: ["channels"], queryFn: endpoints.channels });
  const posts = useQuery({ queryKey: ["posts", job.id], queryFn: () => endpoints.posts(job.id), refetchInterval: 5000 });
  const [channel, setChannel] = useState("");
  const [when, setWhen] = useState("");
  const [trial, setTrial] = useState(false);
  const refresh = () => {
    void qc.invalidateQueries({ queryKey: ["posts", job.id] });
    onDone();
  };
  const connect = useMutation({
    mutationFn: () => endpoints.createChannel("youtube", "Mock YouTube"),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["channels"] }),
  });
  const schedule = useMutation({
    mutationFn: (at: string) => endpoints.schedulePost(job.id, channel, at, isInstagram && trial),
    onSuccess: () => {
      setWhen("");
      refresh();
    },
  });
  const error = connect.error ?? schedule.error;
  const canSchedule = job.status === "APPROVED" || job.status === "SCHEDULED";
  const isInstagram = channels.data?.items.find((c) => c.id === channel)?.platform === "instagram";
  return (
    <section role="region" aria-labelledby="publish-h" className="panel space-y-4 p-5">
      <h2 id="publish-h" className="text-lg font-semibold">
        Publish
      </h2>
      <p className="hint">
        Only this approved version can be posted. Real YouTube and Instagram need your approval to connect, so posts go to
        mock channels for now.
      </p>

      {channels.data && channels.data.items.length === 0 &&
        (me.data?.role === "owner" ? (
          <button className="btn-secondary" disabled={connect.isPending} onClick={() => connect.mutate()}>
            Connect a mock YouTube channel
          </button>
        ) : (
          <p className="hint">An owner needs to connect a channel first.</p>
        ))}

      {canSchedule && channels.data && channels.data.items.length > 0 && (
        <form
          className="space-y-3"
          onSubmit={(e) => {
            e.preventDefault();
            if (when) schedule.mutate(istToUtc(when));
          }}
        >
          <div>
            <label htmlFor="channel" className="label">
              Channel
            </label>
            <select id="channel" className="field" value={channel} onChange={(e) => setChannel(e.target.value)}>
              <option value="">Choose a channel</option>
              {channels.data.items.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.label} ({PLATFORM[c.platform] ?? c.platform}, {c.mode})
                </option>
              ))}
            </select>
          </div>
          {isInstagram && (
            <label className="flex min-h-11 cursor-pointer items-center gap-2 text-sm">
              <input type="checkbox" checked={trial} onChange={(e) => setTrial(e.target.checked)} />
              Trial reel: show it to non-followers first, then share it with followers if it does well
            </label>
          )}
          <div>
            <label htmlFor="when" className="label">
              Publish at (IST)
            </label>
            <input id="when" type="datetime-local" className="field" value={when} onChange={(e) => setWhen(e.target.value)} />
          </div>
          <div className="flex flex-wrap gap-2">
            <button
              type="button"
              className="btn-primary"
              disabled={!channel || schedule.isPending}
              onClick={() => schedule.mutate(new Date().toISOString())}
            >
              Publish now
            </button>
            <button type="submit" className="btn-secondary" disabled={!channel || !when || schedule.isPending}>
              Schedule
            </button>
          </div>
        </form>
      )}

      {error && (
        <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
          {error.message}
        </p>
      )}

      {posts.data && posts.data.items.length > 0 && (
        <ul aria-label="Posts" className="divide-y divide-line rounded-md border border-line">
          {posts.data.items.map((p) => (
            <PostRow key={p.id} p={p} onChange={refresh} />
          ))}
        </ul>
      )}
    </section>
  );
}
