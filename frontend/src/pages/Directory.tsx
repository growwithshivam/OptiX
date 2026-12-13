import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleCheck, Clock, Contact, Mail, Phone, Trash2, Upload, Users, X } from "lucide-react";
import { useDeferredValue, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { endpoints, inr, ist } from "../api/client";
import { directory, isCreatorOps, type DirectoryCreator, type DirectoryStatus, type Filters } from "../api/directory";
import { Failure } from "../components/Form";
import { QueryState } from "../components/QueryState";
import { Confirm } from "../components/ui/confirm";
import { OneTimeLink } from "./Team";
import { Kpi } from "../components/ui/kpi";
import { Sheet, SheetClose, SheetContent } from "../components/ui/sheet";

const PAGE = 50;
const STATUS: Record<DirectoryStatus, [string, string]> = {
  pending_review: ["Waiting for review", "bg-wait-bg text-wait"],
  active: ["Ready for campaigns", "bg-ok-bg text-ok"],
  paused: ["Paused", "bg-raise text-muted"],
  blocked: ["Blocked", "bg-danger-bg text-danger"],
};
const TIER = { nano: "Nano, 1K to 10K", micro: "Micro, 10K to 100K", mid: "Mid, 100K to 500K", macro: "Macro, 500K and up" };
const PLATFORMS: Record<string, [string, (h: string) => string]> = {
  instagram: ["Instagram", (h) => `https://www.instagram.com/${h}/`],
  youtube: ["YouTube", (h) => (/^UC.{22}$/.test(h) ? `https://www.youtube.com/channel/${h}` : `https://www.youtube.com/@${h}`)],
  facebook: ["Facebook", (h) => `https://www.facebook.com/${h}`],
};
const language = new Intl.DisplayNames(["en"], { type: "language" });
const word = (s: string) => s[0].toUpperCase() + s.slice(1);
const count = new Intl.NumberFormat("en-IN", { notation: "compact", maximumFractionDigits: 1 });
const people = (n: number | null) => (n == null ? "Not known" : count.format(n));
const price = (c: DirectoryCreator) =>
  c.rate_min_minor == null ? "Not known" : c.rate_min_minor === c.rate_max_minor ? inr(c.rate_min_minor) : `${inr(c.rate_min_minor)} to ${inr(c.rate_max_minor!)}`;

const Badge = ({ status }: { status: DirectoryStatus }) => <span className={`inline-block rounded-xl px-2.5 py-0.5 text-xs font-semibold sm:whitespace-nowrap ${STATUS[status][1]}`}>{STATUS[status][0]}</span>;
const Demo = () => <span className="rounded-full border border-wait px-2 py-0.5 text-xs font-semibold text-wait">DEMO</span>;

function ContactDetails({ c }: { c: DirectoryCreator }) {
  const see = useMutation({ mutationFn: () => directory.contact(c.id) });
  if (!c.has_phone && !c.has_email) return <p className="hint">No phone or email on file.</p>;
  if (!see.data)
    return (
      <div className="space-y-2">
        <button type="button" className="btn-secondary" disabled={see.isPending} onClick={() => see.mutate()}>
          <Contact aria-hidden="true" className="size-4" /> Show contact details
        </button>
        <p className="hint">Each time someone opens these, it is recorded.</p>
        <Failure error={see.error} />
      </div>
    );
  return (
    <ul className="space-y-2 text-sm">
      {see.data.phone && (
        <li>
          <a className="inline-flex min-h-9 items-center gap-2 font-medium underline" href={`tel:${see.data.phone}`}>
            <Phone aria-hidden="true" className="size-4" /> {see.data.phone}
          </a>
        </li>
      )}
      {see.data.email && (
        <li>
          <a className="inline-flex min-h-9 items-center gap-2 font-medium break-all underline" href={`mailto:${see.data.email}`}>
            <Mail aria-hidden="true" className="size-4" /> {see.data.email}
          </a>
        </li>
      )}
    </ul>
  );
}

/** Their own login shows a creator their own offers and nothing else of this workspace. */
function Login({ c }: { c: DirectoryCreator }) {
  const qc = useQueryClient();
  const make = useMutation({ mutationFn: () => directory.makeLogin(c.id) });
  const remove = useMutation({ meta: { success: "Login removed" }, mutationFn: () => directory.removeLogin(c.id), onSuccess: () => qc.invalidateQueries({ queryKey: ["directory"] }) });
  return (
    <section aria-labelledby="login-h" className="space-y-2 border-t border-line pt-4">
      <h3 id="login-h" className="font-semibold">
        Own login
      </h3>
      {c.has_login ? (
        <>
          <p className="hint">They sign in themselves and see only their own offers, drafts and money.</p>
          <Confirm title={`Take the login of ${c.display_name} away?`} body="They no longer see their offers. Their work and the money lines stay." action="Take it away" onConfirm={() => remove.mutate()}>
            <button type="button" className="btn-secondary" disabled={remove.isPending}>
              Take the login away
            </button>
          </Confirm>
        </>
      ) : !c.demo || c.status !== "active" ? (
        <p className="hint">For now only DEMO creators who are ready for campaigns can get a login.</p>
      ) : make.data ? (
        <OneTimeLink token={make.data.token} />
      ) : (
        <>
          <p className="hint">They answer offers, send drafts and see their money themselves. They see nothing else here.</p>
          <button type="button" className="btn-secondary" disabled={make.isPending} onClick={() => make.mutate()}>
            Make a login link
          </button>
        </>
      )}
      <Failure error={make.error ?? remove.error} />
    </section>
  );
}

function Detail({ c, can, close }: { c: DirectoryCreator; can: boolean; close: () => void }) {
  const qc = useQueryClient();
  const [basis, setBasis] = useState(c.consent_basis ?? "");
  const fresh = () => qc.invalidateQueries({ queryKey: ["directory"] });
  const review = useMutation({
    meta: { success: "Creator updated" },
    mutationFn: (status?: DirectoryStatus) => directory.review(c.id, { status, consent_basis: basis.trim() }),
    onSuccess: fresh,
  });
  const remove = useMutation({
    meta: { success: "Creator deleted" },
    mutationFn: () => directory.remove(c.id),
    onSuccess: () => {
      close();
      return fresh();
    },
  });
  const facts: [string, string][] = [
    ["Place", [c.city, c.state].filter(Boolean).join(", ") || "Not known"],
    ["Languages", c.languages.map((l) => language.of(l)).join(", ") || "Not known"],
    ["Categories", c.niches.map(word).join(", ") || "Not known"],
    ["Size", c.tier ? TIER[c.tier] : "Below 1K or not known"],
    ["Price per post", price(c)],
  ];
  return (
    <>
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0 space-y-1.5">
          <h2 className="text-xl font-bold break-words">{c.display_name}</h2>
          <p className="flex flex-wrap gap-2">
            <Badge status={c.status} /> {c.demo && <Demo />}
          </p>
        </div>
        <SheetClose className="btn-secondary btn-icon" aria-label="Close creator">
          <X aria-hidden="true" className="size-4" />
        </SheetClose>
      </div>
      <ul aria-label="Accounts" className="divide-y divide-line rounded-md border border-line">
        {c.accounts.map((a) => (
          <li key={a.platform + a.handle} className="flex items-center justify-between gap-3 p-3 text-sm">
            <span className="min-w-0">
              <span className="block text-muted">{PLATFORMS[a.platform][0]}</span>
              {c.demo ? (
                <span className="font-medium">@{a.handle}</span>
              ) : (
                <a className="font-medium break-all underline" href={PLATFORMS[a.platform][1](a.handle)} target="_blank" rel="noreferrer noopener">
                  @{a.handle}
                </a>
              )}
            </span>
            <span className="text-right tabular-nums">{people(a.followers)}</span>
          </li>
        ))}
      </ul>
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-6 gap-y-2 text-sm">
        {facts.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-muted">{k}</dt>
            <dd>{v}</dd>
          </div>
        ))}
      </dl>
      {can ? (
        <>
          <section aria-labelledby="contact-h" className="space-y-2 border-t border-line pt-4">
            <h3 id="contact-h" className="font-semibold">
              Contact
            </h3>
            <ContactDetails c={c} />
          </section>
          <Login c={c} />
          <form
            className="space-y-3 border-t border-line pt-4"
            onSubmit={(e) => {
              e.preventDefault();
              review.mutate(undefined);
            }}
          >
            <h3 className="font-semibold">Review</h3>
            <div>
              <label htmlFor="consent" className="label">
                How did they agree to be contacted?
              </label>
              <input id="consent" className="field" maxLength={300} value={basis} placeholder="For example: signed our form on 3 Dec" onChange={(e) => setBasis(e.target.value)} />
              <p className="hint mt-1">{c.consent_at ? `Recorded ${ist(c.consent_at)}. Empty it to withdraw.` : "Needed before this creator can be used in a campaign."}</p>
            </div>
            <div className="flex flex-wrap gap-2">
              {c.status !== "active" && (
                <button type="button" className="btn-primary" disabled={!basis.trim() || review.isPending} onClick={() => review.mutate("active")}>
                  Approve for campaigns
                </button>
              )}
              {basis.trim() !== (c.consent_basis ?? "") && (
                <button type="submit" className="btn-secondary" disabled={review.isPending}>
                  Save consent
                </button>
              )}
              {c.status === "active" && (
                <button type="button" className="btn-secondary" disabled={review.isPending} onClick={() => review.mutate("paused")}>
                  Pause
                </button>
              )}
              {c.status !== "blocked" && (
                <button type="button" className="btn-danger" disabled={review.isPending} onClick={() => review.mutate("blocked")}>
                  Block
                </button>
              )}
            </div>
            <Failure error={review.error ?? remove.error} />
          </form>
          <div className="border-t border-line pt-4">
            <Confirm
              title={`Delete ${c.display_name}?`}
              body="Their profile, accounts and contact details are removed for good. Importing a file that lists them adds them again."
              action="Delete creator"
              onConfirm={() => remove.mutate()}
            >
              <button type="button" className="btn-danger" disabled={remove.isPending}>
                <Trash2 aria-hidden="true" className="size-4" /> Delete creator
              </button>
            </Confirm>
          </div>
        </>
      ) : (
        <p className="hint border-t border-line pt-4">Contact details and reviews need the Creator Ops duty. A workspace owner gives it on the Team page.</p>
      )}
    </>
  );
}

