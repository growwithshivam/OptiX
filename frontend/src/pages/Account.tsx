import { zodResolver } from "@hookform/resolvers/zod";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type ReactNode } from "react";
import { useForm } from "react-hook-form";
import { authApi } from "../api/auth";
import { endpoints, ist, type AccountType, type Me } from "../api/client";
import { Failure, TextField } from "../components/Form";
import { QueryState } from "../components/QueryState";
import { ACCOUNT_TYPES, passwordForm, profileForm } from "../schemas/account";

function Card({ id, title, about, children }: { id: string; title: string; about: string; children: ReactNode }) {
  return (
    <section aria-labelledby={`${id}-h`} className="panel space-y-4 p-5">
      <div>
        <h2 id={`${id}-h`} className="text-lg font-semibold">
          {title}
        </h2>
        <p className="hint">{about}</p>
      </div>
      {children}
    </section>
  );
}

function Profile({ person }: { person: NonNullable<Me["person"]> }) {
  const qc = useQueryClient();
  const form = useForm<{ name: string }>({ resolver: zodResolver(profileForm), defaultValues: { name: person.name } });
  const save = useMutation({
    meta: { success: "Name saved" },
    mutationFn: (v: { name: string }) => authApi.rename(v.name),
    // The API may serve the old name for a few seconds, so the page shows the saved one itself.
    onSuccess: (_r, v) => {
      qc.setQueryData<Me>(["me"], (m) => (m?.person ? { ...m, person: { ...m.person, name: v.name } } : m));
      form.reset(v);
    },
  });
  const kind = useMutation({
    meta: { success: "Account type saved" },
    mutationFn: (t: AccountType) => endpoints.saveAccountType(t),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["me"] }),
  });
  return (
    <Card id="profile" title="Profile" about={`You sign in as ${person.email}.`}>
      <form noValidate className="space-y-4" onSubmit={form.handleSubmit((v) => save.mutate(v))}>
        <TextField id="name" label="Name" autoComplete="name" error={form.formState.errors.name?.message} field={form.register("name")} />
        <Failure error={save.error} />
        <button className="btn-primary" type="submit" disabled={save.isPending || !form.formState.isDirty}>
          Save name
        </button>
      </form>
      <div>
        <label htmlFor="account-type" className="label">
          I am a
        </label>
        <select id="account-type" className="field" value={person.account_type ?? ""} disabled={kind.isPending} onChange={(e) => kind.mutate(e.target.value as AccountType)}>
          {!person.account_type && <option value="">Not set</option>}
          {ACCOUNT_TYPES.map((t) => (
            <option key={t.value} value={t.value}>
              {t.label} ({t.about.toLowerCase()})
            </option>
          ))}
        </select>
        <Failure error={kind.error} />
      </div>
    </Card>
  );
}

function Password() {
  const qc = useQueryClient();
  const form = useForm<{ current: string; next: string }>({ resolver: zodResolver(passwordForm), defaultValues: { current: "", next: "" } });
  const save = useMutation({
    meta: { success: "Password changed. Other devices were signed out." },
    mutationFn: async (v: { current: string; next: string }) => {
      // A session check still in flight carries the old cookie; its late answer would clear the new one.
      await qc.cancelQueries({ queryKey: ["sessions"] });
      await authApi.changePassword(v.current, v.next);
    },
    onSuccess: () => {
      form.reset();
      void qc.invalidateQueries({ queryKey: ["sessions"] });
    },
  });
  const { errors } = form.formState;
  return (
    <Card id="password" title="Password" about="Changing it signs you out everywhere else.">
      <form noValidate className="space-y-4" onSubmit={form.handleSubmit((v) => save.mutate(v))}>
        <TextField id="current" label="Current password" type="password" autoComplete="current-password" error={errors.current?.message} field={form.register("current")} />
        <TextField id="next" label="New password" type="password" autoComplete="new-password" hint="At least 8 characters." error={errors.next?.message} field={form.register("next")} />
        <Failure error={save.error} />
        <button className="btn-primary" type="submit" disabled={save.isPending}>
          Change password
        </button>
      </form>
    </Card>
  );
}

/** "Chrome on Windows" from a user agent. */
function device(ua: string | null): string {
  if (!ua) return "Unknown device";
  const browser = /Edg\//.test(ua) ? "Edge" : /OPR\//.test(ua) ? "Opera" : /Chrome\//.test(ua) ? "Chrome" : /Firefox\//.test(ua) ? "Firefox" : /Safari\//.test(ua) ? "Safari" : "A browser";
  const os = /Android/.test(ua) ? "Android" : /iPhone|iPad/.test(ua) ? "iOS" : /Windows/.test(ua) ? "Windows" : /Mac OS/.test(ua) ? "macOS" : /Linux/.test(ua) ? "Linux" : "";
  return os ? `${browser} on ${os}` : browser;
}

