-- Slice 13 (master W9–10, upgrade M08): topic discovery and the content calendar.
-- See docs/adr/0006-discovery-calendar.md.

-- Per-brand discovery schedule. Rust leases due brands to a worker (one at a time).
CREATE TABLE brand_discovery (
    brand_id     uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    enabled      boolean NOT NULL DEFAULT true,
    next_run_at  timestamptz NOT NULL DEFAULT now(),
    lease_token  uuid,
    lease_until  timestamptz,
    last_run_at  timestamptz,
    FOREIGN KEY (workspace_id, brand_id) REFERENCES brands(workspace_id, id) ON DELETE CASCADE
);

-- Deduplicated topic ideas. `dedup_key` is computed by Rust, never trusted from a worker.
CREATE TABLE topics (
    id            uuid PRIMARY KEY,
    workspace_id  uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    brand_id      uuid NOT NULL,
    title         text NOT NULL,
    dedup_key     text NOT NULL,
    sources       jsonb NOT NULL DEFAULT '[]',
    scores        jsonb NOT NULL,
    score         double precision NOT NULL CHECK (score BETWEEN 0 AND 100),
    rationale     text NOT NULL DEFAULT '',
    synthetic     boolean NOT NULL,
    status        text NOT NULL DEFAULT 'new' CHECK (status IN ('new', 'planned', 'rejected', 'used')),
    discovered_at timestamptz NOT NULL DEFAULT now(),
    last_seen_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, brand_id, dedup_key),
    FOREIGN KEY (workspace_id, brand_id) REFERENCES brands(workspace_id, id) ON DELETE CASCADE
);
CREATE INDEX topics_best ON topics(workspace_id, brand_id, status, score DESC);

CREATE TABLE calendar_entries (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    brand_id     uuid NOT NULL,
    topic_id     uuid NOT NULL REFERENCES topics(id) ON DELETE CASCADE,
    slot_date    date NOT NULL,
    status       text NOT NULL DEFAULT 'planned' CHECK (status IN ('planned', 'in_production')),
    job_id       uuid REFERENCES content_jobs(id),
    planned_by   text NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, brand_id, slot_date),
    UNIQUE (topic_id)
);
CREATE INDEX calendar_entries_range ON calendar_entries(workspace_id, slot_date);
