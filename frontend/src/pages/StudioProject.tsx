import { useMutation, useQuery } from "@tanstack/react-query";
import { ArrowLeft, CloudAlert, CloudCheck, LoaderCircle, Pause, Pencil, Play, Redo2, Undo2 } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Link, useParams } from "react-router-dom";
import { studio, type StudioProjectDetail } from "../api/studio";
import { QueryState } from "../components/QueryState";
import { notify } from "../lib/notify";
import { CaptionsPanel } from "../studio/CaptionsPanel";
import { ExportDialog } from "../studio/ExportDialog";
import { clock } from "../studio/format";
import { MediaPanel } from "../studio/MediaPanel";
import { applyTranscript, place, splitAt, total, type Ratio } from "../studio/model";
import { seek, toggle, usePlayhead } from "../studio/playhead";
import { Preview } from "../studio/Preview";
import { StylePanel } from "../studio/StylePanel";
import { Timeline } from "../studio/Timeline";
import { useEdit, type SaveState } from "../studio/useEdit";
import { useUploads } from "../studio/uploads";
import { VoicePanel } from "../studio/VoicePanel";

/** One Creator Studios project: its files, captions, look, timeline and exports. */
export function StudioProjectPage() {
  const { id = "" } = useParams();
  const q = useQuery({
    queryKey: ["studio", "project", id],
    queryFn: () => studio.project(id),
    refetchInterval: (s) => {
      const d = s.state.data;
      return d && (d.assets.some((a) => a.status === "processing") || d.runs.some((r) => r.status === "queued" || r.status === "running")) ? 2000 : false;
    },
  });
  return (
    <>
      <QueryState q={q} what="this project" lines={8} />
      {q.data && <Editor key={id} p={q.data} />}
    </>
  );
}

const TABS = ["Media", "Voice", "Captions", "Style"] as const;
const RATIOS: [Ratio, string][] = [["9:16", "Vertical 9:16"], ["4:5", "Portrait 4:5"], ["1:1", "Square 1:1"], ["16:9", "Wide 16:9"]];

