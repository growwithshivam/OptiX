import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";

/** Join class names; a later Tailwind class wins over an earlier one for the same property. */
export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

/** An http(s) URL from untrusted data, or undefined; blocks javascript: and data: links. */
export function safeHref(u: unknown): string | undefined {
  return typeof u === "string" && /^https?:\/\//i.test(u) ? u : undefined;
}

/** A web address short enough to stand in for a missing title: "example.com/blog/how-we-automated…". */
export function shortLink(url: string): string {
  const s = url.replace(/^https?:\/\/(www\.)?/i, "");
  if (s.length <= 60) return s;
  const path = s.replace(/[?#].*$/, "");
  return path.length <= 60 ? path : `${path.slice(0, 59)}…`;
}

const languages = new Intl.DisplayNames(["en"], { type: "language" });
/** "hi" to "Hindi". */
export const languageName = (code: string) => languages.of(code) ?? code;
