import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Download, FileUp } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router-dom";
import { endpoints, ist } from "../api/client";
import { directory, isCreatorOps, type CreatorField, type CreatorFile, type CreatorFilePreview, type CreatorImportReport } from "../api/directory";
import { Failure } from "../components/Form";
import { QueryState } from "../components/QueryState";
import { notify } from "../lib/notify";

const MAX = 10 * 1024 * 1024;
const FIELDS: Record<CreatorField, string> = {
  name: "Name",
  instagram: "Instagram account",
  instagram_followers: "Instagram followers",
  youtube: "YouTube channel",
  youtube_followers: "YouTube subscribers",
  facebook: "Facebook page",
  facebook_followers: "Facebook followers",
  city: "City",
  state: "State",
  pin_code: "PIN code",
  languages: "Languages",
  niches: "Categories",
  phone: "Phone",
  email: "Email",
  rate: "Price per post",
};

const Counts = ({ r }: { r: { inserted: number; merged: number; rejected: number } }) => (
  <>
    {r.inserted} new, {r.merged} already here, {r.rejected} left out
  </>
);

function Report({ r, again }: { r: CreatorImportReport; again: () => void }) {
  return (
    <section aria-labelledby="done-h" className="panel space-y-4 p-5">
      <h2 id="done-h" role="status" className="text-lg font-semibold">
        Imported {r.filename}: <Counts r={r} />
      </h2>
      {r.problems.length > 0 && (
        <details open={r.rejected > 0} className="rounded-md border border-line p-3 text-sm">
          <summary className="min-h-6 cursor-pointer font-semibold">
            {r.problems.length === 500 ? "The first 500 rows" : `${r.problems.length} ${r.problems.length === 1 ? "row" : "rows"}`} with something to check
          </summary>
          <ul className="mt-3 max-h-80 space-y-1.5 overflow-y-auto">
            {r.problems.map((p) => (
              <li key={p.row}>
                <span className="font-medium">Creator {p.row} in the file</span>
                {p.rejected ? <span className="text-danger"> left out</span> : <span className="text-muted"> added</span>}: {p.notes.join("; ")}
              </li>
            ))}
          </ul>
        </details>
      )}
      <p className="hint">New creators wait for review before they can be used in a campaign.</p>
      <div className="flex flex-wrap gap-2">
        <Link to="/directory" className="btn-primary">
          Open the directory
        </Link>
        <button type="button" className="btn-secondary" onClick={again}>
          Import another file
        </button>
      </div>
    </section>
  );
}

