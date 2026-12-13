import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState, type FormEvent } from "react";
import { Link } from "react-router-dom";
import {
  endpoints,
  ist,
  type EditorParams,
  type SkillRun,
} from "../api/client";
import { isOpen, RunStatus, SkillRunView } from "../components/SkillRunView";

/** What Tony's `scan` returns (media-worker `editor.scan`). */
type Version = {
  version: string;
  styles: string[];
  qc: "none" | "passed" | "failed";
  published: boolean;
  videos: { file: string; passed: boolean; failed_checks: string[] }[];
};
type Project = {
  name: string;
  title: string;
  brand: string;
  has_brief: boolean;
  raw_clips: number;
  parts: string[];
  in_review: string[];
  folders: string[];
  versions: Version[];
  changes: {
    version: string;
    date: string;
    change: string;
    reason: string;
    source: string;
  }[];
};
type Creator = {
  name: string;
  person: string;
  memory: string | null;
  projects: Project[];
};
type Scan = { creators: Creator[]; brain_connected: boolean };

const OPS: Record<string, string> = {
  scan: "Scan the editor folder",
  transcribe: "Transcribe raw footage",
  render: "Render",
  audit: "Audit cuts",
  qc: "QC",
  thumbnails: "Thumbnails",
  promote: "Promote",
  tracker: "Update the tracker",
};
const SOURCES: [string, string][] = [
  ["creator", "The creator"],
  ["brand", "The brand"],
  ["team", "The team"],
  ["internal", "Our own review"],
];

/** Queue one editor operation; Editor Guard's answer comes back as the error. */
function useEdit() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({
      request,
      params,
    }: {
      request: string;
      params: EditorParams;
    }) => endpoints.runSkill({ skill: "tony", request, params }),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["skill-runs"] }),
  });
}

function qcText(v: Version): string {
  if (v.qc === "none") return "No QC yet";
  if (v.qc === "passed") return "QC passed";
  const failed = v.videos
    .filter((x) => !x.passed)
    .map((x) => `${x.failed_checks.join(", ") || "failed"} (${x.file})`);
  return `QC failed: ${failed.join("; ")}`;
}


const QC_CHIP = { none: "bg-raise text-muted", passed: "bg-ok-bg text-ok", failed: "bg-danger-bg text-danger" };

/** What each look does. A project's shot list may define its own looks; those show by name only. */
const LOOKS: Record<string, string> = {
  clean: "Jump cuts with a light punch-in and soft dissolves",
  motion: "The same cut with moving titles and sliding transitions",
};
/** Looks planned in docs/pending/create-studio-full-studio.md (T1, T2, T6, T7, T8). Not built. */
const SOON: [string, string][] = [
  ["Title card", "One large word over the shot, for chapter openers"],
  ["Typed prompt", "A chat bar types on screen, for AI explainers"],
  ["Meter", "A bar runs from one number to another"],
  ["Framed clip", "Your clip in a window on a printed pattern"],
  ["Music card", "Cover, track and artist, for numbered lists"],
];
const TABS = ["Style", "Storyboard", "Draft"] as const;
type Tab = (typeof TABS)[number];

