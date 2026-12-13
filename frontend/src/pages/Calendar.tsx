import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { endpoints, type CalendarEntry } from "../api/client";
import { ViewTabs } from "../components/ui/view-tabs";
import { useCreatorId } from "../creator";

/** Calendar dates are plain days (no time zone); compute them in UTC. */
const iso = (d: Date) => d.toISOString().slice(0, 10);
const addDays = (d: Date, n: number) => new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate() + n));
const mondayOf = (d: Date) => addDays(d, -((d.getUTCDay() + 6) % 7));
const dayLabel = (d: Date) =>
  new Intl.DateTimeFormat("en-GB", { weekday: "short", day: "numeric", month: "short", timeZone: "UTC" }).format(d);
const shortLabel = (d: Date) =>
  new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "short", timeZone: "UTC" }).format(d);

function Entry({ e }: { e: CalendarEntry }) {
  const qc = useQueryClient();
  const done = () => {
    for (const key of [["calendar"], ["topics"], ["jobs"]]) void qc.invalidateQueries({ queryKey: key });
  };
  const make = useMutation({ mutationFn: () => endpoints.entryToJob(e.id), onSuccess: done });
  const remove = useMutation({ mutationFn: () => endpoints.removeEntry(e.id), onSuccess: done });
  const error = make.error ?? remove.error;
  return (
    <div className="space-y-2 rounded-md border border-line bg-surface p-3">
      <p className="text-sm font-semibold">{e.topic_title}</p>
      <p className="hint">
        Score {Math.round(e.topic_score)} · {e.planned_by === "auto" ? "Planned automatically" : "Planned by hand"}
      </p>
      {e.status === "in_production" && e.job_id ? (
        <Link to={`/jobs/${e.job_id}`} className="btn-secondary">
          Open video job
        </Link>
      ) : (
        <div className="flex flex-wrap gap-2">
          <button className="btn-primary" disabled={make.isPending || remove.isPending} onClick={() => make.mutate()}>
            Make video
          </button>
          <button className="btn-secondary" disabled={make.isPending || remove.isPending} onClick={() => remove.mutate()}>
            Remove
          </button>
        </div>
      )}
      {error && (
        <p role="alert" className="text-sm text-danger">
          {error.message}
        </p>
      )}
    </div>
  );
}

function Week({ title, start, entries, brandId }: { title: string; start: Date; entries: CalendarEntry[]; brandId?: string }) {
  const qc = useQueryClient();
  const [slots, setSlots] = useState(3);
  const plan = useMutation({
    mutationFn: () => endpoints.planWeek(brandId ?? "", iso(start), slots),
    onSuccess: () => {
      for (const key of [["calendar"], ["topics"]]) void qc.invalidateQueries({ queryKey: key });
    },
  });
  const days = Array.from({ length: 7 }, (_, i) => addDays(start, i));
  const label = `${title}, ${shortLabel(start)} – ${shortLabel(days[6])}`;
  const control = `${title} videos`.replace("This week videos", "Videos this week").replace("Next week videos", "Videos next week");
  return (
    <section role="region" aria-label={label} className="space-y-3">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <h2 className="text-lg font-semibold">{label}</h2>
        {/* Only upcoming weeks can be planned (the server refuses a week that has started). */}
        {entries.length === 0 && brandId && iso(start) >= iso(new Date()) && (
          <form
            className="flex flex-wrap items-end gap-2"
            onSubmit={(ev) => {
              ev.preventDefault();
              plan.mutate();
            }}
          >
            <div>
              <label htmlFor={`slots-${iso(start)}`} className="label">
                {control}
              </label>
              <select
                id={`slots-${iso(start)}`}
                className="field w-24"
                value={slots}
                onChange={(ev) => setSlots(Number(ev.target.value))}
              >
                {[1, 2, 3, 4, 5, 6, 7].map((n) => (
                  <option key={n} value={n}>
                    {n}
                  </option>
                ))}
              </select>
            </div>
            <button className="btn-primary" type="submit" disabled={plan.isPending}>
              Plan {title.toLowerCase()}
            </button>
          </form>
        )}
      </div>
      {plan.isError && (
        <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
          {plan.error.message}
        </p>
      )}
      <ol className="grid gap-2 sm:grid-cols-2 lg:grid-cols-7">
        {days.map((d) => {
          const here = entries.filter((e) => e.slot_date === iso(d));
          return (
            <li
              key={iso(d)}
              aria-label={`${dayLabel(d).replace(",", "")}${here.length ? `: ${here.length} video` : ": free"}`}
              // Past empty days are noise on small screens; the desktop grid keeps the whole week.
              className={`min-h-24 space-y-2 rounded-lg border border-line p-2 ${
                iso(d) < iso(new Date()) && here.length === 0 ? "hidden lg:block" : ""
              }`}
            >
              <p className="text-xs font-semibold text-muted">{dayLabel(d).replace(",", "")}</p>
              {here.map((e) => (
                <Entry key={e.id} e={e} />
              ))}
            </li>
          );
        })}
      </ol>
    </section>
  );
}

