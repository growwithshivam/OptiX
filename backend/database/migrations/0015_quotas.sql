-- M15 (slice 18a): per-tenant quotas. See docs/adr/0010-quotas-backpressure.md.
ALTER TABLE workspaces
    ADD COLUMN max_active_jobs integer NOT NULL DEFAULT 20 CHECK (max_active_jobs > 0),
    ADD COLUMN max_running_tasks integer NOT NULL DEFAULT 4 CHECK (max_running_tasks > 0),
    ADD COLUMN api_requests_per_minute integer NOT NULL DEFAULT 600 CHECK (api_requests_per_minute > 0);
-- Counting a workspace's running tasks at claim time.
CREATE INDEX tasks_running_ws ON tasks(workspace_id) WHERE status = 'running';
