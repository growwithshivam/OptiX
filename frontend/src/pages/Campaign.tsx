import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent, type ReactNode } from "react";
import { Link, useParams } from "react-router-dom";
import { CAMPAIGN_STATUS, campaigns, PLATFORM, type Campaign, type CampaignCreator, type CampaignRequest, type CampaignStatus, type CampaignStep } from "../api/campaigns";
import { endpoints, inr, ist } from "../api/client";
import { Failure } from "../components/Form";
import { QueryState } from "../components/QueryState";
import { useModules } from "../modules";
import { CopyButton } from "../components/SkillRunView";
import { Confirm } from "../components/ui/confirm";
import { saveCsv, toCsv } from "../lib/csv";
import { INDUSTRIES } from "../lib/industries";
import { languageName, safeHref } from "../lib/utils";
import { paise, words } from "../schemas/campaign";
import { DemoBadge, StatusPill } from "./Campaigns";

const PHASES: [string, CampaignStatus[]][] = [
  ["Contract", ["draft_intent", "contract_pending"]],
  ["Plan", ["planning", "plan_pending"]],
  ["Shortlist", ["matching"]],
  ["Brief", ["briefing", "brief_pending"]],
  ["Creators", ["outreach", "in_production", "review_pending"]],
  ["Posts", ["live", "measuring"]],
  ["Close", ["settling", "closed"]],
];
const PERSON: Record<CampaignCreator["status"], string> = {
  shortlisted: "On the shortlist",
  removed: "Taken off the list",
  offered: "Offer open",
  declined: "Said no",
  expired: "Did not answer in time",
  drafting: "Working on a draft",
  submitted: "Draft waits for approval",
  changes_requested: "Draft needs changes",
  approved: "Draft approved, ready to post",
  published: "Post is out, not checked yet",
  verified: "Post verified",
  disputed: "In dispute, its money is frozen",
  failed_verification: "Post did not pass the check",
  dropped: "Dropped out",
  paid: "Settled with practice money",
};
const ENDED: CampaignCreator["status"][] = ["removed", "declined", "expired", "dropped"];
const EVENT: Record<string, string> = { contract_signed: "Contract signed", funded: "Practice money held", accepted: "Said yes" };
const count = new Intl.NumberFormat("en-IN", { notation: "compact", maximumFractionDigits: 1 });

/** Run one change, then show the campaign as the server now has it. */
function useChange<V = void>(id: string, run: (v: V) => Promise<unknown>, success?: string) {
  const qc = useQueryClient();
  return useMutation({
    meta: success ? { success } : undefined,
    mutationFn: run,
    onSettled: () => {
      for (const key of [["campaign", id], ["campaigns"], ["finance"], ["approval-requests"]]) void qc.invalidateQueries({ queryKey: key });
    },
  });
}

function Field({ id, label, hint, value, set, rows, number }: { id: string; label: string; hint?: string; value: string; set: (v: string) => void; rows?: number; number?: [number, number] }) {
  const common = { id, className: "field", value, "aria-describedby": hint ? `${id}-hint` : undefined };
  return (
    <div>
      <label htmlFor={id} className="label">
        {label}
      </label>
      {rows ? (
        <textarea {...common} rows={rows} onChange={(e) => set(e.target.value)} />
      ) : (
        <input {...common} type={number ? "number" : "text"} min={number?.[0]} max={number?.[1]} autoComplete="off" onChange={(e) => set(e.target.value)} />
      )}
      {hint && (
        <p id={`${id}-hint`} className="hint mt-1">
          {hint}
        </p>
      )}
    </div>
  );
}

const Facts = ({ items }: { items: [string, ReactNode][] }) => (
  <dl className="grid grid-cols-2 gap-x-6 gap-y-3 text-sm sm:grid-cols-3">
    {items.map(([k, v]) => (
      <div key={k} className="min-w-0">
        <dt className="text-muted">{k}</dt>
        <dd className="font-semibold break-words tabular-nums">{v}</dd>
      </div>
    ))}
  </dl>
);

const submit = (run: () => void) => (e: FormEvent) => {
  e.preventDefault();
  run();
};

// ---------------- the documents ----------------

function ContractFacts({ c }: { c: Campaign }) {
  const k = c.documents.contract?.body;
  if (!k) return null;
  const pay = Math.floor((k.unit_price_minor * k.creator_share_percent) / 100);
  return (
    <Facts
      items={[
        ["You pay for", `${k.posts} verified ${k.posts === 1 ? "post" : "posts"}`],
        ["Price of one post", inr(k.unit_price_minor)],
        ["At most in total", inr(k.posts * k.unit_price_minor)],
        ["A creator gets", `${inr(pay)} a post`],
        ["A post has to stay up", k.window_days === 0 ? "Checked straight away" : `${k.window_days} days`],
      ]}
    />
  );
}

