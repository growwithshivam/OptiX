import { safeHref } from "../lib/utils";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Link, useLocation, useNavigate, useParams } from "react-router-dom";
import { endpoints, ist, PLATFORM } from "../api/client";
import { radar, type Idea } from "../api/radar";
import { Synthetic } from "../components/RadarBits";
import { ViewTabs } from "../components/ui/view-tabs";
import { useCreatorId } from "../creator";
import { AiEdit, HookStylePanel, RemixPanel, ResearchPanel, Teleprompter, Versions } from "../ideas/panels";
import { editorBrief, ideaRows, lines, spoken } from "../ideas/variables";
import { Patterns, Pitch } from "../ideas/views";
import { saveCsv, toCsv } from "../lib/csv";

const STATUS: Record<Idea["status"], string> = {
  saved: "Saved",
  generating: "Writing…",
  scripted: "Scripted",
  in_production: "Video made",
  archived: "Archived",
};
/** Board columns: what is waiting to be written, what has a script, and what became a video. */
const BOARD: [string, Idea["status"][]][] = [
  ["Saved", ["saved"]],
  ["Scripted", ["generating", "scripted"]],
  ["Video made", ["in_production"]],
];
const VIEWS: [string, string][] = [
  ["/ideas", "Board"],
  ["/ideas/pitch", "Pitch"],
  ["/ideas/patterns", "Patterns"],
];
const PITCH = { go: "Go", later: "Later", no_go: "No-go" };
const PLATFORMS = ["youtube", "instagram", "tiktok", "linkedin", "facebook"] as const;

