import { zodResolver } from "@hookform/resolvers/zod";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ExternalLink } from "lucide-react";
import { useForm, useWatch } from "react-hook-form";
import { Link } from "react-router-dom";
import { z } from "zod";
import { api, inr, ist } from "../api/client";
import type { components } from "../api/schema";
import { Failure, TextField } from "../components/Form";
import { QueryState } from "../components/QueryState";
import { CopyButton } from "../components/SkillRunView";
import { Confirm } from "../components/ui/confirm";
import { safeHref } from "../lib/utils";
import { paise } from "../schemas/campaign";

type S = components["schemas"];
type Payment = S["Payment"];
const post = (path: string, body: unknown = {}) => api(`/api/v1/payments${path}`, { method: "POST", body: JSON.stringify(body) });

const STATUS: Record<S["PaymentStatus"], [string, string]> = {
  preparing: ["Making the link", "bg-raise text-action"],
  waiting: ["Waiting for payment", "bg-wait-bg text-wait"],
  cancelling: ["Cancelling", "bg-raise text-action"],
  paid: ["Paid", "bg-ok-bg text-ok"],
  cancelled: ["Cancelled", "bg-well text-muted"],
  expired: ["Expired", "bg-well text-muted"],
  failed: ["No link", "bg-danger-bg text-danger"],
  review: ["Needs a look", "bg-danger-bg text-danger"],
};
const KEYS = {
  test: ["Connected in test mode", "text-ok"],
  missing: ["Not connected", "text-muted"],
  live_refused: ["Live keys are refused; use test keys", "text-danger"],
} as const;
const OPEN = ["preparing", "waiting", "cancelling"];

const form = z
  .object({
    campaign_id: z.string(),
    purpose: z.string().trim().min(3, "Say what it is for.").max(200, "Keep this under 200 characters."),
    amount: z.string(),
    phone: z.string().refine((v) => !v.trim() || /^\+?\d{10,13}$/.test(v.replace(/[\s-]/g, "")), "Enter the number with 10 digits."),
  })
  .refine((v) => v.campaign_id || (paise(v.amount) >= 100 && paise(v.amount) <= 50_000_000), { path: ["amount"], message: "Enter an amount between ₹1 and ₹5,00,000." });

function NewPayment({ data }: { data: S["Payments"] }) {
  const qc = useQueryClient();
  const razorpay = data.providers.some((p) => p.id === "razorpay" && p.keys === "test");
  const cashfree = data.providers.some((p) => p.id === "cashfree" && p.keys === "test");
  const { register, handleSubmit, control, reset, formState } = useForm({ resolver: zodResolver(form), defaultValues: { campaign_id: "", purpose: "", amount: "", phone: "" } });
  const picked = useWatch({ control, name: "campaign_id" });
  const campaign = data.campaigns.find((c) => c.id === picked);
  const make = useMutation({
    meta: { success: "The link is being made" },
    mutationFn: (v: z.output<typeof form>) =>
      post("", {
        purpose: v.purpose,
        ...(v.campaign_id ? { campaign_id: v.campaign_id } : { amount_minor: paise(v.amount) }),
        ...(v.phone.trim() && { payer_phone: v.phone.trim() }),
      } satisfies S["NewPayment"]),
    onSuccess: () => {
      reset();
      return qc.invalidateQueries({ queryKey: ["payments"] });
    },
  });
  const e = formState.errors;
  return (
    <form aria-labelledby="new-pay-h" className="panel max-w-3xl space-y-4 p-5" onSubmit={(ev) => void handleSubmit((v) => make.mutate(v))(ev)}>
      <h2 id="new-pay-h" className="text-lg font-semibold">
        New payment link
      </h2>
      <label className="block text-sm">
        For
        <select className="field" {...register("campaign_id")}>
          <option value="">Something else</option>
          {data.campaigns.map((c) => (
            <option key={c.id} value={c.id}>
              {c.name}: {inr(c.hold_minor)}
            </option>
          ))}
        </select>
      </label>
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField id="purpose" label="What it is for" hint="The payer reads this." autoComplete="off" maxLength={200} error={e.purpose?.message} field={register("purpose")} />
        {campaign ? (
          <p className="self-center text-sm">
            <span className="hint block">Amount, from the approved plan</span>
            {inr(campaign.hold_minor)}
          </p>
        ) : (
          <TextField id="amount" label="Amount (₹)" autoComplete="off" error={e.amount?.message} field={register("amount")} />
        )}
      </div>
      {cashfree && (
        <TextField
          id="phone"
          label={razorpay ? "Payer's phone number (optional)" : "Payer's phone number"}
          hint={razorpay ? "Only for Cashfree, when Razorpay does not answer. Deleted once the link exists." : "Cashfree asks for it. Deleted once the link exists."}
          autoComplete="off"
          error={e.phone?.message}
          field={register("phone")}
        />
      )}
      <button className="btn-primary" disabled={make.isPending}>
        Make the link
      </button>
      <Failure error={make.error} />
    </form>
  );
}

