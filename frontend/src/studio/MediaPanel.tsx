import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Film, Plus, RotateCcw, Trash2, Upload, X } from "lucide-react";
import { useEffect, useRef } from "react";
import { studio, type StudioAsset, type StudioRun } from "../api/studio";
import { Confirm } from "../components/ui/confirm";
import { notify } from "../lib/notify";
import { clock, size } from "./format";
import { uid, without } from "./model";
import { ACCEPT, cancel, refuse, retry, upload, useUploads } from "./uploads";
import type { Edit } from "./useEdit";

export function Bar({ label, value }: { label: string; value: number }) {
  return (
    <div role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={value} className="h-1.5 overflow-hidden rounded-full bg-line">
      <div className="h-full rounded-full bg-action transition-transform duration-200 ease-linear" style={{ transform: `translateX(${Math.max(2, value) - 100}%)` }} />
    </div>
  );
}

/** Take a file out of the edit, then delete it. */
export function useRemoveFile(id: string, edit: Edit) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async (a: StudioAsset) => {
      // First take it out of the saved edit, so the edit never points at a file that is gone.
      edit.apply((v) => ({ ...v, captions: without(v.captions, a.id), clips: v.clips.filter((x) => x.asset !== a.id), voice: v.voice?.asset === a.id ? undefined : v.voice }));
      await new Promise((r) => setTimeout(r)); // let the change reach the saver
      await edit.flush();
      await studio.removeAsset(a.id);
    },
    onError: notify.error,
    onSettled: () => qc.invalidateQueries({ queryKey: ["studio", "project", id] }),
  });
}

export function MediaPanel({ id, edit, assets, runs, max }: { id: string; edit: Edit; assets: StudioAsset[]; runs: StudioRun[]; max: number }) {
  const qc = useQueryClient();
  const picker = useRef<HTMLInputElement>(null);
  const uploads = useUploads((s) => s.items).filter((u) => u.project === id);
  // An upload can start on the dashboard and end here, so watch the list instead of each call.
  const going = uploads.map((u) => u.asset).join();
  useEffect(() => {
    void qc.invalidateQueries({ queryKey: ["studio", "project", id] });
  }, [going, id, qc]);
  const open = (files: FileList | null) => {
    for (const f of files ?? []) {
      const no = refuse(f, max);
      if (no) notify.error(no);
      else void upload(id, f);
    }
  };
  const remove = useRemoveFile(id, edit);

  return (
    <div className="space-y-3">
      <button type="button" className="btn-secondary w-full" onClick={() => picker.current?.click()}>
        <Upload aria-hidden="true" className="size-4" /> Upload video
      </button>
      <input
        ref={picker}
        type="file"
        multiple
        accept={ACCEPT}
        aria-label="Video files"
        className="hidden"
        onChange={(e) => {
          open(e.target.files);
          e.target.value = "";
        }}
      />
      <ul aria-label="Files" className="space-y-2">
        {uploads.map((u) => (
          <li key={u.key} className="space-y-2 rounded-md border border-line p-3">
            <p className="flex items-center gap-2 text-sm">
              <span className="min-w-0 flex-1 truncate font-medium">{u.file.name}</span>
              {!u.error && <span className="text-muted tabular-nums">{u.percent}%</span>}
              <button type="button" className="btn-secondary btn-icon" aria-label={u.error ? `Dismiss ${u.file.name}` : `Cancel upload of ${u.file.name}`} onClick={() => cancel(u.key)}>
                <X aria-hidden="true" className="size-4" />
              </button>
            </p>
            {u.error ? (
              <div role="alert" className="flex items-center gap-2 text-sm text-danger">
                <span className="flex-1">{u.error}</span>
                <button type="button" className="btn-secondary btn-sm" onClick={() => void retry(u)}>
                  <RotateCcw aria-hidden="true" className="size-4" /> Try again
                </button>
              </div>
            ) : (
              <Bar label={`Uploading ${u.file.name}`} value={u.percent} />
            )}
          </li>
        ))}
        {assets
          .filter((a) => !uploads.some((u) => u.asset === a.id))
          .map((a) => {
            const run = runs.find((r) => r.asset_id === a.id && r.op === "ingest");
            return (
              <li key={a.id} aria-label={a.filename} className="flex gap-3 rounded-md border border-line p-2">
                <span className="relative h-16 w-12 shrink-0 overflow-hidden rounded bg-rail">
                  {a.thumb_url ? <img src={a.thumb_url} alt="" className="size-full object-cover" /> : <Film aria-hidden="true" className="absolute inset-0 m-auto size-5 text-[#8b93a7]" />}
                </span>
                <div className="min-w-0 flex-1 space-y-1">
                  <p className="truncate text-sm font-medium">{a.filename}</p>
                  {a.status === "ready" && (
                    <p className="text-xs text-muted">
                      {clock(a.duration_ms ?? 0)} · {a.width}×{a.height} · {size(a.bytes)}
                      {!a.has_audio && " · no sound"}
                    </p>
                  )}
                  {a.status === "processing" && (
                    <>
                      <p role="status" className="text-xs text-muted">
                        Preparing
                      </p>
                      <Bar label={`Preparing ${a.filename}`} value={run?.progress ?? 0} />
                    </>
                  )}
                  {a.status === "uploading" && <p className="text-xs text-wait">This upload did not finish. Remove it and upload the file again.</p>}
                  {a.status === "failed" && <p className="text-xs text-danger">{run?.error?.message ?? "This file could not be opened."}</p>}
                  <div className="flex gap-1.5">
                    {a.status === "ready" && (
                      <button
                        type="button"
                        className="btn-secondary btn-sm"
                        onClick={() => edit.change((v) => ({ ...v, clips: [...v.clips, { id: uid(), asset: a.id, in: 0, out: a.duration_ms! }] }))}
                      >
                        <Plus aria-hidden="true" className="size-4" /> Add to end
                      </button>
                    )}
                    {a.status !== "processing" && (
                      <Confirm title={`Remove ${a.filename}?`} body="Its clips and captions leave this project too. This cannot be undone." action="Remove file" onConfirm={() => remove.mutate(a)}>
                        <button type="button" className="btn-danger btn-icon" aria-label={`Remove ${a.filename}`} disabled={remove.isPending}>
                          <Trash2 aria-hidden="true" className="size-4" />
                        </button>
                      </Confirm>
                    )}
                  </div>
                </div>
              </li>
            );
          })}
      </ul>
      {!uploads.length && !assets.length && <p className="hint">Upload a video to start. MP4, MOV, M4V, MKV or WebM, up to {size(max)}.</p>}
    </div>
  );
}
