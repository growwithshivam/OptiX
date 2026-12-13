-- Week 6b: rejection reasons and revisions.
-- A revision re-runs the pipeline from a chosen stage as job version N+1. The old
-- outputs of that stage and later ones become 'superseded': kept for audit, but
-- excluded from upstream inputs and from the artifact hash.
ALTER TABLE approvals ADD COLUMN reason text;

ALTER TABLE tasks DROP CONSTRAINT tasks_status_check;
ALTER TABLE tasks ADD CONSTRAINT tasks_status_check
    CHECK (status IN ('queued', 'running', 'succeeded', 'failed', 'cancelled', 'superseded'));

CREATE INDEX content_jobs_ws_pending ON content_jobs(workspace_id, updated_at)
    WHERE status = 'AWAITING_APPROVAL';
