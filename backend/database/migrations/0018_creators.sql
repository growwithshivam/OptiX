-- Slice U1 (ADR 0013): multi-creator foundation. A creator is a brand row: it
-- already owns voice, audience and style, and every job already points at it.
-- These columns add the profile and a status; no existing row or job changes.
ALTER TABLE brands
    ADD COLUMN handle       text,
    ADD COLUMN creator_type text NOT NULL DEFAULT 'brand'
        CHECK (creator_type IN ('individual', 'brand', 'company', 'show', 'podcast', 'channel', 'client')),
    ADD COLUMN status       text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'paused', 'archived')),
    ADD COLUMN niche        text NOT NULL DEFAULT '',
    ADD COLUMN bio          text NOT NULL DEFAULT '',
    ADD COLUMN timezone     text NOT NULL DEFAULT 'Asia/Kolkata',
    ADD COLUMN updated_at   timestamptz NOT NULL DEFAULT now();
-- One name per workspace, whatever the capitalisation.
CREATE UNIQUE INDEX brands_ws_name ON brands (workspace_id, lower(name));
