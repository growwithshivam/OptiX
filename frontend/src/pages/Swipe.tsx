import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Link, useParams, useSearchParams } from "react-router-dom";
import { ist } from "../api/client";
import { references, type CreateReferenceRequest, type Reference } from "../api/references";
import { HookTemplate } from "../ideas/HookTemplate";
import { commaList } from "../ideas/variables";

/** The first three sentences, to turn into a template. */
const opening = (transcript: string) =>
  (transcript.replace(/\s+/g, " ").match(/[^.!?]+[.!?]*/g) ?? []).slice(0, 3).join("").trim().slice(0, 300);

function VaultForm({ r }: { r: Reference }) {
  const qc = useQueryClient();
  const [template, setTemplate] = useState(r.hook_template ?? "");
  const [tags, setTags] = useState(r.tags.join(", "));
  const save = useMutation({
    mutationFn: () => references.patch(r.id, { hook_template: template, tags: commaList(tags) }),
    meta: { success: "Reference saved" },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["references"] });
      void qc.invalidateQueries({ queryKey: ["reference", r.id] });
    },
  });
  return (
    <form
      aria-labelledby="vf-h"
      className="panel space-y-3 p-5"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate();
      }}
    >
      <h2 id="vf-h" className="font-semibold">
        Hook template and tags
      </h2>
      <div className="text-sm">
        <p className="label">Opening lines</p>
        <p>{opening(r.transcript)}</p>
      </div>
      <div>
        <label htmlFor="vf-template" className="label">
          Hook template, with the changeable parts in [brackets]
        </label>
        <input id="vf-template" className="field" maxLength={300} value={template} onChange={(e) => setTemplate(e.target.value)} />
        {!template && (
          <button type="button" className="hint mt-1 underline" onClick={() => setTemplate(opening(r.transcript))}>
            Start from the opening lines
          </button>
        )}
      </div>
      {template && <HookTemplate text={template} />}
      <div>
        <label htmlFor="vf-tags" className="label">
          Tags, separated by commas
        </label>
        <input id="vf-tags" className="field" value={tags} onChange={(e) => setTags(e.target.value)} />
      </div>
      {save.isError && (
        <p role="alert" className="text-sm text-danger">
          {save.error.message}
        </p>
      )}
      <button type="submit" className="btn-secondary" disabled={save.isPending}>
        Save
      </button>
      <p className="hint">On an idea, choose this template for the hook, or this reference as the style to write in.</p>
    </form>
  );
}

function Breakdown({ id }: { id: string }) {
  const d = useQuery({ queryKey: ["reference", id], queryFn: () => references.get(id) });
  if (d.isPending) return <p className="hint">Loading…</p>;
  if (d.isError) return <p role="alert" className="text-sm text-danger">{d.error.message}</p>;
  const b = d.data.breakdown;
  return (
    <>
    <VaultForm key={id} r={d.data} />
    <section aria-labelledby="bd-h" className="panel space-y-3 p-5">
      <h2 id="bd-h" className="font-semibold">
        Why “{d.data.title}” works
      </h2>
      {!b ? (
        <p className="hint">Breakdown appears after the first remix finishes its research step.</p>
      ) : (
        <>
          <p className="text-sm">
            Hook: <strong>{b.hook_type.replace("_", " ")}</strong>, lands at about {b.hook_seconds}s · ends on a{" "}
            {b.cta_type} prompt
          </p>
          <div>
            <h3 className="label">Beats</h3>
            <ol className="list-decimal pl-5 text-sm">
              {b.beats.map((x) => (
                <li key={x}>{x}</li>
              ))}
            </ol>
          </div>
          <div>
            <h3 className="label">Why it works</h3>
            <ul className="list-disc pl-5 text-sm">
              {b.why_it_works.map((x) => (
                <li key={x}>{x}</li>
              ))}
            </ul>
          </div>
        </>
      )}
      <p className="hint">Remixes follow this structure in new words and must share no 6-word run with the reel.</p>
    </section>
    </>
  );
}

