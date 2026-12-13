import type { Idea, RemixPlan, VariableName } from "../api/radar";

/** The seven variables of a short video, with what to write for each. */
export const VARIABLES: [VariableName, string, string][] = [
  ["topic", "Topic", "What it is about"],
  ["angle", "Angle", "The take on that topic"],
  ["hook_format", "Hook format", "e.g. question, bold claim, result first"],
  ["story_format", "Story format", "e.g. list, problem then fix, day in the life"],
  ["visual_format", "Visual format", "e.g. talking head, screen recording"],
  ["visuals", "Visuals", "What is on screen, cuts, text"],
  ["audio", "Audio", "Voice, music, sound effects"],
];

/** Written for this product. The [bracketed] parts are filled in for each idea. */
export const STARTER_HOOKS = [
  "I tried [thing] for [time], and [unexpected result].",
  "If you still [common habit], read this before [event].",
  "The [noun] everyone recommends is why you [problem].",
  "Here is what [number] of [thing] taught me about [topic].",
  "You do not need [expensive thing] to [result].",
  "[Person or brand] did one thing differently: [surprising move].",
  "Stop [action]. Do [simpler action] instead.",
  "Nobody warns you about [hidden cost] when you [goal].",
];

export const words = (s: string) => s.split(/\s+/).filter(Boolean).length;
/** "84 words, about 34 seconds" at 150 words a minute. */
export const spoken = (s: string) => {
  const n = words(s);
  return `${n} ${n === 1 ? "word" : "words"}, about ${Math.round(n / 2.5)} seconds aloud`;
};

export const lines = (s: string) => s.split("\n").map((x) => x.trim()).filter(Boolean);
export const commaList = (s: string) => [...new Set(s.split(",").map((x) => x.trim()).filter(Boolean))];

/** How often each choice of a variable comes up, most used first. Letter case is ignored. */
export function patterns(plans: RemixPlan[], name: VariableName): [string, number][] {
  const seen = new Map<string, [string, number]>();
  for (const p of plans) {
    const v = p[name]?.value.trim();
    if (!v) continue;
    const row = seen.get(v.toLowerCase()) ?? [v, 0];
    seen.set(v.toLowerCase(), [row[0], row[1] + 1]);
  }
  return [...seen.values()].sort((a, b) => b[1] - a[1]);
}

export const ideaRows = (ideas: Idea[]): string[][] => [
  ["Title", "Platform", "Status", "Decision", "Angle", "Source", ...VARIABLES.flatMap(([, n]) => [n, `${n}: keep or change`])],
  ...ideas.map((i) => [
    i.title, i.platform, i.status, i.pitch ?? "", i.angle, i.source_url ?? "",
    ...VARIABLES.flatMap(([k]) => [i.variables[k]?.value ?? "", i.variables[k]?.mode ?? ""]),
  ]),
];

/** What an editor needs to cut the video, as plain text. */
export function editorBrief(i: Idea): string {
  const plan = VARIABLES.filter(([k]) => i.variables[k]?.value).map(([k, n]) => `${n}: ${i.variables[k]!.value} (${i.variables[k]!.mode})`);
  return [
    i.title,
    `Platform: ${i.platform}`,
    `Angle: ${i.angle || "not set"}`,
    ...(i.source_url ? [`Reference video: ${i.source_url}`] : []),
    ...(plan.length ? ["", "Plan", ...plan] : []),
    ...(i.outline.length ? ["", "Beats", ...i.outline.map((b, n) => `${n + 1}. ${b}`)] : []),
    "", `Script (${spoken(i.script ?? "")})`, i.script ?? "",
    "",
  ].join("\n");
}