function PlanFacts({ c }: { c: Campaign }) {
  const p = c.documents.plan?.body;
  if (!p) return null;
  const tiers = Object.entries(p.tiers).filter(([, n]) => n > 0);
  return (
    <div className="space-y-3">
      <Facts
        items={[
          ["Best fitting creators", tiers.map(([t, n]) => `${n} ${t}`).join(", ")],
          ["Their followers together", count.format(p.followers)],
          ["Creators ready now", p.ready],
          ["Practice money to hold", inr(p.hold_minor)],
          ["To creators / platform fee", `${inr(p.creator_pay_minor)} / ${inr(p.platform_fee_minor)} a post`],
          ["Time to answer / to send a draft", `${p.offer_hours} hours / ${p.draft_days} days`],
        ]}
      />
      <p className="hint">There is no forecast of views: no earlier campaign exists to base one on.</p>
    </div>
  );
}

function BriefText({ c }: { c: Campaign }) {
  const b = c.documents.brief?.body;
  if (!b) return null;
  return (
    <div className="space-y-3">
      <p className="rounded-md bg-well p-4 text-sm break-words whitespace-pre-wrap">{b.text}</p>
      <Facts
        items={[
          ["Paid label", b.disclosure],
          ["Must say", b.must_say.join(", ") || "Nothing fixed"],
          ["Must not say", b.must_avoid.join(", ") || "Nothing fixed"],
        ]}
      />
    </div>
  );
}

function ContractForm({ c, done }: { c: Campaign; done: () => void }) {
  const k = c.documents.contract?.body;
  const [posts, setPosts] = useState(String(k?.posts ?? 3));
  // A contract that exists keeps its own price; the rate card only fills in a new one.
  const rate = useQuery({ queryKey: ["rate-card"], queryFn: campaigns.rates, enabled: !k }).data?.unit_price_minor;
  const [typed, setPrice] = useState(k ? String(k.unit_price_minor / 100) : null);
  const price = typed ?? (rate ? String(rate / 100) : "");
  const [share, setShare] = useState(String(k?.creator_share_percent ?? 70));
  const [days, setDays] = useState(String(k?.window_days ?? 7));
  const send = useChange(c.id, () => campaigns.contract(c.id, { posts: Number(posts), unit_price_minor: paise(price) || 0, creator_share_percent: Number(share), window_days: Number(days) }), "Contract sent for signing");
  const total = Number(posts) * paise(price);
  return (
    <form className="space-y-4" onSubmit={submit(() => send.mutate(undefined, { onSuccess: done }))}>
      <div className="grid gap-4 sm:grid-cols-2">
        <Field id="posts" label="Posts" number={[1, 50]} value={posts} set={setPosts} hint="One post for each creator." />
        <Field id="price" label="Price of one verified post (₹)" value={price} set={setPrice} hint={`${typed === null && rate ? "From your rate card; you can change it. " : ""}Budget ${inr(c.intent.budget_minor)}${total > 0 ? `, this comes to ${inr(total)}` : ""}.`} />
        <Field id="share" label="Creator's share (%)" number={[1, 100]} value={share} set={setShare} />
        <Field id="days" label="Days a post has to stay up" number={[0, 30]} value={days} set={setDays} hint="0 lets you check straight away, for a quick trial." />
      </div>
      <Failure error={send.error} />
      <button className="btn-primary" disabled={send.isPending}>
        Send for signing
      </button>
    </form>
  );
}

function PlanForm({ c, done }: { c: Campaign; done: () => void }) {
  const p = c.documents.plan?.body;
  const [hours, setHours] = useState(String(p?.offer_hours ?? 48));
  const [days, setDays] = useState(String(p?.draft_days ?? 5));
  const send = useChange(c.id, () => campaigns.plan(c.id, { offer_hours: Number(hours), draft_days: Number(days) }), "Plan sent for approval");
  return (
    <form className="space-y-4" onSubmit={submit(() => send.mutate(undefined, { onSuccess: done }))}>
      <p className="text-sm">The plan is worked out from the signed contract and the DEMO creators who are ready now.</p>
      <div className="grid gap-4 sm:grid-cols-2">
        <Field id="hours" label="Hours to answer an offer" number={[1, 168]} value={hours} set={setHours} />
        <Field id="draft-days" label="Days to send a draft" number={[1, 60]} value={days} set={setDays} />
      </div>
      <Failure error={send.error} />
      <button className="btn-primary" disabled={send.isPending}>
        Work out the plan
      </button>
    </form>
  );
}

type AgentText = { mock?: boolean; deliverables?: { text: string }[] };

