import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Download, Film, X } from "lucide-react";
import { useState } from "react";
import { studio, type StudioRun } from "../api/studio";
import { Sheet, SheetClose, SheetContent, SheetTrigger } from "../components/ui/sheet";
import { notify } from "../lib/notify";
import { ago, clock, size } from "./format";
import { Bar } from "./MediaPanel";
import { toAss, total } from "./model";
import type { Edit } from "./useEdit";

const busy = (r: StudioRun) => r.status === "queued" || r.status === "running";

export function ExportDialog({ id, edit, rev, runs }: { id: string; edit: Edit; rev: number; runs: StudioRun[] }) {
  const qc = useQueryClient();
  const [long, setLong] = useState(1920);
  const [fps, setFps] = useState(30);
  const fresh = () => qc.invalidateQueries({ queryKey: ["studio", "project", id] });
  const list = runs.filter((r) => r.op === "export");
  const start = useMutation({
    mutationFn: async () => studio.export(id, { rev: await edit.flush(), long_side: long, fps, ass: toAss(edit.c) }),
    onError: notify.error,
    onSettled: fresh,
  });
  const stop = useMutation({ mutationFn: studio.cancel, onError: notify.error, onSettled: fresh });
  const get = useMutation({ mutationFn: studio.download, onSuccess: ({ url }) => location.assign(url), onError: notify.error });
  return (
    <Sheet>
      <SheetTrigger className="btn-primary">
        <Film aria-hidden="true" className="size-4" /> Export
      </SheetTrigger>
      <SheetContent side="right" title="Export" className="inset-y-0 right-0 w-[min(100vw,26rem)] gap-5 overflow-y-auto border-l border-line bg-surface p-5">
        <div className="flex items-center justify-between">
          <h2 className="text-lg font-semibold">Export</h2>
          <SheetClose className="btn-secondary btn-icon" aria-label="Close export">
            <X aria-hidden="true" className="size-4" />
          </SheetClose>
        </div>
        <div className="grid grid-cols-2 gap-3">
          <label className="text-sm">
            Quality
            <select className="field" value={long} onChange={(e) => setLong(Number(e.target.value))}>
              <option value={1920}>1080p</option>
              <option value={1280}>720p</option>
            </select>
          </label>
          <label className="text-sm">
            Frames per second
            <select className="field" value={fps} onChange={(e) => setFps(Number(e.target.value))}>
              {[24, 25, 30, 60].map((f) => (
                <option key={f}>{f}</option>
              ))}
            </select>
          </label>
        </div>
        <p className="hint">
          {clock(total(edit.c.clips))} long, {edit.c.ratio}, MP4 with the captions drawn in. Sound is levelled for social apps.
        </p>
        <button type="button" className="btn-primary" disabled={!edit.c.clips.length || start.isPending || list.some(busy)} onClick={() => start.mutate()}>
          {list.some(busy) ? "Exporting" : "Export video"}
        </button>
        <section aria-labelledby="exports-h">
          <h3 id="exports-h" className="mb-2 font-semibold">
            Exports
          </h3>
          {!list.length && <p className="hint">Nothing exported yet.</p>}
          <ul className="space-y-2">
            {list.map((r) => (
              <li key={r.id} className="space-y-2 rounded-md border border-line p-3 text-sm">
                <p className="flex justify-between gap-2">
                  <span className="font-medium">
                    {r.export?.width}×{r.export?.height}
                    {r.export?.bytes ? ` · ${size(r.export.bytes)}` : ""}
                  </span>
                  <span className="text-muted">{ago(r.created_at)}</span>
                </p>
                {busy(r) && (
                  <div className="space-y-2">
                    <p role="status" className="text-muted">
                      {r.status === "queued" ? "Waiting to start" : `${r.progress}% done`}. You can leave this page.
                    </p>
                    <Bar label="Export" value={r.progress} />
                    <button type="button" className="btn-secondary btn-sm" disabled={stop.isPending} onClick={() => stop.mutate(r.id)}>
                      Cancel export
                    </button>
                  </div>
                )}
                {r.status === "succeeded" && (
                  <>
                    <button type="button" className="btn-secondary btn-sm" disabled={get.isPending} onClick={() => get.mutate(r.id)}>
                      <Download aria-hidden="true" className="size-4" /> Download
                    </button>
                    {(r.export?.rev !== rev || edit.state !== "saved") && <p className="text-xs text-muted">The project changed after this export.</p>}
                  </>
                )}
                {r.status === "cancelled" && <p className="text-muted">Cancelled</p>}
                {r.status === "failed" && (
                  <p role="alert" className="text-danger">
                    {r.error?.message ?? "The export failed."} Press Export video to try again.
                  </p>
                )}
              </li>
            ))}
          </ul>
        </section>
      </SheetContent>
    </Sheet>
  );
}
