-- Slice U1b: a skill-agent run belongs to the creator it was made for, so runs
-- can be listed per creator. NULL for runs made without one and for older runs.
ALTER TABLE skill_runs ADD COLUMN brand_id uuid REFERENCES brands(id) ON DELETE SET NULL;
CREATE INDEX skill_runs_brand ON skill_runs(brand_id, created_at DESC) WHERE brand_id IS NOT NULL;
