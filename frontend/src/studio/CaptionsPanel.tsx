import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Download, Merge, Plus, RefreshCw, Replace, Split, Trash2, Upload } from "lucide-react";
import { memo, useMemo, useRef, useState } from "react";
import { studio, type StudioAsset, type StudioRun } from "../api/studio";
import { Confirm } from "../components/ui/confirm";
import { notify } from "../lib/notify";
import { clock, LANGUAGES } from "./format";
import { cues, importSubtitles, locate, mergeWithNext, retext, splitCaption, spoken, text, toSrt, toVtt, uid, without, type Caption, type Language } from "./model";
import { seek, usePlayhead } from "./playhead";
import type { Edit } from "./useEdit";

/** Save text as a file on this computer. */
function keepFile(name: string, body: string) {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(new Blob([body], { type: "text/plain;charset=utf-8" }));
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

export function CaptionsPanel({ edit, assets: files, runs, title }: { edit: Edit; assets: StudioAsset[]; runs: StudioRun[]; title: string }) {
  const { c, change } = edit;
  // With a voice-over, its words are the ones on screen.
  const assets = files.filter((a) => (c.voice ? a.id === c.voice.asset : a.kind !== "audio"));
  const [find, setFind] = useState("");
  const [into, setInto] = useState("");
  const file = useRef<HTMLInputElement>(null);
  const shown = useMemo(() => cues(c), [c]);
  const when = useMemo(() => new Map(shown.map((q) => [q.id, q])), [shown]);
  const used = assets.filter((a) => c.captions[a.id]?.length);
  const needle = find.trim().toLowerCase();

  const set = (asset: string, fn: (list: Caption[]) => Caption[]) => change((v) => ({ ...v, captions: { ...v.captions, [asset]: fn(v.captions[asset] ?? []) } }));
  const replaceAll = () => {
    const re = new RegExp(find.trim().replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
    change((v) => ({
      ...v,
      captions: Object.fromEntries(
        Object.entries(v.captions).map(([a, list]) => [
          a,
          list.flatMap((x) => {
            const t = text(x).replace(re, () => into);
            return t === text(x) ? [x] : (retext(x, t) ?? []);
          }),
        ]),
      ),
    }));
  };
  const add = () => {
    const at = usePlayhead.getState().at;
    const hit = locate(spoken(c), at);
    if (!hit) return;
    const s = Math.round(hit.source);
    set(spoken(c)[hit.index].asset, (list) =>
      [...list, { id: uid(), words: ["New", "caption"].map((t, i) => ({ s: s + i * 600, e: s + (i + 1) * 600, t })) }].sort((a, b) => a.words[0].s - b.words[0].s),
    );
  };
  const read = async (f?: File) => {
    if (!f) return;
    try {
      const captions = importSubtitles(c, await f.text());
      change((v) => ({ ...v, captions: { ...v.captions, ...captions } }));
      notify.success("Captions imported");
    } catch (e) {
      notify.error((e as Error).message);
    }
  };

  return (
    <div className="space-y-4">
      {assets.filter((a) => a.status === "ready" && a.has_audio).map((a) => (
        <Writer key={a.id} a={a} edit={edit} run={runs.find((r) => r.asset_id === a.id && r.op === "transcribe")} />
      ))}
      <div className="flex flex-wrap gap-2">
        <button type="button" className="btn-secondary btn-sm" disabled={!c.clips.length} onClick={add}>
          <Plus aria-hidden="true" className="size-4" /> Add caption
        </button>
        <button type="button" className="btn-secondary btn-sm" disabled={!shown.length} onClick={() => keepFile(`${title}.srt`, toSrt(shown))}>
          <Download aria-hidden="true" className="size-4" /> SRT
        </button>
        <button type="button" className="btn-secondary btn-sm" disabled={!shown.length} onClick={() => keepFile(`${title}.vtt`, toVtt(shown))}>
          <Download aria-hidden="true" className="size-4" /> VTT
        </button>
        <button type="button" className="btn-secondary btn-sm" disabled={!c.clips.length} onClick={() => file.current?.click()}>
          <Upload aria-hidden="true" className="size-4" /> Import
        </button>
        <input
          ref={file}
          type="file"
          accept=".srt,.vtt"
          aria-label="Subtitle file"
          className="hidden"
          onChange={(e) => {
            void read(e.target.files?.[0]);
            e.target.value = "";
          }}
        />
      </div>
      {!!used.length && (
        <div className="flex flex-wrap gap-2">
          <input type="search" aria-label="Find in captions" placeholder="Find" className="field mt-0 min-w-0 flex-1 basis-24" value={find} onChange={(e) => setFind(e.target.value)} />
          <input aria-label="Replace with" placeholder="Replace with" className="field mt-0 min-w-0 flex-1 basis-24" value={into} onChange={(e) => setInto(e.target.value)} />
          <button type="button" className="btn-secondary" disabled={!needle} onClick={replaceAll}>
            <Replace aria-hidden="true" className="size-4" /> Replace all
          </button>
        </div>
      )}
      {used.map((a) => (
        <ol key={a.id} aria-label={`Captions of ${a.filename}`} className="space-y-1.5">
          {c.captions[a.id].map((x, i, list) => (
            needle && !text(x).toLowerCase().includes(needle) ? null : (
              <Row key={x.id} x={x} asset={a.id} start={when.get(x.id)?.start} end={when.get(x.id)?.end} last={i === list.length - 1} set={set} />
            )
          ))}
        </ol>
      ))}
      {!used.length && <p className="hint">No captions yet.</p>}
    </div>
  );
}

/** Write the captions of one file, for the first time or again. */
function Writer({ a, edit, run }: { a: StudioAsset; edit: Edit; run?: StudioRun }) {
  const [language, setLanguage] = useState<Language>(edit.c.setup.language);
  const qc = useQueryClient();
  const write = useMutation({
    mutationFn: () => studio.transcribe(a.id, language),
    onSuccess: ({ run_id }) => {
      edit.change((v) => ({ ...v, captions: without(v.captions, a.id), awaiting: { ...v.awaiting, [a.id]: run_id } }));
      return qc.invalidateQueries({ queryKey: ["studio", "project"] }); // shows the new run, which starts the polling
    },
    onError: notify.error,
  });
  const busy = write.isPending || run?.status === "queued" || run?.status === "running";
  const again = !!edit.c.captions[a.id]?.length;
  const button = (
    <button type="button" className="btn-secondary btn-sm" disabled={busy} onClick={again ? undefined : () => write.mutate()}>
      <RefreshCw aria-hidden="true" className={`size-4 ${busy ? "animate-spin" : ""}`} /> {busy ? "Writing captions" : again ? "Write again" : "Write captions"}
    </button>
  );
  return (
    <div className="space-y-2 rounded-md bg-well p-3">
      <p className="truncate text-sm font-medium">{a.filename}</p>
      <div className="flex flex-wrap items-center gap-2">
        <select aria-label={`Language of ${a.filename}`} className="field mt-0 min-h-9 w-auto py-0" value={language} disabled={busy} onChange={(e) => setLanguage(e.target.value as Language)}>
          {LANGUAGES.map(([v, t]) => (
            <option key={v} value={v}>
              {t}
            </option>
          ))}
        </select>
        {again ? (
          <Confirm title="Write these captions again?" body="Your changes to this file's captions are replaced. Undo brings them back." action="Write again" onConfirm={() => write.mutate()}>
            {button}
          </Confirm>
        ) : (
          button
        )}
      </div>
      {busy && <p role="status" className="hint">{run?.status === "running" ? `${run.progress}% done` : "Waiting to start"}. This runs on the Opti X server; no outside service hears your video.</p>}
      {run?.status === "failed" && (
        <p role="alert" className="text-sm text-danger">
          {run.error?.message ?? "Captions could not be written."}
        </p>
      )}
    </div>
  );
}

type RowProps = { x: Caption; asset: string; start?: number; end?: number; last: boolean; set: (asset: string, fn: (list: Caption[]) => Caption[]) => void };
const Row = memo(
  function Row({ x, asset, start, end, last, set }: RowProps) {
    const on = usePlayhead((s) => start !== undefined && end !== undefined && s.at >= start && s.at < end);
    const value = text(x);
    const put = (t: string) => t.trim() !== value && set(asset, (l) => l.flatMap((c) => (c.id === x.id ? (retext(c, t) ?? []) : [c])));
    return (
      <li className={`rounded-md border p-2 ${on ? "border-action bg-raise" : "border-line"}`}>
        <div className="flex items-center gap-2">
          {start === undefined ? (
            <span className="w-12 shrink-0 text-xs text-muted" title="This part of the video was cut">
              Cut
            </span>
          ) : (
            <button type="button" className="w-12 shrink-0 rounded text-left text-xs font-medium text-action tabular-nums" aria-label={`Go to ${clock(start)}`} onClick={() => seek(start)}>
              {clock(start)}
            </button>
          )}
          {/* Keyed by the text, so an undo or a replace shows up here too. */}
          <input
            key={value}
            aria-label="Caption text"
            defaultValue={value}
            className="field mt-0 min-h-9 min-w-0 flex-1"
            onFocus={() => start !== undefined && !usePlayhead.getState().playing && seek(start)}
            onBlur={(e) => put(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
          />
        </div>
        {on && (
          <div className="mt-2 flex flex-wrap items-center gap-1.5">
            {x.words.map((w, i) => (
              <button
                key={i}
                type="button"
                aria-pressed={!!w.k}
                title="Highlight this word"
                className={`min-h-7 rounded px-2 text-xs ${w.k ? "bg-action font-semibold text-on-action" : "bg-well hover:bg-surface"}`}
                onClick={() => set(asset, (l) => l.map((c) => (c.id === x.id ? { ...c, words: c.words.map((v, j) => (j === i ? { ...v, k: v.k ? undefined : true } : v)) } : c)))}
              >
                {w.t}
              </button>
            ))}
            <span className="ml-auto flex gap-1">
              <button type="button" className="btn-secondary btn-icon" aria-label="Split caption" disabled={x.words.length < 2} onClick={() => set(asset, (l) => splitCaption(l, x.id))}>
                <Split aria-hidden="true" className="size-4" />
              </button>
              <button type="button" className="btn-secondary btn-icon" aria-label="Join with the next caption" disabled={last} onClick={() => set(asset, (l) => mergeWithNext(l, x.id))}>
                <Merge aria-hidden="true" className="size-4" />
              </button>
              <button type="button" className="btn-danger btn-icon" aria-label="Delete caption" onClick={() => set(asset, (l) => l.filter((c) => c.id !== x.id))}>
                <Trash2 aria-hidden="true" className="size-4" />
              </button>
            </span>
          </div>
        )}
      </li>
    );
  },
  // `set` is new on every render but always does the same thing.
  (a, b) => a.x === b.x && a.start === b.start && a.end === b.end && a.last === b.last,
);
