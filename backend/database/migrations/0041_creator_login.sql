-- Optivon AIx slice S8 (ADR 0028): a creator signs in with their own account and sees only their own offers.
-- They never become a member of the workspace, because a member can read all of it.
ALTER TABLE creators ADD COLUMN user_id uuid REFERENCES users(id) ON DELETE SET NULL;
CREATE UNIQUE INDEX creators_login ON creators(user_id, workspace_id) WHERE user_id IS NOT NULL;

-- An invitation is either for a teammate (with a role) or for one creator (without one).
ALTER TABLE invitations
    ADD COLUMN creator_id uuid,
    ALTER COLUMN role DROP NOT NULL,
    ADD FOREIGN KEY (workspace_id, creator_id) REFERENCES creators(workspace_id, id) ON DELETE CASCADE,
    ADD CHECK ((role IS NULL) = (creator_id IS NOT NULL));