function Editor({ p }: { p: StudioProjectDetail }) {
  const edit = useEdit(p);
  const { c, change, apply, undo, redo } = edit;
  const limits = useQuery({ queryKey: ["studio", "overview"], queryFn: studio.overview });
  const [tab, setTab] = useState<(typeof TABS)[number]>("Media");
  const [picked, pick] = useState<string>();
  const uploading = useUploads((s) => s.items.some((u) => u.project === p.id));
  const working = p.assets.some((a) => a.kind !== "audio" && a.status === "processing");

  useEffect(() => usePlayhead.setState({ at: 0, playing: false, jump: 0 }), []);

  // A file that is ready goes on the timeline at once; its captions and first cut follow when they are written.
  useEffect(() => {
    for (const a of p.assets) if (a.kind !== "audio" && a.status === "ready" && a.duration_ms && !c.placed?.includes(a.id)) apply((v) => place(v, a.id, a.duration_ms!));
  }, [p.assets, c.placed, apply]);

  const wanted = p.assets.find((a) => {
    const run = p.runs.find((r) => r.id === c.awaiting?.[a.id]);
    // A rewrite that was just asked for may not be in the list yet, so an unknown run is not over.
    const over = !c.awaiting?.[a.id] || (!!run && run.status !== "queued" && run.status !== "running");
    return a.has_transcript && !c.captions[a.id] && over && (a.kind === "audio" || c.placed?.includes(a.id));
  });
  const heard = useQuery({
    // The run is part of the key: a rewrite must not get the old words from the cache.
    queryKey: ["studio", "transcript", wanted?.id, c.awaiting?.[wanted?.id ?? ""] ?? ""],
    queryFn: () => studio.transcript(wanted!.id),
    enabled: !!wanted,
    staleTime: Infinity,
  });
  useEffect(() => {
    if (wanted && heard.data) apply((v) => (v.captions[wanted.id] ? v : applyTranscript(v, wanted.id, wanted.duration_ms!, heard.data)));
  }, [wanted, heard.data, apply]);

  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (t.closest("input, textarea, select, [role=dialog], [role=alertdialog], [role=menu]")) return;
      const mod = e.ctrlKey || e.metaKey;
      const key = e.key.toLowerCase();
      const { at } = usePlayhead.getState();
      if (mod && key === "z") (e.shiftKey ? redo : undo)();
      else if (mod && key === "y") redo();
      else if (mod || e.altKey) return;
      else if (key === " " && !t.closest("button, a")) toggle();
      else if (key === "s") change((v) => ({ ...v, clips: splitAt(v.clips, at) }));
      else if ((key === "delete" || key === "backspace") && picked) change((v) => ({ ...v, clips: v.clips.filter((x) => x.id !== picked) }));
      else if (key === "arrowleft") seek(at - (e.shiftKey ? 1000 : 34));
      else if (key === "arrowright") seek(Math.min(total(c.clips), at + (e.shiftKey ? 1000 : 34)));
      else return;
      e.preventDefault();
    };
    addEventListener("keydown", on);
    return () => removeEventListener("keydown", on);
  }, [change, undo, redo, picked, c.clips]);

  const ready = useMemo(() => p.assets.filter((a) => a.status === "ready"), [p.assets]);
  return (
    <section aria-labelledby="project-h" className="space-y-4">
      <header className="flex flex-wrap items-center gap-2">
        <Link to="/editor" className="btn-secondary btn-icon" aria-label="Back to Studio">
          <ArrowLeft aria-hidden="true" className="size-4" />
        </Link>
        <Title id={p.id} title={p.title} />
        <Saved state={edit.state} />
        <span className="ml-auto flex flex-wrap items-center gap-2">
          <button type="button" className="btn-secondary btn-icon" aria-label="Undo" disabled={!edit.canUndo} onClick={undo}>
            <Undo2 aria-hidden="true" className="size-4" />
          </button>
          <button type="button" className="btn-secondary btn-icon" aria-label="Redo" disabled={!edit.canRedo} onClick={redo}>
            <Redo2 aria-hidden="true" className="size-4" />
          </button>
          <select aria-label="Shape" className="field mt-0 w-auto" value={c.ratio} onChange={(e) => change((v) => ({ ...v, ratio: e.target.value as Ratio }))}>
            {RATIOS.map(([v, t]) => (
              <option key={v} value={v}>
                {t}
              </option>
            ))}
          </select>
          <select aria-label="Framing" className="field mt-0 w-auto" value={c.fit} onChange={(e) => change((v) => ({ ...v, fit: e.target.value as "fill" | "fit" }))}>
            <option value="fill">Fill the frame</option>
            <option value="fit">Show everything</option>
          </select>
          <ExportDialog id={p.id} edit={edit} rev={p.rev} runs={p.runs} />
        </span>
      </header>
      {edit.state === "conflict" && <Conflict resolve={edit.resolve} />}
      {(uploading || working) && !ready.length && (
        <p role="status" className="panel flex items-center gap-2 p-3 text-sm">
          <LoaderCircle aria-hidden="true" className="size-4 animate-spin text-action" />
          {uploading ? "Uploading your video. Keep this site open until it finishes." : "Preparing your video."}
        </p>
      )}
      <div className="grid items-start gap-4 lg:grid-cols-[20rem_minmax(0,1fr)]">
        <div className="space-y-3 lg:order-2">
          <Preview c={c} assets={ready} />
          <Transport end={total(c.clips)} />
        </div>
        <div className="panel lg:order-1">
          <div role="tablist" aria-label="Tools" className="flex gap-1 border-b border-line p-2">
            {TABS.map((t) => (
              <button
                key={t}
                type="button"
                role="tab"
                id={`tab-${t}`}
                aria-selected={tab === t}
                aria-controls="tool"
                className={`min-h-9 flex-1 rounded-md text-sm font-medium ${tab === t ? "is-active" : "text-muted hover:bg-raise"}`}
                onClick={() => setTab(t)}
              >
                {t}
              </button>
            ))}
          </div>
          <div role="tabpanel" id="tool" aria-labelledby={`tab-${tab}`} className="max-h-[62vh] overflow-y-auto p-3">
            {tab === "Media" && <MediaPanel id={p.id} edit={edit} assets={p.assets.filter((a) => a.kind !== "audio")} runs={p.runs} max={limits.data?.limits.file_bytes ?? 500 * 1024 ** 2} />}
            {tab === "Voice" && <VoicePanel id={p.id} edit={edit} assets={p.assets.filter((a) => a.kind === "audio")} runs={p.runs} o={limits.data} />}
            {tab === "Captions" && <CaptionsPanel edit={edit} assets={p.assets} runs={p.runs} title={p.title} />}
            {tab === "Style" && <StylePanel edit={edit} />}
          </div>
        </div>
      </div>
      <Timeline edit={edit} assets={p.assets} picked={picked} pick={pick} />
      <p className="hint pointer-coarse:hidden">Keys: Space plays, S splits, Delete removes the selected clip, arrows move one frame (with Shift, one second), Ctrl+Z undoes.</p>
    </section>
  );
}

