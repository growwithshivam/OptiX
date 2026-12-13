import { zodResolver } from "@hookform/resolvers/zod";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Check, CircleAlert, Clapperboard, Eye, EyeOff, KeyRound, Lock, Mail, type LucideIcon } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { useForm, useWatch, type UseFormRegisterReturn } from "react-hook-form";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import "../auth.css";
import { ApiError, endpoints, type AccountType } from "../api/client";
import { authApi, safeNext } from "../api/auth";
import { takeInvite } from "../lib/invite";
import { messageOf } from "../lib/notify";
import { ACCOUNT_TYPES, codeForm, emailForm, registerForm, resetForm, signInForm } from "../schemas/account";

/** The look is docs/plans/auth-kit: a brand panel on the left, the form on the right. */
function Frame({ chip, title, about, aside = "login", children }: { chip: string; title: string; about: ReactNode; aside?: "login" | "register"; children: ReactNode }) {
  useEffect(() => {
    document.title = `${title} | Opti X`;
    return () => {
      document.title = "Opti X";
    };
  }, [title]);
  return (
    <div className={`auth auth--${aside}`}>
      <aside className="auth__aside">{aside === "login" ? <LoginPanel /> : <RegisterPanel />}</aside>
      <main className="auth__main">
        <div className="auth__card">
          <Logo />
          <div className="auth-head">
            <span className="auth-head__chip">{chip}</span>
            <h1>{title}</h1>
            <p>{about}</p>
          </div>
          {children}
        </div>
      </main>
    </div>
  );
}

const Logo = () => (
  <Link className="auth-brand" to="/">
    <span className="auth-brand__mark">
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <path d="M5.5 5.5l13 13M18.5 5.5l-13 13" />
      </svg>
    </span>
    Opti X
  </Link>
);

function LoginPanel() {
  return (
    <div className="auth-panel">
      <div>
        <Logo />
        <p className="auth-panel__eyebrow">Your dashboard</p>
        <h2 className="auth-panel__title">See what is waiting for your approval.</h2>
        <p className="auth-panel__lead">Sign in to see what your agents made, what waits for your approval, and what goes out next.</p>
      </div>
      <div className="auth-demo">
        <div aria-hidden="true">
          <div className="auth-glass">
            <div className="auth-demo__host">
              <Clapperboard /> Studio
            </div>
            <div className="auth-demo__row">
              <div className="auth-demo__chart">
                <div className="auth-demo__bars">
                  {Array.from({ length: 7 }, (_, i) => (
                    <i key={i} />
                  ))}
                </div>
                <div className="auth-demo__caption">Activity, last 7 days</div>
              </div>
            </div>
          </div>
          <div className="auth-demo__toast">
            <div className="auth-demo__badge">X</div>
            <div>
              <strong>Ready for review</strong>
              <span>A video is waiting for your approval.</span>
              <em>Review</em>
            </div>
          </div>
        </div>
        <p className="auth-demo__note">Product preview, illustrative</p>
      </div>
    </div>
  );
}