function IdeaEditor({ id }: { id: string }) {
  const qc = useQueryClient();
  const nav = useNavigate();
  const d = useQuery({
    queryKey: ["idea", id],
    queryFn: () => radar.idea(id),
    refetchInterval: (q) => (q.state.data?.status === "generating" ? 2000 : false),
  });
  const [draft, setDraft] = useState<{ v: number; title: string; angle: string; hooks: string; outline: string; script: string } | null>(null);
  const [selection, setSelection] = useState("");
  const idea = d.data;
  // Reset the form whenever the server's version moves on (a generation finished, or a save).
  // A draft from an older version is stale: it neither blocks "Make the video" nor enables Save.
  const dirty = !!draft && draft.v === idea?.version;
  const form =
    idea && !dirty
      ? { v: idea.version, title: idea.title, angle: idea.angle, hooks: idea.hooks.join("\n"), outline: idea.outline.join("\n"), script: idea.script ?? "" }
      : draft;
  const done = () => void qc.invalidateQueries({ queryKey: ["idea", id] });
  const save = useMutation({
    mutationFn: () =>
      radar.patchIdea(id, { title: form!.title.trim(), angle: form!.angle.trim(), hooks: lines(form!.hooks), outline: lines(form!.outline), script: form!.script }),
    onSuccess: () => {
      setDraft(null);
      done();
      void qc.invalidateQueries({ queryKey: ["ideas"] });
    },
  });
  const gen = useMutation({ mutationFn: () => radar.generate(id), onSuccess: done });
  const make = useMutation({ mutationFn: () => radar.toJob(id), onSuccess: (r) => nav(`/jobs/${r.job_id}`) });
  const archive = useMutation({
    mutationFn: () => radar.patchIdea(id, { status: "archived" }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["ideas"] });
      nav("/ideas");
    },
  });
  if (d.isPending) return <p className="hint">Loading…</p>;
  if (d.isError) return <p role="alert" className="text-danger">{d.error.message}</p>;
  if (!idea || !form) return null;
  const locked = idea.status === "in_production" || idea.status === "generating";
  const set = (k: keyof typeof form) => (e: { target: { value: string } }) => setDraft({ ...form, [k]: e.target.value });
  const panel = { idea, locked, busy: locked || dirty };
  const err = save.error ?? gen.error ?? make.error ?? archive.error;
  return (
    <article aria-labelledby="idea-h" className="space-y-4">
      <Link to="/ideas" className="hint inline-block underline">
        ← All ideas
      </Link>
      <div className="flex flex-wrap items-center gap-3">
        <h2 id="idea-h" className="text-xl font-semibold">
          {idea.title}
        </h2>
        <span className="rounded-full bg-raise px-2 text-xs">{STATUS[idea.status]}</span>
        <Synthetic on={idea.synthetic} />
        {idea.topic_id && (
          <Link to={`/radar/${idea.topic_id}`} className="hint underline">
            From the Radar
          </Link>
        )}
        {idea.job_id && (
          <Link to={`/jobs/${idea.job_id}`} className="hint underline">
            Open the video
          </Link>
        )}
        {idea.pitch && <span className="rounded-full bg-raise px-2 text-xs">{PITCH[idea.pitch]}</span>}
        {idea.script && (
          <span className="flex flex-wrap gap-2 sm:ml-auto">
            <Teleprompter script={idea.script} />
            <button type="button" className="btn-secondary" onClick={() => saveCsv("editor-brief.txt", editorBrief(idea), "text/plain")}>
              Editor brief
            </button>
          </span>
        )}
      </div>
      {idea.pitch_note && <p className="text-sm text-muted">Pitch note: {idea.pitch_note}</p>}
      <RemixPanel {...panel} />
      <ResearchPanel {...panel} />
      <HookStylePanel {...panel} />
      <form
        className="panel space-y-4 p-5"
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          save.mutate();
        }}
      >
        <fieldset disabled={locked} className="space-y-4">
          <div>
            <label htmlFor="i-title" className="label">
              Title
            </label>
            <input id="i-title" className="field" value={form.title} maxLength={200} onChange={set("title")} />
          </div>
          <div>
            <label htmlFor="i-angle" className="label">
              Angle
            </label>
            <input id="i-angle" className="field" value={form.angle} maxLength={400} onChange={set("angle")} />
          </div>
          <div className="grid gap-4 md:grid-cols-2">
            <div>
              <label htmlFor="i-hooks" className="label">
                Hooks, one per line. The first opens the script
              </label>
              <textarea id="i-hooks" className="field min-h-28" value={form.hooks} onChange={set("hooks")} />
            </div>
            <div>
              <label htmlFor="i-outline" className="label">
                Outline, one beat per line
              </label>
              <textarea id="i-outline" className="field min-h-28" value={form.outline} onChange={set("outline")} />
            </div>
          </div>
          <div>
            <label htmlFor="i-script" className="label">
              Script draft
            </label>
            <textarea
              id="i-script"
              className="field min-h-40"
              value={form.script}
              maxLength={8000}
              onChange={set("script")}
              onSelect={(e) => setSelection(e.currentTarget.value.slice(e.currentTarget.selectionStart, e.currentTarget.selectionEnd))}
            />
            <p className="hint mt-1">{spoken(form.script)}</p>
          </div>
        </fieldset>
        <AiEdit {...panel} selection={selection} />
        {err && (
          <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
            {err.message}
          </p>
        )}
        {!!(idea.originality as { warnings?: string[] } | null)?.warnings?.length && (
          <div role="status" className="rounded-md bg-wait-bg p-3 text-sm text-wait">
            <p className="font-medium">Check the wording before you use it:</p>
            <ul className="list-disc pl-5">
              {(idea.originality as { warnings: string[] }).warnings.map((w) => (
                <li key={w}>{w}</li>
              ))}
            </ul>
          </div>
        )}
        {idea.status === "generating" && <p className="hint">Writing hooks, outline and a script from the evidence…</p>}
        <div className="flex flex-wrap gap-2">
          <button type="submit" className="btn-secondary" disabled={locked || save.isPending || !dirty}>
            Save changes
          </button>
          <button type="button" className="btn-secondary" disabled={locked || gen.isPending} onClick={() => gen.mutate()}>
            {idea.script ? "Write again from evidence" : "Write from evidence"}
          </button>
          <button type="button" className="btn-primary" disabled={locked || make.isPending || dirty} onClick={() => make.mutate()}>
            Make the video
          </button>
          <button type="button" className="btn-secondary" disabled={locked || archive.isPending} onClick={() => archive.mutate()}>
            Archive
          </button>
        </div>
        <p className="hint">Writing follows your angle, key points, opening hook, template and style. An angle and hooks you already have stay as they are.</p>
        <p className="hint">The video follows your opening hook and script. Claims without evidence are changed or left out, and nothing is published before you approve it.</p>
      </form>
      <Versions {...panel} />
      {idea.evidence.length > 0 && (
        <section aria-labelledby="ie-h" className="panel space-y-2 p-5">
          <h3 id="ie-h" className="font-semibold">
            Built on
          </h3>
          <ul className="list-disc pl-5 text-sm">
            {idea.evidence.map((e, i) => (
              <li key={String(e.id ?? i)}>
                <a href={safeHref(e.url)} target="_blank" rel="noreferrer" className="underline">
                  {String(e.title ?? e.url)}
                </a>
              </li>
            ))}
          </ul>
        </section>
      )}
    </article>
  );
}

