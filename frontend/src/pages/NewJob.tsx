import { useCreatorId } from "../creator";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { zodResolver } from "@hookform/resolvers/zod";
import { useState } from "react";
import { useForm } from "react-hook-form";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import { endpoints, inr, PLATFORM, type CreateJobRequest } from "../api/client";
import { references } from "../api/references";
import { newVideo, PLATFORMS, type NewVideo } from "../schemas/newVideo";
import { latestKits, THEMES } from "./StyleKits";

const NEXT: [string, string][] = [
  ["Research", "Finds and checks sources for the topic."],
  ["Script", "Writes the hook, body and call to action in the creator's voice."],
  ["Voice & visuals", "Records the voice-over and builds each scene."],
  ["Render", "Puts together a vertical 1080×1920 video with captions."],
  ["Quality check", "Checks length, sound, captions and the creator's rules."],
  ["Your approval", "You review the exact version before anything is scheduled."],
];

export function NewJobPage() {
  const usage = useQuery({ queryKey: ["usage"], queryFn: endpoints.usage });
  const nav = useNavigate();
  const qc = useQueryClient();
  // Checked as you type, so a bad field says why before anything is sent.
  const [params] = useSearchParams();
  const form = useForm<NewVideo>({
    resolver: zodResolver(newVideo),
    mode: "onChange",
    defaultValues: { topic: params.get("topic") ?? "", target_seconds: 45, language: "en", platforms: ["youtube"], style_kit_id: "" },
  });
  const { register, formState } = form;
  const errors = formState.errors;
  const [brand, setBrand] = useState(params.get("creator") ?? "");
  const working = useCreatorId();
  // Only active creators take new videos (the server refuses the rest).
  const creators = useQuery({ queryKey: ["creators"], queryFn: endpoints.creators });
  const active = creators.data?.items.filter((c) => c.status === "active") ?? [];
  const brandId = [brand, working].find((id) => active.some((c) => c.id === id)) ?? active[0]?.id ?? "";
  const referenceId = params.get("reference_id") ?? "";
  const kits = useQuery({ queryKey: ["style-kits"], queryFn: endpoints.styleKits });
  const reference = useQuery({
    queryKey: ["reference", referenceId],
    queryFn: () => references.get(referenceId),
    enabled: !!referenceId,
  });

  const create = useMutation({
    mutationFn: (body: CreateJobRequest) => endpoints.createJob(body),
    meta: { success: "Video started" },
    onSuccess: (res) => {
      void qc.invalidateQueries({ queryKey: ["jobs"] });
      void qc.invalidateQueries({ queryKey: ["usage"] });
      nav(`/jobs/${res.job_id}`);
    },
  });

  const submit = form.handleSubmit((v) =>
    create.mutate({
      brand_id: brandId,
      topic: v.topic,
      format: "short",
      language: v.language,
      target_seconds: v.target_seconds,
      platforms: v.platforms,
      ...(referenceId ? { reference_id: referenceId } : {}),
      ...(v.style_kit_id ? { style_kit_id: v.style_kit_id } : {}),
    }),
  );

  return (
    <section aria-labelledby="new-h" className="space-y-6">
      <header>
        <p className="eyebrow">Workspace</p>
        <h1 id="new-h" className="page-title">
          New video
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">Give it a topic. Research, script, voice, render and a quality check run on their own.</p>
      </header>
      {referenceId && (
        <p role="status" className="panel p-4 text-sm">
          {reference.data ? <>Remixing “{reference.data.title}”.</> : reference.isError ? "Reference not found." : "Loading reference…"}{" "}
          The script follows its structure in new words. <Link to="/jobs/new" className="underline">Start blank</Link>
        </p>
      )}
      <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,36rem)_minmax(0,1fr)]">
      <form onSubmit={submit} className="panel space-y-5 p-5" noValidate>
        <div>
          <label htmlFor="brand" className="label">
            Creator
          </label>
          <select id="brand" className="field" value={brandId} onChange={(e) => setBrand(e.target.value)} required>
            {creators.isPending && <option value="">Loading…</option>}
            {active.map((b) => (
              <option key={b.id} value={b.id}>
                {b.name}
              </option>
            ))}
          </select>
          {creators.data && active.length === 0 && (
            <p className="mt-2 rounded-md bg-wait-bg p-3 text-sm text-wait">
              No active creator, so no video can start.{" "}
              <Link to="/creators" className="font-semibold underline">
                Restore a creator
              </Link>
            </p>
          )}
        </div>
        <div>
          <label htmlFor="topic" className="label">
            Topic
          </label>
          <input
            id="topic"
            className="field"
            maxLength={200}
            placeholder="Automate competitor research"
            aria-invalid={!!errors.topic}
            aria-describedby="topic-help"
            {...register("topic")}
          />
          {errors.topic ? (
            <p id="topic-help" className="mt-1 text-sm text-danger">
              {errors.topic.message}
            </p>
          ) : (
            <p id="topic-help" className="hint mt-1">
              One idea, 3–200 characters. It becomes the video title.
            </p>
          )}
        </div>
        <div className="flex gap-4">
          <div className="flex-1">
            <label htmlFor="seconds" className="label">
              Target seconds
            </label>
            <input
              id="seconds"
              type="number"
              min={15}
              max={180}
              className="field"
              aria-invalid={!!errors.target_seconds}
              aria-describedby={errors.target_seconds ? "seconds-error" : undefined}
              {...register("target_seconds", { valueAsNumber: true })}
            />
            {errors.target_seconds && (
              <p id="seconds-error" className="mt-1 text-sm text-danger">
                {errors.target_seconds.message}
              </p>
            )}
          </div>
          <div className="flex-1">
            <label htmlFor="lang" className="label">
              Language
            </label>
            <select id="lang" className="field" {...register("language")}>
              <option value="en">English</option>
              <option value="hi">Hindi</option>
            </select>
          </div>
        </div>
        {kits.data && kits.data.items.length > 0 && (
          <div>
            <label htmlFor="kit" className="label">
              Style kit
            </label>
            <select id="kit" className="field" {...register("style_kit_id")}>
              <option value="">Default look</option>
              {latestKits(kits.data.items).map(([k]) => (
                <option key={k.id} value={k.id}>
                  {k.name} (version {k.version}, {THEMES.find(([v]) => v === k.theme)?.[1] ?? k.theme})
                </option>
              ))}
            </select>
          </div>
        )}
        <fieldset>
          <legend className="label">Platforms</legend>
          <p className="hint">Nothing is posted until you approve the finished video.</p>
          <div className="mt-2 flex flex-wrap gap-2">
            {PLATFORMS.map((p) => (
              <label key={p} className="flex min-h-11 cursor-pointer items-center gap-2 rounded-md border border-line px-3 text-sm has-[:checked]:border-ink">
                <input type="checkbox" value={p} {...register("platforms")} />
                {PLATFORM[p]}
              </label>
            ))}
          </div>
        </fieldset>
        {create.isError && (
          <p role="alert" className="rounded-md bg-danger-bg p-3 text-sm text-danger">
            {create.error.message}
          </p>
        )}
        <button
          type="submit"
          className="btn-primary"
          disabled={create.isPending || !formState.isValid || !brandId}
        >
          {create.isPending ? "Creating…" : "Create video"}
        </button>
      </form>
      <aside aria-label="What happens next" className="space-y-4">
        {usage.data && (
          <div className="panel p-5">
            <p className="text-sm text-muted">Budget left this month</p>
            <p className="mt-1 font-display text-2xl font-bold">{inr(Math.max(0, usage.data.monthly_cap_minor - usage.data.committed_minor))}</p>
            <p className="hint mt-1">Each video reserves its budget before work starts; unused money is released when it finishes.</p>
          </div>
        )}
        <div className="panel p-5">
          <h2 className="text-lg font-bold">What happens next</h2>
          <ol className="mt-4 space-y-4">
            {NEXT.map(([name, text], i) => (
              <li key={name} className="flex gap-3">
                <span aria-hidden="true" className="grid size-7 shrink-0 place-items-center rounded-full bg-raise text-xs font-bold text-action">
                  {i + 1}
                </span>
                <span>
                  <span className="block font-semibold">{name}</span>
                  <span className="hint block">{text}</span>
                </span>
              </li>
            ))}
          </ol>
          <p className="mt-4 rounded-xl bg-well p-3 text-sm">Nothing is posted without your approval of the exact version.</p>
        </div>
      </aside>
      </div>
    </section>
  );
}
