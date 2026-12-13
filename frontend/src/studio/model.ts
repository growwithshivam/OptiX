/**
 * The edit of one Creator Studios project (ADR 0019), and everything worked out from it. Pure functions.
 * Times are whole milliseconds. Captions are kept per uploaded file in that file's own time, so cutting,
 * moving or removing clips never needs the captions to be re-timed.
 */
export type Ratio = "9:16" | "16:9" | "1:1" | "4:5";
export type Kind = "viral" | "youtube" | "reels" | "podcast" | "talking" | "custom";
export type Language = "auto" | "en" | "hi" | "hinglish";
export type Clip = { id: string; asset: string; in: number; out: number };
/** `k`: emphasised by hand. */
export type Word = { s: number; e: number; t: string; k?: true };
/** One caption as shown on screen. */
export type Caption = { id: string; words: Word[] };
export type Style = {
  template: string;
  font: string;
  /** Text height, in a frame whose longer side is 1920. */
  size: number;
  color: string;
  accent: string;
  outline: number;
  edge: "outline" | "box" | "glow";
  upper: boolean;
  /** Colour each word as it is spoken. */
  karaoke: boolean;
  anim: "none" | "pop" | "fade" | "slide";
  words: number;
  /** Middle of the caption, 0 (top) to 1 (bottom). */
  y: number;
};
export type Settings = { target_ms: number | null; cut_silence: boolean; remove_fillers: boolean; auto_captions: boolean; language: Language };
export type Composition = {
  version: 1;
  ratio: Ratio;
  fit: "fill" | "fit";
  clips: Clip[];
  captions: Record<string, Caption[]>;
  style: Style;
  /** The quick settings when the project was made; they shape the first cut only. */
  setup: Settings;
  /** Files that were put on the timeline once, so one removed by hand does not come back. */
  placed?: string[];
  /** Files whose captions are being written again, and the run that does it. */
  awaiting?: Record<string, string>;
  /** The voice-over file, and how loud the clips' own sound stays under it (0-100). */
  voice?: { asset: string; keep: number };
  /** The script being written, so it is still here after a reload. */
  script?: { text: string; voice: string; style: string };
};
export type Transcript = { language: string; segments: { start: number; end: number; words: [number, number, string][] }[] };

export const without = <T,>(all: Record<string, T>, key: string): Record<string, T> => Object.fromEntries(Object.entries(all).filter(([k]) => k !== key));
export const uid = () => crypto.randomUUID().slice(0, 8);

const base = { color: "#ffffff", accent: "#d9e982", outline: 5, edge: "outline", upper: false, karaoke: false, anim: "none", words: 5, y: 0.72 } as const;
/** Caption looks. `font` must be the name inside a file in public/studio-fonts. */
export const TEMPLATES: { name: string; about: string; style: Style }[] = [
  { name: "Clean", about: "Simple white text", style: { ...base, template: "Clean", font: "Poppins", size: 72 } },
  { name: "Karaoke", about: "Lights up each word", style: { ...base, template: "Karaoke", font: "Montserrat Black", size: 78, upper: true, karaoke: true, anim: "pop", words: 4 } },
  { name: "Punch", about: "Big, few words", style: { ...base, template: "Punch", font: "Anton", size: 118, upper: true, karaoke: true, accent: "#ffd60a", outline: 7, anim: "pop", words: 3 } },
  { name: "Editorial", about: "Elegant serif", style: { ...base, template: "Editorial", font: "Playfair Display Black", size: 84, outline: 2, anim: "fade", accent: "#f5c2a5", y: 0.66 } },
  { name: "Neon", about: "Glowing edge", style: { ...base, template: "Neon", font: "Poppins", size: 78, edge: "glow", outline: 6, accent: "#2de2ff", karaoke: true, anim: "fade", words: 4 } },
  { name: "Box", about: "Dark background", style: { ...base, template: "Box", font: "Poppins", size: 64, edge: "box", outline: 14, anim: "slide" } },
];
export const FONTS = ["Poppins", "Montserrat Black", "Anton", "Playfair Display Black"];

