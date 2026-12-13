-- Slices E1–E3 (ADR 0012): runs of skill agents (converted Instagram and YouTube
-- skills, Khusha, Tony, Editor Guard). A run is not tied to a content job, so it
-- gets its own small lease queue instead of `tasks` (whose job_id is NOT NULL).
CREATE TABLE skill_runs (
    id               uuid PRIMARY KEY,
    workspace_id     uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    skill            text NOT NULL,
    capability       text NOT NULL CHECK (capability IN ('ai', 'media')),
    agent_version_id uuid NOT NULL REFERENCES agent_versions(id),
    input            jsonb NOT NULL,
    -- Editor Guard's pre-dispatch verdict for editor runs; NULL for other skills.
    guard            jsonb,
    status           text NOT NULL DEFAULT 'queued'
                     CHECK (status IN ('queued', 'running', 'succeeded', 'failed')),
    output           jsonb,
    error            jsonb,
    attempts         integer NOT NULL DEFAULT 0,
    lease_token      uuid,
    lease_expires_at timestamptz,
    run_after        timestamptz NOT NULL DEFAULT now(),
    cost_minor       bigint NOT NULL DEFAULT 0,
    created_by       uuid REFERENCES users(id),
    created_at       timestamptz NOT NULL DEFAULT now(),
    started_at       timestamptz,
    finished_at      timestamptz
);
CREATE INDEX skill_runs_ws_time ON skill_runs(workspace_id, created_at DESC);
CREATE INDEX skill_runs_open ON skill_runs(capability, created_at) WHERE status IN ('queued', 'running');
