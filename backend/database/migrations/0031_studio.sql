-- Creator Studios (ADR 0019): projects people edit in the browser, and the files they upload for them.
-- Files live in private object storage; these rows hold their keys.
CREATE TABLE studio_projects (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    created_by   uuid REFERENCES users(id) ON DELETE SET NULL,
    title        text NOT NULL,
    kind         text NOT NULL CHECK (kind IN ('viral', 'youtube', 'reels', 'podcast', 'talking', 'custom')),
    -- The whole edit: clips, captions and style. The only copy; nothing else stores the timeline.
    composition  jsonb NOT NULL,
    -- Goes up with every save. A save must name the revision it started from.
    rev          integer NOT NULL DEFAULT 1,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX studio_projects_ws ON studio_projects(workspace_id, updated_at DESC);

CREATE TABLE studio_assets (
    id            uuid PRIMARY KEY,
    workspace_id  uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    project_id    uuid NOT NULL REFERENCES studio_projects(id) ON DELETE CASCADE,
    filename      text NOT NULL,
    mime          text NOT NULL,
    bytes         bigint NOT NULL CHECK (bytes > 0),
    status        text NOT NULL DEFAULT 'uploading' CHECK (status IN ('uploading', 'processing', 'ready')),
    -- A duplicated project shares the stored files, so one key can appear on several rows.
    storage_key   text NOT NULL,
    play_key      text, -- H.264 copy, only when browsers cannot play the original
    thumb_key     text,
    duration_ms   integer,
    width         integer,
    height        integer,
    fps           real,
    has_audio     boolean,
    peaks         jsonb, -- waveform, 0-100 per step
    transcript    jsonb,
    created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX studio_assets_project ON studio_assets(project_id, created_at);
CREATE INDEX studio_assets_ws_key ON studio_assets(workspace_id, storage_key);

-- Studio work runs on the agent run queue. A run belongs to a project, reports progress and can be cancelled.
ALTER TABLE skill_runs
    ADD COLUMN project_id uuid REFERENCES studio_projects(id) ON DELETE CASCADE,
    ADD COLUMN asset_id   uuid REFERENCES studio_assets(id) ON DELETE CASCADE,
    ADD COLUMN progress   smallint NOT NULL DEFAULT 0 CHECK (progress BETWEEN 0 AND 100);
ALTER TABLE skill_runs DROP CONSTRAINT skill_runs_status_check;
ALTER TABLE skill_runs ADD CONSTRAINT skill_runs_status_check
    CHECK (status IN ('queued', 'running', 'succeeded', 'failed', 'cancelled'));
CREATE INDEX skill_runs_project ON skill_runs(project_id, created_at DESC) WHERE project_id IS NOT NULL;

-- Each person's defaults for new studio projects.
ALTER TABLE memberships ADD COLUMN studio_settings jsonb NOT NULL DEFAULT '{}';
