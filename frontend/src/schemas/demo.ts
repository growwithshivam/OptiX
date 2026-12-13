import { z } from "zod";
import { INDUSTRIES, type Industry } from "../lib/industries";

const text = (what: string, max: number) => z.string().trim().min(1, `Enter ${what}.`).max(max, `Keep this under ${max} characters.`);

export const demoForm = z.object({
  name: text("your name", 80),
  email: z.string().trim().toLowerCase().pipe(z.email("Enter a valid email address.")),
  company: text("your company or channel", 120),
  industry: z.enum(Object.keys(INDUSTRIES) as [Industry, ...Industry[]], "Choose your industry."),
  goal: text("what you want to achieve", 1000),
  consent: z.literal(true, "Agree to be contacted, or we cannot answer."),
});
