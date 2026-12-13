import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Blocks, Captions, ChevronLeft, ChevronRight, CirclePlay, Clapperboard, Copy, Film, FolderOpen, Gift, Grid2x2, List, LoaderCircle, Mic, MoreVertical,
  Palette, PlaySquare, Plus, Scissors, Search, Settings as Cog, Smartphone, Sparkles, Trash2, Upload as UploadIcon, User, Wand2, Zap, type LucideIcon,
} from "lucide-react";
import { useDeferredValue, useRef, useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { endpoints } from "../api/client";
import { studio, type StudioOverview, type StudioProject } from "../api/studio";
import { QueryState } from "../components/QueryState";
import { Confirm } from "../components/ui/confirm";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "../components/ui/dropdown-menu";
import { notify } from "../lib/notify";
import { ago, clock, LANGUAGES, minutes, size } from "../studio/format";
import { MyPlan, needsPlan, PlanCard } from "../studio/PlanCard";
import { KINDS, newComposition, type Kind, type Language, type Settings } from "../studio/model";
import { Switch } from "../studio/Switch";
import { ACCEPT, refuse, upload } from "../studio/uploads";

const KIND_ICON: Record<Kind, LucideIcon> = { viral: Zap, youtube: PlaySquare, reels: Smartphone, podcast: Mic, talking: User, custom: Sparkles };
const FEATURES: [LucideIcon, string, string][] = [
  [Captions, "Auto captions", "English, Hindi and Hinglish, timed to each word"],
  [Scissors, "Pause and filler cuts", "A tighter first cut, ready to adjust"],
  [Sparkles, "Word-by-word highlight", "Each word lights up as it is spoken"],
  [Palette, "Caption styles", "Six looks, with your own font and colors"],
  [Film, "Export up to 1080p", "The captions you see are the captions you get"],
];
const TIPS = [
  "Upload the original file from your phone. A copy sent through a chat app has already lost quality.",
  "For mixed Hindi and English speech, choose Hinglish before you upload. Captions then use Latin letters.",
  "Three to four words per caption read best on a phone. Change it any time under Style.",
];

/** Creator Studios: start a project, find one, see what is used. */
export function StudioPage() {
  const go = useNavigate();
  const overview = useQuery({ queryKey: ["studio", "overview"], queryFn: studio.overview });
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const [planning, setPlanning] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const start = useMutation({
    mutationFn: async ({ kind, file }: { kind: Kind; file?: File }) => {
      const title = file ? file.name.replace(/\.[^.]+$/, "").slice(0, 120) : `${KINDS.find((k) => k.kind === kind)!.title} project`;
      const { id } = await studio.create(title, kind, newComposition(kind, overview.data!.settings));
      if (file) void upload(id, file);
      void go(`/editor/${id}`);
    },
    onError: notify.error,
  });
  const ready = !!overview.data?.storage_ready && !start.isPending;
  const open = (file?: File) => {
    if (!file || !ready) return;
    const no = refuse(file, overview.data!.limits.file_bytes);
    if (no) notify.error(no);
    else start.mutate({ kind: "custom", file });
  };
  const pick = () => picker.current?.click();

  return (
    <section aria-labelledby="studio-h" className="space-y-6">
      <header className="flex flex-wrap items-center gap-4">
        <span className="icon-chip">
          <Clapperboard aria-hidden="true" />
        </span>
        <div className="min-w-0 flex-1 basis-56">
          <h1 id="studio-h" className="text-2xl font-bold tracking-tight">
            Creator Studios
          </h1>
          <p className="hint">Auto-transcribe in Hinglish and export short videos with captions.</p>
        </div>
        <input
          ref={picker}
          type="file"
          accept={ACCEPT}
          aria-label="Video file"
          className="hidden"
          onChange={(e) => {
            open(e.target.files?.[0]);
            e.target.value = "";
          }}
        />
        <button type="button" className="btn-primary" disabled={!ready} onClick={pick}>
          <Plus aria-hidden="true" className="size-4" /> Upload video
        </button>
      </header>

      {overview.data && !overview.data.storage_ready && (
        <p role="alert" className="rounded-md bg-wait-bg p-3 text-sm text-wait">
          Uploads are off: the media bucket is not set up on this server.
        </p>
      )}

      <div className="grid items-start gap-6 xl:grid-cols-[minmax(0,1fr)_19rem]">
        <div className="space-y-6">
          {overview.data?.voice?.provider && planning && <PlanCard o={overview.data} onDone={() => setPlanning(false)} />}
          <Hero max={overview.data?.limits.file_bytes} ready={ready} onFile={open} onPick={pick} />
          <section aria-labelledby="quick-h">
            <h2 id="quick-h" className="mb-3 text-lg font-semibold">
              Quick create
            </h2>
            <ul className="grid grid-cols-2 gap-3 sm:grid-cols-3">
              {KINDS.map((k) => {
                const Icon = KIND_ICON[k.kind];
                return (
                  <li key={k.kind}>
                    <button
                      type="button"
                      className="panel press [--press:0.985] flex h-full w-full items-start gap-3 p-4 text-left hover:border-action/40 hover:bg-raise disabled:opacity-60"
                      disabled={!overview.data || start.isPending}
                      onClick={() => start.mutate({ kind: k.kind })}
                    >
                      <Icon aria-hidden="true" className="size-6 shrink-0 text-action" />
                      <span className="min-w-0">
                        <span className="block font-semibold">{k.title}</span>
                        <span className="hint block">{k.about}</span>
                        <span className="mt-1 block text-xs font-semibold text-action">
                          {k.length} · {k.ratio}
                        </span>
                      </span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </section>
          <Projects />
          <Explore local={!!me.data?.local_editor} />
        </div>
        <aside aria-label="Usage and settings" className="space-y-6">
          <QueryState q={overview} what="your studio" lines={18} />
          {overview.data && (
            <>
              <Usage o={overview.data} workspace={me.data?.workspaces.find((w) => w.id === me.data?.workspace_id)?.name} />
              {!needsPlan(overview.data) && <MyPlan o={overview.data} onChange={() => setPlanning(true)} />}
              <QuickSettings saved={overview.data.settings} />
            </>
          )}
          <Tips />
        </aside>
      </div>
    </section>
  );
}

function Hero({ max, ready, onFile, onPick }: { max?: number; ready: boolean; onFile: (f?: File) => void; onPick: () => void }) {
  const [over, setOver] = useState(false);
  return (
    <section
      aria-label="Start with a video"
      className="panel grid items-center gap-6 overflow-hidden p-5 sm:p-6 lg:grid-cols-[10rem_minmax(0,1fr)_14rem]"
      style={{ background: "radial-gradient(60% 120% at 0% 0%, color-mix(in srgb, var(--color-highlight) 14%, transparent), transparent), var(--color-surface)" }}
    >
      {/* Illustration only */}
      <div aria-hidden="true" className="relative mx-auto hidden h-64 w-36 -rotate-6 lg:block">
        <div className="h-full overflow-hidden rounded-[1.4rem] border-4 border-line" style={{ background: "linear-gradient(160deg,#26304a,#0c0f18 70%)" }}>
          <User className="mx-auto mt-14 size-20 text-[#8b93a7]" strokeWidth={1} />
          <p className="mt-3 px-2 text-center text-[13px] leading-tight font-extrabold text-white uppercase">
            AI se video <span className="text-[#d9e982]">editing</span> itni easy ho gayi hai!
          </p>
        </div>
        <span className="absolute -right-6 bottom-8 rotate-6 rounded-full bg-action px-2.5 py-1 text-[11px] font-semibold whitespace-nowrap text-on-action">Word by word</span>
      </div>
      <div
        className={`rounded-lg border-2 border-dashed p-6 text-center transition-colors sm:p-8 ${over ? "border-action bg-raise" : "border-line bg-well/60"}`}
        onDragOver={(e) => {
          e.preventDefault();
          setOver(true);
        }}
        onDragLeave={() => setOver(false)}
        onDrop={(e) => {
          e.preventDefault();
          setOver(false);
          onFile(e.dataTransfer.files[0]);
        }}
      >
        <UploadIcon aria-hidden="true" className="mx-auto size-9 text-action" />
        <h2 className="mt-3 text-lg font-semibold">Drag and drop a video here</h2>
        <p className="hint mt-1">MP4, MOV, M4V, MKV or WebM{max ? `, up to ${size(max)}` : ""}. Captions in Hinglish, Hindi and English.</p>
        <button type="button" className="btn-primary mt-4" disabled={!ready} onClick={onPick}>
          <FolderOpen aria-hidden="true" className="size-4" /> Choose file
        </button>
        <p className="mt-3 text-xs text-muted">YouTube links are not supported. Download your video from YouTube Studio, then upload it.</p>
      </div>
      <ul className="grid gap-3 sm:grid-cols-2 lg:grid-cols-1">
        {FEATURES.map(([Icon, title, about]) => (
          <li key={title} className="flex gap-3">
            <Icon aria-hidden="true" className="mt-0.5 size-5 shrink-0 text-action" />
            <span>
              <span className="block text-sm font-semibold">{title}</span>
              <span className="block text-xs text-muted">{about}</span>
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

const STATES = [["all", "All"], ["processing", "Processing"], ["completed", "Completed"], ["draft", "Drafts"]] as const;
const BADGE = { processing: "bg-wait-bg text-wait", completed: "bg-ok-bg text-ok", draft: "bg-raise text-muted" };
const FIRST = 8;

function Projects() {
  const q = useQuery({
    queryKey: ["studio", "projects"],
    queryFn: studio.projects,
    refetchInterval: (s) => (s.state.data?.items.some((p) => p.state === "processing") ? 4000 : false),
  });
  const [state, setState] = useState<(typeof STATES)[number][0]>("all");
  const [find, setFind] = useState("");
  const [grid, setGrid] = useState(true);
  const [all, setAll] = useState(false);
  const needle = useDeferredValue(find.trim().toLowerCase());
  const items = q.data?.items ?? [];
  const match = items.filter((p) => (state === "all" || p.state === state) && p.title.toLowerCase().includes(needle));
  const shown = all ? match : match.slice(0, FIRST);
  return (
    <section aria-labelledby="projects-h" className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <h2 id="projects-h" className="mr-2 text-lg font-semibold">
          Recent projects
        </h2>
        {STATES.map(([id, label]) => (
          <button key={id} type="button" className="chip" aria-pressed={state === id} onClick={() => setState(id)}>
            {label} <span className="text-xs text-muted">{q.data ? (id === "all" ? items.length : items.filter((p) => p.state === id).length) : "–"}</span>
          </button>
        ))}
        <span className="ml-auto flex items-center gap-2">
          <span className="relative">
            <Search aria-hidden="true" className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted" />
            <input type="search" aria-label="Search projects" placeholder="Search projects" className="field mt-0 w-44 pl-9" value={find} onChange={(e) => setFind(e.target.value)} />
          </span>
          <button type="button" className="btn-secondary btn-icon" aria-label={grid ? "Show as a list" : "Show as a grid"} onClick={() => setGrid(!grid)}>
            {grid ? <List aria-hidden="true" className="size-4" /> : <Grid2x2 aria-hidden="true" className="size-4" />}
          </button>
        </span>
      </div>
      <QueryState q={q} what="your projects" />
      {q.data && !items.length && <p className="panel hint p-8 text-center">No projects yet. Upload a video to make the first one.</p>}
      {!!items.length && !match.length && <p className="panel hint p-8 text-center">No project matches.</p>}
      {!!shown.length && (
        <ul aria-label="Projects" className={grid ? "grid grid-cols-2 gap-4 md:grid-cols-3 2xl:grid-cols-4" : "panel divide-y divide-line"}>
          {shown.map((p) => (
            <Project key={p.id} p={p} grid={grid} />
          ))}
        </ul>
      )}
      {match.length > FIRST && (
        <button type="button" className="btn-secondary" onClick={() => setAll(!all)}>
          {all ? "Show fewer" : `View all ${match.length} projects`}
        </button>
      )}
    </section>
  );
}

function Project({ p, grid }: { p: StudioProject; grid: boolean }) {
  const qc = useQueryClient();
  const [naming, setNaming] = useState<string>();
  const [asking, setAsking] = useState(false);
  const done = () => qc.invalidateQueries({ queryKey: ["studio"] });
  const rename = useMutation({
    meta: { success: "Project renamed" },
    mutationFn: (t: string) => studio.rename(p.id, t),
    onSuccess: () => {
      setNaming(undefined);
      return done();
    },
    onError: notify.error,
  });
  const copy = useMutation({ meta: { success: "Project duplicated" }, mutationFn: () => studio.duplicate(p.id), onSuccess: done, onError: notify.error });
  const remove = useMutation({ meta: { success: "Project deleted" }, mutationFn: () => studio.remove(p.id), onSuccess: done, onError: notify.error });
  const facts = [p.width && p.height ? `${p.width}×${p.height}` : p.ratio, p.fps ? `${Math.round(p.fps)} FPS` : "", p.bytes ? size(p.bytes) : ""].filter(Boolean).join(" · ");
  return (
    <li aria-label={p.title} className={grid ? "panel relative" : "relative flex items-center gap-4 p-3"}>
      <span className={`relative block shrink-0 overflow-hidden bg-rail ${grid ? "aspect-video w-full rounded-t-lg" : "h-14 w-24 rounded-md"}`}>
        {p.thumb_url ? (
          <img src={p.thumb_url} alt="" loading="lazy" className="size-full object-contain" />
        ) : (
          <Film aria-hidden="true" className="absolute inset-0 m-auto size-7 text-[#8b93a7]" />
        )}
        {p.duration_ms != null && <span className="absolute right-1.5 bottom-1.5 rounded bg-black/75 px-1.5 text-xs font-medium text-white">{clock(p.duration_ms)}</span>}
      </span>
      <div className={`flex min-w-0 flex-1 items-start gap-2 ${grid ? "p-3" : ""}`}>
        <div className="min-w-0 flex-1">
          {naming === undefined ? (
            /* The link covers the whole card; the menu sits above it. */
            <Link to={`/editor/${p.id}`} className="block truncate font-semibold after:absolute after:inset-0">
              {p.title}
            </Link>
          ) : (
            <form
              className="relative z-10 flex gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                if (naming.trim()) rename.mutate(naming);
              }}
            >
              <input
                autoFocus
                aria-label="Project name"
                maxLength={120}
                className="field mt-0 min-h-9"
                value={naming}
                onChange={(e) => setNaming(e.target.value)}
                onKeyDown={(e) => e.key === "Escape" && setNaming(undefined)}
              />
              <button className="btn-primary btn-sm" disabled={rename.isPending}>
                Save
              </button>
            </form>
          )}
          <p className="truncate text-xs text-muted">{facts || "No video yet"}</p>
          <p className="mt-1.5 flex items-center gap-2 text-xs text-muted">
            <span className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 font-semibold capitalize ${BADGE[p.state]}`}>
              {p.state === "processing" && <LoaderCircle aria-hidden="true" className="size-3 animate-spin" />}
              {p.state}
            </span>
            {ago(p.updated_at)}
          </p>
        </div>
        <DropdownMenu>
          <DropdownMenuTrigger className="btn-icon relative z-10 grid min-h-9 place-items-center rounded-md hover:bg-raise" aria-label={`Actions for ${p.title}`}>
            <MoreVertical aria-hidden="true" className="size-4" />
          </DropdownMenuTrigger>
          <DropdownMenuContent className="w-44">
            <DropdownMenuItem onSelect={() => setNaming(p.title)}>Rename</DropdownMenuItem>
            <DropdownMenuItem onSelect={() => copy.mutate()}>
              <Copy aria-hidden="true" className="mr-2 inline size-4" />
              Duplicate
            </DropdownMenuItem>
            <DropdownMenuItem className="text-danger" onSelect={() => setAsking(true)}>
              <Trash2 aria-hidden="true" className="mr-2 inline size-4" />
              Delete
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
      <Confirm
        open={asking}
        onOpenChange={setAsking}
        title={`Delete ${p.title}?`}
        body="The edit, its uploaded video and its exports are removed. This cannot be undone."
        action="Delete project"
        onConfirm={() => remove.mutate()}
      />
    </li>
  );
}

const SOON: [LucideIcon, string, string][] = [
  [Wand2, "AI clipping", "Picks the best moments from a long video."],
  [Blocks, "Plugins", "Sends a project to Premiere Pro or After Effects."],
  [Gift, "Refer and earn", "Opti X has no referral program."],
];

function Explore({ local }: { local: boolean }) {
  return (
    <section aria-labelledby="explore-h">
      <h2 id="explore-h" className="mb-3 text-lg font-semibold">
        Explore Studio
      </h2>
      <ul className="grid gap-3 sm:grid-cols-2 2xl:grid-cols-3">
        {local && <Tile to="/editor/local" icon={FolderOpen} title="Local edit folder" about="Tony's renders and QC on this computer." />}
        <Tile to="/settings" icon={Cog} title="Settings" about="Workspace, access and safety." />
        {SOON.map(([Icon, title, about]) => (
          <li key={title} className="flex gap-3 rounded-lg border border-dashed border-line p-4 text-muted">
            <Icon aria-hidden="true" className="size-6 shrink-0" />
            <span>
              <span className="block font-semibold">{title}</span>
              <span className="block text-sm">{about}</span>
              <span className="mt-1 block text-xs font-semibold">Not available</span>
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function Tile({ to, icon: Icon, title, about }: { to: string; icon: LucideIcon; title: string; about: string }) {
  return (
    <li>
      <Link to={to} className="panel press [--press:0.985] flex h-full gap-3 p-4 hover:border-action/40 hover:bg-raise">
        <Icon aria-hidden="true" className="size-6 shrink-0 text-action" />
        <span>
          <span className="block font-semibold">{title}</span>
          <span className="hint block">{about}</span>
        </span>
      </Link>
    </li>
  );
}

function Usage({ o, workspace }: { o: StudioOverview; workspace?: string }) {
  const part = Math.min(100, (o.usage.storage_bytes / o.limits.storage_bytes) * 100);
  const rows: [LucideIcon, string, string][] = [
    [CirclePlay, "Video uploaded", `${minutes(o.usage.video_ms)} min`],
    [Captions, "Captions written", `${minutes(o.usage.caption_ms)} min`],
    [Film, "Exports", String(o.usage.exports)],
  ];
  return (
    <section aria-labelledby="usage-h" className="panel space-y-4 p-5">
      <div>
        <h2 id="usage-h" className="font-semibold">
          Your usage
        </h2>
        <p className="hint">{workspace ? `${workspace}, this month` : "This month"}</p>
      </div>
      <dl className="space-y-3 text-sm">
        {rows.map(([Icon, label, value]) => (
          <div key={label} className="flex items-center gap-2">
            <Icon aria-hidden="true" className="size-4 text-action" />
            <dt className="flex-1 text-muted">{label}</dt>
            <dd className="font-semibold tabular-nums">{value}</dd>
          </div>
        ))}
      </dl>
      <div>
        <p className="mb-1.5 flex justify-between text-sm">
          <span className="text-muted">Storage</span>
          <span className="font-semibold tabular-nums">
            {size(o.usage.storage_bytes)} of {size(o.limits.storage_bytes)}
          </span>
        </p>
        <div role="meter" aria-label="Storage used" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(part)} className="h-2 overflow-hidden rounded-full bg-well">
          <div className="h-full rounded-full bg-action" style={{ width: `${o.usage.storage_bytes ? Math.max(part, 2) : 0}%` }} />
        </div>
      </div>
    </section>
  );
}

const LENGTHS: [number | null, string][] = [[15_000, "15 seconds"], [30_000, "30 seconds"], [60_000, "60 seconds"], [90_000, "90 seconds"], [null, "Keep full length"]];

function QuickSettings({ saved }: { saved: Settings }) {
  const qc = useQueryClient();
  const save = useMutation({
    mutationFn: studio.saveSettings,
    onMutate: (s) => void qc.setQueryData<StudioOverview>(["studio", "overview"], (o) => (o ? { ...o, settings: s } : o)),
    onError: notify.error,
    onSettled: () => qc.invalidateQueries({ queryKey: ["studio", "overview"] }),
  });
  const set = (v: Partial<Settings>) => save.mutate({ ...saved, ...v });
  return (
    <section aria-labelledby="qs-h" className="panel space-y-4 p-5">
      <div>
        <h2 id="qs-h" className="font-semibold">
          Quick settings
        </h2>
        <p className="hint">Used for the first cut of your next project.</p>
      </div>
      <label className="block text-sm">
        Caption language
        <select className="field" value={saved.language} onChange={(e) => set({ language: e.target.value as Language })}>
          {LANGUAGES.map(([v, t]) => (
            <option key={v} value={v}>
              {t}
            </option>
          ))}
        </select>
      </label>
      <label className="block text-sm">
        Longest first cut
        <select className="field" value={String(saved.target_ms)} onChange={(e) => set({ target_ms: e.target.value === "null" ? null : Number(e.target.value) })}>
          {LENGTHS.map(([v, t]) => (
            <option key={t} value={String(v)}>
              {t}
            </option>
          ))}
        </select>
        <span className="mt-1 block text-xs text-muted">For uploads and Custom projects. The other types bring their own length.</span>
      </label>
      <Switch label="Cut silent pauses" on={saved.cut_silence} set={(v) => set({ cut_silence: v })} />
      <Switch label="Remove filler words" on={saved.remove_fillers} set={(v) => set({ remove_fillers: v })} />
      <Switch label="Write captions after upload" on={saved.auto_captions} set={(v) => set({ auto_captions: v })} />
    </section>
  );
}

function Tips() {
  const [i, setI] = useState(0);
  const step = (d: number) => setI((i + d + TIPS.length) % TIPS.length);
  return (
    <section aria-labelledby="tips-h" className="panel p-5">
      <h2 id="tips-h" className="font-semibold">
        Pro tips
      </h2>
      <p aria-live="polite" className="hint mt-2 min-h-20">
        {TIPS[i]}
      </p>
      <div className="mt-2 flex items-center justify-between">
        <span className="text-xs text-muted">
          {i + 1} of {TIPS.length}
        </span>
        <span className="flex gap-2">
          <button type="button" className="btn-secondary btn-icon" aria-label="Previous tip" onClick={() => step(-1)}>
            <ChevronLeft aria-hidden="true" className="size-4" />
          </button>
          <button type="button" className="btn-secondary btn-icon" aria-label="Next tip" onClick={() => step(1)}>
            <ChevronRight aria-hidden="true" className="size-4" />
          </button>
        </span>
      </div>
    </section>
  );
}