function NewIdea() {
  const qc = useQueryClient();
  const nav = useNavigate();
  const creatorId = useCreatorId();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const brands = me.data?.brands ?? [];
  const [title, setTitle] = useState("");
  const [source, setSource] = useState("");
  const [brand, setBrand] = useState("");
  const [platform, setPlatform] = useState<(typeof PLATFORMS)[number]>("youtube");
  const brandId = brand || creatorId || brands[0]?.id || "";
  const create = useMutation({
    mutationFn: () => radar.createIdea({ brand_id: brandId, title: title.trim(), platform, ...(source.trim() ? { source_url: source.trim() } : {}) }),
    onSuccess: (i) => {
      void qc.invalidateQueries({ queryKey: ["ideas"] });
      nav(`/ideas/${i.id}`);
    },
  });
  return (
    <form
      className="panel flex flex-wrap items-end gap-3 p-4"
      onSubmit={(e) => {
        e.preventDefault();
        create.mutate();
      }}
    >
      <div className="min-w-56 flex-1">
        <label htmlFor="n-title" className="label">
          New idea
        </label>
        <input id="n-title" className="field" value={title} maxLength={200} placeholder="Your own idea" onChange={(e) => setTitle(e.target.value)} />
      </div>
      <div className="min-w-48 flex-1">
        <label htmlFor="n-source" className="label">
          Where it came from (optional)
        </label>
        <input id="n-source" type="url" className="field" value={source} maxLength={2048} placeholder="https:// article or newsletter" onChange={(e) => setSource(e.target.value)} />
      </div>
      {brands.length > 1 && (
        <div>
          <label htmlFor="n-brand" className="label">
            Creator
          </label>
          <select id="n-brand" className="field" value={brandId} onChange={(e) => setBrand(e.target.value)}>
            {brands.map((b) => (
              <option key={b.id} value={b.id}>
                {b.name}
              </option>
            ))}
          </select>
        </div>
      )}
      <div>
        <label htmlFor="n-platform" className="label">
          Platform
        </label>
        <select id="n-platform" className="field" value={platform} onChange={(e) => setPlatform(e.target.value as typeof platform)}>
          {PLATFORMS.map((p) => (
            <option key={p} value={p}>
              {PLATFORM[p] ?? p}
            </option>
          ))}
        </select>
      </div>
      <button type="submit" className="btn-primary" disabled={create.isPending || title.trim().length < 3 || !brandId}>
        Add idea
      </button>
      {create.isError && (
        <p role="alert" className="w-full text-sm text-danger">
          {create.error.message}
        </p>
      )}
    </form>
  );
}

export function IdeasPage() {
  const { id } = useParams();
  const { pathname } = useLocation();
  const creatorId = useCreatorId();
  const list = useQuery({ queryKey: ["ideas", creatorId], queryFn: () => radar.ideas(creatorId || undefined), enabled: !id });
  return (
    <section aria-labelledby="ideas-h" className="space-y-6">
      <header className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <p className="eyebrow">Intelligence</p>
          <h1 id="ideas-h" className="page-title">
            Ideas
          </h1>
          <p className="mt-1 max-w-3xl text-[15px] text-muted">
            Save ideas from the{" "}
            <Link to="/radar" className="underline">
              Trend Radar
            </Link>{" "}
            or write your own, get hooks and a script built on collected evidence, then make the video.
          </p>
        </div>
        {!id && (
          <div className="flex flex-wrap gap-2">
            <ViewTabs views={VIEWS} current={pathname} />
            <button type="button" className="btn-secondary" disabled={!list.data?.items.length} onClick={() => saveCsv("ideas.csv", toCsv(ideaRows(list.data!.items)))}>
              Download CSV
            </button>
          </div>
        )}
      </header>
      {id ? (
        <div className="max-w-4xl">
          <IdeaEditor key={id} id={id} />
        </div>
      ) : (
        <>
          {pathname === "/ideas" && <NewIdea />}
          {list.isPending && <p className="hint">Loading ideas…</p>}
          {list.isError && <p role="alert" className="text-danger">{list.error.message}</p>}
          {pathname === "/ideas" && list.data?.items.length === 0 && <p className="hint">No ideas yet.</p>}
          {pathname === "/ideas/pitch" && list.data && <Pitch ideas={list.data.items} />}
          {pathname === "/ideas/patterns" && list.data && <Patterns ideas={list.data.items} />}
          {pathname === "/ideas" && !!list.data?.items.length && (
            <div className="grid items-start gap-4 lg:grid-cols-3">
              {BOARD.map(([title, states]) => {
                const col = list.data.items.filter((i) => states.includes(i.status));
                return (
                  <section key={title} aria-label={`${title} ideas`} className="space-y-3 rounded-2xl bg-well p-3">
                    <h2 className="flex items-center justify-between px-1 text-[15px] font-bold">
                      {title}
                      <span className="rounded-full bg-surface px-2 text-xs font-semibold text-muted">{col.length}</span>
                    </h2>
                    {col.length === 0 && <p className="hint px-1">None.</p>}
                    <ul className="space-y-3">
                      {col.map((i) => (
                        <li key={i.id} className="panel space-y-2 p-4">
                          <Link to={`/ideas/${i.id}`} className="block font-semibold hover:text-action">
                            {i.title}
                          </Link>
                          <p className="hint">
                            {PLATFORM[i.platform] ?? i.platform} · updated {ist(i.updated_at)} IST
                          </p>
                          <span className="flex flex-wrap items-center gap-2">
                            <Synthetic on={i.synthetic} />
                            <span className="rounded-full bg-raise px-2 py-0.5 text-xs font-semibold text-action">{STATUS[i.status]}</span>
                            {i.pitch && <span className="rounded-full bg-raise px-2 py-0.5 text-xs font-semibold">{PITCH[i.pitch]}</span>}
                          </span>
                        </li>
                      ))}
                    </ul>
                  </section>
                );
              })}
            </div>
          )}
        </>
      )}
    </section>
  );
}