export const KINDS: { kind: Kind; title: string; about: string; length: string; ratio: Ratio; target_ms: number | null; template: string }[] = [
  { kind: "viral", title: "Viral Shorts", about: "Fast, punchy cuts", length: "15–30s", ratio: "9:16", target_ms: 30_000, template: "Punch" },
  { kind: "youtube", title: "YouTube Clips", about: "Highlights in wide format", length: "30–90s", ratio: "16:9", target_ms: 90_000, template: "Clean" },
  { kind: "reels", title: "Reels", about: "Vertical for Instagram", length: "15–60s", ratio: "9:16", target_ms: 60_000, template: "Karaoke" },
  { kind: "podcast", title: "Podcast Clips", about: "Longer talking moments", length: "30–120s", ratio: "9:16", target_ms: 120_000, template: "Box" },
  { kind: "talking", title: "Talking Head", about: "Keeps the full length", length: "Captions + cuts", ratio: "9:16", target_ms: null, template: "Karaoke" },
  { kind: "custom", title: "Custom", about: "Start from a blank project", length: "Your settings", ratio: "9:16", target_ms: null, template: "Clean" },
];

export function newComposition(kind: Kind, settings: Settings): Composition {
  const k = KINDS.find((x) => x.kind === kind)!;
  return {
    version: 1,
    ratio: k.ratio,
    fit: "fill",
    clips: [],
    captions: {},
    style: TEMPLATES.find((t) => t.name === k.template)!.style,
    setup: { ...settings, target_ms: kind === "custom" ? settings.target_ms : k.target_ms },
  };
}

// ---------- timeline ----------

export const length = (c: Clip) => c.out - c.in;
export const total = (clips: Clip[]) => clips.reduce((n, c) => n + length(c), 0);

/** The clip playing at a moment of the finished video, and where that is in its file. */
export function locate(clips: Clip[], at: number): { index: number; start: number; source: number } | null {
  let start = 0;
  for (const [index, c] of clips.entries()) {
    if (at < start + length(c) || index === clips.length - 1) return { index, start, source: Math.min(c.out, c.in + Math.max(0, at - start)) };
    start += length(c);
  }
  return null;
}

const SHORTEST = 100;

export function splitAt(clips: Clip[], at: number): Clip[] {
  const hit = locate(clips, at);
  if (!hit) return clips;
  const c = clips[hit.index];
  if (hit.source - c.in < SHORTEST || c.out - hit.source < SHORTEST) return clips;
  return clips.toSpliced(hit.index, 1, { ...c, out: Math.round(hit.source) }, { ...c, id: uid(), in: Math.round(hit.source) });
}

/** Move one edge of a clip, inside the file and never shorter than a tenth of a second. */
export function trim(clips: Clip[], id: string, edge: "in" | "out", to: number, fileLength: number): Clip[] {
  return clips.map((c) => {
    if (c.id !== id) return c;
    const v = Math.round(to);
    return edge === "in" ? { ...c, in: Math.min(Math.max(0, v), c.out - SHORTEST) } : { ...c, out: Math.max(Math.min(fileLength, v), c.in + SHORTEST) };
  });
}

export function move(clips: Clip[], id: string, by: -1 | 1): Clip[] {
  const i = clips.findIndex((c) => c.id === id);
  const j = i + by;
  if (i < 0 || j < 0 || j >= clips.length) return clips;
  return clips.with(i, clips[j]).with(j, clips[i]);
}

// ---------- first cut ----------

const FILLERS = new Set(["um", "umm", "ummm", "uh", "uhh", "uhm", "hm", "hmm", "hmmm", "er", "erm", "mmm"]);
const isFiller = (t: string) => FILLERS.has(t.toLowerCase().replace(/[^\p{L}]/gu, ""));
const PAUSE = 600;

/** The parts of a file worth keeping: without long pauses, without filler words, up to a target length. */
export function keep(words: Word[], fileLength: number, s: Pick<Settings, "target_ms" | "cut_silence" | "remove_fillers">): { in: number; out: number }[] {
  let parts: { in: number; out: number }[] = [];
  let skipped = false;
  for (const [i, w] of words.entries()) {
    if (s.remove_fillers && isFiller(w.t)) {
      skipped = true;
      continue;
    }
    const last = parts.at(-1);
    const prev = words[i - 1];
    if (last && !skipped && !(s.cut_silence && w.s - prev.e > PAUSE)) last.out = w.e;
    else {
      // Cut right at a filler word, but leave a breath around a pause.
      const room = skipped && prev ? Math.max(0, w.s - prev.e) : Infinity;
      parts.push({ in: Math.max(0, w.s - Math.min(120, room)), out: w.e });
    }
    const next = words[i + 1];
    const cut = !next || (s.cut_silence && next.s - w.e > PAUSE) || (s.remove_fillers && isFiller(next.t));
    if (cut) parts.at(-1)!.out = Math.min(fileLength, w.e + Math.min(180, next ? Math.max(0, next.s - w.e) : 180));
    skipped = false;
  }
  if (!parts.length) parts = [{ in: 0, out: fileLength }];
  if (!s.cut_silence && parts.length === 1) parts = [{ in: 0, out: fileLength }];
  // Neighbours that ended up touching are one part.
  parts = parts.reduce<typeof parts>((all, p) => {
    const last = all.at(-1);
    if (last && p.in <= last.out) last.out = Math.max(last.out, p.out);
    else all.push({ ...p });
    return all;
  }, []);
  if (s.target_ms) {
    let left = s.target_ms;
    parts = parts.flatMap((p) => {
      const out = Math.min(p.out, p.in + left);
      left -= Math.max(0, out - p.in);
      return out - p.in >= SHORTEST ? [{ in: p.in, out }] : [];
    });
  }
  return parts;
}

