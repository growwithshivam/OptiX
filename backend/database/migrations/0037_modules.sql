-- ADR 0024: an owner switches parts of the product on and off for one workspace.
-- Additive only. No row means on, so every workspace keeps everything it has.
CREATE TABLE workspace_modules_off (
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    module       text NOT NULL CHECK (module ~ '^[a-z_]{2,30}$'),
    -- Switched off by the owner of the installation: the workspace's own owner can not switch it back on.
    by_site      boolean NOT NULL DEFAULT false,
    turned_off_by uuid REFERENCES users(id) ON DELETE SET NULL,
    turned_off_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, module)
);

-- For the background loops, which have no signed-in caller to check.
CREATE FUNCTION module_is_off(ws uuid, m text) RETURNS boolean LANGUAGE sql STABLE AS
$$ SELECT EXISTS (SELECT 1 FROM workspace_modules_off o WHERE o.workspace_id = ws AND o.module = m) $$;