function BriefForm({ c, done }: { c: Campaign; done: () => void }) {
  const b = c.documents.brief?.body;
  const [text, setText] = useState(b?.text ?? "");
  const [label, setLabel] = useState(b?.disclosure ?? "#ad");
  const [say, setSay] = useState(b?.must_say.join(", ") ?? "");
  const [avoid, setAvoid] = useState(b?.must_avoid.join(", ") ?? "cures, guaranteed, clinically proven");
  const on = useModules();
  const ask = useChange(c.id, () => campaigns.draftBrief(c.id));
  const send = useChange(c.id, () => campaigns.brief(c.id, { text, disclosure: label, must_say: words(say), must_avoid: words(avoid) }), "Brief sent for approval");
  const run = c.brief_run;
  const busy = ask.isPending || run?.status === "queued" || run?.status === "running";
  const draft = run?.status === "succeeded" ? (run.output as AgentText) : undefined;
  return (
    <form className="space-y-4" onSubmit={submit(() => send.mutate(undefined, { onSuccess: done }))}>
      <div className="space-y-3 rounded-md border border-line p-4">
        <p className="text-sm">The brief agent can write a first draft. You change it and send it; the agent cannot approve anything.{!on("agents") && " It is off now, because the module AI Agents is off."}</p>
        <div className="flex flex-wrap gap-2">
          <button type="button" className="btn-secondary" disabled={busy || !on("agents")} onClick={() => ask.mutate()}>
            {busy ? "The agent is writing…" : run ? "Ask for another draft" : "Ask the agent for a draft"}
          </button>
          {draft?.deliverables?.[0] && (
            <button type="button" className="btn-secondary" onClick={() => setText(draft.deliverables![0].text)}>
              Use the agent's draft
            </button>
          )}
        </div>
        {draft?.mock && <p className="hint">This draft is placeholder text: no AI provider is connected.</p>}
        {run?.status === "failed" && <Failure error="failed" />}
        <Failure error={ask.error} />
      </div>
      <Field id="brief" label="Master brief" rows={10} value={text} set={setText} hint="Every creator works from this text." />
      <div className="grid gap-4 sm:grid-cols-3">
        <Field id="label" label="Paid label" value={label} set={setLabel} hint="Has to be in the first 125 characters." />
        <Field id="say" label="Must say" value={say} set={setSay} hint="Separate with commas." />
        <Field id="avoid" label="Must not say" value={avoid} set={setAvoid} hint="Separate with commas." />
      </div>
      <Failure error={send.error} />
      <button className="btn-primary" disabled={send.isPending || !text.trim()}>
        Send for approval
      </button>
    </form>
  );
}

// ---------------- a decision only a person makes ----------------

function Decide({ c, r, can, yes, no, what }: { c: Campaign; r: CampaignRequest; can: boolean; yes: string; no: string; what: string }) {
  const [why, setWhy] = useState("");
  const decide = useChange(c.id, (d: "approved" | "rejected") => endpoints.resolveRequest(r.id, d, r.action_digest, why.trim() || undefined), "Decision saved");
  if (r.expired) return <p className="text-sm">Nobody decided in time. Send {what} again.</p>;
  if (!can) return <p className="text-sm">Waits for the owner, or a teammate with the Brand or Brand Growth duty. Open until {ist(r.expires_at)} IST.</p>;
  const id = `why-${r.id}`;
  return (
    <div className="space-y-3">
      <Field id={id} label={`What has to change (only for “${no}”)`} value={why} set={setWhy} hint={r.action === "campaign.draft" ? "The creator can read this." : undefined} />
      <div className="flex flex-wrap gap-2">
        <button type="button" className="btn-primary" disabled={decide.isPending} onClick={() => decide.mutate("approved")}>
          {yes}
        </button>
        <button type="button" className="btn-secondary" disabled={decide.isPending || !why.trim()} onClick={() => decide.mutate("rejected")}>
          {no}
        </button>
      </div>
      <p className="hint">
        Your decision covers exactly this version. Open until {ist(r.expires_at)} IST.
      </p>
      <Failure error={decide.error} />
    </div>
  );
}

const GATE = {
  contract_pending: { kind: "contract", title: "Sign the contract", what: "the contract", yes: "Sign the contract", show: ContractFacts, form: ContractForm },
  plan_pending: { kind: "plan", title: "Approve the plan", what: "the plan", yes: "Approve and hold the practice money", show: PlanFacts, form: PlanForm },
  brief_pending: { kind: "brief", title: "Approve the brief", what: "the brief", yes: "Approve the brief", show: BriefText, form: BriefForm },
} as const;

