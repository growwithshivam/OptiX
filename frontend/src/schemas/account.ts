import { z } from "zod";
import type { AccountType } from "../api/client";

export const ACCOUNT_TYPES: { value: AccountType; label: string; about: string }[] = [
  { value: "creator", label: "Creator", about: "Your own channel" },
  { value: "business", label: "Brand", about: "Business" },
  { value: "agency", label: "Agency", about: "Multiple clients" },
  { value: "freelancer", label: "Freelancer", about: "Solo pro" },
  { value: "local", label: "Local", about: "Local business" },
];

const email = z.string().trim().toLowerCase().pipe(z.email("Enter a valid email address."));
const password = z.string().min(8, "Use at least 8 characters.").max(128, "Use at most 128 characters.");
const name = z.string().trim().min(1, "Enter your name.").max(80, "Keep your name under 80 characters.");
const code = z.string().trim().regex(/^\d{6}$/, "Enter the 6-digit code from the email.");

export const signInForm = z.object({ email, password: z.string().min(1, "Enter your password."), remember: z.boolean() });
export const registerForm = z.object({ name, email, password, account_type: z.enum(["creator", "business", "agency", "freelancer", "local"], "Choose one.") });
export const codeForm = z.object({ code });
export const emailForm = z.object({ email });
export const resetForm = z.object({ code, password });
export const profileForm = z.object({ name });
export const passwordForm = z.object({ current: z.string().min(1, "Enter your current password."), next: password });