/** A newly ready file goes to the end of the timeline, once. */
export const place = (c: Composition, asset: string, fileLength: number): Composition =>
  c.placed?.includes(asset) ? c : { ...c, placed: [...(c.placed ?? []), asset], clips: [...c.clips, { id: uid(), asset, in: 0, out: fileLength }] };

/** Put a new transcript into the edit. A file that is still in one uncut piece also gets its first cut. */
export function applyTranscript(c: Composition, asset: string, fileLength: number, t: Transcript): Composition {
  const words = t.segments.flatMap((s) => s.words.map(([s, e, t]): Word => ({ s, e: Math.max(e, s + 1), t })));
  const mine = c.clips.filter((x) => x.asset === asset);
  const untouched = mine.length === 1 && mine[0].in === 0 && mine[0].out === fileLength;
  const said = c.setup.remove_fillers ? words.filter((w) => !isFiller(w.t)) : words;
  const clips = untouched
    ? c.clips.flatMap((x) => (x.asset === asset ? keep(words, fileLength, c.setup).map((p) => ({ id: uid(), asset, ...p })) : [x]))
    : c.clips;
  return { ...c, clips, awaiting: without(c.awaiting ?? {}, asset), captions: { ...c.captions, [asset]: group(said, c.style.words) } };
}

// ---------- captions ----------

/** Break words into captions: at most `max` words, and never across a pause or the end of a sentence. */
export function group(words: Word[], max: number): Caption[] {
  const out: Caption[] = [];
  for (const [i, w] of words.entries()) {
    const prev = words[i - 1];
    const last = out.at(-1);
    if (!last || last.words.length >= max || w.s - prev.e > PAUSE || /[.?!।]$/.test(prev.t)) out.push({ id: uid(), words: [w] });
    else last.words.push(w);
  }
  return out;
}

export const regroup = (c: Composition, max: number): Composition["captions"] =>
  Object.fromEntries(Object.entries(c.captions).map(([a, list]) => [a, group(list.flatMap((x) => x.words), max)]));

export const text = (c: Caption) => c.words.map((w) => w.t).join(" ");

/** New text for a caption. Words that did not change keep their timing; others share the time that is left. */
export function retext(c: Caption, value: string): Caption | null {
  const next = value.split(/\s+/).filter(Boolean);
  if (!next.length) return null;
  const old = c.words;
  if (next.length === old.length) return { ...c, words: old.map((w, i) => ({ ...w, t: next[i] })) };
  let a = 0;
  while (a < old.length && a < next.length && old[a].t === next[a]) a++;
  let b = 0;
  while (b < old.length - a && b < next.length - a && old[old.length - 1 - b].t === next[next.length - 1 - b]) b++;
  const from = a ? old[a - 1].e : old[0].s;
  const to = b ? old[old.length - b].s : old.at(-1)!.e;
  const mid = next.slice(a, next.length - b);
  const step = Math.max(1, to - from) / Math.max(1, mid.length);
  return {
    ...c,
    words: [
      ...old.slice(0, a),
      ...mid.map((t, i): Word => ({ s: Math.round(from + i * step), e: Math.round(from + (i + 1) * step), t })),
      ...(b ? old.slice(old.length - b) : []),
    ],
  };
}

export function splitCaption(list: Caption[], id: string): Caption[] {
  return list.flatMap((c) => {
    const half = Math.ceil(c.words.length / 2);
    return c.id === id && c.words.length > 1 ? [{ ...c, words: c.words.slice(0, half) }, { id: uid(), words: c.words.slice(half) }] : [c];
  });
}