/** What has to happen now, and the form or button for it. */
function NextStep({ c }: { c: Campaign }) {
  const [editing, setEditing] = useState(false);
  const shortlist = useChange(c.id, () => campaigns.shortlist(c.id));
  const offer = useChange(c.id, () => campaigns.offer(c.id), "Offers opened");
  const close = useChange(c.id, () => campaigns.move(c.id, { action: "close", reason: "Every post was checked" }), "Campaign closed");
  const gate = c.status in GATE ? GATE[c.status as keyof typeof GATE] : null;
  const turnedDown = c.events.find((e) => !e.creator_id);
  const back = turnedDown?.from?.endsWith("_pending") && ["draft_intent", "planning", "briefing"].includes(turnedDown.to) ? turnedDown.reason : null;
  const closeForm = () => setEditing(false);
  let title: string;
  let body: ReactNode;
  if (gate) {
    const r = c.requests.find((x) => x.action === `campaign.${gate.kind}`);
    const Form = gate.form;
    title = gate.title;
    body = (
      <>
        {!editing && <gate.show c={c} />}
        {r && !editing && <Decide key={r.id} c={c} r={r} can={c.can.decide} yes={gate.yes} no="Send it back" what={gate.what} />}
        {editing && <Form c={c} done={closeForm} />}
        {c.can.work && (
          <button type="button" className="btn-secondary" onClick={() => setEditing(!editing)}>
            {editing ? "Keep the version as it is" : `Change ${gate.what}`}
          </button>
        )}
      </>
    );
  } else if (c.status === "closed" || c.status === "cancelled") {
    return null;
  } else if (!c.can.work) {
    title = CAMPAIGN_STATUS[c.status][0];
    body = <p className="text-sm">An editor or the owner does the next step.</p>;
  } else if (c.status === "draft_intent") {
    title = "Write the contract";
    body = <ContractForm c={c} done={closeForm} />;
  } else if (c.status === "planning") {
    title = "Make the plan";
    body = <PlanForm c={c} done={closeForm} />;
  } else if (c.status === "matching") {
    title = "Build the shortlist";
    body = (
      <>
        <p className="text-sm">Ready DEMO creators are ranked by language, niche, place and price. You can take anyone off the list before they get an offer.</p>
        <button type="button" className="btn-primary" disabled={shortlist.isPending} onClick={() => shortlist.mutate()}>
          Build the shortlist
        </button>
      </>
    );
  } else if (c.status === "briefing") {
    title = "Write the brief";
    body = <BriefForm c={c} done={closeForm} />;
  } else if (c.status === "outreach") {
    const open = c.creators.filter((x) => x.status === "offered").length;
    const taken = c.creators.filter((x) => x.status !== "shortlisted" && !ENDED.includes(x.status)).length;
    const free = (c.documents.contract?.body.posts ?? 0) - taken;
    title = free > 0 ? "Offer the free places" : "Wait for the answers";
    body = (
      <>
        <p className="text-sm">
          {open > 0 ? `${open} ${open === 1 ? "offer is" : "offers are"} open. Record each answer below.` : "The best people on the shortlist get the offer first."} Nothing is sent from here: copy the offer and contact the creator yourself.
        </p>
        <div className="flex flex-wrap gap-2">
          <button type="button" className="btn-primary" disabled={offer.isPending || free <= 0} onClick={() => offer.mutate()}>
            Offer the free places
          </button>
          <button type="button" className="btn-secondary" disabled={shortlist.isPending} onClick={() => shortlist.mutate()}>
            Add creators to the shortlist
          </button>
        </div>
      </>
    );
  } else if (c.status === "settling") {
    title = "Close the campaign";
    body = c.can.end ? (
      <>
        <p className="text-sm">Verified posts are settled with practice money, and the rest goes back to the brand.</p>
        <button type="button" className="btn-primary" disabled={close.isPending} onClick={() => close.mutate()}>
          Close and settle
        </button>
      </>
    ) : (
      <p className="text-sm">The owner closes the campaign, because closing settles the money.</p>
    );
  } else if (c.status !== "paused") {
    title = CAMPAIGN_STATUS[c.status][0];
    body = <p className="text-sm">The next steps are at each creator below.</p>;
  } else {
    title = "Paused";
    body = <p className="text-sm">Nothing can change until somebody resumes the campaign.</p>;
  }
  return (
    <section aria-labelledby="next-h" className="panel space-y-4 border-action/40 p-5">
      <div>
        <p className="eyebrow">Next step</p>
        <h2 id="next-h" className="text-lg font-semibold">
          {title}
        </h2>
      </div>
      {back && <p className="rounded-md bg-wait-bg p-3 text-sm text-wait">Sent back: {back}</p>}
      {body}
      <Failure error={shortlist.error ?? offer.error ?? close.error} />
    </section>
  );
}

// ---------------- creators ----------------

/** One change that needs a few words, for example why somebody is taken off the list. */
function Say({ id, label, actions, run, busy }: { id: string; label: string; actions: [string, (note: string) => CampaignStep, boolean?][]; run: (s: CampaignStep) => void; busy: boolean }) {
  const [note, setNote] = useState("");
  return (
    <div className="space-y-3">
      <Field id={id} label={label} value={note} set={setNote} />
      <div className="flex flex-wrap gap-2">
        {actions.map(([name, make, main]) => (
          <button key={name} type="button" className={main ? "btn-primary" : "btn-secondary"} disabled={busy || !note.trim()} onClick={() => run(make(note.trim()))}>
            {name}
          </button>
        ))}
      </div>
    </div>
  );
}

