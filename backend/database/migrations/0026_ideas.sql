-- Slice VI6 (ADR 0015): saved ideas. An idea keeps the evidence it was built
-- on, its generated hooks/outline/script draft and the originality check, and
-- becomes an ordinary video job (which then goes through QC and approval).
CREATE TABLE ideas (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    brand_id     uuid NOT NULL REFERENCES brands(id) ON DELETE CASCADE,
    topic_id     uuid REFERENCES topics(id) ON DELETE SET NULL,
    created_by   uuid REFERENCES users(id),
    title        text NOT NULL CHECK (length(title) BETWEEN 3 AND 200),
    platform     text NOT NULL CHECK (platform IN ('youtube', 'instagram', 'tiktok', 'linkedin', 'facebook')),
    angle        text NOT NULL DEFAULT '',
    hooks        jsonb NOT NULL DEFAULT '[]',
    outline      jsonb NOT NULL DEFAULT '[]',
    script       text,
    status       text NOT NULL DEFAULT 'saved'
        CHECK (status IN ('saved', 'generating', 'scripted', 'in_production', 'archived')),
    evidence     jsonb NOT NULL DEFAULT '[]',
    originality  jsonb,
    job_id       uuid REFERENCES content_jobs(id) ON DELETE SET NULL,
    version      integer NOT NULL DEFAULT 1,
    synthetic    boolean NOT NULL DEFAULT false,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ideas_ws ON ideas (workspace_id, updated_at DESC);
