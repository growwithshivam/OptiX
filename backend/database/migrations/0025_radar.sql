-- Slice VI5 (ADR 0015): the Radar. Items are labelled into topic clusters by a
-- cheap LLM pass; Rust aggregates measured item scores per cluster into
-- versioned trend scores and keeps one opportunity (`topics` row) per creator
-- and cluster. `analysis_runs` is the lease queue for Radar LLM work, with
-- Rust validating every evidence ID a result cites.

CREATE TABLE topic_clusters (
    id                     uuid PRIMARY KEY,
    workspace_id           uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    name                   text NOT NULL CHECK (length(name) BETWEEN 2 AND 120),
    dedup_key              text NOT NULL,
    language               text,
    lifecycle              text NOT NULL DEFAULT 'insufficient' CHECK (lifecycle IN
        ('insufficient', 'emerging', 'accelerating', 'peaking', 'declining', 'evergreen')),
    lifecycle_pending      text,
    lifecycle_streak       integer NOT NULL DEFAULT 0,
    lifecycle_evaluated_at timestamptz,
    created_at             timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, dedup_key)
);
CREATE INDEX topic_clusters_trgm ON topic_clusters USING gin (name gin_trgm_ops);

CREATE TABLE content_topics (
    content_item_id uuid NOT NULL REFERENCES content_items(id) ON DELETE CASCADE,
    cluster_id      uuid NOT NULL REFERENCES topic_clusters(id) ON DELETE CASCADE,
    confidence      double precision NOT NULL CHECK (confidence BETWEEN 0 AND 1),
    relevance       double precision CHECK (relevance BETWEEN 0 AND 10),
    method          text NOT NULL CHECK (method IN ('llm', 'trgm', 'embedding', 'manual')),
    PRIMARY KEY (content_item_id, cluster_id)
);
CREATE INDEX content_topics_cluster ON content_topics (cluster_id);

ALTER TABLE content_items
    ADD COLUMN labelled_at  timestamptz,
    ADD COLUMN label_run_id uuid;
CREATE INDEX content_items_unlabelled ON content_items (workspace_id) WHERE labelled_at IS NULL;

CREATE TABLE trend_scores (
    id              uuid PRIMARY KEY,
    workspace_id    uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    cluster_id      uuid NOT NULL REFERENCES topic_clusters(id) ON DELETE CASCADE,
    brand_id        uuid,
    platform        text NOT NULL,
    window_start    timestamptz NOT NULL,
    window_end      timestamptz NOT NULL,
    score           double precision CHECK (score BETWEEN 0 AND 100),
    confidence      double precision NOT NULL CHECK (confidence BETWEEN 0 AND 1),
    confidence_label text NOT NULL,
    coverage        double precision NOT NULL,
    lifecycle       text NOT NULL,
    components      jsonb NOT NULL,
    n_items         integer NOT NULL,
    scoring_version text NOT NULL,
    computed_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX trend_scores_cluster_time ON trend_scores (cluster_id, computed_at DESC);
CREATE INDEX trend_scores_ws_time ON trend_scores (workspace_id, computed_at DESC);

-- Topics become Radar opportunities. Existing rows stay valid: `score` remains
-- the editorial (LLM) score from discovery; measured fields are NULL until scored.
ALTER TABLE topics
    ADD COLUMN cluster_id        uuid REFERENCES topic_clusters(id) ON DELETE SET NULL,
    ADD COLUMN platform          text,
    ADD COLUMN opportunity_score double precision CHECK (opportunity_score BETWEEN 0 AND 100),
    ADD COLUMN confidence        double precision CHECK (confidence BETWEEN 0 AND 1),
    ADD COLUMN confidence_label  text,
    ADD COLUMN lifecycle         text,
    ADD COLUMN components        jsonb,
    ADD COLUMN scoring_version   text,
    ADD COLUMN evidence_count    integer NOT NULL DEFAULT 0,
    ADD COLUMN angle             text,
    ADD COLUMN explanation       text,
    ADD COLUMN last_collected_at timestamptz,
    ADD COLUMN measured_at       timestamptz;
CREATE INDEX topics_cluster ON topics (cluster_id);

CREATE TABLE analysis_runs (
    id               uuid PRIMARY KEY,
    workspace_id     uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    brand_id         uuid REFERENCES brands(id) ON DELETE CASCADE,
    task             text NOT NULL CHECK (task IN ('topic_label', 'opportunity_brief', 'idea_generate')),
    subject_type     text NOT NULL CHECK (subject_type IN ('content_batch', 'topic', 'idea')),
    subject_id       uuid,
    input            jsonb NOT NULL,
    evidence_ids     text[] NOT NULL DEFAULT '{}',   -- the pack Rust built; results may cite only these
    status           text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'succeeded', 'failed')),
    attempts         integer NOT NULL DEFAULT 0,
    lease_token      uuid,
    lease_expires_at timestamptz,
    run_after        timestamptz NOT NULL DEFAULT now(),
    prompt_id        text NOT NULL,
    prompt_version   integer NOT NULL,
    schema_version   text NOT NULL,
    provider         text,
    model            text,
    result           jsonb,
    cited_ids        text[] NOT NULL DEFAULT '{}',
    cost_minor       bigint NOT NULL DEFAULT 0 CHECK (cost_minor >= 0),
    error            jsonb,
    synthetic        boolean,
    created_by       uuid REFERENCES users(id),
    created_at       timestamptz NOT NULL DEFAULT now(),
    finished_at      timestamptz
);
CREATE INDEX analysis_runs_due ON analysis_runs (run_after) WHERE status IN ('queued', 'running');
CREATE INDEX analysis_runs_subject ON analysis_runs (subject_type, subject_id, created_at DESC);
