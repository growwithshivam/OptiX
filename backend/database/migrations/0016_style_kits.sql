-- Slice R3: versioned style kits per workspace. A job snapshots the kit into
-- input.style, and core-api folds that snapshot into artifact_hash.
CREATE TABLE style_kits (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    name         text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 60),
    version      integer NOT NULL CHECK (version > 0),
    theme        text NOT NULL CHECK (theme IN ('clean', 'midnight', 'paper', 'neon', 'chalkboard')),
    pace         integer NOT NULL CHECK (pace BETWEEN 0 AND 100),
    text_density text NOT NULL CHECK (text_density IN ('minimal', 'moderate', 'max')),
    elements     text[] NOT NULL DEFAULT '{}',
    created_by   uuid NOT NULL REFERENCES users(id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, name, version)
);
