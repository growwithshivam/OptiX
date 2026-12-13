import { defineConfig } from "@neon/config/v1";

// What Opti X runs on Neon. The app's job queue stays on its own PostgreSQL: it polls several times a
// second, which would keep a Neon compute awake all month (docs/adr/0018-neon.md).
export default defineConfig({
  auth: true, // Managed Better Auth: sign-in for Opti X
  buckets: {
    uploads: { access: "private" }, // Creator Studios media, reached only through short-lived signed URLs
  },
  functions: {
    sweepuploads: { name: "Sweep abandoned uploads", source: "./sweep-uploads.ts" },
  },
  triggers: {
    "sweep-uploads-hourly": { type: "schedule", function: "sweepuploads", cron: "17 * * * *" },
  },
  branch: (branch) => (!branch.isDefault && !branch.exists ? { ttl: "7d" } : {}),
});