export function mergeWithNext(list: Caption[], id: string): Caption[] {
  const i = list.findIndex((c) => c.id === id);
  return i < 0 || i === list.length - 1 ? list : list.toSpliced(i, 2, { ...list[i], words: [...list[i].words, ...list[i + 1].words] });
}

export type Cue = { id: string; asset: string; start: number; end: number; words: Word[] };

/** Where the spoken words come from: the voice-over when there is one, else the clips themselves. */
export const spoken = (c: Composition): Clip[] => (c.voice ? [{ id: "voice", asset: c.voice.asset, in: 0, out: total(c.clips) }] : c.clips);

/** Captions in the finished video's time: only the words that survived the cuts, in playing order. */
export function cues(c: Composition): Cue[] {
  const out: Cue[] = [];
  let start = 0;
  for (const clip of spoken(c)) {
    for (const cap of c.captions[clip.asset] ?? []) {
      const words = cap.words
        .filter((w) => (w.s + w.e) / 2 >= clip.in && (w.s + w.e) / 2 < clip.out)
        .map((w) => ({ ...w, s: start + Math.max(0, w.s - clip.in), e: start + Math.min(length(clip), w.e - clip.in) }));
      if (words.length) out.push({ id: cap.id, asset: clip.asset, start: words[0].s, end: words.at(-1)!.e, words });
    }
    start += length(clip);
  }
  // Hold each caption for a moment, but never over the next one.
  return out.map((q, i) => ({ ...q, end: Math.min(out[i + 1]?.start ?? start, q.end + 250) })).filter((q) => q.end > q.start);
}

// ---------- subtitle files ----------

const pad = (n: number, w = 2) => String(Math.floor(n)).padStart(w, "0");
const stamp = (ms: number, dot: string) => `${pad(ms / 3600000)}:${pad((ms / 60000) % 60)}:${pad((ms / 1000) % 60)}${dot}${pad(ms % 1000, 3)}`;
const line = (q: Cue) => q.words.map((w) => w.t).join(" ");
export const toSrt = (list: Cue[]) => list.map((q, i) => `${i + 1}\n${stamp(q.start, ",")} --> ${stamp(q.end, ",")}\n${line(q)}\n`).join("\n");
export const toVtt = (list: Cue[]) => `WEBVTT\n\n${list.map((q) => `${stamp(q.start, ".")} --> ${stamp(q.end, ".")}\n${line(q)}\n`).join("\n")}`;

/**
 * Read an SRT or VTT file made for the finished video and store it in the files' own time.
 * Throws a message a person can act on when a line is malformed or two captions overlap.
 */
export function importSubtitles(c: Composition, raw: string): Composition["captions"] {
  const at = (s: string) => {
    const m = /^(?:(\d+):)?(\d{1,2}):(\d{2})[.,](\d{1,3})$/.exec(s);
    if (!m || Number(m[2]) > 59 || Number(m[3]) > 59) throw new Error(`"${s}" is not a time like 00:00:01,500.`);
    return Number(m[1] ?? 0) * 3600000 + Number(m[2]) * 60000 + Number(m[3]) * 1000 + Number(m[4].padEnd(3, "0"));
  };
  const found: { start: number; end: number; words: string[] }[] = [];
  for (const block of raw.replace(/^\ufeff/, "").replace(/\r/g, "").split(/\n{2,}/)) {
    const lines = block.split("\n");
    const i = lines.findIndex((l) => l.includes("-->"));
    if (i < 0) continue;
    const [from, rest] = lines[i].split("-->");
    const start = at(from.trim());
    const end = at(rest.trim().split(/\s+/)[0]);
    if (end <= start) throw new Error(`The caption at ${from.trim()} ends before it starts.`);
    if (found.length && start < found.at(-1)!.end) throw new Error(`The caption at ${from.trim()} overlaps the one before it.`);
    const words = lines.slice(i + 1).join(" ").replace(/<[^>]*>|\{[^}]*\}/g, "").split(/\s+/).filter(Boolean);
    if (words.length) found.push({ start, end, words });
  }
  if (!found.length) throw new Error("No captions were found in this file.");
  const out: Composition["captions"] = {};
  for (const f of found) {
    const hit = locate(spoken(c), f.start);
    if (!hit || f.start >= total(c.clips)) continue;
    const clip = spoken(c)[hit.index];
    const step = (f.end - f.start) / f.words.length;
    const s0 = hit.source;
    (out[clip.asset] ??= []).push({ id: uid(), words: f.words.map((t, i) => ({ s: Math.round(s0 + i * step), e: Math.round(s0 + (i + 1) * step), t })) });
  }
  if (!Object.keys(out).length) throw new Error("Every caption in this file is after the end of the video.");
  for (const list of Object.values(out)) list.sort((a, b) => a.words[0].s - b.words[0].s);
  return out;
}

