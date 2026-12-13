-- Slice R1: swipe file. A reference reel the operator pasted (URL is stored, never fetched).
CREATE TABLE swipe_refs (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    title        text NOT NULL,
    source_url   text,
    transcript   text NOT NULL,
    caption      text,
    created_by   uuid REFERENCES users(id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, id)
);
CREATE INDEX swipe_refs_ws_created ON swipe_refs(workspace_id, created_at DESC);

ALTER TABLE content_jobs ADD COLUMN reference_id uuid;
ALTER TABLE content_jobs ADD FOREIGN KEY (workspace_id, reference_id) REFERENCES swipe_refs(workspace_id, id);
CREATE INDEX content_jobs_reference ON content_jobs(reference_id) WHERE reference_id IS NOT NULL;
