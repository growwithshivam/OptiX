-- Optivon AIx slice S3: a quality check per agent version. Each case is an ordinary agent run, so the
-- queue, retries, limits and cost ledger already apply.

-- A version that changes what an agent writes waits here until it passes; older rows are in use or were.
ALTER TABLE agent_versions ADD COLUMN released boolean NOT NULL DEFAULT true;

CREATE TABLE agent_checks (
    id               uuid PRIMARY KEY,
    workspace_id     uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    agent_version_id uuid NOT NULL REFERENCES agent_versions(id) ON DELETE CASCADE,
    -- Fingerprint of the cases: scores are compared only when both answered the same ones.
    cases_digest     text NOT NULL,
    total            integer NOT NULL CHECK (total > 0),
    finished         integer NOT NULL DEFAULT 0 CHECK (finished BETWEEN 0 AND total),
    passed           integer NOT NULL DEFAULT 0 CHECK (passed BETWEEN 0 AND finished),
    -- At least one answer was placeholder text, so the score says nothing about writing.
    simulated        boolean NOT NULL DEFAULT false,
    cost_minor       bigint NOT NULL DEFAULT 0,
    created_by       uuid REFERENCES users(id),
    created_at       timestamptz NOT NULL DEFAULT now(),
    finished_at      timestamptz,
    CHECK ((finished = total) = (finished_at IS NOT NULL))
);
CREATE INDEX agent_checks_version ON agent_checks(agent_version_id, created_at DESC);
CREATE UNIQUE INDEX agent_checks_one_open ON agent_checks(agent_version_id) WHERE finished_at IS NULL;

ALTER TABLE skill_runs
    ADD COLUMN check_id     uuid REFERENCES agent_checks(id) ON DELETE CASCADE,
    ADD COLUMN check_case   text,
    ADD COLUMN check_result jsonb,
    ADD CONSTRAINT skill_runs_check_case CHECK ((check_id IS NULL) = (check_case IS NULL));
CREATE UNIQUE INDEX skill_runs_check ON skill_runs(check_id, check_case) WHERE check_id IS NOT NULL;
