import { zodResolver } from "@hookform/resolvers/zod";
import { useMutation } from "@tanstack/react-query";
import { Check, CircleCheck } from "lucide-react";
import { MotionConfig, motion } from "motion/react";
import { useEffect, type ReactNode } from "react";
import { useForm } from "react-hook-form";
import { Link } from "react-router-dom";
import { platform, ROLES } from "../api/platform";
import { Brand } from "../components/Brand";
import { Failure, TextField } from "../components/Form";
import { INDUSTRIES, type Industry } from "../lib/industries";
import { demoForm } from "../schemas/demo";

/** Says only what the product does today. Anything not connected yet is named as such. */
const ABOUT =
  "Opti X takes a short video from topic to script, edit and checks, then stops for your approval. This is a preview: the AI steps run in practice mode. You can already caption and export your own footage.";
const PREVIEW = "Preview: AI writing, voice and visuals, posting and payments run in practice mode. Nothing is posted and no campaign money moves.";
const DOES: [string, string][] = [
  ["Plan", "Find topics with sources behind them, fill a week, and keep every channel's own voice and rules."],
  ["Make", "Agents take a topic through script, storyboard, voice, visuals and captions to a vertical video. They run on sample content in this preview."],
  ["Edit", "Cut, caption and export your own footage in Creator Studios, in the browser."],
  ["Prove", "Set what a campaign has to deliver, and check each result against it with evidence."],
];
const CONTROLS: [string, string][] = [
  ["You approve the exact version", "If a script or a clip changes after approval, the approval no longer counts."],
  ["Spending stops at your limit", "Cost is reserved before work starts, for each video and for the month."],
  ["Workspaces stay apart", "People see only the workspaces they were invited to, with the role they were given."],
  ["Contact details are encrypted", "Creator phone numbers and emails open one at a time, and each look is logged."],
  ["Media is private", "Previews open through links that expire after a short time."],
  ["One switch stops everything", "An owner can stop all new work at once, and resume when ready."],
];
/** The same curve as --ease-out in index.css; Motion needs it as numbers. */
const EASE = [0.23, 1, 0.32, 1] as const;
const STAGES = ["Research", "Script", "Storyboard", "Voice and visuals", "Render", "Quality check"];

function Page({ title, about, children }: { title: string; about: string; children: ReactNode }) {
  useEffect(() => {
    // The description itself is in index.html, for search engines and shared links.
    const meta = document.querySelector('meta[name="description"]');
    const before = meta?.getAttribute("content") ?? "";
    meta?.setAttribute("content", about);
    document.title = title;
    return () => {
      meta?.setAttribute("content", before);
      document.title = "Opti X";
    };
  }, [title, about]);
  return (
    <div className="dark-scope min-h-dvh bg-paper">
      <a href="#main" className="sr-only focus:not-sr-only focus:absolute focus:top-4 focus:left-4 focus:z-10 btn-secondary">
        Skip to content
      </a>
      <header className="mx-auto flex max-w-[1200px] items-center justify-between gap-3 px-4 py-4 sm:px-8">
        <Brand />
        <nav aria-label="Account" className="flex items-center gap-2">
          <Link to="/login" className="inline-flex min-h-11 items-center px-3 text-sm font-semibold whitespace-nowrap hover:text-action">
            Sign in
          </Link>
          <Link to="/demo" className="btn-primary whitespace-nowrap max-[400px]:px-3">
            Ask for a demo
          </Link>
        </nav>
      </header>
      <main id="main" tabIndex={-1} className="mx-auto max-w-[1200px] px-4 outline-none sm:px-8">
        {children}
      </main>
      <footer className="mx-auto mt-20 flex max-w-[1200px] flex-wrap justify-between gap-x-8 gap-y-2 border-t border-line px-4 py-8 text-sm text-muted sm:px-8">
        <p>Opti X, for brands and creators across India.</p>
        <p className="max-w-xl">{PREVIEW}</p>
      </footer>
    </div>
  );
}

