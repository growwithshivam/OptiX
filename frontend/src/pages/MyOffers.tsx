import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { campaigns, PLATFORM, type MyOffer, type MyOfferStep } from "../api/campaigns";
import { inr, ist } from "../api/client";
import { Failure } from "../components/Form";
import { QueryState } from "../components/QueryState";
import { CopyButton } from "../components/SkillRunView";
import { Confirm } from "../components/ui/confirm";
import { safeHref } from "../lib/utils";
import { DemoBadge } from "./Campaigns";

/** What each state means for the creator: a short name, and what happens next. */
const STATE: Record<MyOffer["status"], [name: string, next: string, tone: string]> = {
  offered: ["New offer", "Read the brief, then say yes or no.", "bg-wait-bg text-wait"],
  declined: ["You said no", "Nothing more to do.", "bg-raise text-muted"],
  expired: ["Ran out", "The time to answer is over.", "bg-raise text-muted"],
  drafting: ["Send your draft", "Write the caption and add a link to your video. Do not post it yet.", "bg-wait-bg text-wait"],
  submitted: ["Draft is being read", "You hear here if it is approved. Please do not post yet.", "bg-raise text-ink"],
  changes_requested: ["Change your draft", "Something has to change before it can be approved.", "bg-wait-bg text-wait"],
  approved: ["Ready to post", "Post it exactly like your approved draft, then send the link.", "bg-ok-bg text-ok"],
  published: ["Post is being checked", "Keep the post up, with its label.", "bg-raise text-ink"],
  verified: ["Earned", "Your post passed the check. The money is settled when the campaign closes.", "bg-ok-bg text-ok"],
  disputed: ["Being looked at again", "Your money waits until this is decided.", "bg-wait-bg text-wait"],
  failed_verification: ["Did not pass the check", "This post is not paid.", "bg-danger-bg text-danger"],
  dropped: ["Taken off this campaign", "Nothing more to do.", "bg-raise text-muted"],
  paid: ["Settled", "Settled with practice money. No real money was paid.", "bg-ok-bg text-ok"],
};
const UNPAID: MyOffer["status"][] = ["declined", "expired", "dropped", "failed_verification"];
const EARNED: MyOffer["status"][] = ["verified", "paid"];
const AT_WORK: MyOffer["status"][] = ["drafting", "submitted", "changes_requested", "approved", "published", "disputed"];

