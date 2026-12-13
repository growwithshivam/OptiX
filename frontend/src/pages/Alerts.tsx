import { safeHref } from "../lib/utils";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router-dom";
import { endpoints, ist, PLATFORM } from "../api/client";
import { radar } from "../api/radar";
import { commaList } from "../ideas/variables";
import { Synthetic } from "../components/RadarBits";
import { useCreatorId } from "../creator";

const KIND: Record<string, string> = {
  opportunity: "Opportunity",
  tracked_outlier: "Watched creator",
  source_health: "Source problem",
  weekly_report: "Weekly report",
};

function AlertList() {
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["alerts"], queryFn: () => radar.alerts(), refetchInterval: 30000 });
  const done = () => void qc.invalidateQueries({ queryKey: ["alerts"] });
  const read = useMutation({ mutationFn: radar.readAlert, onSuccess: done });
  const all = useMutation({ mutationFn: radar.readAll, onSuccess: done });
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const can = me.data && me.data.role !== "viewer"; // an alert is read for the whole team
  const unread = q.data?.items.filter((a) => !a.read_at).length ?? 0;
  return (
    <section aria-labelledby="al-h" className="panel space-y-3 p-5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 id="al-h" className="font-semibold">
          Alerts {unread > 0 && <span className="hint">({unread} unread)</span>}
        </h2>
        {can && (
          <button className="btn-secondary" disabled={!unread || all.isPending} onClick={() => all.mutate()}>
            Mark all read
          </button>
        )}
      </div>
      {q.isPending && <p className="hint">Loading…</p>}
      {q.isError && <p role="alert" className="text-danger">{q.error.message}</p>}
      {q.data?.items.length === 0 && <p className="hint">No alerts yet. Rules and watched creators are checked every few minutes.</p>}
      <ul className="divide-y divide-line">
        {q.data?.items.map((a) => (
          <li key={a.id} className="flex flex-wrap items-start justify-between gap-3 py-3">
            <div className="min-w-0">
              <p className={a.read_at ? "" : "font-semibold"}>
                <span className="hint mr-2">{KIND[a.kind] ?? a.kind}</span>
                <Link to={a.link} className="hover:underline">
                  {a.title}
                </Link>{" "}
                <Synthetic on={a.synthetic} />
              </p>
              <p className="text-sm text-muted">{a.body}</p>
              <p className="hint">{ist(a.created_at)} IST</p>
            </div>
            {can && !a.read_at && (
              <button className="hint underline" onClick={() => read.mutate(a.id)}>
                Mark read
              </button>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

function Rules() {
  const qc = useQueryClient();
  const creatorId = useCreatorId();
  const q = useQuery({ queryKey: ["alert-rules"], queryFn: radar.rules });
  const done = () => void qc.invalidateQueries({ queryKey: ["alert-rules"] });
  const [name, setName] = useState("");
  const [score, setScore] = useState("60");
  const [conf, setConf] = useState<"low" | "medium" | "high">("medium");
  const create = useMutation({
    mutationFn: () => radar.createRule({ name: name.trim(), min_score: Number(score), min_confidence: conf, brand_id: creatorId || null }),
    onSuccess: () => {
      setName("");
      done();
    },
  });
  const toggle = useMutation({
    mutationFn: (r: { id: string; name: string; min_score: number; min_confidence: "low" | "medium" | "high"; brand_id: string | null; enabled: boolean }) =>
      radar.updateRule(r.id, { name: r.name, min_score: r.min_score, min_confidence: r.min_confidence, brand_id: r.brand_id, enabled: !r.enabled }),
    onSuccess: done,
  });
  const del = useMutation({ mutationFn: radar.deleteRule, onSuccess: done });
  const err = create.error ?? toggle.error ?? del.error;
  return (
    <section aria-labelledby="ru-h" className="panel space-y-3 p-5">
      <h2 id="ru-h" className="font-semibold">
        Opportunity rules
      </h2>
      <p className="hint">Get an alert once when an opportunity reaches a score with at least the confidence you pick.</p>
      <form
        className="flex flex-wrap items-end gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        <div className="min-w-48 flex-1">
          <label htmlFor="r-name" className="label">
            Rule name
          </label>
          <input id="r-name" className="field" value={name} maxLength={120} onChange={(e) => setName(e.target.value)} />
        </div>
        <div>
          <label htmlFor="r-score" className="label">
            Score at least
          </label>
          <input id="r-score" type="number" min={0} max={100} className="field w-24" value={score} onChange={(e) => setScore(e.target.value)} />
        </div>
        <div>
          <label htmlFor="r-conf" className="label">
            Confidence at least
          </label>
          <select id="r-conf" className="field" value={conf} onChange={(e) => setConf(e.target.value as typeof conf)}>
            <option value="low">Low</option>
            <option value="medium">Medium</option>
            <option value="high">High</option>
          </select>
        </div>
        <button type="submit" className="btn-primary" disabled={!name.trim() || score === "" || create.isPending}>
          Add rule
        </button>
      </form>
      {err && (
        <p role="alert" className="text-sm text-danger">
          {err.message}
        </p>
      )}
      <ul className="divide-y divide-line">
        {q.data?.items.map((r) => (
          <li key={r.id} className="flex flex-wrap items-center justify-between gap-3 py-2 text-sm">
            <span>
              <strong>{r.name}</strong> · score ≥ {r.min_score} · {r.min_confidence} confidence or better
              {!r.enabled && <span className="hint"> · paused</span>}
            </span>
            <span className="flex gap-3">
              <button className="hint underline" onClick={() => toggle.mutate(r)}>
                {r.enabled ? "Pause" : "Resume"}
              </button>
              <button className="hint underline" onClick={() => del.mutate(r.id)}>
                Delete
              </button>
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function Watchlist() {
  const qc = useQueryClient();
  const [all, setAll] = useState(false);
  const q = useQuery({ queryKey: ["external-creators", all], queryFn: () => radar.creators(all ? undefined : true) });
  const track = useMutation({
    mutationFn: ({ id, ...b }: { id: string; tracked?: boolean; lists?: string[] }) => radar.watch(id, b),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["external-creators"] }),
  });
  return (
    <section aria-labelledby="wl-h" className="panel space-y-3 p-5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 id="wl-h" className="font-semibold">
          Watched creators
        </h2>
        <label className="flex items-center gap-2 text-sm">
          <input type="checkbox" checked={all} onChange={(e) => setAll(e.target.checked)} />
          Show every collected creator
        </label>
      </div>
      <p className="hint">
        A watched creator raises an alert whenever one of their videos beats their usual. Put creators on named lists, such as
        Competitors, to filter the{" "}
        <Link to="/radar/outliers" className="underline">
          outlier feed
        </Link>
        . 15 to 25 creators on a list is enough. New creators arrive with the channels you add on the{" "}
        <Link to="/sources" className="underline">
          Sources
        </Link>{" "}
        page.
      </p>
      {track.isError && <p role="alert" className="text-danger">{track.error.message}</p>}
      {q.isError && <p role="alert" className="text-danger">{q.error.message}</p>}
      {q.data?.items.length === 0 && <p className="hint">{all ? "No creators collected yet." : "You are not watching anyone yet, and no one is on a list."}</p>}
      <ul className="divide-y divide-line">
        {q.data?.items.map((c) => (
          <li key={c.id} className="flex flex-wrap items-center justify-between gap-3 py-2 text-sm">
            <span>
              {c.profile_url ? (
                <a href={safeHref(c.profile_url)} target="_blank" rel="noreferrer" className="underline">
                  {c.display_name ?? c.handle ?? c.external_id}
                </a>
              ) : (
                (c.display_name ?? c.handle ?? c.external_id)
              )}{" "}
              <span className="hint">
                {PLATFORM[c.platform] ?? c.platform} · {c.items} {c.items === 1 ? "item" : "items"}
              </span>{" "}
              <Synthetic on={c.synthetic} />
            </span>
            <button className="btn-secondary" disabled={track.isPending} onClick={() => track.mutate({ id: c.id, tracked: !c.tracked })}>
              {c.tracked ? "Stop watching" : "Watch"}
            </button>
            <input
              key={c.lists.join()}
              className="field w-full"
              aria-label={`Lists for ${c.display_name ?? c.handle ?? c.external_id}, separated by commas`}
              placeholder="Lists, e.g. Competitors, AI"
              defaultValue={c.lists.join(", ")}
              onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
              onBlur={(e) => {
                const lists = commaList(e.target.value);
                if (lists.join() !== c.lists.join()) track.mutate({ id: c.id, lists });
              }}
            />
          </li>
        ))}
      </ul>
    </section>
  );
}

export function AlertsPage() {
  return (
    <section aria-labelledby="alerts-h" className="space-y-6">
      <header>
        <p className="eyebrow">Intelligence</p>
        <h1 id="alerts-h" className="page-title">
          Alerts & Watchlist
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">In-app alerts from your rules, the creators you watch, and failing sources. Nothing is sent outside the app.</p>
      </header>
      <div className="grid items-start gap-6 xl:grid-cols-3">
        <div className="min-w-0 xl:col-span-2">
          <AlertList />
        </div>
        <div className="min-w-0 space-y-6">
          <Rules />
          <Watchlist />
        </div>
      </div>
    </section>
  );
}