/** The phone on the left: a render that is in review, with the areas Instagram covers drawn on top. */
function Phone({ creator, project, files }: { creator: string; project: string; files: string[] }) {
  const [file, setFile] = useState(files[0] ?? "");
  const [zones, setZones] = useState(false);
  const [url, setUrl] = useState("");
  const load = useMutation({
    mutationFn: () => endpoints.editorPreview(creator, project, file),
    onSuccess: (blob) => setUrl(URL.createObjectURL(blob)),
  });
  useEffect(() => () => URL.revokeObjectURL(url), [url]);
  const id = `phone-${creator}-${project}`.replace(/\W+/g, "-");
  return (
    <div className="space-y-3 lg:sticky lg:top-6">
      <div className="relative mx-auto aspect-[9/16] w-full max-w-[260px] overflow-hidden rounded-[30px] border-[6px] border-ink bg-black shadow-xl">
        {url ? (
          <>
            <video src={url} controls playsInline aria-label={`Draft ${file}`} className="h-full w-full object-contain" />
            {zones && (
              <div aria-hidden="true" className="pointer-events-none absolute inset-0">
                <div className="absolute inset-x-0 top-0 h-[14%] bg-danger/30" />
                <div className="absolute inset-x-0 bottom-0 h-[20%] bg-danger/30" />
                <div className="absolute top-[14%] right-0 bottom-[20%] w-[14%] bg-danger/30" />
              </div>
            )}
          </>
        ) : (
          <div className="flex h-full flex-col items-center justify-center gap-3 rounded-[24px] border-2 border-dashed border-highlight/50 bg-paper p-4 text-center">
            {file ? (
              <>
                <button
                  type="button"
                  aria-label={`Load ${file}`}
                  disabled={load.isPending}
                  onClick={() => load.mutate()}
                  className="press grid h-12 w-12 place-items-center rounded-full bg-surface text-xl text-highlight shadow-md"
                >
                  <span aria-hidden="true">▶</span>
                </button>
                <p className="text-sm font-semibold text-action">{load.isPending ? "Loading…" : "Watch the draft"}</p>
              </>
            ) : (
              <p className="text-sm font-semibold text-muted">No draft yet. The first render lands here.</p>
            )}
          </div>
        )}
      </div>
      {load.isError && (
        <p role="status" className="text-center text-sm text-danger">
          {load.error.message}
        </p>
      )}
      {files.length > 1 && (
        <div>
          <label htmlFor={id} className="label">
            File in review
          </label>
          <select
            id={id}
            className="field bg-surface"
            value={file}
            onChange={(e) => {
              setFile(e.target.value);
              setUrl("");
            }}
          >
            {files.map((f) => (
              <option key={f}>{f}</option>
            ))}
          </select>
        </div>
      )}
      {url && (
        <label className="flex items-center justify-center gap-2 text-sm">
          <input type="checkbox" checked={zones} onChange={(e) => setZones(e.target.checked)} />
          Show where Instagram covers a reel
        </label>
      )}
    </div>
  );
}

