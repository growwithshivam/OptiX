import { describe, expect, it } from "vitest";
import * as m from "../studio/model";

const settings: m.Settings = { target_ms: null, cut_silence: true, remove_fillers: true, auto_captions: true, language: "auto" };
const w = (s: number, e: number, t: string): m.Word => ({ s, e, t });
const comp = (over: Partial<m.Composition> = {}): m.Composition => ({
  ...m.newComposition("custom", settings),
  clips: [{ id: "a", asset: "f", in: 0, out: 10_000 }],
  ...over,
});

describe("studio timeline", () => {
  const clips: m.Clip[] = [{ id: "a", asset: "f", in: 1000, out: 3000 }, { id: "b", asset: "g", in: 0, out: 1000 }];

  it("finds the clip and source time for any moment, including the very end", () => {
    expect(m.locate(clips, 500)).toEqual({ index: 0, start: 0, source: 1500 });
    expect(m.locate(clips, 2000)).toEqual({ index: 1, start: 2000, source: 0 });
    expect(m.locate(clips, 9999)).toEqual({ index: 1, start: 2000, source: 1000 });
    expect(m.locate([], 0)).toBeNull();
  });

  it("splits without losing or adding time, and refuses slivers", () => {
    const cut = m.splitAt(clips, 500);
    expect(cut.map((c) => [c.in, c.out])).toEqual([[1000, 1500], [1500, 3000], [0, 1000]]);
    expect(m.total(cut)).toBe(m.total(clips));
    expect(m.splitAt(clips, 2050)).toBe(clips);
  });

  it("trims inside the file and reorders inside the list", () => {
    expect(m.trim(clips, "a", "in", -50, 5000)[0].in).toBe(0);
    expect(m.trim(clips, "a", "out", 99_999, 5000)[0].out).toBe(5000);
    expect(m.trim(clips, "a", "in", 2999, 5000)[0].in).toBe(2900);
    expect(m.move(clips, "b", -1).map((c) => c.id)).toEqual(["b", "a"]);
    expect(m.move(clips, "b", 1)).toBe(clips);
  });
});

describe("first cut", () => {
  const words = [w(1000, 1400, "Hello"), w(1450, 1600, "umm,"), w(1700, 2000, "world."), w(5000, 5400, "Next")];

  it("drops pauses and filler words", () => {
    const parts = m.keep(words, 8000, settings);
    expect(parts).toEqual([{ in: 880, out: 1450 }, { in: 1600, out: 2180 }, { in: 4880, out: 5580 }]);
  });
  it("keeps the whole file when nothing should be cut, or nobody speaks", () => {
    const off = { ...settings, cut_silence: false, remove_fillers: false };
    expect(m.keep(words, 8000, off)).toEqual([{ in: 0, out: 8000 }]);
    expect(m.keep([], 8000, settings)).toEqual([{ in: 0, out: 8000 }]);
  });
  it("stops at the target length", () => {
    expect(m.keep([], 8000, { ...settings, target_ms: 3000 })).toEqual([{ in: 0, out: 3000 }]);
    const parts = m.keep(words, 8000, { ...settings, target_ms: 1000 });
    expect(parts.reduce((n, p) => n + p.out - p.in, 0)).toBe(1000);
  });
  it("cuts a file once, and leaves an edit made by hand alone", () => {
    const t: m.Transcript = { language: "en", segments: [{ start: 1000, end: 5400, words: words.map((x) => [x.s, x.e, x.t]) }] };
    const first = m.applyTranscript(comp(), "f", 10_000, t);
    expect(first.clips).toHaveLength(3);
    expect(first.captions.f.map(m.text)).toEqual(["Hello world.", "Next"]);
    const mine = comp({ clips: [{ id: "a", asset: "f", in: 500, out: 2000 }] });
    expect(m.applyTranscript(mine, "f", 10_000, t).clips).toEqual(mine.clips);
  });
});

