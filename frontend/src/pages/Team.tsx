import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, Copy, Trash2, UserPlus } from "lucide-react";
import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { endpoints, ist } from "../api/client";
import { team, type Access, type Duty, type Role, type TeamMember } from "../api/directory";
import { ROLES as DASHBOARDS } from "../api/platform";
import { dropInvite, takeInvite } from "../lib/invite";
import { Failure } from "../components/Form";
import { QueryState } from "../components/QueryState";
import { Confirm } from "../components/ui/confirm";

const ROLES: [Role, string][] = [
  ["owner", "Owner: everything, including people and the stop switch"],
  ["editor", "Editor: creates videos, runs agents, reviews drafts"],
  ["viewer", "Viewer: sees everything, changes nothing"],
];
/** Each duty opens that role's dashboard. Creator Ops also handles personal details, so a viewer cannot hold it. */
const DUTIES = (Object.keys(DASHBOARDS) as (keyof typeof DASHBOARDS)[]).filter((d): d is Duty => d !== "founder");
const allowed = (role: Role, d: Duty) => role === "editor" || (role === "viewer" && d !== "creator_ops");
const aboutDuty = (d: Duty) => (d === "creator_ops" ? ": imports and reviews outside creators, and sees their contact details" : "");
const name = (r: Role) => r[0].toUpperCase() + r.slice(1);

