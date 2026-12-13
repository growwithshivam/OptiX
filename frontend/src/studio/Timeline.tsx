import { ArrowLeft, ArrowRight, Scissors, SquareArrowLeft, SquareArrowRight, Trash2, ZoomIn, ZoomOut } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type PointerEvent } from "react";
import type { StudioAsset } from "../api/studio";
import { clock } from "./format";
import { cues, length, locate, move, splitAt, total, trim, type Clip } from "./model";
import { seek, usePlayhead } from "./playhead";
import type { Edit } from "./useEdit";

/** Clips and captions over time. Everything the mouse can do here also has a button. */
export function Timeline({ edit, assets, picked, pick }: { edit: Edit; assets: StudioAsset[]; picked?: string; pick: (id?: string) => void }) {
  const { c, change } = edit;
  const all = total(c.clips);
  const box = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState(800);
  const [zoom, setZoom] = useState(1); // 1 fits the whole video
  const px = (Math.max(200, room - 24) / Math.max(all, 1000)) * zoom;
  const list = useMemo(() => cues(c), [c]);
  const clip = c.clips.find((x) => x.id === picked);
  const index = c.clips.findIndex((x) => x.id === picked);

  useEffect(() => {
    const el = box.current!;
    if (typeof ResizeObserver === "undefined") return;
    const o = new ResizeObserver(() => setRoom(el.clientWidth));
    o.observe(el);
    return () => o.disconnect();
  }, []);

  const fileLength = (x: Clip) => assets.find((a) => a.id === x.asset)?.duration_ms ?? x.out;
  const trimHere = (edge: "in" | "out") => {
    const at = usePlayhead.getState().at;
    const hit = locate(c.clips, at);
    if (!clip || !hit || c.clips[hit.index].id !== clip.id) return;
    change((v) => ({ ...v, clips: trim(v.clips, clip.id, edge, hit.source, fileLength(clip)) }));
    if (edge === "in") seek(hit.start);
  };
  const drag = (e: PointerEvent, x: Clip, edge: "in" | "out") => {
    e.stopPropagation();
    e.preventDefault();
    pick(x.id);
    const from = e.clientX;
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const on = (m: globalThis.PointerEvent) =>
      change((v) => ({ ...v, clips: trim(v.clips, x.id, edge, x[edge] + (m.clientX - from) / px, fileLength(x)) }), `trim-${x.id}-${edge}-${from}`);
    el.addEventListener("pointermove", on);
    el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", on), { once: true });
  };
  const seekTo = (e: { clientX: number }) => {
    const r = box.current!.getBoundingClientRect();
    seek(Math.min(all, (e.clientX - r.left + box.current!.scrollLeft - 12) / px));
  };
  // About one label per 90 px, on a round number of seconds.
  const step = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800].find((s) => s * 1000 * px >= 90) ?? 3600;

  const starts = c.clips.map((_, i) => total(c.clips.slice(0, i)));
  return (
    <section aria-label="Timeline" className="panel p-3">
      <div className="mb-2 flex flex-wrap items-center gap-1.5">
        <button type="button" className="btn-secondary btn-sm" disabled={!c.clips.length} onClick={() => change((v) => ({ ...v, clips: splitAt(v.clips, usePlayhead.getState().at) }))}>
          <Scissors aria-hidden="true" className="size-4" /> Split
        </button>
        <button type="button" className="btn-secondary btn-sm" disabled={!clip} onClick={() => trimHere("in")}>
          <SquareArrowRight aria-hidden="true" className="size-4" /> Start here
        </button>
        <button type="button" className="btn-secondary btn-sm" disabled={!clip} onClick={() => trimHere("out")}>
          <SquareArrowLeft aria-hidden="true" className="size-4" /> End here
        </button>
        <button type="button" className="btn-secondary btn-icon" aria-label="Move clip earlier" disabled={index < 1} onClick={() => change((v) => ({ ...v, clips: move(v.clips, clip!.id, -1) }))}>
          <ArrowLeft aria-hidden="true" className="size-4" />
        </button>
        <button
          type="button"
          className="btn-secondary btn-icon"
          aria-label="Move clip later"
          disabled={index < 0 || index === c.clips.length - 1}
          onClick={() => change((v) => ({ ...v, clips: move(v.clips, clip!.id, 1) }))}
        >
          <ArrowRight aria-hidden="true" className="size-4" />
        </button>
        <button type="button" className="btn-danger btn-sm" disabled={!clip} onClick={() => (change((v) => ({ ...v, clips: v.clips.filter((x) => x.id !== clip!.id) })), pick())}>
          <Trash2 aria-hidden="true" className="size-4" /> Remove clip
        </button>
        <span className="ml-auto flex items-center gap-1.5">
          <button type="button" className="btn-secondary btn-icon" aria-label="Zoom out" disabled={zoom <= 1} onClick={() => setZoom(Math.max(1, zoom / 1.6))}>
            <ZoomOut aria-hidden="true" className="size-4" />
          </button>
          <button type="button" className="btn-secondary btn-icon" aria-label="Zoom in" disabled={zoom > 60} onClick={() => setZoom(zoom * 1.6)}>
            <ZoomIn aria-hidden="true" className="size-4" />
          </button>
        </span>
      </div>
      <div ref={box} className="relative overflow-x-auto rounded-md bg-well pb-2">
        <div className="relative mx-3" style={{ width: all * px }}>
          <div
            className="relative h-7 cursor-pointer touch-none text-[11px] text-muted tabular-nums select-none"
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              seekTo(e);
            }}
            onPointerMove={(e) => e.buttons && seekTo(e)}
          >
            {Array.from({ length: Math.floor(all / 1000 / step) + 1 }, (_, i) => (
              <span key={i} className="absolute top-1.5 border-l border-line pl-1" style={{ left: i * step * 1000 * px }}>
                {clock(i * step * 1000)}
              </span>
            ))}
          </div>
          <ol aria-label="Clips" className="relative h-16">
            {c.clips.map((x, i) => {
              const left = starts[i] * px;
              return (
                <li key={x.id} className="absolute inset-y-0" style={{ left, width: Math.max(3, length(x) * px - 1) }}>
                  <button
                    type="button"
                    aria-label={`Clip ${i + 1}, ${(length(x) / 1000).toFixed(1)} seconds`}
                    aria-pressed={x.id === picked}
                    className={`size-full overflow-hidden rounded-md border-2 bg-raise text-highlight ${x.id === picked ? "border-action" : "border-line"}`}
                    onClick={(e) => {
                      pick(x.id);
                      if (e.detail) seekTo(e); // a mouse click also moves the playhead; the keyboard only selects
                    }}
                  >
                    <Wave peaks={assets.find((a) => a.id === x.asset)?.peaks ?? []} from={x.in / fileLength(x)} to={x.out / fileLength(x)} />
                  </button>
                  {x.id === picked &&
                    (["in", "out"] as const).map((edge) => (
                      <span
                        key={edge}
                        aria-hidden="true"
                        onPointerDown={(e) => drag(e, x, edge)}
                        className={`absolute inset-y-0 z-10 w-3 cursor-ew-resize touch-none bg-action ${edge === "in" ? "left-0 rounded-l-md" : "right-0 rounded-r-md"}`}
                      />
                    ))}
                </li>
              );
            })}
          </ol>
          <div aria-hidden="true" className="relative mt-1.5 h-7">
            {list.map((q, i) => (
              <span
                key={`${q.id}-${i}`}
                className="absolute inset-y-0 cursor-pointer truncate rounded border border-line bg-surface px-1 text-[11px] leading-6"
                style={{ left: q.start * px, width: Math.max(2, (q.end - q.start) * px - 1) }}
                onClick={() => seek(q.start)}
              >
                {q.words.map((w) => w.t).join(" ")}
              </span>
            ))}
          </div>
          <Needle px={px} />
        </div>
      </div>
    </section>
  );
}

function Needle({ px }: { px: number }) {
  const line = useRef<HTMLSpanElement>(null);
  const at = usePlayhead((s) => s.at);
  useEffect(() => {
    const el = line.current!.closest(".overflow-x-auto")!;
    const x = at * px;
    if (x < el.scrollLeft || x > el.scrollLeft + el.clientWidth - 40) el.scrollTo({ left: x - 40 });
  }, [at, px]);
  return <span ref={line} aria-hidden="true" className="pointer-events-none absolute inset-y-0 z-20 w-0.5 bg-danger" style={{ left: at * px }} />;
}

/** The loudness of the part of the file that this clip uses. */
function Wave({ peaks, from, to }: { peaks: number[]; from: number; to: number }) {
  const part = peaks.slice(Math.floor(from * peaks.length), Math.max(1, Math.ceil(to * peaks.length)));
  if (!part.length) return null;
  return (
    <svg aria-hidden="true" viewBox={`0 0 ${part.length} 100`} preserveAspectRatio="none" className="size-full">
      <path d={part.map((p, i) => `M${i + 0.5} ${50 - Math.max(1, p / 2)}V${50 + Math.max(1, p / 2)}`).join("")} stroke="currentColor" strokeWidth={0.7} />
    </svg>
  );
}