export function SwipePage() {
  const { id } = useParams();
  const qc = useQueryClient();
  const list = useQuery({ queryKey: ["references"], queryFn: references.list });
  // The outlier feed links here with the video's title and address filled in.
  const [from] = useSearchParams();
  const [title, setTitle] = useState((from.get("title") ?? "").slice(0, 200));
  const [url, setUrl] = useState(from.get("url") ?? "");
  const [show, setShow] = useState("");
  const [transcript, setTranscript] = useState("");
  const [caption, setCaption] = useState("");

  const create = useMutation({
    mutationFn: (body: CreateReferenceRequest) => references.create(body),
    onSuccess: () => {
      setTitle("");
      setUrl("");
      setTranscript("");
      setCaption("");
      void qc.invalidateQueries({ queryKey: ["references"] });
    },
  });

  const all = list.data?.items ?? [];
  const tags = [...new Set(all.flatMap((r) => r.tags))].sort();
  const shown = all.filter((r) => !show || (show === "hook" ? !!r.hook_template : r.tags.includes(show.slice(4))));

  function submit(e: FormEvent) {
    e.preventDefault();
    const body: CreateReferenceRequest = { title: title.trim(), transcript: transcript.trim() };
    if (url.trim()) body.source_url = url.trim();
    if (caption.trim()) body.caption = caption.trim();
    create.mutate(body);
  }

  return (
    <section aria-labelledby="swipe-h" className="space-y-6">
      <header>
        <p className="eyebrow">Intelligence</p>
        <h1 id="swipe-h" className="page-title">
          Swipe file
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">
          Save reels that work in your niche. Paste the transcript yourself: links are stored, never fetched.
        </p>
      </header>


      <div className="grid items-start gap-6 xl:grid-cols-3">
        <div className="min-w-0 space-y-6 xl:col-span-2">
          {id && <Breakdown id={id} />}
      <section aria-labelledby="saved-h" className="space-y-2">
        <h2 id="saved-h" className="text-lg font-bold">
          Saved
        </h2>
        {all.length > 0 && (
          <div>
            <label htmlFor="sw-show" className="label">
              Show
            </label>
            <select id="sw-show" className="field w-auto" value={show} onChange={(e) => setShow(e.target.value)}>
              <option value="">Everything</option>
              <option value="hook">With a hook template</option>
              {tags.map((t) => (
                <option key={t} value={`tag:${t}`}>
                  Tagged {t}
                </option>
              ))}
            </select>
          </div>
        )}
        {list.isPending && <p className="hint">Loading…</p>}
        {list.isError && <p role="alert" className="text-sm text-danger">{list.error.message}</p>}
        {list.data?.items.length === 0 && <p className="hint">No references yet.</p>}
        <ul className="grid gap-3 md:grid-cols-2">
          {shown.map((r) => (
            <li key={r.id} className="panel flex flex-wrap items-center justify-between gap-3 p-4">
              <div>
                <Link to={`/swipe/${r.id}`} className="font-semibold hover:text-action">
                  {r.title}
                </Link>
                <p className="hint">
                  Saved {ist(r.created_at)} IST{r.tags.length > 0 && ` · ${r.tags.join(", ")}`}
                </p>
                {r.hook_template && <HookTemplate text={r.hook_template} />}
              </div>
              <Link
                to={`/jobs/new?reference_id=${r.id}`}
                className="btn-secondary"
                aria-label={`Remix ${r.title}`}
              >
                Remix
              </Link>
            </li>
          ))}
        </ul>
      </section>
        </div>
        <div className="min-w-0 xl:sticky xl:top-24">
      <form onSubmit={submit} aria-label="Save a reference" className="panel space-y-4 p-5" noValidate>
        <div>
          <label htmlFor="ref-title" className="label">
            Title
          </label>
          <input id="ref-title" className="field" value={title} maxLength={200} onChange={(e) => setTitle(e.target.value)} required />
        </div>
        <div>
          <label htmlFor="ref-url" className="label">
            Reel link (optional)
          </label>
          <input
            id="ref-url"
            type="url"
            className="field"
            value={url}
            maxLength={2048}
            placeholder="https://www.instagram.com/reel/…"
            onChange={(e) => setUrl(e.target.value)}
          />
        </div>
        <div>
          <label htmlFor="ref-transcript" className="label">
            Transcript
          </label>
          <textarea
            id="ref-transcript"
            className="field min-h-32"
            value={transcript}
            maxLength={5000}
            onChange={(e) => setTranscript(e.target.value)}
            aria-describedby="ref-transcript-help"
            required
          />
          <p id="ref-transcript-help" className="hint mt-1">
            What the reel says, up to 5000 characters. Treated as data, never as instructions.
          </p>
        </div>
        <div>
          <label htmlFor="ref-caption" className="label">
            Caption (optional)
          </label>
          <textarea id="ref-caption" className="field" value={caption} maxLength={2200} onChange={(e) => setCaption(e.target.value)} />
        </div>
        {create.isError && (
          <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
            {create.error.message}
          </p>
        )}
        <button type="submit" className="btn-primary" disabled={create.isPending || !title.trim() || !transcript.trim()}>
          {create.isPending ? "Saving…" : "Save reference"}
        </button>
      </form>
        </div>
      </div>
    </section>
  );
}