function Workspace({ creator, memory, p, isOwner }: { creator: string; memory: string | null; p: Project; isOwner: boolean }) {
  const edit = useEdit();
  const [tab, setTab] = useState<Tab>(p.versions.length ? "Draft" : "Style");
  const [style, setStyle] = useState("");
  const [version, setVersion] = useState("");
  const [part, setPart] = useState(1);
  const [note, setNote] = useState("");
  const [source, setSource] = useState("");
  const [showAll, setShowAll] = useState(false);
  const where = { creator, project: p.name };
  const id = `project-${creator}-${p.name}`.replace(/\W+/g, "-");
  const looks = [...new Set(p.versions.flatMap((v) => v.styles))];
  if (looks.length === 0) looks.push("clean", "motion");
  const latest = p.versions[0];
  const status: Record<Tab, string> = {
    Style: p.versions.length ? "picked" : "your turn",
    Storyboard: p.parts.length ? `${p.parts.length} shot ${p.parts.length === 1 ? "list" : "lists"}` : "no shot list yet",
    Draft: p.in_review.length ? "ready to watch" : latest?.published ? "published" : "not yet",
  };
  function render(e: FormEvent) {
    e.preventDefault();
    const params: EditorParams = { op: "render", ...where, part, version: version.trim(), note: note.trim() };
    if (style) params.style = style;
    if (source) params.feedback_source = source as EditorParams["feedback_source"];
    edit.mutate({ request: `Render ${version.trim()} of ${p.name}`, params });
  }
  const act = (op: EditorParams["op"], v?: string, published = false) =>
    edit.mutate({
      request: `${OPS[op]}${v ? ` ${v}` : ""} of ${p.name}`,
      params: { op, ...where, ...(v ? { version: v } : {}), ...(published ? { published: true } : {}) },
    });
  return (
    <article aria-labelledby={id} className="space-y-5">
      <div role="tablist" aria-label={`Steps for ${p.title}`} className="flex flex-wrap gap-2">
        {TABS.map((t, i) => (
          <button
            key={t}
            type="button"
            role="tab"
            id={`${id}-tab-${t}`}
            aria-selected={tab === t}
            aria-controls={`${id}-panel-${t}`}
            onClick={() => setTab(t)}
            className={`press rounded-full border px-4 py-1.5 text-center leading-tight ${tab === t ? "border-action bg-action text-on-action" : "border-line bg-surface hover:bg-raise"}`}
          >
            <span className="block text-sm font-semibold">
              <span className={tab === t ? undefined : "text-action"}>{i + 1}</span> {t}
            </span>
            <span className={`block text-xs ${tab === t ? "" : "text-action"}`}>{status[t]}</span>
          </button>
        ))}
      </div>

      {edit.isError && (
        <p role="alert" className="rounded-md bg-wait-bg p-3 text-sm text-wait">
          {edit.error.message}
        </p>
      )}
      {edit.isSuccess && <p className="hint">Queued. Follow it under Recent editor runs below.</p>}

      <div className="grid items-start gap-6 lg:grid-cols-[280px_minmax(0,1fr)]">
        <Phone creator={creator} project={p.name} files={p.in_review} />

        <div className="min-w-0 space-y-4">
          <div className="panel p-4">
            <p className="studio-label">Your video</p>
            <h3 id={id} className="mt-1 text-lg font-semibold">
              {p.title}
            </h3>
            <p className="hint">
              {p.raw_clips} raw clips{p.has_brief ? ", has a brief" : ""}
              {p.in_review.length ? `, ${p.in_review.length} in review` : ""}
            </p>
          </div>

          <div role="tabpanel" id={`${id}-panel-Style`} aria-labelledby={`${id}-tab-Style`} hidden={tab !== "Style"} className="panel space-y-3 p-4">
            <p className="studio-label">Pick a style</p>
            <p className="rounded-md bg-well p-3 text-sm">
              Pick a look, then write what you want on the Draft step. Tony renders it and the draft lands in the phone.
            </p>
            <div className="grid grid-cols-2 gap-2 xl:grid-cols-4">
              {[["", "All looks", "Every look rendered, so you choose after watching"] as const, ...looks.map((l) => [l, l[0].toUpperCase() + l.slice(1), LOOKS[l] ?? "A look from this project's shot list"] as const)].map(
                ([value, name, about]) => (
                  <button
                    key={value}
                    type="button"
                    aria-pressed={style === value}
                    onClick={() => setStyle(value)}
                    className={`press rounded-lg border bg-well p-3 text-left ${style === value ? "border-highlight ring-1 ring-highlight" : "border-transparent hover:border-line"}`}
                  >
                    <span className="studio-label">Ready</span>
                    <span className="studio-serif mt-1 block text-xl">{name}</span>
                    <span className="mt-1 block text-sm text-muted">{about}</span>
                  </button>
                ),
              )}
              {SOON.map(([name, about]) => (
                <div key={name} className="rounded-lg bg-well p-3 opacity-60">
                  <span className="studio-label">Coming soon</span>
                  <span className="mt-1 block text-lg font-semibold">{name}</span>
                  <span className="mt-1 block text-sm text-muted">{about}</span>
                </div>
              ))}
            </div>
            <button type="button" className="btn-primary rounded-full" onClick={() => setTab("Draft")}>
              Apply {style ? style[0].toUpperCase() + style.slice(1) : "all looks"}
            </button>
          </div>

          <div role="tabpanel" id={`${id}-panel-Storyboard`} aria-labelledby={`${id}-tab-Storyboard`} hidden={tab !== "Storyboard"} className="panel space-y-4 p-4">
            <p className="studio-label">Storyboard</p>
            <p className="text-sm">{p.parts.length ? `Shot lists: ${p.parts.join(", ")}.` : "No shot list yet. Transcribe the footage, then ask Khusha for one below."}</p>
            <div className="flex flex-wrap gap-2">
              <button className="btn-secondary rounded-full" disabled={edit.isPending} onClick={() => act("transcribe")}>
                Transcribe raw footage
              </button>
              <button className="btn-secondary rounded-full" disabled={edit.isPending} onClick={() => act("tracker")}>
                Update the tracker
              </button>
            </div>
            {memory && (
              <details>
                <summary className="cursor-pointer text-sm font-medium">Standing rules and recent log (Opti Brain)</summary>
                <pre className="mt-3 max-h-80 overflow-auto font-sans text-sm whitespace-pre-wrap">{memory}</pre>
              </details>
            )}
            {p.changes.length > 0 && (
              <div>
                <p className="text-sm font-medium">Recent changes</p>
                <ul className="mt-2 space-y-2 text-sm">
                  {p.changes.map((c, i) => (
                    <li key={i}>
                      <span className="font-medium">{c.version}</span> ({c.date}, asked by {c.source || "unknown"}): {c.change}
                    </li>
                  ))}
                </ul>
              </div>
            )}
          </div>

          <div role="tabpanel" id={`${id}-panel-Draft`} aria-labelledby={`${id}-tab-Draft`} hidden={tab !== "Draft"} className="space-y-4">
            <div className="panel space-y-3 p-4">
              <p className="studio-label">Your draft</p>
              {p.versions.length === 0 && <p className="hint">No versions yet. Ask for the first one below.</p>}
              {p.versions.length > 0 && (
                <div className="overflow-x-auto">
                  <table className="w-full text-left text-sm">
                    <thead className="sr-only">
                      <tr>
                        <th scope="col">Version</th>
                        <th scope="col">Styles</th>
                        <th scope="col">Quality check</th>
                        <th scope="col">Actions</th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-line">
                      {(showAll ? p.versions : p.versions.slice(0, 3)).map((v) => (
                        <tr key={v.version}>
                          <th scope="row" className="py-3 pr-4 font-semibold whitespace-nowrap">
                            {v.version}
                            {v.published && <span className="ml-2 rounded-full bg-ok-bg px-2 py-0.5 text-xs text-ok">Published</span>}
                          </th>
                          <td className="py-3 pr-4">{v.styles.join(", ") || "none"}</td>
                          <td className="py-3 pr-4">
                            <span className={`inline-block rounded-md px-2 py-1 text-xs font-medium ${QC_CHIP[v.qc]}`}>{qcText(v)}</span>
                          </td>
                          <td className="py-3">
                            {/* A published version is locked: new content goes in a new part. */}
                            {!v.published && (
                              <div className="flex flex-wrap justify-end gap-2">
                                <button className="btn-secondary btn-sm rounded-full" aria-label={`Run QC on ${v.version}`} disabled={edit.isPending} onClick={() => act("qc", v.version)}>
                                  Run QC
                                </button>
                                <button className="btn-secondary btn-sm rounded-full" aria-label={`Audit cuts of ${v.version}`} disabled={edit.isPending} onClick={() => act("audit", v.version)}>
                                  Audit cuts
                                </button>
                                <button className="btn-secondary btn-sm rounded-full" aria-label={`Thumbnails for ${v.version}`} disabled={edit.isPending} onClick={() => act("thumbnails", v.version)}>
                                  Thumbnails
                                </button>
                                {isOwner && (
                                  <button className={`${v.qc === "passed" ? "btn-primary" : "btn-secondary"} btn-sm rounded-full`} aria-label={`Promote ${v.version}`} disabled={edit.isPending} onClick={() => act("promote", v.version)}>
                                    Promote
                                  </button>
                                )}
                                {isOwner && (
                                  <button className="btn-secondary btn-sm rounded-full" aria-label={`Promote ${v.version} and lock it as published`} disabled={edit.isPending} onClick={() => act("promote", v.version, true)}>
                                    Lock as published
                                  </button>
                                )}
                              </div>
                            )}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                  {p.versions.length > 3 && (
                    <button type="button" className="btn-secondary btn-sm mt-3 rounded-full" aria-expanded={showAll} onClick={() => setShowAll(!showAll)}>
                      {showAll ? "Show the newest 3 only" : `Show ${p.versions.length - 3} older versions`}
                    </button>
                  )}
                </div>
              )}
            </div>

            <form onSubmit={render} className="panel space-y-3 p-4" aria-label={`Render a new version of ${p.title}`}>
              <label htmlFor={`${id}-note`} className="label">
                Want changes? Write them all here, one per line
              </label>
              <textarea id={`${id}-note`} className="field" rows={4} maxLength={500} placeholder="make the captions bigger" value={note} onChange={(e) => setNote(e.target.value)} />
              <div className="grid gap-3 sm:grid-cols-[90px_1fr_1fr]">
                <div>
                  <label htmlFor={`${id}-part`} className="label">
                    Part
                  </label>
                  <input id={`${id}-part`} type="number" min={1} max={99} className="field" value={part} onChange={(e) => setPart(Number(e.target.value))} />
                </div>
                <div>
                  <label htmlFor={`${id}-version`} className="label">
                    Version name
                  </label>
                  <input id={`${id}-version`} className="field" placeholder="part2-v4" value={version} onChange={(e) => setVersion(e.target.value)} />
                </div>
                <div>
                  <label htmlFor={`${id}-source`} className="label">
                    Who asked
                  </label>
                  <select id={`${id}-source`} className="field" value={source} onChange={(e) => setSource(e.target.value)}>
                    <option value="">Choose</option>
                    {SOURCES.map(([v, l]) => (
                      <option key={v} value={v}>
                        {l}
                      </option>
                    ))}
                  </select>
                </div>
              </div>
              <div className="flex flex-wrap items-center gap-3">
                <button type="submit" className="btn-primary rounded-full" disabled={!version.trim() || edit.isPending}>
                  Render new version
                </button>
                <p className="hint">Look: {style || "all"}. Editor Guard pauses a render with no recorded feedback.</p>
              </div>
            </form>
          </div>
        </div>
      </div>
    </article>
  );
}

function AskKhusha({ creators }: { creators: Creator[] }) {
  const qc = useQueryClient();
  const [creator, setCreator] = useState(creators[0]?.name ?? "");
  const [request, setRequest] = useState("");
  const runs = useQuery({
    queryKey: ["skill-runs", "khusha"],
    queryFn: () => endpoints.skillRuns("khusha"),
    refetchInterval: (q) => (q.state.data?.items.some(isOpen) ? 2000 : false),
  });
  const ask = useMutation({
    mutationFn: () =>
      endpoints.runSkill({ skill: "khusha", creator, request: request.trim() }),
    onSuccess: () => {
      setRequest("");
      void qc.invalidateQueries({ queryKey: ["skill-runs"] });
    },
  });
  return (
    <section aria-labelledby="khusha-h" className="space-y-4">
      <div>
        <h2 id="khusha-h" className="text-xl font-semibold">
          Ask Khusha
        </h2>
        <p className="hint mt-1 max-w-prose">
          Khusha is the creative director: briefs, hooks, story and edit
          direction. She reads the creator's standing rules and log first.
        </p>
      </div>
      <form
        className="panel space-y-4 p-5"
        onSubmit={(e) => {
          e.preventDefault();
          if (request.trim()) ask.mutate();
        }}
      >
        <div className="grid gap-4 sm:grid-cols-[220px_1fr]">
          <div>
            <label htmlFor="khusha-creator" className="label">
              Creator
            </label>
            <select
              id="khusha-creator"
              className="field"
              value={creator}
              onChange={(e) => setCreator(e.target.value)}
            >
              {creators.map((c) => (
                <option key={c.name}>{c.name}</option>
              ))}
            </select>
          </div>
          <div>
            <label htmlFor="khusha-request" className="label">
              What do you need?
            </label>
            <textarea
              id="khusha-request"
              className="field"
              rows={2}
              maxLength={4000}
              value={request}
              onChange={(e) => setRequest(e.target.value)}
            />
          </div>
        </div>
        {ask.isError && (
          <p
            role="alert"
            className="rounded-md bg-danger-bg p-3 text-sm text-danger"
          >
            {ask.error.message}
          </p>
        )}
        <button
          type="submit"
          className="btn-primary"
          disabled={!request.trim() || ask.isPending}
        >
          Ask Khusha
        </button>
      </form>
      {runs.data?.items.slice(0, 3).map((r) => (
        <SkillRunView key={r.id} run={r} />
      ))}
    </section>
  );
}

function EditorRuns({ runs }: { runs: SkillRun[] }) {
  if (runs.length === 0) return null;
  return (
    <section aria-labelledby="edruns-h" className="space-y-3">
      <h2 id="edruns-h" className="text-xl font-semibold">
        Recent editor runs
      </h2>
      <ul className="panel divide-y divide-line">
        {runs.slice(0, 10).map((r) => {
          const p = r.input.params;
          const steps =
            (
              r.output as {
                steps?: { script: string; exit_code: number; log: string }[];
              } | null
            )?.steps ?? [];
          return (
            <li key={r.id} className="space-y-2 p-4">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <p className="text-sm">
                  <span className="font-semibold">
                    {OPS[p?.op ?? ""] ?? r.input.request}
                  </span>
                  {p?.project ? ` · ${p.project}` : ""}
                  {p?.version ? ` · ${p.version}` : ""}
                  <span className="text-muted"> · {ist(r.created_at)} IST</span>
                </p>
                <RunStatus status={r.status} />
              </div>
              {r.guard && (
                <p className="hint">
                  Editor Guard: {r.guard.checks?.join("; ")}
                </p>
              )}
              {r.status === "failed" && (
                <p className="text-sm text-danger">{r.error?.message}</p>
              )}
              {p?.op === "qc" && r.status === "succeeded" && (
                <p className="text-sm">
                  {(r.output as { passed?: boolean }).passed
                    ? "Every check passed."
                    : "At least one check failed."}
                </p>
              )}
              {steps.length > 0 && (
                <details>
                  <summary className="cursor-pointer text-sm">Log</summary>
                  <pre className="mt-2 max-h-60 overflow-auto rounded-md bg-paper p-3 text-xs">
                    {steps
                      .map(
                        (s) => `$ ${s.script} (exit ${s.exit_code})\n${s.log}`,
                      )
                      .join("\n")}
                  </pre>
                </details>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}

export function EditorPage() {
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const runs = useQuery({
    queryKey: ["skill-runs", "tony"],
    queryFn: () => endpoints.skillRuns("tony"),
    refetchInterval: (q) => (q.state.data?.items.some(isOpen) ? 2000 : false),
  });
  const edit = useEdit();
  const [picked, setPicked] = useState("");
  const items = runs.data?.items ?? [];
  const last = items.find((r) => r.input.params?.op === "scan" && r.status === "succeeded");
  const scanning = items.some((r) => r.input.params?.op === "scan" && isOpen(r));
  const scan = last?.output as Scan | undefined;
  const rescan = () => edit.mutate({ request: OPS.scan, params: { op: "scan" } });
  const all = (scan?.creators ?? []).flatMap((c) => c.projects.map((p) => ({ key: `${c.name}/${p.name}`, c, p })));
  const open = all.find((x) => x.key === picked) ?? all[0];
  // The server refuses every call here for other workspaces, so do not show controls that cannot work.
  if (me.data && !me.data.local_editor)
    return (
      <section aria-labelledby="editor-h" className="panel space-y-3 p-6">
        <h1 id="editor-h" className="page-title">
          Local edit folder
        </h1>
        <p>This folder belongs to another workspace. Your own videos are in Creator Studios.</p>
        <Link to="/editor" className="btn-primary rounded-full">
          Open Creator Studios
        </Link>
      </section>
    );
  return (
    <section aria-labelledby="editor-h" className="space-y-6">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <p className="eyebrow">Workspace</p>
          <h1 id="editor-h" className="page-title">
            Local edit folder
          </h1>
          <p className="mt-1 max-w-3xl text-[15px] text-muted">
            Tony runs the editor. Every render lands in review, QC must pass, and an owner promotes it. Footage stays on
            this computer.
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {all.length > 1 && (
            <select aria-label="Project" className="field mt-0 inline-block w-auto max-w-[16rem] rounded-full" value={open?.key} onChange={(e) => setPicked(e.target.value)}>
              {all.map((x) => (
                <option key={x.key} value={x.key}>
                  {x.c.name} / {x.p.title}
                </option>
              ))}
            </select>
          )}
          {scan && (
            <button className="btn-secondary rounded-full" disabled={edit.isPending || scanning} onClick={rescan}>
              {scanning ? "Scanning…" : "Scan again"}
            </button>
          )}
        </div>
      </header>

      {runs.isPending && <p className="hint">Loading the editor…</p>}
      {runs.isError && (
        <p role="alert" className="text-danger">
          Could not load the editor: {runs.error.message}
        </p>
      )}
      {edit.isError && (
        <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
          {edit.error.message}
        </p>
      )}

      {runs.data && !scan && (
        <div className="panel space-y-3 p-6">
          <p className="font-medium">Nothing scanned yet.</p>
          <p className="hint">A scan reads the editor folder: creators, projects, versions and QC results. It changes nothing.</p>
          <button className="btn-primary rounded-full" disabled={edit.isPending || scanning} onClick={rescan}>
            {scanning ? "Scanning…" : "Scan the editor folder"}
          </button>
        </div>
      )}

      {scan && all.length === 0 && <p className="hint">The editor folder has no projects yet.</p>}
      {scan && open && (
        <section aria-labelledby="creator-h" className="space-y-4">
          <div className="flex flex-wrap items-baseline justify-between gap-2">
            <h2 id="creator-h" className="text-lg font-semibold">
              {open.c.name}
            </h2>
            <p className="hint">
              {last && `Scanned ${ist(last.finished_at ?? last.created_at)} IST. `}
              {!open.c.memory && (scan.brain_connected ? "This creator has no Opti Brain workspace yet." : "Opti Brain is not connected, so there is no creator memory.")}
            </p>
          </div>
          <Workspace key={open.key} creator={open.c.name} memory={open.c.memory} p={open.p} isOwner={me.data?.role === "owner"} />
        </section>
      )}

      {scan && scan.creators.length > 0 && <AskKhusha creators={scan.creators} />}
      <EditorRuns runs={items.filter((r) => r.input.params?.op !== "scan")} />
    </section>
  );
}
