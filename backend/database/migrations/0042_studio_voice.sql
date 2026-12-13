-- ADR 0029: voice-overs in Creator Studios, and how each creator pays for them.
-- Additive only. A creator without a plan keeps every free tool; only paid work asks for one.
ALTER TABLE memberships
    -- 'budget': paid work stops at the creator's own monthly limit. 'payg': no limit, they pay for what they use.
    ADD COLUMN studio_plan         text CHECK (studio_plan IN ('budget', 'payg')),
    ADD COLUMN studio_budget_minor bigint CHECK (studio_budget_minor > 0),
    -- The version of the Creator Studios terms this person accepted, and when. audit_events keeps every change.
    ADD COLUMN studio_terms        text,
    ADD COLUMN studio_terms_at     timestamptz,
    ADD CONSTRAINT memberships_studio_budget
        CHECK ((studio_plan IS NOT DISTINCT FROM 'budget') = (studio_budget_minor IS NOT NULL)),
    ADD CONSTRAINT memberships_studio_accepted
        CHECK (studio_plan IS NULL OR (studio_terms IS NOT NULL AND studio_terms_at IS NOT NULL));

-- Spending under a creator's own plan. These rows do not count towards the workspace's monthly cap.
-- No foreign keys: the cost stays on record when the project, the run or the person is removed.
ALTER TABLE usage_ledger
    ADD COLUMN studio_user uuid,
    ADD COLUMN studio_run  uuid,
    ADD CONSTRAINT usage_ledger_studio CHECK ((studio_user IS NULL) = (studio_run IS NULL));
-- One reservation, one release and one actual cost for each run, however often a step is repeated.
CREATE UNIQUE INDEX usage_ledger_studio_run ON usage_ledger(studio_run, kind) WHERE studio_run IS NOT NULL;
CREATE INDEX usage_ledger_studio_user ON usage_ledger(workspace_id, studio_user, created_at) WHERE studio_user IS NOT NULL;
