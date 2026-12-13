import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { endpoints, ist, type StyleKit } from "../api/client";

export const THEMES: [string, string][] = [
  ["clean", "Clean"],
  ["midnight", "Midnight"],
  ["paper", "Paper"],
  ["neon", "Neon"],
  ["chalkboard", "Chalkboard"],
];
const DENSITY: Record<string, string> = { minimal: "Minimal text", moderate: "Moderate text", max: "Text on every scene" };
const ELEMENTS: [string, string][] = [
  ["motion_graphics", "Motion graphics"],
  ["charts", "Charts"],
  ["big_type", "Big type"],
  ["screens", "Screens"],
];
const label = (pairs: [string, string][], v: string) => pairs.find(([k]) => k === v)?.[1] ?? v;

/** Kits grouped by name, newest version first (the API lists every version). */
export function latestKits(items: StyleKit[]): StyleKit[][] {
  const by = new Map<string, StyleKit[]>();
  for (const k of items) by.set(k.name, [...(by.get(k.name) ?? []), k]);
  return [...by.values()].map((vs) => vs.sort((a, b) => b.version - a.version));
}

function KitCard({ versions }: { versions: StyleKit[] }) {
  const [k, ...older] = versions;
  const id = `kit-${k.id}`;
  return (
    <article aria-labelledby={id} className="panel space-y-2 p-5">
      <h2 id={id} className="text-lg font-semibold">
        {k.name}
      </h2>
      <p className="text-sm">
        Version {k.version} · {label(THEMES, k.theme)} theme · pace {k.pace}/100 · {DENSITY[k.text_density] ?? k.text_density}
        {k.elements.length > 0 && <> · {k.elements.map((e) => label(ELEMENTS, e)).join(", ")}</>}
      </p>
      <p className="hint">Saved {ist(k.created_at)} IST</p>
      {older.length > 0 && (
        <p className="hint">Earlier: {older.map((o) => `version ${o.version} (${label(THEMES, o.theme)})`).join(", ")}</p>
      )}
    </article>
  );
}

export function StyleKitsPage() {
  const qc = useQueryClient();
  const kits = useQuery({ queryKey: ["style-kits"], queryFn: endpoints.styleKits });
  const [name, setName] = useState("");
  const [theme, setTheme] = useState("clean");
  const [pace, setPace] = useState(50);
  const [density, setDensity] = useState("moderate");
  const [elements, setElements] = useState<string[]>([]);
  const save = useMutation({
    mutationFn: () => endpoints.saveStyleKit({ name: name.trim(), theme, pace, text_density: density, elements }),
    onSuccess: () => {
      setName("");
      void qc.invalidateQueries({ queryKey: ["style-kits"] });
    },
  });
  function submit(e: FormEvent) {
    e.preventDefault();
    if (name.trim()) save.mutate();
  }
  return (
    <section aria-labelledby="kits-h" className="space-y-6">
      <header>
        <p className="eyebrow">Operations</p>
        <h1 id="kits-h" className="page-title">
          Style kits
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">
          A kit sets the look of a video: theme, pace and how much text goes on screen. Saving a kit under an existing
          name makes a new version; videos keep the version they were made with, and changing a video's style needs a
          fresh approval.
        </p>
      </header>


      <div className="grid items-start gap-6 xl:grid-cols-3">
        <div className="min-w-0 space-y-4 xl:col-span-2">
          {kits.isPending && <p className="hint">Loading kits…</p>}
          {kits.data && kits.data.items.length === 0 && <p className="hint">No kits yet. Videos use the default look.</p>}
          <div className="grid gap-4 md:grid-cols-2">
            {kits.data && latestKits(kits.data.items).map((vs) => <KitCard key={vs[0].name} versions={vs} />)}
          </div>
        </div>
        <div className="min-w-0 xl:sticky xl:top-24">
      <form onSubmit={submit} className="panel space-y-4 p-5" aria-label="Save a style kit">
        <div>
          <label htmlFor="kit-name" className="label">
            Name
          </label>
          <input id="kit-name" className="field" value={name} maxLength={60} onChange={(e) => setName(e.target.value)} />
        </div>
        <div className="grid gap-4 sm:grid-cols-2">
          <div>
            <label htmlFor="kit-theme" className="label">
              Theme
            </label>
            <select id="kit-theme" className="field" value={theme} onChange={(e) => setTheme(e.target.value)}>
              {THEMES.map(([v, l]) => (
                <option key={v} value={v}>
                  {l}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label htmlFor="kit-density" className="label">
              On-screen text
            </label>
            <select id="kit-density" className="field" value={density} onChange={(e) => setDensity(e.target.value)}>
              {Object.entries(DENSITY).map(([v, l]) => (
                <option key={v} value={v}>
                  {l}
                </option>
              ))}
            </select>
          </div>
        </div>
        <div>
          <label htmlFor="kit-pace" className="label">
            Pace: {pace}/100
          </label>
          <input id="kit-pace" type="range" min={0} max={100} value={pace} onChange={(e) => setPace(Number(e.target.value))} className="w-full" />
        </div>
        <fieldset>
          <legend className="label">Elements</legend>
          <div className="mt-2 flex flex-wrap gap-2">
            {ELEMENTS.map(([v, l]) => (
              <label key={v} className="flex min-h-11 cursor-pointer items-center gap-2 rounded-md border border-line px-3 text-sm has-[:checked]:border-ink">
                <input
                  type="checkbox"
                  checked={elements.includes(v)}
                  onChange={(e) => setElements(e.target.checked ? [...elements, v] : elements.filter((x) => x !== v))}
                />
                {l}
              </label>
            ))}
          </div>
        </fieldset>
        {save.isError && (
          <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
            {save.error.message}
          </p>
        )}
        <button type="submit" className="btn-primary" disabled={!name.trim() || save.isPending}>
          Save kit
        </button>
      </form>
        </div>
      </div>
    </section>
  );
}