function Row({ p, can }: { p: Payment; can: boolean }) {
  const qc = useQueryClient();
  const fresh = () => qc.invalidateQueries({ queryKey: ["payments"] });
  const check = useMutation({ meta: { success: "Asking the provider" }, mutationFn: () => post(`/${p.id}/check`), onSuccess: fresh });
  const cancel = useMutation({ mutationFn: () => post(`/${p.id}/cancel`), onSuccess: fresh });
  const href = safeHref(p.url);
  return (
    <li aria-label={p.purpose} className="space-y-3 p-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <p className="font-semibold break-words">{p.purpose}</p>
          <p className="hint">
            {p.campaign_id && (
              <>
                <Link to={`/campaigns/${p.campaign_id}`} className="underline underline-offset-4">
                  {p.campaign}
                </Link>{" "}
                ·{" "}
              </>
            )}
            {p.provider === "cashfree" ? "Cashfree · " : p.provider === "razorpay" ? "Razorpay · " : ""}
            {p.paid_at ? `paid ${ist(p.paid_at)}` : `made ${ist(p.created_at)}`} IST
          </p>
        </div>
        <p className="flex items-center gap-3">
          <span className="font-semibold tabular-nums">{inr(p.amount_minor)}</span>
          <span className={`rounded-full px-2.5 py-0.5 text-xs font-semibold ${STATUS[p.status][1]}`}>{STATUS[p.status][0]}</span>
        </p>
      </div>
      {p.note && <p className="text-sm break-words text-muted">{p.note}</p>}
      {OPEN.includes(p.status) && (
        <div className="flex flex-wrap gap-2">
          {href && (
            <>
              <a href={href} target="_blank" rel="noreferrer" className="btn-primary">
                <ExternalLink aria-hidden="true" className="size-4" /> Open the test page
              </a>
              <CopyButton label={`link for ${p.purpose}`} text={href}>
                Copy link
              </CopyButton>
            </>
          )}
          <button type="button" className="btn-secondary" disabled={check.isPending} onClick={() => check.mutate()}>
            Check now
          </button>
          {can && p.status !== "cancelling" && (
            <Confirm title="Cancel this payment?" body="The link stops working. If somebody pays at this moment, the payment shows up here." action="Cancel payment" onConfirm={() => cancel.mutate()}>
              <button type="button" className="btn-danger" disabled={cancel.isPending}>
                Cancel
              </button>
            </Confirm>
          )}
        </div>
      )}
      {can && p.status === "review" && (
        <Confirm title="Close this payment?" body="It will not count as paid. Money that arrived stays with the provider: send it back there." action="Close payment" onConfirm={() => cancel.mutate()}>
          <button type="button" className="btn-secondary" disabled={cancel.isPending}>
            Close as not paid
          </button>
        </Confirm>
      )}
      <Failure error={check.error ?? cancel.error} />
    </li>
  );
}

export function PaymentsPage() {
  const q = useQuery({
    queryKey: ["payments"],
    queryFn: () => api<S["Payments"]>("/api/v1/payments"),
    refetchInterval: (x) => (x.state.data?.items.some((p) => OPEN.includes(p.status)) ? 3000 : false),
  });
  const d = q.data;
  return (
    <section aria-labelledby="pay-h" className="space-y-6">
      <header>
        <p className="eyebrow">Workspace</p>
        <h1 id="pay-h" className="page-title">
          Payments
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">Payment links in test mode: no real money moves. Razorpay is used first, and Cashfree when Razorpay does not answer.</p>
      </header>
      <QueryState q={q} what="the payments" lines={4} />
      {d && (
        <>
          <ul aria-label="Payment providers" className="grid max-w-3xl gap-3 sm:grid-cols-2">
            {d.providers.map((p) => (
              <li key={p.id} className="panel p-4">
                <p className="font-semibold">{p.name}</p>
                <p className={`text-sm font-medium ${KEYS[p.keys][1]}`}>{KEYS[p.keys][0]}</p>
                {p.keys === "test" && <p className="hint">{p.messages ? "Its messages are checked and used." : "No webhook secret: Opti X asks for the state itself."}</p>}
              </li>
            ))}
          </ul>
          {d.connected ? (
            d.can_change && <NewPayment data={d} />
          ) : (
            <div className="panel max-w-3xl space-y-2 p-5">
              <p className="font-medium">Everything else works without payments.</p>
              <p className="hint">
                Campaigns run with practice money until then.
              </p>
              <details className="hint">
                <summary className="min-h-9 cursor-pointer font-medium">For whoever runs the server</summary>
                Put the test keys in the server's .env file (RAZORPAY_KEY_ID and RAZORPAY_KEY_SECRET, CASHFREE_APP_ID and CASHFREE_SECRET_KEY) and restart it.
              </details>
            </div>
          )}
          {d.items.length > 0 ? (
            <ul aria-label="Payments" className="panel divide-y divide-line">
              {d.items.map((p) => (
                <Row key={p.id} p={p} can={d.can_change} />
              ))}
            </ul>
          ) : (
            d.connected && <p className="hint">No payments yet.</p>
          )}
        </>
      )}
    </section>
  );
}