function AccessFields({ id, value, set, disabled }: { id: string; value: Access; set: (a: Access) => void; disabled?: boolean }) {
  return (
    <>
      <label className="block text-sm" htmlFor={`${id}-role`}>
        Role
        <select id={`${id}-role`} className="field" value={value.role} disabled={disabled} onChange={(e) => {
            const role = e.target.value as Role;
            set({ role, duties: value.duties.filter((d) => allowed(role, d)) });
          }}>
          {ROLES.map(([r, t]) => (
            <option key={r} value={r}>
              {t}
            </option>
          ))}
        </select>
      </label>
      {value.role === "owner" ? (
        <p className="hint">An owner opens every dashboard.</p>
      ) : (
        <fieldset>
          <legend className="text-sm">Works as (each one opens that role's dashboard)</legend>
          <div className="mt-1 grid gap-x-6 sm:grid-cols-2">
            {DUTIES.filter((d) => allowed(value.role, d)).map((d) => (
              <label key={d} className={`flex min-h-9 items-center gap-3 text-sm ${d === "creator_ops" ? "sm:col-span-2" : ""}`}>
                <input
                  type="checkbox"
                  className="size-4 shrink-0 accent-action"
                  checked={value.duties.includes(d)}
                  disabled={disabled}
                  onChange={(e) => set({ ...value, duties: e.target.checked ? [...value.duties, d] : value.duties.filter((x) => x !== d) })}
                />
                <span>
                  {DASHBOARDS[d][0]}
                  {aboutDuty(d)}
                </span>
              </label>
            ))}
          </div>
        </fieldset>
      )}
    </>
  );
}

function Member({ m, you, owner }: { m: TeamMember; you: boolean; owner: boolean }) {
  const qc = useQueryClient();
  const fresh = () => Promise.all([qc.invalidateQueries({ queryKey: ["team"] }), qc.invalidateQueries({ queryKey: ["me"] })]);
  const change = useMutation({ meta: { success: "Access changed" }, mutationFn: (a: Access) => team.change(m.user_id, a), onSuccess: fresh });
  const remove = useMutation({ meta: { success: "Member removed" }, mutationFn: () => team.remove(m.user_id), onSuccess: fresh });
  return (
    <li className="space-y-3 p-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <p className="font-semibold">
            {m.name} {you && <span className="ml-1 rounded-full bg-ok-bg px-2 py-0.5 text-xs font-semibold text-ok">You</span>}
          </p>
          <p className="hint wrap-anywhere">
            {m.email ?? "Uses an API token"} · joined {ist(m.created_at)}
          </p>
        </div>
        {owner && !you ? (
          <Confirm title={`Remove ${m.name}?`} body="They lose access to this workspace at once. Their own work stays here." action="Remove member" onConfirm={() => remove.mutate()}>
            <button type="button" className="btn-danger btn-icon" aria-label={`Remove ${m.name}`} disabled={remove.isPending}>
              <Trash2 aria-hidden="true" className="size-4" />
            </button>
          </Confirm>
        ) : (
          <p className="text-sm text-muted">
            {name(m.role)}
            {m.duties.map((d) => `, ${DASHBOARDS[d][0]}`)}
          </p>
        )}
      </div>
      {owner && !you && <AccessFields id={m.user_id} value={m} disabled={change.isPending} set={({ role, duties }) => change.mutate({ role, duties })} />}
      <Failure error={change.error ?? remove.error} />
    </li>
  );
}

/** A link that works once. After the # so its secret never reaches a server log. */
export function OneTimeLink({ token }: { token: string }) {
  const [copied, setCopied] = useState(false);
  const link = `${location.origin}/join#${token}`;
  return (
    <div role="status" className="space-y-2 rounded-md border border-line bg-well p-3 text-sm">
      <p>Send this link to them yourself. It works once, for 7 days, and is shown only now.</p>
      <input readOnly aria-label="Invitation link" className="field font-mono" value={link} onFocus={(e) => e.target.select()} />
      <button type="button" className="btn-secondary btn-sm" onClick={() => void navigator.clipboard?.writeText(link).then(() => setCopied(true))}>
        {copied ? <Check aria-hidden="true" className="size-4" /> : <Copy aria-hidden="true" className="size-4" />}
        {copied ? "Copied" : "Copy link"}
      </button>
    </div>
  );
}

function Invite() {
  const qc = useQueryClient();
  const [note, setNote] = useState("");
  const [access, setAccess] = useState<Access>({ role: "editor", duties: [] });
  const make = useMutation({
    mutationFn: () => team.invite({ note: note.trim(), ...access }),
    onSuccess: () => {
      setNote("");
      return qc.invalidateQueries({ queryKey: ["team"] });
    },
  });
  return (
    <form
      className="panel space-y-4 p-5"
      onSubmit={(e) => {
        e.preventDefault();
        make.mutate();
      }}
    >
      <h2 className="text-lg font-semibold">Invite someone</h2>
      <label className="block text-sm" htmlFor="who">
        Who is it for?
        <input id="who" className="field" maxLength={80} value={note} onChange={(e) => setNote(e.target.value)} />
      </label>
      <AccessFields id="invite" value={access} set={setAccess} />
      <Failure error={make.error} />
      <button type="submit" className="btn-primary" disabled={!note.trim() || make.isPending}>
        <UserPlus aria-hidden="true" className="size-4" /> Make an invitation link
      </button>
      {make.data && <OneTimeLink key={make.data.token} token={make.data.token} />}
    </form>
  );
}

export function TeamPage() {
  const qc = useQueryClient();
  const me = useQuery({ queryKey: ["me"], queryFn: endpoints.me });
  const list = useQuery({ queryKey: ["team"], queryFn: team.list });
  const withdraw = useMutation({ meta: { success: "Invitation withdrawn", toastError: true }, mutationFn: team.withdraw, onSuccess: () => qc.invalidateQueries({ queryKey: ["team"] }) });
  const owner = me.data?.role === "owner";
  return (
    <section aria-labelledby="team-h" className="space-y-6">
      <header>
        <p className="eyebrow">Administration</p>
        <h1 id="team-h" className="page-title">
          Team
        </h1>
        <p className="mt-1 max-w-3xl text-[15px] text-muted">Who works in this workspace and what each person may do.</p>
      </header>
      <QueryState q={list} what="the team" lines={12} />
      <div className="grid items-start gap-6 xl:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
        {list.data && (
          <ul aria-label="Members" className="panel divide-y divide-line">
            {list.data.members.map((m) => (
              <Member key={m.user_id} m={m} you={m.user_id === me.data?.user_id} owner={owner} />
            ))}
          </ul>
        )}
        {owner ? (
          <div className="space-y-6">
            <Invite />
            {!!list.data?.invitations.length && (
              <section aria-labelledby="open-h" className="panel space-y-3 p-5">
                <h2 id="open-h" className="font-semibold">
                  Waiting to be accepted
                </h2>
                <ul className="divide-y divide-line text-sm">
                  {list.data.invitations.map((i) => (
                    <li key={i.id} className="flex items-center justify-between gap-3 py-2">
                      <span className="min-w-0">
                        <span className="block font-medium break-words">{i.note}</span>
                        <span className="text-muted">
                          {name(i.role)}, until {ist(i.expires_at)}
                        </span>
                      </span>
                      <button type="button" className="btn-secondary btn-sm" aria-label={`Withdraw the invitation for ${i.note}`} disabled={withdraw.isPending} onClick={() => withdraw.mutate(i.id)}>
                        Withdraw
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            )}
          </div>
        ) : (
          <p className="hint">Only a workspace owner can invite people or change their access.</p>
        )}
      </div>
    </section>
  );
}

/** Where an invitation link leads. The person says yes here; opening the link alone changes nothing. */
export function JoinPage() {
  const qc = useQueryClient();
  const go = useNavigate();
  const [token] = useState(takeInvite);
  const join = useMutation({
    meta: { success: "You are connected" },
    mutationFn: () => team.join(token),
    onSuccess: async () => {
      dropInvite();
      await go(offer.data?.creator ? "/my-offers" : "/", { replace: true });
      await qc.resetQueries();
    },
  });
  // Not again after joining: the link works once.
  const offer = useQuery({ queryKey: ["invitation", token], queryFn: () => team.look(token), enabled: !!token && join.isIdle, retry: false });
  return (
    <section aria-labelledby="join-h" className="panel max-w-xl space-y-4 p-6">
      <h1 id="join-h" className="text-2xl font-semibold">
        {!offer.data ? "Invitation" : offer.data.creator ? `Are you ${offer.data.creator}?` : `Join ${offer.data.workspace}?`}
      </h1>
      {!token && <p>Open the whole invitation link again. This address is missing its last part.</p>}
      {token && offer.isPending && (
        <p role="status" className="hint">
          Checking the invitation
        </p>
      )}
      <Failure error={offer.error ?? join.error} />
      {offer.data && (
        <>
          {offer.data.role === null ? (
            <p>
              {offer.data.workspace} wants to send you offers. If you say yes, this account sees the offers for {offer.data.creator} under My offers. It sees nothing else of that workspace.
            </p>
          ) : (
          <p>
            You will be {offer.data.role === "viewer" ? "a" : "an"} {offer.data.role} there{offer.data.duties.length > 0 && `, working as ${offer.data.duties.map((d) => DASHBOARDS[d][0]).join(", ")}`}. Your own workspace stays as it is, and you can switch between them under Account.
          </p>
          )}
          <button type="button" className="btn-primary" disabled={join.isPending} onClick={() => join.mutate()}>
            {offer.data.creator ? "Yes, connect my account" : `Join ${offer.data.workspace}`}
          </button>
        </>
      )}
    </section>
  );
}