function DraftForm({ x, run, busy }: { x: CampaignCreator; run: (s: CampaignStep) => void; busy: boolean }) {
  const [caption, setCaption] = useState(x.draft?.caption ?? "");
  const [link, setLink] = useState(x.draft?.media_url ?? "");
  return (
    <form className="space-y-3" onSubmit={submit(() => run({ action: "draft", caption, media_url: link.trim() || null }))}>
      <Field id={`caption-${x.id}`} label="Caption the creator sent" rows={4} value={caption} set={setCaption} />
      <Field id={`media-${x.id}`} label="Link to the video (optional)" value={link} set={setLink} hint="A full https link. The approval covers the caption and this link, not a file that changes behind it." />
      <button className="btn-primary" disabled={busy || !caption.trim()}>
        Check the draft and send it for approval
      </button>
    </form>
  );
}

function PostForm({ x, platform, run, busy }: { x: CampaignCreator; platform: Campaign["intent"]["platform"]; run: (s: CampaignStep) => void; busy: boolean }) {
  const [url, setUrl] = useState("");
  return (
    <form className="space-y-3" onSubmit={submit(() => run({ action: "published", url }))}>
      <Field id={`url-${x.id}`} label="Link to the published post" value={url} set={setUrl} hint={`A post on ${PLATFORM[platform]}. The creator posts it; nothing is posted from here.`} />
      <button className="btn-primary" disabled={busy || !url.trim()}>
        Save the post
      </button>
    </form>
  );
}

function CheckForm({ x, run, busy }: { x: CampaignCreator; run: (s: CampaignStep) => void; busy: boolean }) {
  const [live, setLive] = useState(false);
  const [disclosed, setDisclosed] = useState(false);
  const [note, setNote] = useState("");
  const box = "flex min-h-9 items-center gap-2 text-sm";
  return (
    <form className="space-y-3" onSubmit={submit(() => run({ action: "check", live, disclosed, note }))}>
      <p className="text-sm">Open the post and look. It passes only when both are true, and the result is final.</p>
      <label className={box}>
        <input type="checkbox" checked={live} onChange={(e) => setLive(e.target.checked)} /> The post is live
      </label>
      <label className={box}>
        <input type="checkbox" checked={disclosed} onChange={(e) => setDisclosed(e.target.checked)} /> It is labelled as paid
      </label>
      <Field id={`saw-${x.id}`} label="What you saw" value={note} set={setNote} hint="The creator can read this when the post does not pass." />
      <button className="btn-primary" disabled={busy || !note.trim()}>
        {live && disclosed ? "Record: passed" : "Record: did not pass"}
      </button>
    </form>
  );
}

const offerText = (c: Campaign, x: CampaignCreator) => {
  const k = c.documents.contract!.body;
  return [
    `[DEMO] Hi ${x.name ?? ""},`,
    `${c.brand} would like one ${PLATFORM[c.intent.platform]} post about ${c.intent.product}.`,
    `You get ${inr(Math.floor((k.unit_price_minor * k.creator_share_percent) / 100))} once the post is live, labelled as paid work${k.window_days ? ` and up for ${k.window_days} days` : ""}.`,
    `Please answer by ${ist(x.offer_expires_at!)} IST.`,
    "This is a practice offer. No money is paid.",
  ].join("\n");
};

