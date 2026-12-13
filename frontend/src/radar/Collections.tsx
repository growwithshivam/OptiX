import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { PLATFORM } from "../api/client";
import { radar, type CollectionCategory, type ScoredVideo } from "../api/radar";
import { Confirm } from "../components/ui/confirm";
import { VARIABLES } from "../ideas/variables";
import { saveCsv, toCsv } from "../lib/csv";
import { VideoTable } from "./VideoTable";

const CATEGORIES: [CollectionCategory, string][] = [
  ["formats", "Formats"],
  ["editing_styles", "Editing styles"],
  ["visual_hooks", "Visual hooks"],
  ["signature_series", "Signature series"],
];

const SORTS: Record<string, [string, (a: ScoredVideo, b: ScoredVideo) => number]> = {
  ratio: ["Biggest outliers", (a, b) => (b.ratio ?? -1) - (a.ratio ?? -1)],
  views: ["Most views", (a, b) => (b.views ?? -1) - (a.views ?? -1)],
  recent: ["Newest", (a, b) => (b.published_at ?? "").localeCompare(a.published_at ?? "")],
};

export function Collections() {
  const qc = useQueryClient();
  const nav = useNavigate();
  const q = useQuery({ queryKey: ["collections"], queryFn: radar.collections });
  const [name, setName] = useState("");
  const [category, setCategory] = useState<CollectionCategory>("formats");
  const [find, setFind] = useState("");
  const create = useMutation({
    mutationFn: () => radar.createCollection({ name: name.trim(), category }),
    onSuccess: (c) => {
      void qc.invalidateQueries({ queryKey: ["collections"] });
      nav(`/radar/collections/${c.id}`);
    },
  });
  const shown = (q.data?.items ?? []).filter((c) => c.name.toLowerCase().includes(find.trim().toLowerCase()));
  return (
    <div className="space-y-4">
      <form
        className="panel flex flex-wrap items-end gap-3 p-4"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        <div className="min-w-56 flex-1">
          <label htmlFor="co-name" className="label">
            New collection
          </label>
          <input id="co-name" className="field" maxLength={80} placeholder="e.g. Split screen comparisons" value={name} onChange={(e) => setName(e.target.value)} />
        </div>
        <div>
          <label htmlFor="co-cat" className="label">
            Category
          </label>
          <select id="co-cat" className="field w-auto" value={category} onChange={(e) => setCategory(e.target.value as CollectionCategory)}>
            {CATEGORIES.map(([k, label]) => (
              <option key={k} value={k}>
                {label}
              </option>
            ))}
          </select>
        </div>
        <button type="submit" className="btn-primary" disabled={!name.trim() || create.isPending}>
          Create
        </button>
        {create.isError && <p role="alert" className="w-full text-sm text-danger">{create.error.message}</p>}
      </form>
      {q.isPending && <p className="hint">Loading collections…</p>}
      {q.isError && <p role="alert" className="text-danger">{q.error.message}</p>}
      {q.data?.items.length === 0 && <p className="hint">No collections yet. Create one, then open a video and add it.</p>}
      {!!q.data?.items.length && (
        <>
          <input type="search" className="field max-w-xs" aria-label="Find a collection" placeholder="Find a collection" value={find} onChange={(e) => setFind(e.target.value)} />
          {shown.length === 0 && <p className="hint">Nothing matches.</p>}
          <div className="grid gap-4 md:grid-cols-2">
            {CATEGORIES.map(([k, label]) => {
              const rows = shown.filter((c) => c.category === k);
              return (
                rows.length > 0 && (
                  <section key={k} aria-label={label} className="panel p-5">
                    <h2 className="mb-2 font-semibold">{label}</h2>
                    <ul className="divide-y divide-line">
                      {rows.map((c) => (
                        <li key={c.id} className="flex items-center justify-between gap-3 py-2">
                          <Link to={`/radar/collections/${c.id}`} className="min-w-0 underline">
                            {c.name}
                          </Link>
                          <span className="hint shrink-0">
                            {c.content_item_ids.length} {c.content_item_ids.length === 1 ? "video" : "videos"}
                          </span>
                        </li>
                      ))}
                    </ul>
                  </section>
                )
              );
            })}
          </div>
        </>
      )}
    </div>
  );
}

const csvOf = (videos: ScoredVideo[]) =>
  toCsv([
    ["Title", "Link", "Platform", "Creator", "Published (UTC)", "Views", "Times usual", ...VARIABLES.map(([, n]) => n)],
    ...videos.map((v) => [
      v.title ?? "", v.url, PLATFORM[v.platform] ?? v.platform, v.creator ?? "", v.published_at ?? "", v.views ?? "", v.ratio?.toFixed(2) ?? "",
      ...VARIABLES.map(([k]) => v.variables[k] ?? ""),
    ]),
  ]);

