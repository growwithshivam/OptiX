import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { endpoints, ist, type Guidelines } from "../api/client";
import { setCreator, useCreatorId } from "../creator";

const lines = (s: string) => s.split("\n").map((l) => l.trim()).filter(Boolean);

function Editor({ creatorId, current }: { creatorId: string; current?: Guidelines }) {
  const qc = useQueryClient();
  // The form starts from the current version, so saving is "this, with my changes".
  const [dos, setDos] = useState(current?.dos.join("\n") ?? "");
  const [donts, setDonts] = useState(current?.donts.join("\n") ?? "");
  const [banned, setBanned] = useState(current?.banned_phrases.join("\n") ?? "");
  const [cta, setCta] = useState(current?.call_to_action ?? "");
  const [notes, setNotes] = useState(current?.notes ?? "");
  const save = useMutation({
    meta: { success: "Guidelines saved as a new version" },
    mutationFn: () =>
      endpoints.saveGuidelines(creatorId, {
        dos: lines(dos),
        donts: lines(donts),
        banned_phrases: lines(banned),
        call_to_action: cta.trim(),
        notes: notes.trim(),
      }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["guidelines", creatorId] }),
  });
  function submit(e: FormEvent) {
    e.preventDefault();
    save.mutate();
  }
  const area = (id: string, label: string, hint: string, value: string, set: (v: string) => void) => (
    <div>
      <label htmlFor={id} className="label">
        {label}
      </label>
      <textarea id={id} className="field" rows={5} value={value} onChange={(e) => set(e.target.value)} />
      <p className="hint mt-1">{hint}</p>
    </div>
  );
  return (
    <form onSubmit={submit} aria-label="Guidelines" className="panel space-y-5 p-5">
      <div className="grid gap-5 lg:grid-cols-2">
        {area("g-dos", "Do", "One rule per line.", dos, setDos)}
        {area("g-donts", "Don't", "One rule per line.", donts, setDonts)}
      </div>
      {area(
        "g-banned",
        "Never say",
        "One word or phrase per line. Every script for this creator is checked against this list; it adds to the built-in list.",
        banned,
        setBanned,
      )}
      <div>
        <label htmlFor="g-cta" className="label">
          Usual call to action
        </label>
        <input id="g-cta" className="field" maxLength={300} value={cta} onChange={(e) => setCta(e.target.value)} />
      </div>
      <div>
        <label htmlFor="g-notes" className="label">
          Notes
        </label>
        <textarea id="g-notes" className="field" rows={3} maxLength={2000} value={notes} onChange={(e) => setNotes(e.target.value)} />
      </div>
      {save.isError && (
        <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
          {save.error.message}
        </p>
      )}
      {save.isSuccess && <p role="status" className="text-sm text-ok">Saved as version {save.data.version}.</p>}
      <button type="submit" className="btn-primary" disabled={save.isPending}>
        {current ? `Save as version ${current.version + 1}` : "Save version 1"}
      </button>
    </form>
  );
}

export function GuidelinesPage() {
  const creatorId = useCreatorId();
  const creators = useQuery({ queryKey: ["creators"], queryFn: endpoints.creators });
  const who = creators.data?.items.find((c) => c.id === creatorId);
  const q = useQuery({
    queryKey: ["guidelines", creatorId],
    queryFn: () => endpoints.guidelines(creatorId),
    enabled: !!creatorId,
  });
  const current = q.data?.items[0];
  return (
    <section aria-labelledby="guide-h" className="space-y-7">
      <header>
        <p className="eyebrow">Operations</p>
        <h1 id="guide-h" className="page-title">
          {who ? `Guidelines for ${who.name}` : "Brand & Guidelines"}
        </h1>
        <p className="mt-1 max-w-prose text-[15px] text-muted">
          The rules a creator's content follows. Saving makes a new version. A video keeps the version it was made with;
          new videos and skill agents use the newest.
        </p>
      </header>
      {!creatorId && (
        <div className="rounded-md border border-dashed border-line p-5">
          <p className="text-sm">Pick a creator to see and edit their guidelines.</p>
          <div className="mt-3 flex flex-wrap gap-2">
            {creators.data?.items.filter((c) => c.status === "active").map((b) => (
              <button key={b.id} type="button" className="btn-secondary btn-sm" onClick={() => setCreator(b.id)}>
                {b.name}
              </button>
            ))}
          </div>
        </div>
      )}
      {creatorId && q.isPending && <p className="hint">Loading guidelines…</p>}
      {q.isError && (
        <p role="alert" className="text-danger">
          Could not load guidelines: {q.error.message}
        </p>
      )}
      {q.data && (
        <>
          <p className="hint">
            {current ? `Current: version ${current.version}, saved ${ist(current.created_at)} IST.` : "No guidelines saved yet."}
          </p>
          {/* Remount when the creator or the current version changes, so the form shows what is saved. */}
          <Editor key={`${creatorId}-${current?.version ?? 0}`} creatorId={creatorId} current={current} />
          {q.data.items.length > 1 && (
            <section aria-labelledby="guide-hist" className="space-y-3">
              <h2 id="guide-hist" className="section-label">
                Earlier versions
              </h2>
              <ul className="panel divide-y divide-line">
                {q.data.items.slice(1).map((g) => (
                  <li key={g.id} className="p-4 text-sm">
                    <span className="font-semibold">Version {g.version}</span>
                    <span className="text-muted"> · {ist(g.created_at)} IST · </span>
                    {g.dos.length} do, {g.donts.length} don't, {g.banned_phrases.length} never say
                  </li>
                ))}
              </ul>
            </section>
          )}
        </>
      )}
    </section>
  );
}