function Title({ id, title }: { id: string; title: string }) {
  const [name, setName] = useState(title);
  const [editing, setEditing] = useState(false);
  const save = useMutation({
    mutationFn: (t: string) => studio.rename(id, t),
    onError: (e) => {
      setName(title);
      notify.error(e);
    },
  });
  const done = () => {
    setEditing(false);
    const t = name.trim();
    if (!t) setName(title);
    else if (t !== title) save.mutate(t);
  };
  if (editing)
    return <input autoFocus aria-label="Project name" maxLength={120} className="field mt-0 w-64" value={name} onChange={(e) => setName(e.target.value)} onBlur={done} onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />;
  return (
    <>
      <h1 id="project-h" title={title} className="max-w-72 truncate text-xl font-bold xl:max-w-md">
        {name}
      </h1>
      <button type="button" className="grid size-9 place-items-center rounded-md text-muted hover:bg-raise hover:text-ink" aria-label="Rename project" onClick={() => setEditing(true)}>
        <Pencil aria-hidden="true" className="size-4" />
      </button>
    </>
  );
}

function Saved({ state }: { state: SaveState }) {
  const bad = state === "failed" || state === "conflict";
  return (
    <p role="status" className={`flex items-center gap-1.5 text-sm ${bad ? "text-danger" : "text-muted"}`}>
      {bad ? <CloudAlert aria-hidden="true" className="size-4" /> : <CloudCheck aria-hidden="true" className="size-4" />}
      {{ saved: "Saved", dirty: "Saving", saving: "Saving", failed: "Not saved, trying again", conflict: "Not saved" }[state]}
    </p>
  );
}

function Conflict({ resolve }: { resolve: (mine: boolean) => Promise<void> }) {
  const go = useMutation({ mutationFn: resolve, onError: notify.error });
  return (
    <div role="alert" className="flex flex-wrap items-center gap-3 rounded-lg border border-wait bg-wait-bg p-3 text-sm text-wait">
      <p className="min-w-0 flex-1 basis-64">This project was changed in another window. Which version do you want to keep?</p>
      <button type="button" className="btn-secondary btn-sm" disabled={go.isPending} onClick={() => go.mutate(false)}>
        Open the other version
      </button>
      <button type="button" className="btn-secondary btn-sm" disabled={go.isPending} onClick={() => go.mutate(true)}>
        Keep this version
      </button>
    </div>
  );
}

function Transport({ end }: { end: number }) {
  const at = usePlayhead((s) => s.at);
  const playing = usePlayhead((s) => s.playing);
  return (
    <div className="flex items-center gap-3">
      <button type="button" className="btn-primary btn-icon" aria-label={playing ? "Pause" : "Play"} disabled={!end} onClick={toggle}>
        {playing ? <Pause aria-hidden="true" className="size-4" /> : <Play aria-hidden="true" className="size-4" />}
      </button>
      <input type="range" aria-label="Position" aria-valuetext={clock(at)} min={0} max={Math.max(1, end)} value={Math.min(at, end)} className="min-w-0 flex-1 accent-action" onChange={(e) => seek(Number(e.target.value))} />
      <span className="text-sm text-muted tabular-nums">
        {clock(at)} / {clock(end)}
      </span>
    </div>
  );
}
