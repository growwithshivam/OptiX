-- Plan §11, V1-a and §3.4: per-item analysis of outliers, watchlist alerts and
-- "report bad data". Rust owns every row; workers only return results.

-- Item analysis (content_analysis/v1), only for outliers, cached per item and prompt version.
ALTER TABLE analysis_runs DROP CONSTRAINT analysis_runs_task_check;
ALTER TABLE analysis_runs ADD CONSTRAINT analysis_runs_task_check
    CHECK (task IN ('topic_label', 'content_analysis', 'opportunity_brief', 'idea_generate'));
ALTER TABLE analysis_runs DROP CONSTRAINT analysis_runs_subject_type_check;
ALTER TABLE analysis_runs ADD CONSTRAINT analysis_runs_subject_type_check
    CHECK (subject_type IN ('content_batch', 'content_item', 'topic', 'idea'));

CREATE TABLE content_analyses (
    content_item_id uuid NOT NULL REFERENCES content_items(id) ON DELETE CASCADE,
    prompt_version  integer NOT NULL,
    workspace_id    uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    run_id          uuid NOT NULL,
    result          jsonb NOT NULL,
    synthetic       boolean NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (content_item_id, prompt_version)
);

-- Alert rules: an opportunity crossing a score with at least a confidence label.
CREATE TABLE alert_rules (
    id             uuid PRIMARY KEY,
    workspace_id   uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    brand_id       uuid REFERENCES brands(id) ON DELETE CASCADE,
    name           text NOT NULL CHECK (length(name) BETWEEN 1 AND 120),
    min_score      double precision NOT NULL CHECK (min_score BETWEEN 0 AND 100),
    min_confidence text NOT NULL DEFAULT 'medium' CHECK (min_confidence IN ('low', 'medium', 'high')),
    enabled        boolean NOT NULL DEFAULT true,
    created_by     uuid REFERENCES users(id),
    created_at     timestamptz NOT NULL DEFAULT now()
);

-- In-app alerts. dedup_key makes evaluation idempotent: one alert per rule and
-- opportunity, per tracked-creator outlier, and per failing source per day.
CREATE TABLE alerts (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    kind         text NOT NULL CHECK (kind IN ('opportunity', 'tracked_outlier', 'source_health')),
    rule_id      uuid REFERENCES alert_rules(id) ON DELETE SET NULL,
    subject_id   uuid NOT NULL,
    title        text NOT NULL,
    body         text NOT NULL,
    link         text NOT NULL,
    dedup_key    text NOT NULL,
    synthetic    boolean NOT NULL DEFAULT false,
    created_at   timestamptz NOT NULL DEFAULT now(),
    read_at      timestamptz,
    UNIQUE (workspace_id, dedup_key)
);
CREATE INDEX alerts_unread ON alerts (workspace_id, created_at DESC) WHERE read_at IS NULL;

-- "Report bad data" on an opportunity or item (plan §3.4). Reviewed by a person.
CREATE TABLE data_reports (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    subject_type text NOT NULL CHECK (subject_type IN ('topic', 'content_item')),
    subject_id   uuid NOT NULL,
    reason       text NOT NULL CHECK (length(reason) BETWEEN 3 AND 1000),
    created_by   uuid REFERENCES users(id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    resolved_at  timestamptz
);