type Names = Record<string, string>;

/** The whole month, Monday to Sunday. A creator with two videos on one day gets a warning. */
function Month({ start, end, month, entries, names }: { start: Date; end: Date; month: number; entries: CalendarEntry[]; names: Names }) {
  const days: Date[] = [];
  for (let d = start; iso(d) <= iso(end); d = addDays(d, 1)) days.push(d);
  return (
    <ol className="grid grid-cols-2 gap-2 sm:grid-cols-4 lg:grid-cols-7">
      {days.map((d) => {
        const here = entries.filter((e) => e.slot_date === iso(d));
        const perCreator = new Map<string, number>();
        for (const e of here) perCreator.set(e.brand_id, (perCreator.get(e.brand_id) ?? 0) + 1);
        return (
          <li
            key={iso(d)}
            aria-label={`${iso(d)}${here.length ? `: ${here.length} planned` : ""}`}
            className={`min-h-24 space-y-1 rounded-lg border border-line p-2 ${d.getUTCMonth() === month ? "bg-surface" : "bg-well"} ${
              here.length === 0 ? "hidden lg:block" : ""
            }`}
          >
            <Link to={`/calendar?view=day&date=${iso(d)}`} aria-label={`Open ${iso(d)}`} className="text-xs font-semibold text-muted hover:text-action">
              {dayLabel(d).replace(",", "")}
            </Link>
            {here.map((e) => (
              <p key={e.id} className="truncate text-xs font-medium" title={e.topic_title}>
                {e.topic_title}
              </p>
            ))}
            {[...perCreator].filter(([, n]) => n > 1).map(([brand, n]) => (
              <p key={brand} className="rounded bg-wait-bg px-1.5 py-0.5 text-xs text-wait">
                {names[brand] ?? "One creator"} has {n} videos on this day
              </p>
            ))}
          </li>
        );
      })}
    </ol>
  );
}

function Agenda({ entries, names }: { entries: CalendarEntry[]; names: Names }) {
  if (entries.length === 0) return <p className="hint">Nothing is planned in the next 30 days.</p>;
  return (
    <ol aria-label="Agenda" className="panel divide-y divide-line">
      {entries.map((e) => (
        <li key={e.id} className="grid gap-1 p-4 sm:grid-cols-[130px_minmax(0,1fr)_auto] sm:items-center sm:gap-4">
          <Link to={`/calendar?view=day&date=${e.slot_date}`} className="text-sm text-muted hover:text-action">
            {dayLabel(new Date(`${e.slot_date}T00:00:00Z`)).replace(",", "")}
          </Link>
          <span className="min-w-0">
            <span className="block truncate text-sm font-semibold">{e.topic_title}</span>
            <span className="hint block text-xs">{names[e.brand_id] ?? ""}</span>
          </span>
          {e.status === "in_production" && e.job_id ? (
            <Link to={`/jobs/${e.job_id}`} className="text-sm text-action underline underline-offset-4">
              In production
            </Link>
          ) : (
            <span className="hint text-xs">Planned</span>
          )}
        </li>
      ))}
    </ol>
  );
}

