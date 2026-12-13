import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useSearchParams } from "react-router-dom";
import { PLATFORM } from "../api/client";
import { fmtRatio, radar, viewCount, type WeeklyReport } from "../api/radar";
import { Synthetic } from "../components/RadarBits";
import { VideoTable } from "./VideoTable";

const PATTERNS: [keyof WeeklyReport["patterns"], string][] = [
  ["hook_format", "Hook format"],
  ["story_format", "Story format"],
  ["visual_format", "Visual format"],
];

/** The Monday `weeks` away from a Monday, both as YYYY-MM-DD. */
const shift = (monday: string, weeks: number) => new Date(Date.parse(monday) + weeks * 7 * 86_400_000).toISOString().slice(0, 10);
const day = (iso: string) => new Date(iso).toLocaleDateString("en-IN", { day: "numeric", month: "long", year: "numeric", timeZone: "UTC" });

export function Weekly() {
  const qc = useQueryClient();
  const [params, setParams] = useSearchParams();
  const week = params.get("week") ?? undefined;
  const q = useQuery({ queryKey: ["weekly", week], queryFn: () => radar.weekly(week) });
  const watch = useMutation({
    mutationFn: (id: string) => radar.watch(id, { tracked: true }),
    meta: { success: "Watching" },
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["weekly"] });
      void qc.invalidateQueries({ queryKey: ["external-creators"] });
    },
  });
  if (q.isPending) return <p className="hint">Working out the report…</p>;
  if (q.isError) return <p role="alert" className="text-danger">{q.error.message}</p>;
  const r = q.data;
  const repeating = PATTERNS.filter(([k]) => r.patterns[k].length > 0);
  return (
    <article aria-labelledby="wr-h" className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 id="wr-h" className="text-xl font-semibold">
            {day(r.week)} to {day(new Date(Date.parse(r.week) + 6 * 86_400_000).toISOString())} <Synthetic on={r.synthetic} />
          </h2>
          <p className="hint">{r.complete ? "Monday to Sunday, IST. Numbers are today's readings for that week's videos." : "This week is not over yet."}</p>
        </div>
        <div className="flex gap-2">
          <button className="btn-secondary" onClick={() => setParams({ week: shift(r.week, -1) })}>
            Week before
          </button>
          <button className="btn-secondary" disabled={!r.complete} onClick={() => setParams({ week: shift(r.week, 1) })}>
            Week after
          </button>
        </div>
      </div>

      <section aria-labelledby="wr-top" className="panel">
        <h3 id="wr-top" className="p-5 pb-0 font-semibold">
          {r.watchlist_only ? "Top videos from your watchlist" : "Top videos"}
        </h3>
        {!r.watchlist_only && (
          <p className="hint px-5">
            You are not watching anyone, so this covers every collected creator.{" "}
            <Link to="/alerts" className="underline">
              Pick who to watch
            </Link>
          </p>
        )}
        {r.outliers.length ? (
          <VideoTable videos={r.outliers} caption="Videos that beat their creator's usual this week" />
        ) : (
          <p className="hint p-5 pt-2">
            {r.watchlist_only && r.outliers_total > 0
              ? `Nobody you watch beat their usual. ${r.outliers_total} other collected ${r.outliers_total === 1 ? "video" : "videos"} did.`
              : "No collected video beat its creator's usual."}
          </p>
        )}
      </section>

      <div className="grid gap-4 md:grid-cols-2">
        <section aria-labelledby="wr-pat" className="panel space-y-3 p-5">
          <h3 id="wr-pat" className="font-semibold">
            What repeats
          </h3>
          {!repeating.length && <p className="hint">Nothing was shared by two or more of these videos. Hook and story come from the breakdowns you save on a video.</p>}
          {repeating.map(([k, label]) => (
            <div key={k}>
              <p className="hint">{label}</p>
              <ul className="text-sm">
                {r.patterns[k].map((p) => (
                  <li key={p.value} className="flex justify-between gap-3 py-1">
                    <span className="min-w-0">{p.value}</span>
                    <span className="hint shrink-0">{p.videos} videos</span>
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </section>
        <section aria-labelledby="wr-new" className="panel space-y-3 p-5">
          <h3 id="wr-new" className="font-semibold">
            Creators worth watching
          </h3>
          {!r.creators.length && <p className="hint">Nobody outside your watchlist stood out.</p>}
          <ul className="divide-y divide-line">
            {r.creators.map((c) => (
              <li key={c.id} className="flex items-center justify-between gap-3 py-2 text-sm">
                <div className="min-w-0">
                  <p className="font-medium">{c.name ?? "unknown"}</p>
                  <p className="hint">
                    {PLATFORM[c.platform] ?? c.platform} · {c.outliers} {c.outliers === 1 ? "outlier" : "outliers"} · best{" "}
                    <Link to={`/radar/content/${c.best.content_item_id}`} className="underline">
                      {fmtRatio(c.best.ratio)}
                    </Link>
                  </p>
                </div>
                <button className="btn-secondary shrink-0" aria-label={`Watch ${c.name ?? "this creator"}`} disabled={watch.isPending} onClick={() => watch.mutate(c.id)}>
                  Watch
                </button>
              </li>
            ))}
          </ul>
          {watch.isError && <p role="alert" className="text-sm text-danger">{watch.error.message}</p>}
        </section>
      </div>

      <section aria-labelledby="wr-own" className="panel space-y-3 p-5">
        <h3 id="wr-own" className="font-semibold">
          Your own posts
        </h3>
        {!r.own_posts.length && <p className="hint">Nothing was published this week.</p>}
        <ul className="divide-y divide-line">
          {r.own_posts.map((p) => (
            <li key={`${p.job_id}-${p.platform}`} className="flex flex-wrap items-start justify-between gap-3 py-2 text-sm sm:flex-nowrap">
              <div className="min-w-0">
                <Link to={`/jobs/${p.job_id}`} className="underline">
                  {p.topic}
                </Link>{" "}
                <Synthetic on={p.synthetic} />
                <p className="hint">
                  {PLATFORM[p.platform] ?? p.platform}
                  {(p.hook_template ?? p.hook) && (
                    <>
                      {" "}
                      · hook: <bdi>{p.hook_template ?? p.hook}</bdi>
                    </>
                  )}
                </p>
              </div>
              <p className="tabular-nums sm:shrink-0 sm:text-right">
                {viewCount(p.views)}
                <span className="hint block">{p.vs_usual == null ? "not enough posts to compare" : `${fmtRatio(p.vs_usual)} after ${p.window?.slice(1)} ${p.window === "d1" ? "day" : "days"}`}</span>
              </p>
            </li>
          ))}
        </ul>
        {r.hook_templates.length > 0 && (
          <div>
            <h4 className="text-sm font-semibold">Your hook templates, all posts so far</h4>
            <ul className="divide-y divide-line text-sm">
              {r.hook_templates.map((t) => (
                <li key={t.hook_template} className="flex justify-between gap-3 py-2">
                  <span className="min-w-0">{t.hook_template}</span>
                  <span className="hint shrink-0">
                    {fmtRatio(t.vs_usual)} · {t.posts} {t.posts === 1 ? "post" : "posts"}
                  </span>
                </li>
              ))}
            </ul>
            <p className="hint">The middle result of each template. A few posts are a hint, not proof.</p>
          </div>
        )}
      </section>
    </article>
  );
}
