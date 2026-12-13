-- M04 (slice 8): versioned agent registry; tasks pin the agent version that runs them.
-- See docs/adr/0002-agent-registry.md.

CREATE TABLE agents (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    slug         text NOT NULL CHECK (slug ~ '^[a-z][a-z0-9-]{1,47}$'),
    name         text NOT NULL,
    created_by   uuid REFERENCES users(id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, slug),
    UNIQUE (workspace_id, id)
);

-- Immutable: a change is a new row with version + 1. Rows are never updated.
CREATE TABLE agent_versions (
    id                uuid PRIMARY KEY,
    workspace_id      uuid NOT NULL,
    agent_id          uuid NOT NULL,
    version           integer NOT NULL CHECK (version >= 1),
    stages            text[] NOT NULL CHECK (cardinality(stages) >= 1),
    capability        text NOT NULL CHECK (capability IN ('ai', 'media')),
    allowed_tools     text[] NOT NULL,
    prompt_versions   jsonb NOT NULL DEFAULT '{}',
    timeout_seconds   integer NOT NULL CHECK (timeout_seconds BETWEEN 1 AND 3600),
    cost_limit_minor  bigint NOT NULL CHECK (cost_limit_minor >= 0),
    concurrency_limit integer NOT NULL CHECK (concurrency_limit BETWEEN 1 AND 64),
    enabled           boolean NOT NULL,
    created_by        uuid REFERENCES users(id),
    created_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (agent_id, version),
    FOREIGN KEY (workspace_id, agent_id) REFERENCES agents(workspace_id, id) ON DELETE CASCADE
);
CREATE INDEX agent_versions_latest ON agent_versions(agent_id, version DESC);

ALTER TABLE tasks ADD COLUMN agent_version_id uuid REFERENCES agent_versions(id);
CREATE INDEX tasks_running_by_agent ON tasks(agent_version_id) WHERE status = 'running';