const VIEWS: [string, string][] = [
  ["/calendar", "Week"],
  ["/calendar?view=month", "Month"],
  ["/calendar?view=agenda", "Agenda"],
];

export function CalendarPage() {
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const creatorId = useCreatorId();
  const [params] = useSearchParams();
  const view = params.get("view") ?? "week";
  const today = addDays(new Date(), 0);
  const thisWeek = mondayOf(today);
  const nextWeek = addDays(thisWeek, 7);
  const day = /^\d{4}-\d{2}-\d{2}$/.test(params.get("date") ?? "") ? new Date(`${params.get("date")}T00:00:00Z`) : today;
  const monthEnd = new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth() + 1, 0));
  const [from, to] =
    view === "month"
      ? [mondayOf(new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth(), 1))), addDays(mondayOf(monthEnd), 6)]
      : view === "agenda"
        ? [today, addDays(today, 29)]
        : view === "day"
          ? [day, day]
          : [thisWeek, addDays(nextWeek, 6)];
  const q = useQuery({
    queryKey: ["calendar", iso(from), iso(to)],
    queryFn: () => endpoints.calendar(iso(from), iso(to)),
    refetchInterval: 15000,
  });
  // Plans are made for the creator you are working as; with all creators shown, for the first one.
  const brandId = creatorId || me.data?.brands[0]?.id;
  const names: Names = Object.fromEntries((me.data?.brands ?? []).map((b) => [b.id, b.name]));
  const items = (q.data?.items ?? [])
    .filter((e) => (!creatorId || e.brand_id === creatorId) && e.slot_date >= iso(from) && e.slot_date <= iso(to))
    .sort((x, y) => x.slot_date.localeCompare(y.slot_date));
  const inWeek = (start: Date) => items.filter((e) => e.slot_date >= iso(start) && e.slot_date <= iso(addDays(start, 6)));
  return (
    <section aria-labelledby="calendar-h" className="space-y-8">
      <header className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <p className="eyebrow">Workspace</p>
          <h1 id="calendar-h" className="page-title">
            Calendar & Schedule
          </h1>
          <p className="mt-1 max-w-2xl text-[15px] text-muted">
            {creatorId ? `Showing ${names[creatorId] ?? "one creator"}.` : "Showing all creators."} Next week is planned automatically from the
            best new topics a few days before it starts. Remove what doesn't fit, or make a video now.
          </p>
        </div>
        <ViewTabs views={VIEWS} current={VIEWS.some(([to]) => to.endsWith(`=${view}`)) ? `/calendar?view=${view}` : "/calendar"} />
      </header>
      {q.isError && (
        <p role="alert" className="text-danger">
          Could not load the calendar: {q.error.message}
        </p>
      )}
      {q.isPending && <p className="hint">Loading the calendar…</p>}
      {/* Only once loaded: an empty-looking week must never offer "Plan" while data is still on its way. */}
      {q.data && view === "month" && (
        <section aria-labelledby="cal-month" className="space-y-3">
          <h2 id="cal-month" className="text-lg font-semibold">
            {new Intl.DateTimeFormat("en-GB", { month: "long", year: "numeric", timeZone: "UTC" }).format(today)}
          </h2>
          <Month start={from} end={to} month={today.getUTCMonth()} entries={items} names={names} />
        </section>
      )}
      {q.data && view === "agenda" && <Agenda entries={items} names={names} />}
      {q.data && view === "day" && (
        <section aria-labelledby="cal-day" className="space-y-3">
          <h2 id="cal-day" className="text-lg font-semibold">
            {dayLabel(day).replace(",", "")}
          </h2>
          {items.length === 0 && <p className="hint">Nothing is planned on this day.</p>}
          <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-3">
            {items.map((e) => (
              <Entry key={e.id} e={e} />
            ))}
          </div>
        </section>
      )}
      {q.data && !["month", "agenda", "day"].includes(view) && (
        <>
          <Week title="This week" start={thisWeek} entries={inWeek(thisWeek)} brandId={brandId} />
          <Week title="Next week" start={nextWeek} entries={inWeek(nextWeek)} brandId={brandId} />
        </>
      )}
    </section>
  );
}
