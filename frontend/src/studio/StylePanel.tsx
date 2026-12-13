import { FONTS, regroup, TEMPLATES, type Composition, type Style } from "./model";
import { Switch } from "./Switch";
import type { Edit } from "./useEdit";

const EDGES: [Style["edge"], string][] = [["outline", "Outline"], ["box", "Dark box"], ["glow", "Glow"]];
const MOVES: [Style["anim"], string][] = [["none", "None"], ["pop", "Pop"], ["fade", "Fade"], ["slide", "Slide up"]];
const WEB_FONT: Record<string, string> = { Poppins: "Poppins", "Montserrat Black": "Montserrat Black", Anton: "Anton", "Playfair Display Black": "Playfair Display Black" };

/** A style that changes how many words fit also breaks the captions again. */
const restyle = (v: Composition, s: Partial<Style>): Composition => {
  const style = { ...v.style, ...s };
  return { ...v, style, captions: style.words === v.style.words ? v.captions : regroup(v, style.words) };
};

export function StylePanel({ edit }: { edit: Edit }) {
  const s = edit.c.style;
  const set = (v: Partial<Style>, tag?: string) => edit.change((c) => restyle(c, v), tag);
  const range = (label: string, key: "size" | "words" | "outline" | "y", min: number, max: number, step: number, show: (v: number) => string) => (
    <label className="block text-sm">
      <span className="flex justify-between">
        {label} <span className="text-muted tabular-nums">{show(s[key])}</span>
      </span>
      <input type="range" min={min} max={max} step={step} value={s[key]} className="mt-1 w-full accent-action" onChange={(e) => set({ [key]: Number(e.target.value) }, key)} />
    </label>
  );
  const pick = <T extends string>(label: string, value: T, options: readonly (readonly [T, string])[], put: (v: T) => void) => (
    <label className="block text-sm">
      {label}
      <select className="field" value={value} onChange={(e) => put(e.target.value as T)}>
        {options.map(([v, t]) => (
          <option key={v} value={v}>
            {t}
          </option>
        ))}
      </select>
    </label>
  );
  const color = (label: string, key: "color" | "accent") => (
    <label className="flex items-center justify-between gap-2 text-sm">
      {label}
      <input type="color" value={s[key]} className="h-9 w-14 rounded border border-line bg-well" onChange={(e) => set({ [key]: e.target.value }, key)} />
    </label>
  );
  return (
    <div className="space-y-5">
      <ul aria-label="Caption looks" className="grid grid-cols-2 gap-2">
        {TEMPLATES.map((t) => (
          <li key={t.name}>
            <button
              type="button"
              aria-pressed={s.template === t.name}
              className={`press w-full rounded-md border-2 p-2 text-left ${s.template === t.name ? "border-action" : "border-line hover:border-action/40"}`}
              onClick={() => set(t.style)}
            >
              <span
                aria-hidden="true"
                className="grid h-14 place-items-center rounded bg-[#0c0f18] text-base"
                style={{ fontFamily: WEB_FONT[t.style.font], color: t.style.color, textTransform: t.style.upper ? "uppercase" : "none" }}
              >
                <span className={t.style.edge === "box" ? "bg-black px-2" : ""} style={t.style.edge === "glow" ? { textShadow: `0 0 8px ${t.style.accent}` } : undefined}>
                  Opti <span style={t.style.karaoke ? { color: t.style.accent } : undefined}>style</span>
                </span>
              </span>
              <span className="mt-1.5 block text-sm font-semibold">{t.name}</span>
              <span className="block text-xs text-muted">{t.about}</span>
            </button>
          </li>
        ))}
      </ul>
      {pick("Font", s.font, FONTS.map((f) => [f, f] as const), (font) => set({ font }))}
      {range("Size", "size", 32, 180, 2, String)}
      {range("Words per caption", "words", 1, 10, 1, String)}
      {range("Height on screen", "y", 0.08, 0.94, 0.01, (v) => `${Math.round(v * 100)}%`)}
      {color("Text color", "color")}
      {color("Highlight color", "accent")}
      {pick("Edge", s.edge, EDGES, (edge) => set({ edge }))}
      {range("Edge thickness", "outline", 0, 24, 1, String)}
      {pick("Entrance", s.anim, MOVES, (anim) => set({ anim }))}
      <Switch label="Light up each spoken word" on={s.karaoke} set={(karaoke) => set({ karaoke })} />
      <Switch label="Capital letters" on={s.upper} set={(upper) => set({ upper })} />
    </div>
  );
}
