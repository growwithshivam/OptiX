-- M06 (slice 10): emergency stops, autonomy levels, digest-bound approval
-- requests and scoped agent memory. See docs/adr/0004-governance.md.

-- One row per workspace, created on demand; absent row = defaults (L2, running).
CREATE TABLE workspace_controls (
    workspace_id   uuid PRIMARY KEY REFERENCES workspaces(id) ON DELETE CASCADE,
    autonomy_level integer NOT NULL DEFAULT 2 CHECK (autonomy_level BETWEEN 0 AND 4),
    emergency_stop boolean NOT NULL DEFAULT false,
    stop_reason    text,
    updated_by     uuid REFERENCES users(id),
    updated_at     timestamptz NOT NULL DEFAULT now()
);

-- Exactly one row: the global stop for every workspace.
CREATE TABLE system_controls (
    id             integer PRIMARY KEY CHECK (id = 1),
    emergency_stop boolean NOT NULL DEFAULT false,
    stop_reason    text,
    updated_at     timestamptz NOT NULL DEFAULT now()
);
INSERT INTO system_controls (id) VALUES (1);

-- A request to approve one exact action. The digest covers the action's content;
-- if the content changes, the request is superseded and a new one is opened.
CREATE TABLE approval_requests (
    id             uuid PRIMARY KEY,
    workspace_id   uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    action         text NOT NULL,
    subject_id     uuid NOT NULL,
    action_digest  text NOT NULL CHECK (action_digest ~ '^[0-9a-f]{64}$'),
    policy_version text NOT NULL,
    summary        text NOT NULL,
    status         text NOT NULL CHECK (status IN ('pending', 'approved', 'rejected', 'superseded')),
    expires_at     timestamptz NOT NULL,
    decided_by     uuid REFERENCES users(id),
    decided_at     timestamptz,
    created_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX approval_requests_pending ON approval_requests(workspace_id, created_at) WHERE status = 'pending';
CREATE INDEX approval_requests_subject ON approval_requests(subject_id);

CREATE TABLE agent_memory (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    scope        text NOT NULL CHECK (scope IN ('workspace', 'agent')),
    scope_id     uuid,
    key          text NOT NULL,
    content      text NOT NULL,
    provenance   jsonb NOT NULL,
    expires_at   timestamptz,
    created_by   uuid REFERENCES users(id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    CHECK ((scope = 'workspace') = (scope_id IS NULL))
);
CREATE INDEX agent_memory_ws ON agent_memory(workspace_id, scope, scope_id);
CREATE INDEX agent_memory_expiry ON agent_memory(expires_at) WHERE expires_at IS NOT NULL;

-- Supervised runs can now wait as proposals (L1) or for a dispatch approval (L2).
ALTER TABLE agent_runs DROP CONSTRAINT agent_runs_status_check;
ALTER TABLE agent_runs ADD CONSTRAINT agent_runs_status_check
    CHECK (status IN ('proposed', 'awaiting_approval', 'active', 'blocked', 'completed', 'cancelled'));