function Sessions() {
  const qc = useQueryClient();
  const sessions = useQuery({
    queryKey: ["sessions"],
    queryFn: async ({ signal }) => {
      const [all, now] = await Promise.all([authApi.sessions(signal), authApi.current(signal)]);
      return all.map((s) => ({ ...s, here: s.token === now?.session.token })).sort((a, b) => Number(b.here) - Number(a.here));
    },
  });
  const end = useMutation({
    meta: { success: "Signed out there" },
    mutationFn: (token?: string) => (token ? authApi.endSession(token) : authApi.endOtherSessions()),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["sessions"] }),
  });
  return (
    <Card id="sessions" title="Where you are signed in" about="End any session you do not recognise, then change your password.">
      <QueryState q={sessions} what="your sessions" />
      <ul className="divide-y divide-line">
        {sessions.data?.map((s) => (
          <li key={s.id} className="flex flex-wrap items-center justify-between gap-3 py-3">
            <span className="min-w-0">
              <span className="block font-medium">
                {device(s.userAgent)} {s.here && <span className="ml-1 rounded-full bg-ok-bg px-2 py-0.5 text-xs font-semibold text-ok">This device</span>}
              </span>
              <span className="hint block">Last active {ist(s.updatedAt)}</span>
            </span>
            {!s.here && (
              <button type="button" className="btn-secondary btn-sm" disabled={end.isPending} aria-label={`Sign out ${device(s.userAgent)}`} onClick={() => end.mutate(s.token)}>
                Sign out
              </button>
            )}
          </li>
        ))}
      </ul>
      <Failure error={end.error} />
      {(sessions.data?.length ?? 0) > 1 && (
        <button type="button" className="btn-danger" disabled={end.isPending} onClick={() => end.mutate(undefined)}>
          Sign out everywhere else
        </button>
      )}
    </Card>
  );
}

function Workspaces({ me }: { me: Me }) {
  const qc = useQueryClient();
  const [token, setToken] = useState("");
  const go = useMutation({
    meta: { success: "Workspace changed" },
    mutationFn: (id: string) => endpoints.switchWorkspace(id),
    onSuccess: () => qc.resetQueries(),
  });
  const join = useMutation({
    meta: { success: "Workspace connected" },
    mutationFn: () => endpoints.claimWorkspace(token.trim()),
    onSuccess: () => {
      setToken("");
      return qc.resetQueries();
    },
  });
  return (
    <Card id="workspaces" title="Workspaces" about="Videos, creators and budget belong to a workspace.">
      <ul className="divide-y divide-line">
        {me.workspaces.map((w) => (
          <li key={w.id} className="flex flex-wrap items-center justify-between gap-3 py-3">
            <span>
              <span className="block font-medium">{w.name}</span>
              <span className="hint block capitalize">{w.role}</span>
            </span>
            {w.id === me.workspace_id ? (
              <span className="rounded-full bg-ok-bg px-2.5 py-0.5 text-xs font-semibold text-ok">Open now</span>
            ) : (
              <button type="button" className="btn-secondary btn-sm" disabled={go.isPending} onClick={() => go.mutate(w.id)}>
                Open {w.name}
              </button>
            )}
          </li>
        ))}
      </ul>
      <Failure error={go.error} />
      <details className="rounded-md border border-line p-3">
        <summary className="min-h-6 cursor-pointer text-sm font-semibold">Connect an existing workspace</summary>
        <form
          className="mt-3 space-y-3"
          onSubmit={(e) => {
            e.preventDefault();
            join.mutate();
          }}
        >
          <label htmlFor="ws-token" className="label">
            Workspace access token
          </label>
          <input id="ws-token" type="password" autoComplete="off" className="field" value={token} onChange={(e) => setToken(e.target.value)} />
          <p className="hint">Needed once. Whoever set up the workspace has it.</p>
          <Failure error={join.error} />
          <button className="btn-primary" type="submit" disabled={!token.trim() || join.isPending}>
            Connect workspace
          </button>
        </form>
      </details>
    </Card>
  );
}

export function AccountPage() {
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  return (
    <section aria-labelledby="account-h" className="space-y-6">
      <header>
        <p className="eyebrow">Account</p>
        <h1 id="account-h" className="page-title">
          Your account
        </h1>
      </header>
      <QueryState q={me} what="your account" />
      {me.data?.person && (
        <div className="grid items-start gap-6 xl:grid-cols-2">
          <div className="space-y-6">
            <Profile person={me.data.person} />
            <Password />
          </div>
          <div className="space-y-6">
            <Sessions />
            <Workspaces me={me.data} />
          </div>
        </div>
      )}
    </section>
  );
}