function Mapping({ p, busy, change }: { p: CreatorFilePreview; busy: boolean; change: (m: Record<string, CreatorField>) => void }) {
  const map = Object.fromEntries(p.columns.flatMap((c) => (c.field ? [[c.index, c.field]] : []))) as Record<string, CreatorField>;
  const pick = (index: number, field: CreatorField | "") => {
    // A field belongs to one column, so choosing it here takes it from the column that had it.
    const next = Object.fromEntries(Object.entries(map).filter(([i, f]) => i !== String(index) && f !== field));
    change(field ? { ...next, [index]: field } : next);
  };
  return (
    <div className="max-h-[28rem] overflow-y-auto rounded-md border border-line">
      <table className="w-full text-left text-sm">
        <caption className="sr-only">Which column holds what</caption>
        <thead className="border-b border-line text-muted">
          <tr>
            <th scope="col" className="px-3 py-2 font-medium">
              Column in your file
            </th>
            <th scope="col" className="px-3 py-2 font-medium">
              Is saved as
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {p.columns.map((c) => (
            <tr key={c.index}>
              <th scope="row" className="px-3 py-2 font-medium break-words">
                {c.name || `Column ${c.index + 1}`}
                <span className="block font-normal text-muted">
                  {c.filled} of {p.rows} filled
                </span>
              </th>
              <td className="px-3 py-2">
                <select aria-label={`${c.name || `Column ${c.index + 1}`} is saved as`} className="field mt-0" disabled={busy} value={c.field ?? ""} onChange={(e) => pick(c.index, e.target.value as CreatorField | "")}>
                  <option value="">Not imported</option>
                  {Object.entries(FIELDS).map(([k, t]) => (
                    <option key={k} value={k}>
                      {t}
                    </option>
                  ))}
                </select>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function DirectoryImportPage() {
  const qc = useQueryClient();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const can = isCreatorOps(me.data);
  const past = useQuery({ queryKey: ["directory", "imports"], queryFn: directory.imports, enabled: can });
  const [file, setFile] = useState<CreatorFile>();
  const [consent, setConsent] = useState("");
  const look = useMutation({ mutationFn: directory.preview });
  const run = useMutation({
    mutationFn: () => directory.import({ ...file!, consent_basis: consent.trim() || null }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["directory"] }),
  });
  const p = look.data;
  const start = async (f: File | undefined) => {
    if (!f) return;
    if (/\.(xlsx?|ods|numbers)$/i.test(f.name)) return void notify.error("Save the sheet as CSV first, then choose that file.");
    if (f.size > MAX) return void notify.error("This file is larger than 10 MB. Split it into smaller files.");
    const next = { filename: f.name, text: await f.text(), demo: /demo/i.test(f.name) };
    run.reset();
    setFile(next);
    look.mutate(next);
  };
  const named = p?.columns.some((c) => c.field === "name");
  return (
    <section aria-labelledby="imp-h" className="space-y-6">
      <header className="space-y-2">
        <Link to="/directory" className="inline-flex min-h-9 items-center gap-2 text-sm font-medium text-muted hover:text-ink">
          <ArrowLeft aria-hidden="true" className="size-4" /> Creator directory
        </Link>
        <h1 id="imp-h" className="page-title">
          Import creators
        </h1>
        <p className="max-w-3xl text-[15px] text-muted">A CSV or JSON list, up to 10,000 creators. Importing the same list again updates follower counts and adds nobody twice.</p>
      </header>
      <QueryState q={me} what="your access" />
      {me.data && !can && <p className="panel p-5">Importing needs the Creator Ops duty. A workspace owner gives it on the Team page.</p>}
      {run.data && (
        <Report
          r={run.data}
          again={() => {
            run.reset();
            look.reset();
            setFile(undefined);
          }}
        />
      )}
      {can && !run.data && (
        <div className="grid items-start gap-6 xl:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
          <section aria-labelledby="file-h" className="panel space-y-4 p-5">
            <h2 id="file-h" className="text-lg font-semibold">
              {file ? file.filename : "1. Choose a file"}
            </h2>
            <div className="flex flex-wrap gap-2">
              <label className={`${file ? "btn-secondary" : "btn-primary"} cursor-pointer focus-within:outline-2 focus-within:outline-offset-2 focus-within:outline-focus`}>
                <FileUp aria-hidden="true" className="size-4" /> {file ? "Choose another file" : "Choose file"}
                <input
                  type="file"
                  accept=".csv,.tsv,.txt,.json"
                  aria-label="Creator list"
                  className="sr-only"
                  onChange={(e) => {
                    void start(e.target.files?.[0]);
                    e.target.value = "";
                  }}
                />
              </label>
              <a className="btn-secondary" href="/demo-creators.csv" download>
                <Download aria-hidden="true" className="size-4" /> Get the demo file
              </a>
            </div>
            <Failure error={look.error} />
            {look.isPending && !p && (
              <p role="status" className="hint">
                Reading the file
              </p>
            )}
            {p && file && (
              <>
                <h3 className="font-semibold">2. Check the columns</h3>
                <Mapping
                  p={p}
                  busy={look.isPending}
                  change={(mapping) => {
                    const next = { ...file, mapping };
                    setFile(next);
                    look.mutate(next);
                  }}
                />
              </>
            )}
          </section>
          {p && file && (
            <form
              className="panel space-y-4 p-5"
              onSubmit={(e) => {
                e.preventDefault();
                run.mutate();
              }}
            >
              <h2 className="text-lg font-semibold">3. Import</h2>
              <p role="status" className="text-sm">
                {p.usable} of {p.rows} rows can be used{p.repeated ? `, ${p.repeated} of them repeat an account from this file` : ""}.
              </p>
              {p.notes.length > 0 && (
                <ul className="space-y-1 text-sm text-muted">
                  {p.notes.slice(0, 8).map((n) => (
                    <li key={n.text}>
                      {n.text} ({n.rows} {n.rows === 1 ? "row" : "rows"})
                    </li>
                  ))}
                </ul>
              )}
              <div>
                <label htmlFor="basis" className="label">
                  How did these creators agree to be contacted?
                </label>
                <input id="basis" className="field" maxLength={300} value={consent} placeholder="For example: joined through our sign-up form" onChange={(e) => setConsent(e.target.value)} />
                <p className="hint mt-1">Leave it empty if you are not sure. They are imported, but cannot be used until someone records it.</p>
              </div>
              <label className="flex min-h-9 items-center gap-3 text-sm">
                <input type="checkbox" className="size-4 accent-action" checked={file.demo} onChange={(e) => setFile({ ...file, demo: e.target.checked })} />
                These are made-up demo creators
              </label>
              <Failure error={run.error} />
              {!named && <p className="text-sm text-wait">Choose the column that holds the name.</p>}
              <button type="submit" className="btn-primary" disabled={!p.usable || !named || look.isPending || run.isPending}>
                {run.isPending ? "Importing" : `Import ${p.usable} ${p.usable === 1 ? "row" : "rows"}`}
              </button>
            </form>
          )}
        </div>
      )}
      {!!past.data?.items.length && (
        <section aria-labelledby="past-h" className="space-y-3">
          <h2 id="past-h" className="text-lg font-semibold">
            Earlier imports
          </h2>
          <ul className="panel divide-y divide-line text-sm">
            {past.data.items.map((i) => (
              <li key={i.id} className="flex flex-wrap justify-between gap-x-6 gap-y-1 p-4">
                <span className="min-w-0 font-medium break-all">
                  {i.filename} {i.demo && <span className="text-wait">(demo)</span>}
                </span>
                <span className="text-muted">
                  <Counts r={i} /> · {i.created_by} · {ist(i.created_at)}
                </span>
              </li>
            ))}
          </ul>
        </section>
      )}
    </section>
  );
}
