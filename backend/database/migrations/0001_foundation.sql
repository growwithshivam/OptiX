-- Week 1–2 foundation: tenancy, jobs, durable task queue, events, ledger, audit.
-- All tenant-owned rows carry workspace_id. Times are timestamptz (UTC).

CREATE TABLE workspaces (
    id          uuid PRIMARY KEY,
    name        text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE users (
    id          uuid PRIMARY KEY,
    email       text NOT NULL UNIQUE,
    display_name text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE memberships (
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    user_id      uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role         text NOT NULL CHECK (role IN ('owner', 'editor', 'viewer')),
    created_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, user_id)
);

-- Bearer tokens for API access (dev/test stand-in until session auth lands).
-- Only the SHA-256 hash of the token is stored.
CREATE TABLE api_tokens (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    user_id      uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_sha256 text NOT NULL UNIQUE,
    created_at   timestamptz NOT NULL DEFAULT now(),
    revoked_at   timestamptz
);

CREATE TABLE brands (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    name         text NOT NULL,
    language     text NOT NULL DEFAULT 'en',
    audience     text NOT NULL DEFAULT '',
    voice        text NOT NULL DEFAULT '',
    style        text NOT NULL DEFAULT '',
    policy       jsonb NOT NULL DEFAULT '{}',
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, id)
);

CREATE TABLE content_jobs (
    id            uuid PRIMARY KEY,
    workspace_id  uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    brand_id      uuid NOT NULL,
    topic         text NOT NULL,
    format        text NOT NULL,
    language      text NOT NULL,
    target_seconds integer NOT NULL CHECK (target_seconds BETWEEN 15 AND 180),
    platforms     text[] NOT NULL DEFAULT '{}',
    status        text NOT NULL CHECK (status IN (
                    'DRAFT','RESEARCH','SCRIPT','STORYBOARD','ASSETS','RENDER','QC',
                    'AWAITING_APPROVAL','APPROVED','SCHEDULED','PUBLISHED',
                    'FAILED','CANCELLED','REVISION_REQUIRED','PUBLISH_UNKNOWN')),
    version       integer NOT NULL DEFAULT 1,
    artifact_hash text,
    budget_minor  bigint NOT NULL CHECK (budget_minor >= 0),
    currency      text NOT NULL DEFAULT 'INR',
    simulate      jsonb,
    error         jsonb,
    created_by    uuid REFERENCES users(id),
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (workspace_id, brand_id) REFERENCES brands(workspace_id, id)
);
CREATE INDEX content_jobs_ws_created ON content_jobs(workspace_id, created_at DESC);
CREATE INDEX content_jobs_ws_status ON content_jobs(workspace_id, status);

CREATE TABLE tasks (
    id              uuid PRIMARY KEY,
    workspace_id    uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    job_id          uuid NOT NULL REFERENCES content_jobs(id) ON DELETE CASCADE,
    stage           text NOT NULL,
    capability      text NOT NULL CHECK (capability IN ('ai', 'media')),
    status          text NOT NULL DEFAULT 'queued'
                    CHECK (status IN ('queued','running','succeeded','failed','cancelled')),
    input           jsonb NOT NULL DEFAULT '{}',
    output          jsonb,
    error           jsonb,
    attempt         integer NOT NULL DEFAULT 0,
    max_attempts    integer NOT NULL DEFAULT 3,
    run_after       timestamptz NOT NULL DEFAULT now(),
    lease_until     timestamptz,
    lease_token     uuid,
    worker_id       text,
    idempotency_key text NOT NULL UNIQUE,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    completed_at    timestamptz
);
CREATE INDEX tasks_ready ON tasks(capability, run_after) WHERE status = 'queued';
CREATE INDEX tasks_leased ON tasks(lease_until) WHERE status = 'running';
CREATE INDEX tasks_job ON tasks(job_id, created_at);

-- Append-only job event log; doubles as the SSE source and a future outbox.
CREATE TABLE job_events (
    id           bigserial PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    job_id       uuid NOT NULL REFERENCES content_jobs(id) ON DELETE CASCADE,
    task_id      uuid,
    event_type   text NOT NULL,
    payload      jsonb NOT NULL DEFAULT '{}',
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX job_events_job ON job_events(job_id, id);

CREATE TABLE approvals (
    id            uuid PRIMARY KEY,
    workspace_id  uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    job_id        uuid NOT NULL REFERENCES content_jobs(id) ON DELETE CASCADE,
    version       integer NOT NULL,
    artifact_hash text NOT NULL,
    actor         uuid NOT NULL REFERENCES users(id),
    decision      text NOT NULL CHECK (decision IN ('approved', 'rejected')),
    created_at    timestamptz NOT NULL DEFAULT now()
);

-- Immutable ledger. kind: reservation | actual | release. Amounts in minor units.
CREATE TABLE usage_ledger (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    job_id       uuid REFERENCES content_jobs(id) ON DELETE CASCADE,
    task_id      uuid REFERENCES tasks(id) ON DELETE CASCADE,
    kind         text NOT NULL CHECK (kind IN ('reservation', 'actual', 'release')),
    provider     text NOT NULL,
    units        double precision NOT NULL DEFAULT 0,
    amount_minor bigint NOT NULL,
    currency     text NOT NULL DEFAULT 'INR',
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX usage_ledger_ws_time ON usage_ledger(workspace_id, created_at);
CREATE UNIQUE INDEX usage_ledger_task_actual ON usage_ledger(task_id) WHERE kind = 'actual';

CREATE TABLE audit_events (
    id           uuid PRIMARY KEY,
    workspace_id uuid REFERENCES workspaces(id) ON DELETE CASCADE,
    actor        text NOT NULL,
    action       text NOT NULL,
    entity       text NOT NULL,
    entity_id    uuid,
    metadata     jsonb NOT NULL DEFAULT '{}',
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX audit_events_ws_time ON audit_events(workspace_id, created_at);
