import { ApiError } from "./client";

/**
 * Sign-in calls (ADR 0018). Neon Auth (Better Auth) answers them through our own origin at
 * /api/auth, so the session is an HttpOnly cookie. Scripts cannot read the cookie, but the calls below
 * that list sessions answer with the same key. The Content-Security-Policy keeps foreign scripts out.
 */
const TEXT: Record<string, string> = {
  INVALID_EMAIL_OR_PASSWORD: "That email and password do not match an account.",
  INVALID_OTP: "That code is not right. Check the email and try again.",
  OTP_EXPIRED: "That code has expired. Ask for a new one.",
  TOO_MANY_ATTEMPTS: "Too many wrong codes. Ask for a new one.",
  INVALID_PASSWORD: "Your current password is not right.",
  PASSWORD_TOO_SHORT: "Use at least 8 characters.",
  PASSWORD_TOO_LONG: "Use at most 128 characters.",
  INVALID_ORIGIN: "Sign-in is not allowed from this address. Open the app at its usual address.",
};

async function auth<T = unknown>(path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const res = await fetch(`/api/auth${path}`, {
    signal,
    method: body === undefined ? "GET" : "POST",
    ...(body === undefined ? {} : { headers: { "content-type": "application/json" }, body: JSON.stringify(body) }),
  });
  if (res.ok) return (await res.json()) as T;
  const e = (await res.json().catch(() => null)) as { code?: string; message?: string } | null;
  const code = e?.code ?? "auth_error";
  const message =
    TEXT[code] ??
    (res.status === 429
      ? "Too many tries. Wait a minute, then try again."
      : res.status === 404 || res.status >= 500
        ? "Sign-in is not available right now. Try again in a moment."
        : (e?.message ?? "Something went wrong. Try again."));
  throw new ApiError(res.status, code, message);
}

export type Session = { id: string; token: string; userAgent: string | null; ipAddress: string | null; updatedAt: string };

export const authApi = {
  signIn: (email: string, password: string, rememberMe: boolean) => auth("/sign-in/email", { email, password, rememberMe }),
  signUp: (name: string, email: string, password: string) => auth("/sign-up/email", { name, email, password }),
  sendCode: (email: string) => auth("/email-otp/send-verification-otp", { email, type: "email-verification" }),
  verifyEmail: (email: string, otp: string) => auth("/email-otp/verify-email", { email, otp }),
  requestReset: (email: string) => auth("/email-otp/request-password-reset", { email }),
  resetPassword: (email: string, otp: string, password: string) => auth("/email-otp/reset-password", { email, otp, password }),
  signOut: () => auth("/sign-out", {}),
  rename: (name: string) => auth("/update-user", { name }),
  changePassword: (currentPassword: string, newPassword: string) =>
    auth("/change-password", { currentPassword, newPassword, revokeOtherSessions: true }),
  current: (signal?: AbortSignal) => auth<{ session: { token: string } } | null>("/get-session", undefined, signal),
  sessions: (signal?: AbortSignal) => auth<Session[]>("/list-sessions", undefined, signal),
  endSession: (token: string) => auth("/revoke-session", { token }),
  endOtherSessions: () => auth("/revoke-other-sessions", {}),
};

/** Where to go after signing in: only a path inside this app, never another site. */
export function safeNext(next: string | null): string {
  return next && /^\/(?![/\\])/.test(next) && !/^\/(login|register|forgot-password)\b/.test(next) ? next : "/";
}

/** A workspace token saved by an earlier version of this page. It is only ever used to connect that workspace to an account. */
const OLD_TOKEN = "contentos.apiToken";
export const oldToken = () => localStorage.getItem(OLD_TOKEN) ?? "";
export const forgetOldToken = () => localStorage.removeItem(OLD_TOKEN);