function Person({ c, x }: { c: Campaign; x: CampaignCreator }) {
  const step = useChange(c.id, (s: CampaignStep) => campaigns.step(x.id, s));
  const run = (s: CampaignStep) => step.mutate(s);
  const busy = step.isPending;
  const request = c.requests.find((r) => r.subject_id === x.id);
  const work = c.can.work && !["paused", "closed", "cancelled"].includes(c.status);
  const at = `note-${x.id}`;
  const name = x.name ?? "Deleted creator";
  const href = safeHref(x.post_url);
  const forms: ReactNode[] = [];
  if (work && x.status === "shortlisted") forms.push(<Say key="r" id={at} label="Why they should not be asked" busy={busy} run={run} actions={[["Take off the list", (reason) => ({ action: "remove", reason })]]} />);
  if (work && x.status === "offered")
    forms.push(
      <div key="o" className="space-y-3">
        <CopyButton label={`the offer for ${name}`} text={offerText(c, x)}>
          Copy the offer
        </CopyButton>
        <p className="hint">Open until {ist(x.offer_expires_at!)} IST. Contact details are in the creator directory.</p>
        <Say id={at} label="How they answered" busy={busy} run={run} actions={[["They said yes", (note) => ({ action: "answer", accepted: true, note }), true], ["They said no", (note) => ({ action: "answer", accepted: false, note })]]} />
      </div>,
    );
  if (work && ["drafting", "changes_requested"].includes(x.status)) forms.push(<DraftForm key={`d${x.draft?.version}`} x={x} run={run} busy={busy} />);
  if (x.status === "submitted" && request) forms.push(<Decide key={request.id} c={c} r={request} can={c.can.decide_drafts && work} yes="Approve this draft" no="Ask for changes" what="the draft" />);
  if (work && x.status === "submitted" && request?.expired) forms.push(<DraftForm key="again" x={x} run={run} busy={busy} />);
  if (work && x.status === "approved") forms.push(<PostForm key="p" x={x} platform={c.intent.platform} run={run} busy={busy} />);
  if (work && x.status === "published") forms.push(c.can.check ? <CheckForm key="c" x={x} run={run} busy={busy} /> : <p key="c" className="text-sm">Somebody with the Creator Ops duty checks the post.</p>);
  const said = c.events.find((e) => e.creator_id === x.id && e.to === "disputed");
  if (x.status === "disputed")
    forms.push(
      <div key="q" className="space-y-3">
        <p className="rounded-md bg-wait-bg p-3 text-sm break-words text-wait">{said?.reason}</p>
        {c.can.end ? (
          <Say
            id={at}
            label="Why you decide this (the creator can read it when the post does not count)"
            busy={busy}
            run={run}
            actions={[
              ["The post counts", (reason) => ({ action: "decide_dispute", counts: true, reason }), true],
              ["It does not count", (reason) => ({ action: "decide_dispute", counts: false, reason })],
            ]}
          />
        ) : (
          <p className="text-sm">The owner decides this.</p>
        )}
      </div>,
    );
  const mayDispute = x.status === "verified" && c.can.decide && !["paused", "closed", "cancelled"].includes(c.status);
  const mayDrop = work && ["drafting", "changes_requested", "submitted", "approved"].includes(x.status);
  return (
    <li aria-label={name} className="space-y-4 p-4 sm:p-5">
      <div className="flex flex-wrap items-start justify-between gap-x-6 gap-y-2">
        <div className="min-w-0">
          <p className="font-semibold break-words">{name}</p>
          <p className="hint break-words">
            {[x.handle && `@${x.handle}`, x.city ?? x.state, x.tier, x.followers != null && `${count.format(x.followers)} followers`].filter(Boolean).join(" · ")}
          </p>
        </div>
        <div className="text-sm sm:text-right">
          <p className="font-medium">{PERSON[x.status]}</p>
          <p className="text-muted">Fit {x.score} of 100</p>
        </div>
      </div>
      {x.status === "shortlisted" && <p className="text-sm text-muted">{x.reasons.join(" · ")}</p>}
      {x.draft && !["drafting", "changes_requested"].includes(x.status) && (
        <div className="space-y-2 rounded-md bg-well p-4 text-sm">
          <p className="text-muted">Draft {x.draft.version}</p>
          <p className="break-words whitespace-pre-wrap">{x.draft.caption}</p>
          {safeHref(x.draft.media_url) && (
            <a className="underline underline-offset-4" href={safeHref(x.draft.media_url)} target="_blank" rel="noreferrer">
              Open the video
            </a>
          )}
        </div>
      )}
      {x.status === "changes_requested" && x.draft && (
        <div className="rounded-md bg-wait-bg p-3 text-sm text-wait">
          {x.draft.problems.length ? (
            <ul className="space-y-1">
              {x.draft.problems.map((p) => (
                <li key={p}>{p}</li>
              ))}
            </ul>
          ) : (
            c.events.find((e) => e.creator_id === x.id)?.reason
          )}
        </div>
      )}
      {href && (
        <p className="text-sm">
          <a className="break-all underline underline-offset-4" href={href} target="_blank" rel="noreferrer">
            {href}
          </a>
          {x.checked_at ? ` · checked by hand ${ist(x.checked_at)} IST: ${x.check_note}` : " · not checked yet"}
        </p>
      )}
      {forms}
      <Failure error={step.error} />
      {mayDispute && (
        <details className="text-sm">
          <summary className="cursor-pointer text-muted">Something is wrong with this post</summary>
          <div className="mt-3">
            <Say id={`dispute-${x.id}`} label="What is wrong" busy={busy} run={run} actions={[["Open a dispute", (reason) => ({ action: "dispute", reason })]]} />
          </div>
        </details>
      )}
      {mayDrop && (
        <details className="text-sm">
          <summary className="cursor-pointer text-muted">They cannot deliver</summary>
          <div className="mt-3">
            <Say id={`drop-${x.id}`} label="What happened" busy={busy} run={run} actions={[["Free their place", (reason) => ({ action: "drop", reason })]]} />
          </div>
        </details>
      )}
    </li>
  );
}