export function CollectionView({ id }: { id: string }) {
  const qc = useQueryClient();
  const nav = useNavigate();
  const q = useQuery({ queryKey: ["collections", id], queryFn: () => radar.collection(id) });
  const [find, setFind] = useState("");
  const [sort, setSort] = useState("ratio");
  const done = () => qc.invalidateQueries({ queryKey: ["collections"] });
  const takeOut = useMutation({ mutationFn: (item: string) => radar.inCollection(id, item, false), onSuccess: done });
  const remove = useMutation({
    mutationFn: () => radar.deleteCollection(id),
    onSuccess: () => {
      nav("/radar/collections");
      qc.removeQueries({ queryKey: ["collections", id] });
      void done();
    },
  });
  if (q.isPending) return <p className="hint">Loading…</p>;
  if (q.isError) return <p role="alert" className="text-danger">{q.error.message}</p>;
  const { collection: c, videos } = q.data;
  const text = find.trim().toLowerCase();
  const shown = videos.filter((v) => `${v.title ?? ""} ${v.creator ?? ""}`.toLowerCase().includes(text)).sort(SORTS[sort]![1]);
  const error = takeOut.error ?? remove.error;
  return (
    <article aria-labelledby="co-h" className="space-y-4">
      <Link to="/radar/collections" className="hint inline-block underline">
        ← All collections
      </Link>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 id="co-h" className="text-xl font-semibold">
            {c.name}
          </h2>
          <p className="hint">
            {CATEGORIES.find(([k]) => k === c.category)?.[1]} · {videos.length} {videos.length === 1 ? "video" : "videos"}
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          <button className="btn-secondary" disabled={!videos.length} onClick={() => saveCsv(`collection-${c.name.replace(/[^\p{L}\p{M}\p{N}]+/gu, "-").toLowerCase()}.csv`, csvOf(shown))}>
            Download CSV
          </button>
          <Confirm title={`Delete ${c.name}?`} body="The collection goes. The videos in it stay collected." action="Delete collection" onConfirm={() => remove.mutate()}>
            <button className="btn-secondary" disabled={remove.isPending}>
              Delete
            </button>
          </Confirm>
        </div>
      </div>
      {error && <p role="alert" className="text-sm text-danger">{error.message}</p>}
      {!videos.length ? (
        <p className="hint">
          Nothing here yet. Open a video from{" "}
          <Link to="/radar/outliers" className="underline">
            Outliers
          </Link>{" "}
          and add it to this collection.
        </p>
      ) : (
        <div className="panel">
          <div className="flex flex-wrap items-end gap-3 p-4">
            <input type="search" className="field max-w-xs" aria-label="Find a video or creator" placeholder="Find a video or creator" value={find} onChange={(e) => setFind(e.target.value)} />
            <select className="field w-auto" aria-label="Order" value={sort} onChange={(e) => setSort(e.target.value)}>
              {Object.entries(SORTS).map(([k, [label]]) => (
                <option key={k} value={k}>
                  {label}
                </option>
              ))}
            </select>
          </div>
          {shown.length === 0 ? (
            <p className="hint px-4 pb-4">Nothing matches.</p>
          ) : (
            <VideoTable
              videos={shown}
              caption={`Videos in ${c.name}`}
              action={(v) => (
                <button className="hint underline" aria-label={`Take ${v.title ?? "this video"} out`} disabled={takeOut.isPending} onClick={() => takeOut.mutate(v.content_item_id)}>
                  Take out
                </button>
              )}
            />
          )}
        </div>
      )}
      <p className="hint">A video also leaves when its collected data is deleted: YouTube videos 30 days after their last reading.</p>
    </article>
  );
}

/** On a video: tick the collections it belongs to. */
export function CollectionPicker({ item }: { item: string }) {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["collections"], queryFn: radar.collections });
  const set = useMutation({
    mutationFn: ({ id, on }: { id: string; on: boolean }) => radar.inCollection(id, item, on),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["collections"] }),
  });
  return (
    <section aria-labelledby="cp-h" className="panel space-y-2 p-5">
      <h3 id="cp-h" className="font-semibold">
        Collections
      </h3>
      {q.isError && <p role="alert" className="text-sm text-danger">{q.error.message}</p>}
      {q.data?.items.length === 0 && (
        <p className="hint">
          No collections yet.{" "}
          <Link to="/radar/collections" className="underline">
            Create one
          </Link>
          .
        </p>
      )}
      <div className="flex flex-wrap gap-x-5 gap-y-2">
        {q.data?.items.map((c) => (
          <label key={c.id} className="flex min-h-9 items-center gap-2 text-sm">
            <input type="checkbox" className="shrink-0" checked={c.content_item_ids.includes(item)} disabled={set.isPending} onChange={(e) => set.mutate({ id: c.id, on: e.target.checked })} />
            {c.name}
          </label>
        ))}
      </div>
      {set.isError && <p role="alert" className="text-sm text-danger">{set.error.message}</p>}
    </section>
  );
}
