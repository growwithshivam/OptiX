import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Trash2 } from "lucide-react";
import { ist } from "../api/client";
import { platform, type DemoRequest, type DemoStatus } from "../api/platform";
import { Failure } from "../components/Form";
import { QueryState } from "../components/QueryState";
import { Confirm } from "../components/ui/confirm";
import { INDUSTRIES } from "../lib/industries";

const STATUS: Record<DemoStatus, string> = { new: "New", contacted: "Contacted", closed: "Closed" };

function Item({ r }: { r: DemoRequest }) {
  const qc = useQueryClient();
  const fresh = () => qc.invalidateQueries({ queryKey: ["demo-requests"] });
  const move = useMutation({ meta: { success: "Status changed" }, mutationFn: (s: DemoStatus) => platform.moveDemo(r.id, s), onSuccess: fresh });
  const remove = useMutation({ meta: { success: "Request deleted" }, mutationFn: () => platform.removeDemo(r.id), onSuccess: fresh });
  return (
    <li className="space-y-3 p-4 sm:p-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 className="font-semibold break-words">
            {r.name}, {r.company}
          </h2>
          <p className="hint break-words">
            {INDUSTRIES[r.industry]} · asked {ist(r.created_at)} ·{" "}
            <a className="underline hover:text-ink" href={`mailto:${r.email}`}>
              {r.email}
            </a>
          </p>
        </div>
        <div className="flex items-center gap-2">
          <select aria-label={`Status of the request from ${r.name}`} className="field mt-0 w-auto" value={r.status} disabled={move.isPending} onChange={(e) => move.mutate(e.target.value as DemoStatus)}>
            {Object.entries(STATUS).map(([k, name]) => (
              <option key={k} value={k}>
                {name}
              </option>
            ))}
          </select>
          <Confirm title={`Delete the request from ${r.name}?`} body="Their name, email and message are removed for good." action="Delete request" onConfirm={() => remove.mutate()}>
            <button type="button" className="btn-danger btn-icon" aria-label={`Delete the request from ${r.name}`} disabled={remove.isPending}>
              <Trash2 aria-hidden="true" className="size-4" />
            </button>
          </Confirm>
        </div>
      </div>
      <p className="max-w-3xl text-[15px] break-words whitespace-pre-wrap">{r.goal}</p>
      <Failure error={move.error ?? remove.error} />
    </li>
  );
}

export function DemoRequestsPage() {
  const q = useQuery({ queryKey: ["demo-requests"], queryFn: platform.demoRequests, refetchInterval: 60000 });
  return (
    <section aria-labelledby="demo-h" className="space-y-6">
      <header>
        <p className="eyebrow">Administration</p>
        <h1 id="demo-h" className="page-title">
          Demo requests
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">People who asked for a demo on the public page. New ones come first.</p>
      </header>
      <QueryState q={q} what="the demo requests" />
      {q.data &&
        (q.data.items.length ? (
          <ul aria-label="Demo requests" className="panel divide-y divide-line">
            {q.data.items.map((r) => (
              <Item key={r.id} r={r} />
            ))}
          </ul>
        ) : (
          <p className="panel max-w-xl p-5">Nobody has asked yet. The form is at {location.origin}/demo.</p>
        ))}
    </section>
  );
}
