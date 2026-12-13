-- Slice 15 (master W9–10, upgrade M12, roadmap R5): post analytics with provenance,
-- lead attribution via UTM, and per-brand baselines. See docs/adr/0008-analytics.md.
-- A metric the platform doesn't report is ABSENT from `metrics`, never 0.

CREATE TABLE analytics_snapshots (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    post_id      uuid NOT NULL REFERENCES published_posts(id) ON DELETE CASCADE,
    job_id       uuid NOT NULL REFERENCES content_jobs(id) ON DELETE CASCADE,
    platform     text NOT NULL,
    -- 'window' is reserved in SQL, so the column is snapshot_window.
    snapshot_window text NOT NULL CHECK (snapshot_window IN ('d1', 'd3', 'd7', 'd30')),
    observed_at  timestamptz NOT NULL,
    metrics      jsonb NOT NULL,
    source       text NOT NULL,
    evidence_ref text,
    synthetic    boolean NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (post_id, snapshot_window)
);
CREATE INDEX analytics_snapshots_ws ON analytics_snapshots(workspace_id, snapshot_window);

CREATE TABLE lead_events (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    job_id       uuid REFERENCES content_jobs(id) ON DELETE SET NULL,
    utm_source   text,
    utm_campaign text NOT NULL,
    occurred_at  timestamptz NOT NULL,
    external_ref text NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, external_ref)
);
CREATE INDEX lead_events_job ON lead_events(job_id);