function Offer({ o }: { o: MyOffer }) {
  const qc = useQueryClient();
  const [caption, setCaption] = useState(o.draft?.caption ?? "");
  const [media, setMedia] = useState(o.draft?.media_url ?? "");
  const [url, setUrl] = useState("");
  const step = useMutation({
    meta: { success: "Saved" },
    mutationFn: (s: MyOfferStep) => campaigns.myStep(o.id, s),
    onSettled: () => qc.invalidateQueries({ queryKey: ["my-offers"] }),
  });
  // The sweep that closes late offers runs a little later; the server refuses them at once.
  const late = o.status === "offered" && !!o.offer_expires_at && new Date(o.offer_expires_at) <= new Date();
  const [name, next, tone] = STATE[late ? "expired" : o.status];
  const can = o.open && !late;
  const writes = can && (o.status === "drafting" || o.status === "changes_requested");
  const link = o.post_url && safeHref(o.post_url);
  return (
    <li aria-label={o.campaign} className="panel min-w-0 space-y-4 p-4 sm:p-5">
      <div className="space-y-1.5">
        <p className="flex flex-wrap items-center gap-2">
          <span className={`rounded-full px-2.5 py-0.5 text-xs font-semibold ${tone}`}>{name}</span>
          {o.demo && <DemoBadge />}
        </p>
        <h2 className="text-lg font-semibold break-words">{o.campaign}</h2>
        <p className="hint break-words">
          {o.brand}, {o.product}
        </p>
      </div>
      <dl className="grid grid-cols-2 gap-x-4 gap-y-3 text-sm">
        <div>
          <dt className="text-muted">{UNPAID.includes(o.status) ? "Was offered" : "You get"}</dt>
          <dd className="text-base font-semibold tabular-nums">{inr(o.pay_minor)}</dd>
        </div>
        <div>
          <dt className="text-muted">For</dt>
          <dd className="font-semibold">One {PLATFORM[o.platform]} post</dd>
        </div>
        {o.status === "offered" && o.offer_expires_at && (
          <div className="col-span-2">
            <dt className="text-muted">Answer before</dt>
            <dd className="font-semibold">{ist(o.offer_expires_at)}</dd>
          </div>
        )}
        {o.window_days > 0 && (
          <div className="col-span-2">
            <dt className="text-muted">Your post has to stay up</dt>
            <dd className="font-semibold">{o.window_days} days</dd>
          </div>
        )}
      </dl>
      <p className="text-sm">{next}</p>
      {o.note && <p className="rounded-md bg-wait-bg p-3 text-sm break-words whitespace-pre-wrap text-wait">{o.note}</p>}
      {!o.open && !UNPAID.includes(o.status) && o.status !== "paid" && <p className="hint">This campaign is paused or has ended, so nothing can be sent now.</p>}
      {o.brief && (
        <details open={["offered", "drafting", "changes_requested"].includes(o.status)} className="rounded-md border border-line p-3 text-sm">
          <summary className="min-h-6 cursor-pointer font-semibold">The brief</summary>
          <p className="mt-2 leading-relaxed break-words whitespace-pre-wrap">{o.brief.text}</p>
          <dl className="mt-3 space-y-2">
            {(
              [
                ["Start your caption with", o.brief.disclosure],
                ["Say", o.brief.must_say.join(", ")],
                ["Do not say", o.brief.must_avoid.join(", ")],
              ] as const
            ).map(
              ([k, v]) =>
                v && (
                  <div key={k}>
                    <dt className="text-muted">{k}</dt>
                    <dd className="font-medium break-words">{v}</dd>
                  </div>
                ),
            )}
          </dl>
        </details>
      )}
      {o.status === "offered" && can && (
        <div className="flex flex-wrap gap-2">
          <button type="button" className="btn-primary" disabled={step.isPending} onClick={() => step.mutate({ action: "answer", accepted: true })}>
            Yes, I will do it
          </button>
          <Confirm title="Say no to this offer?" body="The place goes to somebody else. You can not change this later." action="Say no" onConfirm={() => step.mutate({ action: "answer", accepted: false })}>
            <button type="button" className="btn-secondary" disabled={step.isPending}>
              No, thanks
            </button>
          </Confirm>
        </div>
      )}
      {writes && (
        <form
          className="space-y-3"
          onSubmit={(e) => {
            e.preventDefault();
            step.mutate({ action: "draft", caption, media_url: media.trim() || null });
          }}
        >
          <label className="block text-sm" htmlFor={`${o.id}-caption`}>
            Your caption
            <textarea id={`${o.id}-caption`} className="field min-h-32 leading-relaxed" required maxLength={5000} value={caption} onChange={(e) => setCaption(e.target.value)} />
          </label>
          <label className="block text-sm" htmlFor={`${o.id}-media`}>
            Link to your video (optional)
            <input id={`${o.id}-media`} className="field" type="url" placeholder="https://" value={media} onChange={(e) => setMedia(e.target.value)} />
          </label>
          <button className="btn-primary" disabled={step.isPending}>
            Send my draft
          </button>
        </form>
      )}
      {o.draft && !writes && (
        <div className="space-y-2 rounded-md border border-line p-3 text-sm">
          <p className="text-muted">{["submitted", "changes_requested"].includes(o.status) ? "Your draft" : "Your caption"}</p>
          <p className="leading-relaxed break-words whitespace-pre-wrap">{o.draft.caption}</p>
          {o.status === "approved" && <CopyButton label="Copy your caption" text={o.draft.caption} />}
        </div>
      )}
      {o.status === "approved" && can && (
        <form
          className="space-y-3"
          onSubmit={(e) => {
            e.preventDefault();
            step.mutate({ action: "published", url });
          }}
        >
          <label className="block text-sm" htmlFor={`${o.id}-url`}>
            Link to your post
            <input id={`${o.id}-url`} className="field" type="url" required placeholder="https://" value={url} onChange={(e) => setUrl(e.target.value)} />
          </label>
          <button className="btn-primary" disabled={step.isPending}>
            Send the link
          </button>
        </form>
      )}
      {link && (
        <a href={link} target="_blank" rel="noreferrer noopener" className="inline-block text-sm font-semibold break-all underline">
          Open my post
        </a>
      )}
      <Failure error={step.error} />
    </li>
  );
}

/** A creator's own work, with their own login (ADR 0028). Made for a narrow phone first. */
export function MyOffersPage() {
  const q = useQuery({ queryKey: ["my-offers"], queryFn: campaigns.mine, refetchInterval: 30000 });
  const items = q.data?.items ?? [];
  const sum = (of: MyOffer[]) => inr(of.reduce((n, o) => n + o.pay_minor, 0));
  return (
    <section aria-labelledby="mine-h" className="mx-auto max-w-2xl space-y-5">
      <header>
        <h1 id="mine-h" className="page-title">
          My offers
        </h1>
        <p className="mt-1 text-[15px] text-muted">Work that brands offer you, from the first yes to the money. This is practice money; nothing is paid out.</p>
      </header>
      <QueryState q={q} what="your offers" lines={4} />
      {q.data && !items.length && <p className="panel p-5 text-sm">No offers yet. They appear here as soon as a team sends you one. You only see offers after a team has connected your profile with a link.</p>}
      {items.length > 0 && (
        <>
          <dl aria-label="My money" className="panel grid grid-cols-2 gap-4 p-4 sm:p-5">
            <div>
              <dt className="text-sm text-muted">Earned</dt>
              <dd className="text-xl font-bold tabular-nums">{sum(items.filter((o) => EARNED.includes(o.status)))}</dd>
            </div>
            <div>
              <dt className="text-sm text-muted">Not earned yet</dt>
              <dd className="text-xl font-bold tabular-nums">{sum(items.filter((o) => AT_WORK.includes(o.status) && (o.open || o.status === "disputed")))}</dd>
            </div>
          </dl>
          <ul aria-label="My offers" className="space-y-4">
            {items.map((o) => (
              <Offer key={o.id + o.status} o={o} />
            ))}
          </ul>
        </>
      )}
    </section>
  );
}
