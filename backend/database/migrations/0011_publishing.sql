-- Slice 14 (master W7–8, upgrade M11): publishing with mock channels only.
-- See docs/adr/0007-publishing.md. Live channels are refused until OAuth is approved.

CREATE TABLE channel_accounts (
    id            uuid PRIMARY KEY,
    workspace_id  uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    platform      text NOT NULL CHECK (platform IN ('youtube', 'instagram', 'linkedin', 'facebook')),
    label         text NOT NULL,
    mode          text NOT NULL CHECK (mode IN ('mock', 'live')),
    -- Test hook for the mock adapter: how the fake platform answers.
    mock_behavior text NOT NULL DEFAULT 'ok'
                  CHECK (mock_behavior IN ('ok', 'ambiguous_then_found', 'ambiguous_then_missing', 'fail')),
    created_by    uuid REFERENCES users(id),
    created_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, id)
);

CREATE TABLE publishing_queue (
    id            uuid PRIMARY KEY,
    workspace_id  uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    job_id        uuid NOT NULL REFERENCES content_jobs(id) ON DELETE CASCADE,
    job_version   integer NOT NULL,
    artifact_hash text NOT NULL,
    platform      text NOT NULL,
    account_id    uuid NOT NULL,
    scheduled_at  timestamptz NOT NULL,
    status        text NOT NULL CHECK (status IN ('queued', 'publishing', 'unknown', 'published', 'failed', 'cancelled')),
    -- Stable idempotency key sent to the platform; reconciliation looks it up.
    operation_id  uuid NOT NULL UNIQUE,
    attempts      integer NOT NULL DEFAULT 0,
    last_error    text,
    created_by    uuid REFERENCES users(id),
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (workspace_id, account_id) REFERENCES channel_accounts(workspace_id, id)
);
-- One live (not cancelled/failed) post per job and platform.
CREATE UNIQUE INDEX publishing_queue_one_per_platform ON publishing_queue(job_id, platform)
    WHERE status NOT IN ('cancelled', 'failed');
CREATE INDEX publishing_queue_due ON publishing_queue(scheduled_at) WHERE status IN ('queued', 'unknown');

CREATE TABLE published_posts (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    queue_id     uuid NOT NULL UNIQUE REFERENCES publishing_queue(id) ON DELETE CASCADE,
    job_id       uuid NOT NULL REFERENCES content_jobs(id) ON DELETE CASCADE,
    platform     text NOT NULL,
    external_id  text NOT NULL,
    url          text NOT NULL,
    synthetic    boolean NOT NULL,
    published_at timestamptz NOT NULL
);

-- The mock "remote platform": posts keyed by operation id (idempotent like a real API).
CREATE TABLE mock_platform_posts (
    operation_id uuid PRIMARY KEY,
    platform     text NOT NULL,
    external_id  text NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now()
);
