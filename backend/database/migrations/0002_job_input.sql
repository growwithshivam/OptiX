-- Week 3: persist the full task input (job params + brand profile snapshot) on the
-- job so every stage receives the same brand voice the job was created with.
ALTER TABLE content_jobs ADD COLUMN input jsonb NOT NULL DEFAULT '{}';