function People({ c }: { c: Campaign }) {
  if (!c.creators.length) return null;
  const working = c.creators.filter((x) => x.status !== "shortlisted" && !ENDED.includes(x.status));
  const groups: [string, string, CampaignCreator[], boolean][] = [
    ["working", "Creators in this campaign", working, true],
    ["list", "Shortlist", c.creators.filter((x) => x.status === "shortlisted"), !working.length],
    ["ended", "No longer taking part", c.creators.filter((x) => ENDED.includes(x.status)), false],
  ];
  return groups
    .filter(([, , xs]) => xs.length)
    .map(([id, title, xs, open]) => (
      <details key={id} open={open} className="panel">
        <summary className="cursor-pointer p-4 text-lg font-semibold sm:p-5">
          {title} ({xs.length})
        </summary>
        <ul aria-label={title} className="divide-y divide-line border-t border-line">
          {xs.map((x) => (
            <Person key={x.id} c={c} x={x} />
          ))}
        </ul>
      </details>
    ));
}

// ---------------- money, report, history ----------------

function Report({ c }: { c: Campaign }) {
  const r = c.report;
  const k = c.documents.contract?.body;
  if (!r.hold_minor || !k) return null;
  const spent = r.creator_pay_minor + r.platform_fee_minor;
  const ended = c.status === "closed" || c.status === "cancelled";
  const save = () =>
    saveCsv(
      `campaign-${c.id.slice(0, 8)}.csv`,
      toCsv([
        ["DEMO campaign", "Creator", "Status", "Post", "Published", "Checked", "What was seen", "Creator pay (INR)", "Platform fee (INR)"],
        ...c.creators
          .filter((x) => x.offer_expires_at)
          .map((x) => {
            const ok = x.status === "verified" || x.status === "paid";
            const pay = Math.floor((k.unit_price_minor * k.creator_share_percent) / 100);
            return [c.name, x.name ?? "Deleted creator", PERSON[x.status], x.post_url ?? "", x.published_at ?? "", x.checked_at ?? "", x.check_note ?? "", ok ? pay / 100 : 0, ok ? (k.unit_price_minor - pay) / 100 : 0];
          }),
      ]),
    );
  return (
    <section aria-labelledby="report-h" className="panel space-y-4 p-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 id="report-h" className="text-lg font-semibold">
            {ended ? "Report" : "So far"}
          </h2>
          <p className="hint">Posts are checked by hand. Money is practice money.</p>
        </div>
        <button type="button" className="btn-secondary" onClick={save}>
          Download as CSV
        </button>
      </div>
      <Facts
        items={[
          ["Posts verified", `${r.verified} of ${k.posts}`],
          ["Posts that did not pass", r.failed],
          ["Offers accepted", r.offered ? `${r.accepted} of ${r.offered}` : "None sent yet"],
          ["Held", inr(r.hold_minor)],
          ["To creators", inr(r.creator_pay_minor)],
          ["Platform fee", inr(r.platform_fee_minor)],
          ...(r.frozen_minor ? ([["Of these, frozen by a dispute", inr(r.frozen_minor)]] as [string, string][]) : []),
          ended ? ["Back to the brand", inr(r.refund_minor)] : ["Still held", inr(r.hold_minor - spent)],
          ["Cost of a verified post", r.verified ? inr((spent - r.frozen_minor) / r.verified) : "None verified yet"],
        ]}
      />
      {ended && (
        <p className="text-sm">
          {inr(r.creator_pay_minor)} + {inr(r.platform_fee_minor)} + {inr(r.refund_minor)} = {inr(r.hold_minor)}: the money adds up.
        </p>
      )}
    </section>
  );
}

function History({ c }: { c: Campaign }) {
  const name = (id: string) => c.creators.find((x) => x.id === id)?.name ?? "Deleted creator";
  const what = (s: string, person: boolean) => EVENT[s] ?? (person ? PERSON[s as CampaignCreator["status"]] : CAMPAIGN_STATUS[s as CampaignStatus]?.[0]) ?? s;
  return (
    <details className="panel">
      <summary className="cursor-pointer p-4 text-lg font-semibold sm:p-5">History ({c.events.length})</summary>
      <ol aria-label="History" className="divide-y divide-line border-t border-line text-sm">
        {c.events.map((e, n) => (
          <li key={n} className="flex flex-wrap justify-between gap-x-6 gap-y-1 px-4 py-3 sm:px-5">
            <span className="min-w-0 flex-1 basis-64 break-words">
              <span className="font-medium">
                {e.creator_id && `${name(e.creator_id)}: `}
                {what(e.to, !!e.creator_id)}
              </span>
              <span className="block text-muted">{e.reason}</span>
            </span>
            <span className="text-muted">
              {e.by ?? "Opti X"}, {ist(e.at)}
            </span>
          </li>
        ))}
      </ol>
    </details>
  );
}

