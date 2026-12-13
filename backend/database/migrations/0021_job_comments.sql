-- Plan step A3: review comments on a video. A comment records the version it was
-- written about and is never edited.
CREATE TABLE job_comments (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    job_id       uuid NOT NULL REFERENCES content_jobs(id) ON DELETE CASCADE,
    job_version  integer NOT NULL,
    user_id      uuid NOT NULL REFERENCES users(id),
    body         text NOT NULL CHECK (char_length(body) BETWEEN 1 AND 2000),
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX job_comments_job ON job_comments(job_id, created_at);
