import { z } from "zod";

/** A new creator. The limits mirror the API (backend/services/core-api/src/creators.rs), so a refusal shows before sending. */
export const newCreator = z.object({
  name: z.string().trim().min(1, "Give the creator a name.").max(80, "Keep the name under 80 characters."),
  // A leading @ is dropped; empty means no handle.
  handle: z
    .string()
    .trim()
    .transform((h) => h.replace(/^@/, ""))
    .refine((h) => h === "" || /^[A-Za-z0-9._]{1,30}$/.test(h), "Use up to 30 letters, digits, dots or underscores."),
  creator_type: z.string(),
  niche: z.string().trim().max(120, "Keep the niche under 120 characters."),
  audience: z.string().trim().max(500, "Keep this under 500 characters."),
  voice: z.string().trim().max(500, "Keep this under 500 characters."),
  style: z.string().trim().max(500, "Keep this under 500 characters."),
});

export type NewCreatorForm = z.input<typeof newCreator>;
export type NewCreator = z.output<typeof newCreator>;
