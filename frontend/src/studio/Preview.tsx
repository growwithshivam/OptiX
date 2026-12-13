import type JASSUB from "jassub";
import { useEffect, useMemo, useRef, useState } from "react";
import type { StudioAsset } from "../api/studio";
import { frame, locate, toAss, total, type Composition } from "./model";
import { usePlayhead } from "./playhead";

const FONT_FILES = ["Poppins-Bold", "Montserrat-Black", "Anton-Regular", "PlayfairDisplay-Black"].map((f) => `/studio-fonts/${f}.ttf`);

/**
 * The finished video as it will be exported: the clips in order, with the captions drawn by the same
 * library the export uses. Two players take turns, so the next clip is ready before a cut.
 */
export function Preview({ c, assets }: { c: Composition; assets: StudioAsset[] }) {
  const players = useRef<(HTMLVideoElement | null)[]>([null, null]);
  const [front, setFront] = useState(0);
  const now = useRef({ front: 0, index: 0, clips: c.clips, assets });
  const { w, h } = frame(c.ratio);
  const jump = usePlayhead((s) => s.jump);
  const playing = usePlayhead((s) => s.playing);
  const broken = assets.find((a) => a.status === "ready" && !a.url);

  // Follow a seek, play and pause, and every change to the clips.
  useEffect(() => {
    const n = now.current;
    n.clips = c.clips;
    n.assets = assets;
    const load = (v: HTMLVideoElement | null, clip: Composition["clips"][number] | undefined, at: number) => {
      if (!v || !clip) return;
      const url = n.assets.find((a) => a.id === clip.asset)?.url;
      // The signed link changes every hour. A file that is already open keeps playing from the old one.
      if (url && (v.dataset.asset !== clip.asset || v.error)) {
        v.dataset.asset = clip.asset;
        v.src = url;
      }
      if (Math.abs(v.currentTime * 1000 - at) > (playing ? 40 : 1)) v.currentTime = at / 1000;
    };
    const show = (i: number) => {
      n.front = i;
      setFront(i);
    };
    const { at } = usePlayhead.getState();
    const end = total(c.clips);
    if (at > end) usePlayhead.setState({ at: end });
    const hit = locate(c.clips, playing && at >= end ? 0 : at);
    if (!hit) return;
    n.index = hit.index;
    const [a, b] = [players.current[n.front], players.current[1 - n.front]];
    load(a, c.clips[hit.index], hit.source);
    load(b, c.clips[hit.index + 1], c.clips[hit.index + 1]?.in);
    b?.pause();
    if (!playing) return a?.pause();
    const stop = () => usePlayhead.setState({ playing: false });
    void a?.play().catch((e: DOMException) => e.name !== "AbortError" && stop());
    let raf = 0;
    let start = hit.start;
    const tick = () => {
      const v = players.current[n.front]!;
      const clip = n.clips[n.index];
      const t = v.currentTime * 1000;
      if (t >= clip.out - 8 || v.ended) {
        start += clip.out - clip.in;
        v.pause();
        if (n.index + 1 >= n.clips.length) return usePlayhead.setState({ at: start, playing: false });
        n.index++;
        show(1 - n.front);
        void players.current[n.front]!.play().catch((e: DOMException) => e.name !== "AbortError" && stop());
        load(v, n.clips[n.index + 1], n.clips[n.index + 1]?.in);
      } else if (!v.seeking) usePlayhead.setState({ at: Math.round(start + Math.max(0, t - clip.in)) });
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [c.clips, assets, jump, playing]);

  const voice = c.voice && assets.find((a) => a.id === c.voice!.asset);
  const loud = voice ? c.voice!.keep / 100 : 1;

  return (
    <div
      className="relative mx-auto overflow-hidden rounded-lg bg-black"
      style={{ aspectRatio: `${w} / ${h}`, width: `min(100%, calc(var(--preview-h, 56vh) * ${w / h}))` }}
    >
      {[0, 1].map((i) => (
        <video
          key={i}
          ref={(el) => {
            players.current[i] = el;
            if (el) el.volume = loud;
          }}
          playsInline
          preload="auto"
          aria-label={i === front ? "Preview" : undefined}
          aria-hidden={i !== front}
          className={`absolute inset-0 size-full ${c.fit === "fill" ? "object-cover" : "object-contain"} ${i === front && c.clips.length ? "" : "invisible"}`}
        />
      ))}
      <Captions c={c} w={w} h={h} />
      {voice?.url && <VoiceOver key={voice.id} url={voice.url} />}
      {!c.clips.length && <p className="absolute inset-0 grid place-items-center p-4 text-center text-sm text-[#8b93a7]">Nothing on the timeline</p>}
      {broken && <p className="absolute inset-x-0 bottom-0 bg-black/70 p-2 text-center text-xs text-white">{broken.filename} cannot be played here.</p>}
    </div>
  );
}

/** Plays the voice-over in step with the video. */
function VoiceOver({ url }: { url: string }) {
  const el = useRef<HTMLAudioElement>(null);
  const [src] = useState(url); // the signed link changes every hour; a file that is open keeps playing
  const playing = usePlayhead((s) => s.playing);
  useEffect(() => {
    const a = el.current!;
    if (!playing) return;
    const follow = (at: number) => {
      const t = at / 1000;
      if (t >= a.duration) return a.pause();
      if (Math.abs(a.currentTime - t) > 0.2) a.currentTime = t;
      if (a.paused) void a.play().catch(() => undefined);
    };
    follow(usePlayhead.getState().at);
    const off = usePlayhead.subscribe((s) => follow(s.at));
    return () => {
      off();
      a.pause();
    };
  }, [playing]);
  return <audio ref={el} src={src} preload="auto" data-testid="voice-over" />;
}

function Captions({ c, w, h }: { c: Composition; w: number; h: number }) {
  const box = useRef<HTMLDivElement>(null);
  const [lib, setLib] = useState<JASSUB>();
  const [failed, setFailed] = useState(false);
  const ass = useMemo(() => toAss(c), [c]);

  useEffect(() => {
    let off = false;
    let made: JASSUB | undefined;
    const canvas = document.createElement("canvas"); // handed over to a worker for good, so each mount needs its own
    canvas.className = "absolute inset-0 size-full";
    box.current!.append(canvas);
    import("jassub")
      .then(async ({ default: J }) => {
        if (off) return;
        made = new J({ canvas, subContent: "[Script Info]\nScriptType: v4.00+\n", fonts: FONT_FILES.map((f) => new URL(f, location.href).href), defaultFont: "poppins", queryFonts: false });
        await made.ready;
        if (!off) setLib(made);
      })
      .catch(() => !off && setFailed(true));
    return () => {
      off = true;
      setLib(undefined);
      void made?.destroy();
      canvas.remove();
    };
  }, []);

  useEffect(() => {
    if (!lib) return;
    const draw = (repaint: boolean) => void lib.manualRender({ mediaTime: usePlayhead.getState().at / 1000, width: w, height: h, expectedDisplayTime: 0 }, repaint);
    void lib.renderer.setTrack(ass).then(() => draw(true));
    return usePlayhead.subscribe((s, was) => s.at !== was.at && draw(false));
  }, [lib, ass, w, h]);

  return (
    <div ref={box} aria-hidden="true" className="pointer-events-none absolute inset-0" data-captions={lib ? "ready" : failed ? "failed" : "loading"}>
      {failed && <p className="absolute inset-x-0 top-0 bg-black/70 p-2 text-center text-xs text-white">This browser cannot draw captions here. The export still has them.</p>}
    </div>
  );
}
