-- Sign-in (ADR 0018). Who a person is lives in Neon Auth (neon_auth schema on Neon);
-- this table links that account to the user, memberships and roles kept here.
CREATE TABLE auth_identities (
    auth_user_id        uuid PRIMARY KEY,
    user_id             uuid NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE,
    -- The workspace this person is looking at. Falls back to their oldest one.
    active_workspace_id uuid REFERENCES workspaces(id) ON DELETE SET NULL,
    created_at          timestamptz NOT NULL DEFAULT now()
);
