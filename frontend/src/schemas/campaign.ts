import { z } from "zod";
import { INDUSTRIES, type Industry } from "../lib/industries";

const text = (what: string, max: number) => z.string().trim().min(1, `Enter ${what}.`).max(max, `Keep this under ${max} characters.`);

/** Rupees as typed, for example 25,000 or 649.50, to paise. */
export const paise = (v: string) => (/^\d+(\.\d{1,2})?$/.test(v.replace(/[,\s₹]/g, "")) ? Math.round(Number(v.replace(/[,\s₹]/g, "")) * 100) : NaN);
export const words = (v: string) => v.split(/[,\n]/).map((x) => x.trim()).filter(Boolean);

export const campaignForm = z.object({
  name: text("a name", 120),
  brand_id: z.string().min(1, "Choose the brand."),
  industry: z.enum(Object.keys(INDUSTRIES) as [Industry, ...Industry[]], "Choose the industry."),
  product: text("the product", 300),
  goal: text("what the campaign should achieve", 1000),
  audience: z.string().trim().max(500, "Keep this under 500 characters."),
  platform: z.enum(["instagram", "youtube", "facebook"]),
  places: z.string().refine((v) => words(v).length <= 20, "Name at most 20 places."),
  budget: z.string().refine((v) => paise(v) >= 100, "Enter the budget in rupees."),
});
