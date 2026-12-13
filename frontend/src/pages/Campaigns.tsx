import { zodResolver } from "@hookform/resolvers/zod";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CirclePlus } from "lucide-react";
import { useState } from "react";
import { useForm } from "react-hook-form";
import { Link, useNavigate } from "react-router-dom";
import type { z } from "zod";
import { CAMPAIGN_STATUS, campaigns, type CampaignStatus } from "../api/campaigns";
import { endpoints, ist } from "../api/client";
import { directory } from "../api/directory";
import { Failure, TextField } from "../components/Form";
import { QueryState } from "../components/QueryState";
import { INDUSTRIES } from "../lib/industries";
import { languageName } from "../lib/utils";
import { campaignForm, paise, words } from "../schemas/campaign";

export const DemoBadge = () => <span className="rounded-full border border-wait px-2 py-0.5 text-xs font-semibold text-wait">DEMO</span>;
export const StatusPill = ({ status }: { status: CampaignStatus }) => (
  <span className={`inline-block rounded-full px-2.5 py-0.5 text-xs font-semibold ${CAMPAIGN_STATUS[status][1]}`}>{CAMPAIGN_STATUS[status][0]}</span>
);

export function CampaignsPage() {
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const q = useQuery({ queryKey: ["campaigns"], queryFn: campaigns.list });
  const can = me.data && me.data.role !== "viewer";
  const create = (
    <Link to="/campaigns/new" className="btn-primary">
      <CirclePlus aria-hidden="true" className="size-4" /> New campaign
    </Link>
  );
  return (
    <section aria-labelledby="campaigns-h" className="space-y-6">
      <header className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <p className="eyebrow">Workspace</p>
          <h1 id="campaigns-h" className="page-title">
            Campaigns
          </h1>
          <p className="mt-1 max-w-3xl text-[15px] text-muted">A brand pays creators for posts. You sign the contract, approve the plan, the brief and every draft, and pay only for posts that were checked.</p>
        </div>
        {can && create}
      </header>
      <p className="panel max-w-3xl p-4 text-sm">
        <DemoBadge /> These are practice campaigns: they use DEMO creators and practice money. Nothing is sent, posted or paid.
      </p>
      <QueryState q={q} what="the campaigns" lines={4} />
      {q.data?.items.length === 0 && (
        <div className="panel space-y-3 p-6">
          <p className="font-medium">No campaigns yet.</p>
          <p className="hint">
            You need a few DEMO creators who are ready for campaigns. Import them in the{" "}
            <Link to="/directory" className="underline underline-offset-4">
              creator directory
            </Link>
            .
          </p>
        </div>
      )}
      {!!q.data?.items.length && (
        <ul aria-label="Campaigns" className="panel divide-y divide-line">
          {q.data.items.map((c) => (
            <li key={c.id} className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 p-4">
              <div className="min-w-0 flex-1 basis-64">
                <Link to={`/campaigns/${c.id}`} className="font-semibold break-words hover:text-action">
                  {c.name}
                </Link>
                <p className="hint">
                  {c.brand} · {INDUSTRIES[c.industry]} · changed {ist(c.updated_at)} IST
                </p>
              </div>
              <span className="flex flex-wrap items-center gap-3 text-sm">
                {c.posts != null && (
                  <span className="text-muted tabular-nums">
                    {c.verified} of {c.posts} posts verified
                  </span>
                )}
                <StatusPill status={c.status} />
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/** Choose any of these; choosing none means all. Only what the directory has is offered. */
function Pick({ label, none, options, value, set, name = (x) => x }: { label: string; none: string; options: string[]; value: string[]; set: (v: string[]) => void; name?: (x: string) => string }) {
  if (!options.length) return null;
  return (
    <fieldset>
      <legend className="label">{label}</legend>
      <p className="hint mb-2">{none}</p>
      <div className="flex flex-wrap gap-2">
        {options.map((o) => (
          <button key={o} type="button" className="chip" aria-pressed={value.includes(o)} onClick={() => set(value.includes(o) ? value.filter((x) => x !== o) : [...value, o])}>
            {name(o)}
          </button>
        ))}
      </div>
    </fieldset>
  );
}

export function NewCampaignPage() {
  const nav = useNavigate();
  const qc = useQueryClient();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const brands = useQuery({ queryKey: ["creators"], queryFn: endpoints.creators });
  const people = useQuery({ queryKey: ["directory", "choices"], queryFn: () => directory.list({}, 0) });
  const [languages, setLanguages] = useState<string[]>([]);
  const [niches, setNiches] = useState<string[]>([]);
  const form = useForm<z.input<typeof campaignForm>, unknown, z.output<typeof campaignForm>>({
    resolver: zodResolver(campaignForm),
    defaultValues: { name: "", brand_id: "", industry: "d2c", product: "", goal: "", audience: "", platform: "instagram", places: "", budget: "" },
  });
  const { errors } = form.formState;
  const create = useMutation({
    mutationFn: ({ name, brand_id, budget, places, ...i }: z.output<typeof campaignForm>) =>
      campaigns.create({ name, brand_id, intent: { ...i, languages, niches, places: words(places), budget_minor: paise(budget) } }),
    onSuccess: (c) => {
      void qc.invalidateQueries({ queryKey: ["campaigns"] });
      nav(`/campaigns/${c.id}`);
    },
  });
  const area = (id: "goal" | "audience", label: string, hint: string) => (
    <div>
      <label htmlFor={id} className="label">
        {label}
      </label>
      <textarea id={id} rows={3} className="field" aria-invalid={!!errors[id]} aria-describedby={`${id}-help`} {...form.register(id)} />
      <p id={`${id}-help`} className={`mt-1 text-sm ${errors[id] ? "text-danger" : "text-muted"}`}>
        {errors[id]?.message ?? hint}
      </p>
    </div>
  );
  if (me.data?.role === "viewer") return <p className="panel p-6">You can look at campaigns here. An editor or the owner creates them.</p>;
  return (
    <section aria-labelledby="new-campaign-h" className="max-w-2xl space-y-6">
      <header>
        <p className="eyebrow">Campaigns</p>
        <h1 id="new-campaign-h" className="page-title">
          New campaign
        </h1>
        <p className="mt-1 text-[15px] text-muted">Say what the brand wants. The price and the number of posts come next, in the contract.</p>
      </header>
      <form className="panel space-y-5 p-5" noValidate onSubmit={form.handleSubmit((v) => create.mutate(v))}>
        <TextField id="name" label="Campaign name" autoComplete="off" maxLength={120} field={form.register("name")} error={errors.name?.message} />
        <div className="grid gap-5 sm:grid-cols-2">
          <div>
            <label htmlFor="brand" className="label">
              Brand
            </label>
            <select id="brand" className="field" aria-invalid={!!errors.brand_id} aria-describedby={errors.brand_id ? "brand-help" : undefined} {...form.register("brand_id")}>
              <option value="">Choose</option>
              {brands.data?.items
                .filter((b) => b.status === "active")
                .map((b) => (
                  <option key={b.id} value={b.id}>
                    {b.name}
                  </option>
                ))}
            </select>
            {brands.data && !brands.data.items.some((b) => b.status === "active") && (
              <p className="hint mt-1">
                There is no brand yet.{" "}
                <Link to="/creators" className="underline underline-offset-4">
                  Add one on the Creators page
                </Link>{" "}
                first.
              </p>
            )}
            {errors.brand_id && (
              <p id="brand-help" className="mt-1 text-sm text-danger">
                {errors.brand_id.message}
              </p>
            )}
          </div>
          <div>
            <label htmlFor="industry" className="label">
              Industry
            </label>
            <select id="industry" className="field" {...form.register("industry")}>
              {Object.entries(INDUSTRIES).map(([k, v]) => (
                <option key={k} value={k}>
                  {v}
                </option>
              ))}
            </select>
          </div>
        </div>
        <TextField id="product" label="Product" autoComplete="off" maxLength={300} hint="What it is, in one line." field={form.register("product")} error={errors.product?.message} />
        {area("goal", "Goal", "What should people do after they see a post?")}
        {area("audience", "Audience (optional)", "Who should see it?")}
        <div className="grid gap-5 sm:grid-cols-2">
          <div>
            <label htmlFor="platform" className="label">
              Platform
            </label>
            <select id="platform" className="field" {...form.register("platform")}>
              <option value="instagram">Instagram</option>
              <option value="youtube">YouTube</option>
              <option value="facebook">Facebook</option>
            </select>
          </div>
          <TextField id="budget" label="Budget (₹)" autoComplete="off" hint="The contract cannot cost more." field={form.register("budget")} error={errors.budget?.message} />
        </div>
        <Pick label="Languages" none="Choose none for any language." options={people.data?.languages ?? []} value={languages} set={setLanguages} name={languageName} />
        <Pick label="Niches" none="Choose none for any niche." options={people.data?.niches ?? []} value={niches} set={setNiches} name={(x) => x[0].toUpperCase() + x.slice(1)} />
        <TextField id="places" label="Cities or states" autoComplete="off" hint="Separate them with commas. Leave empty for all of India." field={form.register("places")} error={errors.places?.message} />
        <Failure error={create.error} />
        <button className="btn-primary" disabled={create.isPending}>
          Create campaign
        </button>
      </form>
    </section>
  );
}