/** One video on its way through the stages. It ends where the product does: with a person deciding. */
function Journey() {
  return (
    <MotionConfig reducedMotion="user">
      <figure className="rounded-[24px] border border-line bg-[linear-gradient(160deg,#1d283a_0%,#0a0c12_55%,#121828_100%)] p-5 sm:p-8">
        <div role="img" aria-label={`A video passes through ${STAGES.join(", ")}, and then waits for your approval.`} className="grid grid-cols-[minmax(0,5fr)_minmax(0,6fr)] items-center gap-5 sm:gap-8">
          <div className="relative flex aspect-[9/16] flex-col justify-end overflow-hidden rounded-2xl border border-white/10 bg-[radial-gradient(ellipse_at_30%_20%,#d9e98233,transparent_60%),#0e1420] p-3 sm:p-4">
            <p className="text-[clamp(15px,4.2vw,24px)] leading-tight font-bold">
              Why does your skin feel dry by <span className="bg-action px-1 whitespace-nowrap text-on-action">4 pm?</span>
            </p>
            <div className="mt-4 flex h-6 items-center gap-[3px]">
              {[4, 9, 14, 8, 18, 22, 12, 7, 16, 20, 11, 5, 13, 8].map((h, i) => (
                <span key={i} className="w-1 rounded-full bg-white/40" style={{ height: h }} />
              ))}
            </div>
          </div>
          <div className="relative text-[13px] sm:text-[15px]">
            <span className="absolute top-3 bottom-8 left-[9px] w-px bg-line" />
            {STAGES.map((s, i) => (
              <motion.p key={s} initial={{ opacity: 0.25 }} animate={{ opacity: 1 }} transition={{ delay: 0.2 + i * 0.12, duration: 0.25, ease: EASE }} className="relative flex items-center gap-3 py-1.5 sm:py-2">
                <span className="grid size-[19px] shrink-0 place-items-center rounded-full border border-line bg-surface text-action">
                  <Check className="size-3" strokeWidth={3} />
                </span>
                {s}
              </motion.p>
            ))}
            <motion.p initial={{ opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} transition={{ delay: 1.1, duration: 0.3, ease: EASE }} className="relative mt-3 flex items-center gap-2.5 rounded-xl bg-action p-2.5 font-bold text-on-action sm:p-3">
              <CircleCheck className="size-5 shrink-0" />
              Your approval
            </motion.p>
          </div>
        </div>
        <figcaption className="mt-4 text-xs text-muted">Illustration</figcaption>
      </figure>
    </MotionConfig>
  );
}

const H2 = ({ id, children }: { id: string; children: ReactNode }) => (
  <h2 id={id} className="max-w-2xl text-[26px] leading-tight font-bold tracking-tight text-balance sm:text-[34px]">
    {children}
  </h2>
);

export function LandingPage() {
  const [first, ...others] = Object.entries(INDUSTRIES) as [Industry, string][];
  return (
    <Page title="Opti X: no video goes out until you say yes" about={ABOUT}>
      <section className="grid items-center gap-10 pt-8 pb-6 sm:pt-14 lg:grid-cols-[minmax(0,11fr)_minmax(0,10fr)] lg:gap-14">
        <div>
          <h1 className="text-[40px] leading-[1.04] font-extrabold tracking-[-0.03em] text-balance sm:text-[60px]">No video goes out until you say yes.</h1>
          <p className="mt-5 max-w-xl text-[17px] leading-relaxed text-ink/80">{ABOUT}</p>
          <div className="mt-8 flex flex-wrap gap-3">
            <Link to="/demo" className="btn-primary px-6">
              Ask for a demo
            </Link>
            <Link to="/register" className="btn-secondary px-6">
              Create an account
            </Link>
          </div>
          <p className="mt-4 max-w-xl text-sm text-muted">{PREVIEW}</p>
        </div>
        <Journey />
      </section>

      <section aria-labelledby="does-h" className="pt-20">
        <H2 id="does-h">One place from the first topic to the final number</H2>
        <dl className="mt-8 grid gap-x-10 sm:grid-cols-2">
          {DOES.map(([name, about]) => (
            <div key={name} className="border-t border-line py-5">
              <dt className="text-lg font-semibold">{name}</dt>
              <dd className="mt-1 text-[15px] leading-relaxed text-muted">{about}</dd>
            </div>
          ))}
        </dl>
      </section>

      <section aria-labelledby="industry-h" className="pt-20">
        <H2 id="industry-h">Starting with D2C, open to every industry</H2>
        <div className="mt-8 grid gap-6 lg:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]">
          <div className="flex flex-col justify-between gap-8 rounded-[24px] bg-action p-6 text-on-action sm:p-8">
            <p className="text-2xl leading-tight font-bold sm:text-[28px]">{first[1]}</p>
            <p className="text-[15px] leading-relaxed">We begin here. Set what a campaign must deliver, approve every creator draft, and see each post checked against it. Campaigns run with demo creators and practice money today.</p>
          </div>
          <ul aria-label="Other industries" className="grid content-start gap-x-8 text-[15px] sm:grid-cols-2">
            {others.map(([k, name]) => (
              <li key={k} className="border-b border-line py-2.5">
                {name}
              </li>
            ))}
          </ul>
        </div>
      </section>

      <section aria-labelledby="roles-h" className="pt-20">
        <H2 id="roles-h">Each person sees the numbers their job depends on</H2>
        <p className="mt-3 max-w-2xl text-[15px] text-muted">Every number shows how it is counted and where it comes from. When something is not measured yet, the dashboard says so.</p>
        <dl className="mt-8 grid gap-x-10 sm:grid-cols-2 lg:grid-cols-4">
          {Object.entries(ROLES).map(([k, [name, about]]) => (
            <div key={k} className="border-t border-line py-4">
              <dt className="font-semibold">{name}</dt>
              <dd className="mt-1 text-sm leading-relaxed text-muted">{about}</dd>
            </div>
          ))}
        </dl>
      </section>

      <section aria-labelledby="control-h" className="pt-20">
        <H2 id="control-h">You stay in control</H2>
        <ul className="mt-8 grid gap-x-10 gap-y-6 sm:grid-cols-2 lg:grid-cols-3">
          {CONTROLS.map(([name, about]) => (
            <li key={name} className="flex gap-3">
              <Check aria-hidden="true" className="mt-1 size-4 shrink-0 text-action" strokeWidth={3} />
              <div>
                <h3 className="font-semibold">{name}</h3>
                <p className="mt-1 text-sm leading-relaxed text-muted">{about}</p>
              </div>
            </li>
          ))}
        </ul>
      </section>

      <section aria-labelledby="ask-h" className="mt-20 flex flex-wrap items-center justify-between gap-6 rounded-[24px] border border-line bg-surface p-6 sm:p-10">
        <H2 id="ask-h">Tell us what you sell and what you want to achieve</H2>
        <Link to="/demo" className="btn-primary px-6">
          Ask for a demo
        </Link>
      </section>
    </Page>
  );
}

export function DemoPage() {
  const f = useForm({ resolver: zodResolver(demoForm), defaultValues: { name: "", email: "", company: "", goal: "" } });
  const ask = useMutation({ mutationFn: platform.askDemo });
  const { errors } = f.formState;
  return (
    <Page title="Ask for a demo | Opti X" about="Tell us what you want to achieve, and we show you how Opti X would do it.">
      <div className="mx-auto max-w-xl pt-8">
        {ask.isSuccess ? (
          <section role="status" className="panel space-y-4 p-6">
            <h1 className="text-2xl font-bold">We have your request</h1>
            <p>A person reads every request. We answer to {ask.variables.email}. If you send the form again with this email, it updates this request.</p>
            <Link to="/" className="btn-secondary">
              Back to Opti X
            </Link>
          </section>
        ) : (
          <>
            <h1 className="text-[32px] leading-tight font-bold tracking-tight sm:text-[40px]">Ask for a demo</h1>
            <p className="mt-2 text-muted">Tell us what you want to achieve, and we show you how Opti X would do it.</p>
            <form noValidate className="panel mt-6 space-y-4 p-5 sm:p-6" onSubmit={(e) => void f.handleSubmit((v) => ask.mutate(v))(e)}>
              <TextField id="name" label="Your name" autoComplete="name" maxLength={80} field={f.register("name")} error={errors.name?.message} />
              <TextField id="email" label="Work email" type="email" autoComplete="email" maxLength={254} field={f.register("email")} error={errors.email?.message} />
              <TextField id="company" label="Company or channel" autoComplete="organization" maxLength={120} field={f.register("company")} error={errors.company?.message} />
              <div>
                <label htmlFor="industry" className="label">
                  Industry
                </label>
                <select id="industry" className="field" defaultValue="" aria-invalid={!!errors.industry} aria-describedby={errors.industry && "industry-help"} {...f.register("industry")}>
                  <option value="" disabled>
                    Choose one
                  </option>
                  {Object.entries(INDUSTRIES).map(([k, name]) => (
                    <option key={k} value={k}>
                      {name}
                    </option>
                  ))}
                </select>
                {errors.industry && (
                  <p id="industry-help" className="mt-1 text-sm text-danger">
                    {errors.industry.message}
                  </p>
                )}
              </div>
              <div>
                <label htmlFor="goal" className="label">
                  What do you want to achieve?
                </label>
                <textarea id="goal" rows={4} maxLength={1000} className="field py-2.5" aria-invalid={!!errors.goal} aria-describedby={errors.goal && "goal-help"} {...f.register("goal")} />
                {errors.goal && (
                  <p id="goal-help" className="mt-1 text-sm text-danger">
                    {errors.goal.message}
                  </p>
                )}
              </div>
              <div>
                <label className="flex items-start gap-3 text-sm">
                  <input type="checkbox" className="mt-0.5 size-4 shrink-0 accent-action" aria-invalid={!!errors.consent} aria-describedby={errors.consent && "consent-help"} {...f.register("consent")} />
                  You may use these details to answer this request. I can ask you to delete them.
                </label>
                {errors.consent && (
                  <p id="consent-help" className="mt-1 text-sm text-danger">
                    {errors.consent.message}
                  </p>
                )}
              </div>
              <Failure error={ask.error} />
              <button type="submit" className="btn-primary w-full" disabled={ask.isPending}>
                Send request
              </button>
            </form>
          </>
        )}
      </div>
    </Page>
  );
}
