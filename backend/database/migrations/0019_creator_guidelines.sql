-- Slice U2 (upgrade spec 4.5, 4.7): a creator's written guidelines. Immutable
-- versions: saving adds a row with version + 1. Rows are never updated.
CREATE TABLE creator_guidelines (
    id             uuid PRIMARY KEY,
    workspace_id   uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    brand_id       uuid NOT NULL REFERENCES brands(id) ON DELETE CASCADE,
    version        integer NOT NULL CHECK (version >= 1),
    dos            text[] NOT NULL DEFAULT '{}',
    donts          text[] NOT NULL DEFAULT '{}',
    banned_phrases text[] NOT NULL DEFAULT '{}',
    call_to_action text NOT NULL DEFAULT '',
    notes          text NOT NULL DEFAULT '',
    created_by     uuid REFERENCES users(id),
    created_at     timestamptz NOT NULL DEFAULT now(),
    UNIQUE (brand_id, version)
);