function Controls({ c }: { c: Campaign }) {
  const [why, setWhy] = useState("");
  const move = useChange(c.id, (action: "pause" | "resume" | "cancel") => campaigns.move(c.id, { action, reason: why.trim() }), "Campaign changed");
  if (!c.can.work || ["closed", "cancelled"].includes(c.status)) return null;
  const off = move.isPending || !why.trim();
  return (
    <details className="panel" open={c.status === "paused"}>
      <summary className="cursor-pointer p-4 text-lg font-semibold sm:p-5">{c.status === "paused" ? "Resume or cancel" : "Pause or cancel"}</summary>
      <div className="space-y-3 border-t border-line p-4 sm:p-5">
        <Field id="why-move" label="Reason" value={why} set={setWhy} />
        <div className="flex flex-wrap gap-2">
          <button type="button" className="btn-secondary" disabled={off} onClick={() => move.mutate(c.status === "paused" ? "resume" : "pause")}>
            {c.status === "paused" ? "Resume" : "Pause"}
          </button>
          {c.can.end && (
            <Confirm title="Cancel this campaign?" body="Open offers and drafts end. Verified posts are settled and the rest of the practice money goes back. This cannot be undone." action="Cancel the campaign" onConfirm={() => move.mutate("cancel")}>
              <button type="button" className="btn-danger" disabled={off}>
                Cancel the campaign
              </button>
            </Confirm>
          )}
        </div>
        <Failure error={move.error} />
      </div>
    </details>
  );
}

const DOCS = [
  ["contract", "Contract", ContractFacts],
  ["plan", "Plan", PlanFacts],
  ["brief", "Brief", BriefText],
] as const;

export function CampaignPage() {
  const { id = "" } = useParams();
  const q = useQuery({
    queryKey: ["campaign", id],
    queryFn: () => campaigns.get(id),
    // Fast while the agent writes, slow otherwise, so a teammate's step appears too.
    refetchInterval: (x) => (["queued", "running"].includes(x.state.data?.brief_run?.status ?? "") ? 1500 : 15000),
  });
  const c = q.data;
  if (!c) return <QueryState q={q} what="the campaign" lines={6} />;
  const shown = c.status === "paused" ? (c.paused_from as CampaignStatus) : c.status;
  const phase = PHASES.findIndex(([, s]) => s.includes(shown));
  return (
    <section aria-labelledby="campaign-h" className="space-y-6">
      <header className="space-y-2">
        <p className="eyebrow">
          <Link to="/campaigns">Campaigns</Link>
        </p>
        <div className="flex flex-wrap items-center gap-3">
          <h1 id="campaign-h" className="page-title break-words">
            {c.name}
          </h1>
          <DemoBadge />
          <StatusPill status={c.status} />
        </div>
        <p className="max-w-3xl text-[15px] text-muted">
          {c.brand} · {INDUSTRIES[c.intent.industry]} · {c.intent.product}
        </p>
      </header>
      {phase >= 0 && (
        <ol aria-label="Progress" className="flex flex-wrap gap-2 text-sm">
          {PHASES.map(([name], n) => (
            <li key={name} aria-current={n === phase ? "step" : undefined} className={`rounded-full px-3 py-1 font-medium ${n === phase ? "bg-action text-on-action" : n < phase ? "bg-ok-bg text-ok" : "bg-raise text-muted"}`}>
              {name}
              {n < phase && <span className="sr-only"> (done)</span>}
            </li>
          ))}
        </ol>
      )}
      <NextStep key={c.status} c={c} />
      <Report c={c} />
      <People c={c} />
      <details className="panel">
        <summary className="cursor-pointer p-4 text-lg font-semibold sm:p-5">What the brand wants</summary>
        <div className="space-y-4 border-t border-line p-4 sm:p-5">
          <p className="text-sm break-words whitespace-pre-wrap">{c.intent.goal}</p>
          <Facts
            items={[
              ["Audience", c.intent.audience || "Not given"],
              ["Platform", PLATFORM[c.intent.platform]],
              ["Budget", inr(c.intent.budget_minor)],
              ["Languages", c.intent.languages.map(languageName).join(", ") || "Any"],
              ["Niches", c.intent.niches.join(", ") || "Any"],
              ["Places", c.intent.places.join(", ") || "All of India"],
            ]}
          />
        </div>
      </details>
      {DOCS.map(([kind, title, Show]) => {
        const d = c.documents[kind];
        return (
          d?.approved_at && (
            <details key={kind} className="panel">
              <summary className="cursor-pointer p-4 text-lg font-semibold sm:p-5">
                {title}, version {d.version}
              </summary>
              <div className="space-y-3 border-t border-line p-4 sm:p-5">
                <p className="hint">Approved {ist(d.approved_at)} IST</p>
                <Show c={c} />
              </div>
            </details>
          )
        );
      })}
      <History c={c} />
      <Controls c={c} />
    </section>
  );
}