function RegisterPanel() {
  return (
    <div className="auth-panel">
      <Logo />
      <div className="auth-panel__body">
        <div>
          <p className="auth-panel__eyebrow">Get started</p>
          <h2 className="auth-panel__title">Plan, edit and approve short videos in one place.</h2>
          <p className="auth-panel__lead">Opti X runs the content work for creators and the teams behind them. You approve every post.</p>
        </div>
        <ul className="auth-glass auth-benefits">
          {["A private workspace of your own", "AI agents for hooks, scripts and captions", "Nothing is published without your approval"].map((t) => (
            <li key={t}>
              <Check aria-hidden="true" />
              {t}
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}

type FieldProps = {
  id: string;
  label: string;
  icon?: LucideIcon;
  error?: string;
  field: UseFormRegisterReturn;
  type?: "text" | "email" | "password";
  autoComplete: string;
  placeholder?: string;
  inputMode?: "numeric";
  maxLength?: number;
  autoFocus?: boolean;
  children?: ReactNode;
};

function Field({ id, label, icon: Icon, error, field, type = "text", children, ...input }: FieldProps) {
  const [show, setShow] = useState(false);
  const secret = type === "password";
  return (
    <div className="auth-field">
      <label className="auth-field__label" htmlFor={id}>
        {label}
      </label>
      <div className="auth-field__box">
        {Icon && <Icon className="auth-field__icon" aria-hidden="true" />}
        <input
          className={`auth-field__input ${secret ? "auth-field__input--toggle" : ""}`}
          id={id}
          type={secret && show ? "text" : type}
          autoCapitalize="none"
          spellCheck={false}
          aria-invalid={!!error}
          aria-describedby={error ? `${id}-error` : undefined}
          {...input}
          {...field}
        />
        {secret && (
          <button className="auth-toggle" type="button" aria-label="Show password" aria-pressed={show} onClick={() => setShow(!show)}>
            <Eye className="auth-toggle__on" aria-hidden="true" />
            <EyeOff className="auth-toggle__off" aria-hidden="true" />
          </button>
        )}
      </div>
      {error && (
        <p className="auth-field__error" id={`${id}-error`}>
          {error}
        </p>
      )}
      {children}
    </div>
  );
}

/** Length is what makes a password strong here, so that is all the meter measures. */
function Meter({ value }: { value: string }) {
  const n = [...value].length;
  if (!n) return null;
  const level = n < 8 ? 1 : n < 12 ? 2 : 3;
  return (
    <div className="auth-meter" data-level={level}>
      <i />
      <i />
      <i />
      <span>{["", "Weak", "Fair", "Strong"][level]}</span>
    </div>
  );
}

function Alert({ error }: { error: unknown }) {
  if (!error) return null;
  return (
    <div className="auth-alert" role="alert">
      <CircleAlert aria-hidden="true" />
      <span>{messageOf(error)}</span>
    </div>
  );
}

/** aria-disabled, not disabled: the button keeps keyboard focus. useMutation callers ignore a second press. */
function Submit({ busy, doing, children }: { busy: boolean; doing: string; children: ReactNode }) {
  return (
    <button className="auth-submit" type="submit" aria-disabled={busy} onClick={(e) => busy && e.preventDefault()}>
      {busy ? doing : children}
    </button>
  );
}

/** Nothing cached for an earlier person may be shown to the next one. */
function useEnter() {
  const qc = useQueryClient();
  const go = useNavigate();
  const [params] = useSearchParams();
  return () => {
    qc.clear();
    void go(safeNext(params.get("next")), { replace: true });
  };
}

/** Keeps ?next= while moving between the sign-in pages. */
function useWithNext() {
  const [params] = useSearchParams();
  const next = params.get("next");
  return (to: string) => (next ? `${to}?next=${encodeURIComponent(next)}` : to);
}

function CodeField({ error, field }: { error?: string; field: UseFormRegisterReturn }) {
  return <Field id="code" label="Code" icon={KeyRound} autoComplete="one-time-code" inputMode="numeric" maxLength={6} placeholder="6-digit code" autoFocus error={error} field={field} />;
}

type Pending = { email: string; password: string; account_type?: AccountType };

/** The 6-digit code that proves an email address, with a way to ask for another. */
function CodeStep({ email, password, account_type }: Pending) {
  const enter = useEnter();
  const form = useForm<{ code: string }>({ resolver: zodResolver(codeForm), defaultValues: { code: "" } });
  const verify = useMutation({
    mutationFn: async ({ code }: { code: string }) => {
      await authApi.verifyEmail(email, code);
      // Verifying signs the person in. If that setting is ever off, sign in with what they just typed.
      if (!(await authApi.current())) await authApi.signIn(email, password, true);
      // The account is ready either way; if this fails, Account shows the type as not set.
      if (account_type) await endpoints.saveAccountType(account_type).catch(() => undefined);
    },
    onSuccess: enter,
  });
  const resend = useMutation({ mutationFn: () => authApi.sendCode(email) });
  return (
    <Frame
      chip="Email check"
      title="Check your email"
      about={
        <>
          We sent a 6-digit code to <strong>{email}</strong>.
        </>
      }
    >
      <Alert error={verify.error ?? resend.error} />
      <form noValidate className="auth-form" onSubmit={form.handleSubmit((v) => verify.mutate(v))}>
        <CodeField error={form.formState.errors.code?.message} field={form.register("code")} />
        <Submit busy={verify.isPending} doing="Checking the code...">
          Verify and continue
        </Submit>
      </form>
      <p className="auth-foot">
        No email? Look in spam, or{" "}
        <button type="button" className="auth-link" disabled={resend.isPending} onClick={() => resend.mutate()}>
          send another code
        </button>
        .
      </p>
      <p role="status" className="auth-foot">
        {resend.isSuccess ? "A new code is on its way." : ""}
      </p>
    </Frame>
  );
}

export function LoginPage() {
  const enter = useEnter();
  const withNext = useWithNext();
  const [unverified, setUnverified] = useState<Pending>();
  const form = useForm<{ email: string; password: string; remember: boolean }>({
    resolver: zodResolver(signInForm),
    defaultValues: { email: "", password: "", remember: true },
  });
  const signIn = useMutation({
    mutationFn: async (v: { email: string; password: string; remember: boolean }) => {
      try {
        await authApi.signIn(v.email, v.password, v.remember);
        return true;
      } catch (e) {
        if (!(e instanceof ApiError && e.code === "EMAIL_NOT_VERIFIED")) throw e;
        await authApi.sendCode(v.email);
        return false;
      }
    },
    onSuccess: (signedIn, v) => (signedIn ? enter() : setUnverified(v)),
    onError: () => {
      form.resetField("password");
      form.setFocus("password");
    },
  });
  if (unverified) return <CodeStep {...unverified} />;
  const { errors } = form.formState;
  const invited = !!takeInvite();
  return (
    <Frame
      chip="Secure account sign-in"
      title={invited ? "You have an invitation" : "Welcome back"}
      about={invited ? "Sign in to open it. If you are new here, create a free account first." : "Sign in with your email and password."}
    >
      <Alert error={signIn.error} />
      <form noValidate className="auth-form" onSubmit={form.handleSubmit((v) => signIn.mutate(v))}>
        <Field id="email" label="Email" icon={Mail} type="email" autoComplete="email" placeholder="you@company.com" autoFocus error={errors.email?.message} field={form.register("email")} />
        <Field
          id="password"
          label="Password"
          icon={Lock}
          type="password"
          autoComplete="current-password"
          placeholder="Enter your password"
          error={errors.password?.message}
          field={form.register("password")}
        />
        <div className="auth-options">
          <label>
            <input type="checkbox" {...form.register("remember")} />
            Keep me signed in
          </label>
          <Link to={withNext("/forgot-password")} className="auth-link">
            Forgot password?
          </Link>
        </div>
        <Submit busy={signIn.isPending} doing="Signing in...">
          Sign in to dashboard
        </Submit>
      </form>
      <p className="auth-foot">
        Need an account?{" "}
        <Link to={withNext("/register")} className="auth-link">
          Create one free
        </Link>
      </p>
    </Frame>
  );
}

type NewAccount = { name: string; email: string; password: string; account_type: AccountType };

export function RegisterPage() {
  const withNext = useWithNext();
  const [sent, setSent] = useState<NewAccount>();
  const form = useForm<NewAccount>({
    resolver: zodResolver(registerForm),
    defaultValues: { name: "", email: "", password: "" },
  });
  const invited = !!takeInvite();
  const password = useWatch({ control: form.control, name: "password" });
  const signUp = useMutation({
    mutationFn: (v: NewAccount) => authApi.signUp(v.name, v.email, v.password),
    onSuccess: (_r, v) => setSent(v),
  });
  if (sent) return <CodeStep email={sent.email} password={sent.password} account_type={sent.account_type} />;
  const { errors } = form.formState;
  return (
    <Frame aside="register" chip="Free account setup" title={invited ? "Create an account to open your invitation" : "Create your free account"} about="You get your own private workspace. No credit card required.">
      <Alert error={signUp.error} />
      <form noValidate className="auth-form" onSubmit={form.handleSubmit((v) => signUp.mutate(v))}>
        <fieldset>
          <legend className="auth-field__label">I am a…</legend>
          <div className="auth-types">
            {ACCOUNT_TYPES.map((t) => (
              <label key={t.value} className="auth-type">
                <input type="radio" value={t.value} aria-describedby={errors.account_type && "account_type-help"} {...form.register("account_type")} />
                <b>{t.label}</b>
                <small>{t.about}</small>
              </label>
            ))}
          </div>
          {errors.account_type && (
            <p id="account_type-help" role="alert" className="auth-field__error">
              {errors.account_type.message}
            </p>
          )}
        </fieldset>
        <Field id="name" label="Full name" autoComplete="name" placeholder="Jane Smith" error={errors.name?.message} field={form.register("name")} />
        <Field id="email" label="Email" icon={Mail} type="email" autoComplete="email" placeholder="you@company.com" error={errors.email?.message} field={form.register("email")} />
        <Field
          id="password"
          label="Password"
          icon={Lock}
          type="password"
          autoComplete="new-password"
          placeholder="Create a password (min. 8 characters)"
          error={errors.password?.message}
          field={form.register("password")}
        >
          <Meter value={password} />
        </Field>
        <Submit busy={signUp.isPending} doing="Creating account...">
          Sign up free
        </Submit>
        <p className="auth-foot">You must be 18 or older to use Opti X.</p>
      </form>
      <p className="auth-foot">
        Already have an account?{" "}
        <Link to={withNext("/login")} className="auth-link">
          Sign in
        </Link>
      </p>
    </Frame>
  );
}

export function ForgotPasswordPage() {
  const withNext = useWithNext();
  const go = useNavigate();
  const [email, setEmail] = useState("");
  const ask = useForm<{ email: string }>({ resolver: zodResolver(emailForm), defaultValues: { email: "" } });
  const reset = useForm<{ code: string; password: string }>({ resolver: zodResolver(resetForm), defaultValues: { code: "", password: "" } });
  const password = useWatch({ control: reset.control, name: "password" });
  const send = useMutation({ mutationFn: (v: { email: string }) => authApi.requestReset(v.email), onSuccess: (_r, v) => setEmail(v.email) });
  const save = useMutation({ mutationFn: (v: { code: string; password: string }) => authApi.resetPassword(email, v.code, v.password) });
  const back = (
    <p className="auth-foot">
      <Link to={withNext("/login")} className="auth-link">
        Back to sign in
      </Link>
    </p>
  );
  if (save.isSuccess)
    return (
      <Frame chip="Password reset" title="Password changed" about="You were signed out on every device. Sign in with the new password.">
        <button type="button" className="auth-submit" onClick={() => void go(withNext("/login"))}>
          Sign in
        </button>
      </Frame>
    );
  if (!email)
    return (
      <Frame chip="Password reset" title="Reset your password" about="We will email you a 6-digit code.">
        <Alert error={send.error} />
        <form key="ask" noValidate className="auth-form" onSubmit={ask.handleSubmit((v) => send.mutate(v))}>
          <Field id="email" label="Email" icon={Mail} type="email" autoComplete="email" placeholder="you@company.com" autoFocus error={ask.formState.errors.email?.message} field={ask.register("email")} />
          <Submit busy={send.isPending} doing="Sending the code...">
            Send the code
          </Submit>
        </form>
        {back}
      </Frame>
    );
  return (
    <Frame
      chip="Password reset"
      title="Choose a new password"
      about={
        <>
          If <strong>{email}</strong> has an account, a code is on its way to it.
        </>
      }
    >
      <Alert error={save.error ?? send.error} />
      <form key="reset" noValidate className="auth-form" onSubmit={reset.handleSubmit((v) => save.mutate(v))}>
        <CodeField error={reset.formState.errors.code?.message} field={reset.register("code")} />
        <Field
          id="new-password"
          label="New password"
          icon={Lock}
          type="password"
          autoComplete="new-password"
          placeholder="At least 8 characters"
          error={reset.formState.errors.password?.message}
          field={reset.register("password")}
        >
          <Meter value={password} />
        </Field>
        <Submit busy={save.isPending} doing="Saving...">
          Change password
        </Submit>
      </form>
      <p className="auth-foot">
        <button type="button" className="auth-link" disabled={send.isPending} onClick={() => send.mutate({ email })}>
          Send another code
        </button>
      </p>
      {back}
    </Frame>
  );
}
