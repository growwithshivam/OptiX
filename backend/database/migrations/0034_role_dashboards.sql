-- Optivon AIx role dashboards: every role in the spec is a duty, and targets keep their history.
ALTER TABLE memberships DROP CONSTRAINT memberships_duties_check;
ALTER TABLE memberships ADD CONSTRAINT memberships_duties_check
    CHECK (duties <@ ARRAY['creator', 'brand', 'creator_ops', 'brand_growth', 'marketer', 'fde', 'devops']);
ALTER TABLE invitations DROP CONSTRAINT invitations_duties_check;
ALTER TABLE invitations ADD CONSTRAINT invitations_duties_check
    CHECK (duties <@ ARRAY['creator', 'brand', 'creator_ops', 'brand_growth', 'marketer', 'fde', 'devops']);

-- The newest row whose day has come is the target in force. Rows are only added.
CREATE TABLE kpi_targets (
    id             uuid PRIMARY KEY,
    workspace_id   uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    metric         text NOT NULL,
    target         double precision NOT NULL CHECK (target >= 0 AND target <= 1e15),
    effective_from date NOT NULL,
    created_by     uuid NOT NULL REFERENCES users(id),
    created_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX kpi_targets_in_force ON kpi_targets(workspace_id, metric, effective_from DESC, created_at DESC);
