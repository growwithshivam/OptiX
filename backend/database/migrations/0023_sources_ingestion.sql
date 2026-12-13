-- Slice VI1 (ADR 0014): viral intelligence ingestion. A source registry with
-- leases (Rust schedules, the ingest-worker collects), external content with its
-- provenance, and timestamped metric snapshots where NULL means "not reported".
CREATE EXTENSION IF NOT EXISTS pg_trgm;

CREATE TABLE sources (
    id               uuid PRIMARY KEY,
    workspace_id     uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    brand_id         uuid REFERENCES brands(id) ON DELETE CASCADE,  -- NULL = serves every creator
    connector        text NOT NULL CHECK (connector IN ('mock', 'youtube_data', 'vidiq', 'web')),
    source_type      text NOT NULL CHECK (source_type IN ('search', 'channel', 'playlist', 'page', 'feed')),
    source_key       text NOT NULL CHECK (length(source_key) BETWEEN 1 AND 500),
    display_name     text NOT NULL CHECK (length(display_name) BETWEEN 1 AND 200),
    canonical_url    text,
    configuration    jsonb NOT NULL DEFAULT '{}',
    permitted_use    text NOT NULL DEFAULT '',
    reliability      double precision NOT NULL DEFAULT 0.7 CHECK (reliability BETWEEN 0 AND 1),
    enabled          boolean NOT NULL DEFAULT false,
    interval_minutes integer NOT NULL DEFAULT 1440 CHECK (interval_minutes BETWEEN 15 AND 10080),
    next_run_at      timestamptz NOT NULL DEFAULT now(),
    lease_token      uuid,
    lease_until      timestamptz,
    backoff_until    timestamptz,
    consecutive_failures integer NOT NULL DEFAULT 0,
    last_run_at      timestamptz,
    created_by       uuid REFERENCES users(id),
    created_at       timestamptz NOT NULL DEFAULT now(),
    -- An enabled source must point at its recorded terms review.
    CHECK (NOT enabled OR length(permitted_use) > 0),
    UNIQUE (workspace_id, connector, source_type, source_key)
);
CREATE INDEX sources_due ON sources (next_run_at) WHERE enabled;

CREATE TABLE ingestion_runs (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    source_id    uuid NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    kind         text NOT NULL CHECK (kind IN ('collect', 'snapshot')),
    status       text NOT NULL CHECK (status IN ('running', 'succeeded', 'degraded', 'failed', 'expired')),
    lease_token  uuid NOT NULL,
    started_at   timestamptz NOT NULL DEFAULT now(),
    finished_at  timestamptz,
    seen         integer NOT NULL DEFAULT 0,
    saved        integer NOT NULL DEFAULT 0,
    deduplicated integer NOT NULL DEFAULT 0,
    rejected     integer NOT NULL DEFAULT 0,
    snapshots    integer NOT NULL DEFAULT 0,
    quota_units  integer NOT NULL DEFAULT 0,
    error        jsonb,
    synthetic    boolean NOT NULL
);
CREATE INDEX ingestion_runs_source ON ingestion_runs (source_id, started_at DESC);
CREATE INDEX ingestion_runs_ws ON ingestion_runs (workspace_id, started_at DESC);

CREATE TABLE external_creators (
    id            uuid PRIMARY KEY,
    workspace_id  uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    platform      text NOT NULL CHECK (platform IN ('youtube', 'instagram', 'tiktok', 'web')),
    external_id   text NOT NULL,
    handle        text,
    display_name  text,
    profile_url   text,
    followers     bigint CHECK (followers >= 0),
    tracked       boolean NOT NULL DEFAULT false,
    metadata      jsonb NOT NULL DEFAULT '{}',
    first_seen_at timestamptz NOT NULL DEFAULT now(),
    refreshed_at  timestamptz NOT NULL DEFAULT now(),
    synthetic     boolean NOT NULL,
    UNIQUE (workspace_id, platform, external_id)
);

CREATE TABLE content_items (
    id                    uuid PRIMARY KEY,
    workspace_id          uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    source_id             uuid NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    platform              text NOT NULL CHECK (platform IN ('youtube', 'instagram', 'tiktok', 'web')),
    external_id           text,
    canonical_url         text NOT NULL,
    url_hash              text NOT NULL,
    creator_id            uuid REFERENCES external_creators(id) ON DELETE SET NULL,
    title                 text,
    description           text,
    published_at          timestamptz,
    duration_seconds      integer CHECK (duration_seconds >= 0),
    format                text CHECK (format IN ('short', 'long', 'reel', 'article', 'other')),
    language              text,
    region                text,
    raw_fields            jsonb NOT NULL DEFAULT '{}',
    extraction_confidence double precision CHECK (extraction_confidence BETWEEN 0 AND 1),
    permitted_use         text NOT NULL,
    first_seen_at         timestamptz NOT NULL DEFAULT now(),
    last_seen_at          timestamptz NOT NULL DEFAULT now(),
    refreshed_at          timestamptz NOT NULL DEFAULT now(),
    next_snapshot_at      timestamptz,
    snapshot_lease_token  uuid,
    snapshot_lease_until  timestamptz,
    synthetic             boolean NOT NULL
);
CREATE UNIQUE INDEX content_items_ext ON content_items (workspace_id, platform, external_id)
    WHERE external_id IS NOT NULL;
CREATE UNIQUE INDEX content_items_url ON content_items (workspace_id, source_id, url_hash)
    WHERE external_id IS NULL;
CREATE INDEX content_items_pub ON content_items (workspace_id, platform, published_at DESC);
CREATE INDEX content_items_creator ON content_items (creator_id, published_at DESC);
CREATE INDEX content_items_due ON content_items (next_snapshot_at) WHERE next_snapshot_at IS NOT NULL;

CREATE TABLE content_metric_snapshots (
    id              uuid PRIMARY KEY,
    workspace_id    uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    content_item_id uuid NOT NULL REFERENCES content_items(id) ON DELETE CASCADE,
    captured_at     timestamptz NOT NULL,
    run_id          uuid REFERENCES ingestion_runs(id) ON DELETE SET NULL,
    -- NULL = the platform didn't report it; 0 = an observed zero.
    views           bigint CHECK (views >= 0),
    likes           bigint CHECK (likes >= 0),
    comments        bigint CHECK (comments >= 0),
    shares          bigint CHECK (shares >= 0),
    saves           bigint CHECK (saves >= 0),
    source_metrics  jsonb NOT NULL DEFAULT '{}',
    corrected       boolean NOT NULL DEFAULT false,
    UNIQUE (content_item_id, captured_at)
);
CREATE INDEX cms_item_time ON content_metric_snapshots (content_item_id, captured_at);