export function DirectoryPage() {
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const can = isCreatorOps(me.data);
  const [f, setF] = useState<Filters>({});
  const [offset, setOffset] = useState(0);
  // Closing keeps the creator, so the panel still has its content while it slides away.
  const [openId, setOpenId] = useState<string>();
  const [open, setOpen] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  const wanted = useDeferredValue(f);
  const qc = useQueryClient();
  const list = useQuery({ queryKey: ["directory", wanted, offset], queryFn: () => directory.list(wanted, offset), placeholderData: keepPreviousData });
  const clear = useMutation({ meta: { success: "Demo creators removed", toastError: true }, mutationFn: directory.removeDemo, onSuccess: () => qc.invalidateQueries({ queryKey: ["directory"] }) });
  const d = list.data;
  const shown = d?.items.find((c) => c.id === openId);
  const set = (k: keyof Filters, v: string) => {
    setF((x) => ({ ...x, [k]: v }));
    setOffset(0);
  };
  const pick = (k: keyof Filters, label: string, any: string, options: [string, string][]) => (
    <label className="text-sm">
      {label}
      <select className="field" value={f[k] ?? ""} onChange={(e) => set(k, e.target.value)}>
        <option value="">{any}</option>
        {options.map(([v, t]) => (
          <option key={v} value={v}>
            {t}
          </option>
        ))}
      </select>
    </label>
  );
  const filtered = Object.values(f).some(Boolean);
  return (
    <section aria-labelledby="dir-h" className="space-y-6">
      <header className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <p className="eyebrow">Campaigns</p>
          <h1 id="dir-h" className="page-title">
            Creator directory
          </h1>
          <p className="mt-1 max-w-3xl text-[15px] text-muted">Nano and micro creators you can work with on campaigns. Your own channels are under Creators.</p>
        </div>
        {can && (
          <Link to="/directory/import" className="btn-primary">
            <Upload aria-hidden="true" className="size-4" /> Import creators
          </Link>
        )}
      </header>
      <QueryState q={list} what="the directory" lines={6} />
      {d && d.all === 0 && (
        <div className="panel space-y-3 p-6">
          <h2 className="text-lg font-semibold">No creators yet</h2>
          <p className="hint">{can ? "Import a CSV or JSON list, or try it with the demo file on the import page." : "A workspace owner, or someone with the Creator Ops duty, can import a list."}</p>
        </div>
      )}
      {d && d.all > 0 && (
        <>
          <ul aria-label="Directory numbers" className="grid gap-4 sm:grid-cols-3">
            <Kpi icon={Users} hue="lime" label="Creators" value={d.all} note={d.demo ? `${d.demo} are demo` : undefined} />
            <Kpi icon={Clock} hue="amber" label="Waiting for review" value={d.waiting} />
            <Kpi icon={CircleCheck} hue="teal" label="Match these filters" value={d.total} />
          </ul>
          <div role="search" aria-label="Filter creators" className="panel grid grid-cols-2 gap-3 p-4 md:grid-cols-4">
            <label className="col-span-2 text-sm">
              Name or account
              <input type="search" className="field" value={f.q ?? ""} onChange={(e) => set("q", e.target.value)} />
            </label>
            {pick("status", "Status", "Any status", Object.entries(STATUS).map(([k, [t]]) => [k, t]))}
            {pick("tier", "Size", "Any size", Object.entries(TIER))}
            {pick("platform", "Platform", "Any platform", Object.entries(PLATFORMS).map(([k, [t]]) => [k, t]))}
            {pick("city", "City", "Any city", d.cities.map((c) => [c, c]))}
            {pick("language", "Language", "Any language", d.languages.map((l) => [l, language.of(l) ?? l]))}
            {pick("niche", "Category", "Any category", d.niches.map((n) => [n, word(n)]))}
          </div>
          {d.total === 0 && (
            <p className="hint">
              Nobody matches.{" "}
              <button type="button" className="font-semibold underline" onClick={() => setF({})}>
                Clear the filters
              </button>
            </p>
          )}
          {d.total > 0 && (
            <div className="panel overflow-x-auto">
              <table className="w-full text-left text-sm">
                <caption className="sr-only">Creators, largest first</caption>
                <thead className="border-b border-line text-muted">
                  <tr>
                    {["Creator", "Followers", "Place", "Categories", "Price per post", "Status"].map((h, i) => (
                      <th key={h} scope="col" className={`px-4 py-3 font-medium ${[2, 3, 4].includes(i) ? "hidden lg:table-cell" : ""}`}>
                        {h}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody className="divide-y divide-line">
                  {d.items.map((c) => (
                    <tr key={c.id} className="hover:bg-raise/50">
                      <th scope="row" className="px-4 py-2 font-normal">
                        <button type="button" className="min-h-9 text-left" aria-label={`Open ${c.display_name}`} onClick={(e) => {
                            opener.current = e.currentTarget;
                            setOpenId(c.id);
                            setOpen(true);
                          }}>
                          <span className="flex flex-wrap items-center gap-2 font-semibold">
                            <span className="underline-offset-2 hover:underline">{c.display_name}</span> {c.demo && <Demo />}
                          </span>
                          <span className="block text-muted">{c.accounts[0] ? `@${c.accounts[0].handle}` : "No account on file"}</span>
                        </button>
                      </th>
                      <td className="px-4 py-2 tabular-nums">{people(c.followers)}</td>
                      <td className="hidden px-4 py-2 lg:table-cell">{c.city ?? "Not known"}</td>
                      <td className="hidden px-4 py-2 lg:table-cell">{c.niches.map(word).join(", ") || "Not known"}</td>
                      <td className="hidden px-4 py-2 tabular-nums lg:table-cell">{price(c)}</td>
                      <td className="px-4 py-2">
                        <Badge status={c.status} />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <div className="flex flex-wrap items-center justify-between gap-3">
            <p role="status" className="hint">
              {d.total > 0 && `${offset + 1} to ${offset + d.items.length} of ${d.total}`}
            </p>
            <div className="flex flex-wrap gap-2">
              {can && d.demo > 0 && !filtered && (
                <Confirm title={`Remove ${d.demo} demo creators?`} body="Real creators are not touched." action="Remove demo creators" onConfirm={() => clear.mutate()}>
                  <button type="button" className="btn-secondary" disabled={clear.isPending}>
                    Remove demo creators
                  </button>
                </Confirm>
              )}
              <button type="button" className="btn-secondary" disabled={!offset} onClick={() => setOffset(Math.max(0, offset - PAGE))}>
                Previous
              </button>
              <button type="button" className="btn-secondary" disabled={offset + PAGE >= d.total} onClick={() => setOffset(offset + PAGE)}>
                Next
              </button>
            </div>
          </div>
        </>
      )}
      <Sheet open={open && !!shown} onOpenChange={setOpen}>
        {shown && (
          <SheetContent side="right" onCloseAutoFocus={() => opener.current?.focus()} title={shown.display_name} className="inset-y-0 right-0 w-[min(100vw,28rem)] gap-5 overflow-y-auto border-l border-line bg-surface p-5">
            <Detail key={shown.id + shown.updated_at} c={shown} can={can} close={() => setOpen(false)} />
          </SheetContent>
        )}
      </Sheet>
    </section>
  );
}
