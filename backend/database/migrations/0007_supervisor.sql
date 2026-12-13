-- M05 (slice 9): supervisor runs, immutable plan versions and DAG nodes.
-- See docs/adr/0003-supervisor.md.

CREATE TABLE agent_runs (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    brand_id     uuid NOT NULL,
    objective    text NOT NULL,
    status       text NOT NULL CHECK (status IN ('active', 'blocked', 'completed', 'cancelled')),
    plan_version integer NOT NULL DEFAULT 1,
    max_parallel integer NOT NULL CHECK (max_parallel BETWEEN 1 AND 10),
    platforms    text[] NOT NULL DEFAULT '{}',
    last_error   text,
    created_by   uuid NOT NULL REFERENCES users(id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (workspace_id, brand_id) REFERENCES brands(workspace_id, id)
);
CREATE INDEX agent_runs_live ON agent_runs(updated_at) WHERE status IN ('active', 'blocked');
CREATE INDEX agent_runs_ws ON agent_runs(workspace_id, created_at DESC);

-- Immutable history: a replan inserts version N+1 and never edits earlier rows.
CREATE TABLE plan_versions (
    id         uuid PRIMARY KEY,
    run_id     uuid NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    version    integer NOT NULL,
    reason     text NOT NULL,
    nodes      jsonb NOT NULL,
    created_by uuid REFERENCES users(id),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (run_id, version)
);

CREATE TABLE plan_nodes (
    id             uuid PRIMARY KEY,
    run_id         uuid NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    plan_version   integer NOT NULL,
    key            text NOT NULL,
    topic          text NOT NULL,
    target_seconds integer NOT NULL,
    depends_on     text[] NOT NULL DEFAULT '{}',
    status         text NOT NULL CHECK (status IN ('pending', 'running', 'succeeded', 'failed', 'cancelled')),
    job_id         uuid REFERENCES content_jobs(id),
    created_at     timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now(),
    UNIQUE (run_id, plan_version, key)
);
CREATE INDEX plan_nodes_job ON plan_nodes(job_id);
