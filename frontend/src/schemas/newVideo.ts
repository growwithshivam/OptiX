import { z } from "zod";

export const PLATFORMS = ["youtube", "instagram", "linkedin", "facebook"] as const;

/** What a person fills in to start a video. The limits mirror the API contract, so a refusal shows before sending. */
export const newVideo = z.object({
  topic: z.string().trim().min(3, "A topic needs at least 3 characters.").max(200, "Keep the topic under 200 characters."),
  target_seconds: z
    .number({ error: "Enter the length in seconds." })
    .int("Use whole seconds.")
    .min(15, "Between 15 and 180 seconds.")
    .max(180, "Between 15 and 180 seconds."),
  language: z.enum(["en", "hi"]),
  platforms: z.array(z.enum(PLATFORMS)),
  style_kit_id: z.string(),
});

export type NewVideo = z.infer<typeof newVideo>;
