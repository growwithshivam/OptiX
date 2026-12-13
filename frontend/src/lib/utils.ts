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

const languages = new Intl.DisplayNames(["en"], { type: "language" });
/** "hi" to "Hindi". */
export const languageName = (code: string) => languages.of(code) ?? code;
