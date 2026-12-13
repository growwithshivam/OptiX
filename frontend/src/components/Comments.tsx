import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { endpoints, ist } from "../api/client";

/** Review notes on a video. Each note names the version it was written about. */
export function Comments({ jobId }: { jobId: string }) {
  const qc = useQueryClient();
  const [body, setBody] = useState("");
  const q = useQuery({ queryKey: ["comments", jobId], queryFn: () => endpoints.comments(jobId) });
  const add = useMutation({
    meta: { success: "Comment added" },
    mutationFn: () => endpoints.addComment(jobId, body),
    onSuccess: () => {
      setBody("");
      void qc.invalidateQueries({ queryKey: ["comments", jobId] });
    },
  });
  return (
    <section aria-labelledby="comments-h" className="space-y-3">
      <h2 id="comments-h" className="text-lg font-semibold">
        Comments
      </h2>
      {q.data && q.data.items.length === 0 && <p className="hint">No comments yet.</p>}
      <ul className="space-y-2">
        {q.data?.items.map((c) => (
          <li key={c.id} className="panel p-3">
            <p className="text-sm whitespace-pre-wrap">{c.body}</p>
            <p className="hint mt-1 text-xs">
              {c.author}, on version {c.job_version} · {ist(c.created_at)}
            </p>
          </li>
        ))}
      </ul>
      <form
        className="space-y-2"
        onSubmit={(e) => {
          e.preventDefault();
          if (body.trim()) add.mutate();
        }}
      >
        <label htmlFor="comment-body" className="label">
          Add a comment
        </label>
        <textarea id="comment-body" className="field" rows={2} maxLength={2000} value={body} onChange={(e) => setBody(e.target.value)} />
        {add.isError && (
          <p role="alert" className="text-sm text-danger">
            {add.error.message}
          </p>
        )}
        <button type="submit" className="btn-secondary btn-sm" disabled={add.isPending || !body.trim()}>
          Comment
        </button>
      </form>
    </section>
  );
}