describe("captions", () => {
  const caption: m.Caption = { id: "1", words: [w(0, 100, "aaj"), w(100, 200, "hum"), w(200, 300, "edit"), w(300, 400, "karenge")] };

  it("follow their words through cuts and reordering", () => {
    const c = comp({ clips: [{ id: "b", asset: "f", in: 200, out: 400 }, { id: "a", asset: "f", in: 0, out: 200 }], captions: { f: [caption] } });
    expect(m.cues(c).map((q) => [q.start, q.end, q.words.map((x) => x.t).join(" ")])).toEqual([[0, 200, "edit karenge"], [200, 400, "aaj hum"]]);
  });
  it("keep the timing of words that were not edited", () => {
    const next = m.retext(caption, "aaj hum video edit karenge")!;
    expect(next.words.map((x) => x.t)).toEqual(["aaj", "hum", "video", "edit", "karenge"]);
    expect(next.words[3]).toEqual(caption.words[2]);
    expect(m.retext(caption, "AAJ hum edit karenge")!.words[0]).toEqual(w(0, 100, "AAJ"));
    expect(m.retext(caption, "  ")).toBeNull();
  });
  it("split and merge back to the same words", () => {
    const two = m.splitCaption([caption], "1");
    expect(two.map(m.text)).toEqual(["aaj hum", "edit karenge"]);
    expect(m.mergeWithNext(two, "1").map(m.text)).toEqual([m.text(caption)]);
  });
  it("survive a round trip through SRT and VTT, Hindi included", () => {
    const c = comp({ captions: { f: [{ id: "1", words: [w(1000, 1500, "नमस्ते"), w(1500, 2000, "doston")] }, { id: "2", words: [w(3000, 3500, "Hi")] }] } });
    expect(m.toSrt(m.cues(c))).toContain("1\n00:00:01,000 --> 00:00:02,250\nनमस्ते doston\n");
    for (const file of [m.toSrt(m.cues(c)), m.toVtt(m.cues(c))]) expect(m.importSubtitles(c, file).f.map(m.text)).toEqual(["नमस्ते doston", "Hi"]);
  });
  it("refuse a broken subtitle file with a useful message", () => {
    expect(() => m.importSubtitles(comp(), "hello")).toThrow("No captions");
    expect(() => m.importSubtitles(comp(), "1\n00:00:0x,000 --> 00:00:02,000\nA")).toThrow("not a time");
    expect(() => m.importSubtitles(comp(), "1\n00:00:03,000 --> 00:00:02,000\nA")).toThrow("ends before");
    expect(() => m.importSubtitles(comp(), "1\n00:00:01,000 --> 00:00:03,000\nA\n\n2\n00:00:02,000 --> 00:00:04,000\nB")).toThrow("overlaps");
  });
});

describe("the drawn captions", () => {
  it("light one word at a time and never run commands typed as text", () => {
    const style = m.TEMPLATES.find((t) => t.name === "Karaoke")!.style;
    const c = comp({ style, captions: { f: [{ id: "1", words: [w(0, 500, "{\\pos(0,0)}hey"), w(500, 1000, "नमस्ते")] }] } });
    const lines = m.toAss(c).split("\n").filter((l) => l.startsWith("Dialogue"));
    expect(lines).toHaveLength(2);
    expect(lines[0]).toMatch(/^Dialogue: 0,0:00:00\.00,0:00:00\.50,/);
    expect(lines[0]).toContain("(/POS(0,0))HEY");
    expect(lines[1]).toContain("{\\fnPoppins\\b1}नमस्ते");
    expect(lines[1]).toContain("{\\1c&H0082E9D9&}");
  });
});

describe("voice-over", () => {
  const cap = (asset: string, s: number, t: string) => ({ [asset]: [{ id: asset, words: [w(s, s + 400, t)] }] });
  const c = comp({ clips: [{ id: "a", asset: "f", in: 2000, out: 5000 }], captions: { ...cap("f", 2500, "filmed"), ...cap("v", 1000, "spoken"), ...cap("w", 0, "older") } });

  it("takes the captions from the voice-over, on the finished video's time, and gives them back", () => {
    expect(m.cues(c).map((q) => [q.start, m.text(q)])).toEqual([[500, "filmed"]]);
    const on = { ...c, voice: { asset: "v", keep: 0 } };
    expect(m.cues(on).map((q) => [q.start, m.text(q)])).toEqual([[1000, "spoken"]]);
    expect(m.cues({ ...on, voice: undefined })).toEqual(m.cues(c));
  });
  it("drops words after the end of the video, and needs no clips to be safe", () => {
    const late = { ...c, voice: { asset: "v", keep: 0 }, captions: cap("v", 3100, "late") };
    expect(m.cues(late)).toEqual([]);
    expect(m.cues({ ...late, clips: [] })).toEqual([]);
  });
  it("imports subtitles onto the voice-over", () => {
    const got = m.importSubtitles({ ...c, voice: { asset: "v", keep: 0 } }, "1\n00:00:01,000 --> 00:00:02,000\nHi there\n");
    expect(Object.keys(got)).toEqual(["v"]);
    expect(got.v[0].words[0].s).toBe(1000);
  });
});
