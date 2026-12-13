-- Optivon AIx slice S1b: people who ask for a demo on the public page. They have no account, so the
-- request goes to the workspace that runs this installation (EDITOR_WORKSPACE_ID).
CREATE TABLE demo_requests (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    name         text NOT NULL,
    email        text NOT NULL,
    company      text NOT NULL,
    industry     text NOT NULL,
    goal         text NOT NULL,
    consent_at   timestamptz NOT NULL,
    status       text NOT NULL DEFAULT 'new' CHECK (status IN ('new', 'contacted', 'closed')),
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);
-- Asking again before anyone answered updates the open request.
CREATE UNIQUE INDEX demo_requests_open ON demo_requests(workspace_id, email) WHERE status = 'new';
CREATE INDEX demo_requests_newest ON demo_requests(workspace_id, created_at DESC);