// ---------- what is drawn ----------

export function frame(ratio: Ratio): { w: number; h: number } {
  return { "9:16": { w: 1080, h: 1920 }, "16:9": { w: 1920, h: 1080 }, "1:1": { w: 1080, h: 1080 }, "4:5": { w: 1080, h: 1350 } }[ratio];
}

const assTime = (ms: number) => `${Math.floor(ms / 3600000)}:${pad((ms / 60000) % 60)}:${pad((ms / 1000) % 60)}.${pad((ms % 1000) / 10)}`;
/** #rrggbb as ASS writes it: blue, green, red. */
const bgr = (hex: string) => `&H00${hex.slice(5, 7)}${hex.slice(3, 5)}${hex.slice(1, 3)}`.toUpperCase();
// Text must never be read as a drawing command.
const plain = (t: string) => t.replace(/\\/g, "/").replace(/\{/g, "(").replace(/\}/g, ")").replace(/[\r\n]+/g, " ");
const HINDI = /[ऀ-ॿ]/;

/**
 * The captions as Advanced SubStation text. This one text is drawn by libass in both places: in the page
 * for the preview and inside FFmpeg for the export. So what you see is what is exported.
 */
export function toAss(c: Composition): string {
  const { w, h } = frame(c.ratio);
  const s = c.style;
  const main = bgr(s.color);
  const dark = "&H00100C0A";
  const edge = s.edge === "glow" ? bgr(s.accent) : dark;
  // Poppins is a regular family with a bold file; the other names are already their heavy cut.
  const bold = s.font === "Poppins" ? -1 : 0;
  const head = [
    "[Script Info]", "ScriptType: v4.00+", `PlayResX: ${w}`, `PlayResY: ${h}`, "WrapStyle: 0", "ScaledBorderAndShadow: yes", "",
    "[V4+ Styles]",
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding",
    `Style: Caption,${s.font},${s.size},${main},${main},${edge},&H80000000,${bold},0,0,0,100,100,0,0,${s.edge === "box" ? 3 : 1},${s.outline},${s.edge === "outline" ? 2 : 0},5,70,70,0,1`,
    "", "[Events]", "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text",
  ];
  const x = w / 2;
  const y = Math.round(h * s.y);
  const enter = {
    none: `\\pos(${x},${y})`,
    pop: `\\pos(${x},${y})\\fscx80\\fscy80\\t(0,90,\\fscx106\\fscy106)\\t(90,160,\\fscx100\\fscy100)`,
    fade: `\\pos(${x},${y})\\fad(140,0)`,
    slide: `\\move(${x},${y + 40},${x},${y},0,140)\\fad(100,0)`,
  }[s.anim];
  const blur = s.edge === "glow" ? "\\blur6" : "";
  const events = cues(c).flatMap((q) => {
    // With karaoke, one line per spoken word: the same caption with another word lit.
    const steps = s.karaoke ? q.words.map((word, i) => ({ from: i ? word.s : q.start, lit: i })) : [{ from: q.start, lit: -1 }];
    return steps.flatMap(({ from, lit }, i) => {
      const to = steps[i + 1]?.from ?? q.end;
      if (assTime(from) === assTime(to)) return [];
      const body = q.words
        .map((word, j) => {
          const t = plain(s.upper ? word.t.toUpperCase() : word.t);
          const font = HINDI.test(t) && s.font !== "Poppins" ? `{\\fnPoppins\\b1}${t}{\\fn${s.font}\\b0}` : t;
          return j === lit || word.k ? `{\\1c${bgr(s.accent)}&}${font}{\\1c${main}&}` : font;
        })
        .join(" ");
      return [`Dialogue: 0,${assTime(from)},${assTime(to)},Caption,,0,0,0,,{${i ? `\\pos(${x},${y})` : enter}${blur}}${body}`];
    });
  });
  return [...head, ...events, ""].join("\n");
}
