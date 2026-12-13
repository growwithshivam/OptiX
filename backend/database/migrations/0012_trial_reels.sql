-- Slice 14b / roadmap R4: Instagram Trial Reels (shown to non-followers first).
-- Only valid for Instagram posts; enforced in publishing::schedule.
ALTER TABLE publishing_queue ADD COLUMN trial boolean NOT NULL DEFAULT false;
