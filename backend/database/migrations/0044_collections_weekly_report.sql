-- Collections: sets of collected videos a person curates. A video leaves its collections when retention deletes its data.
CREATE TABLE collections (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    name         text NOT NULL,
    category     text NOT NULL CHECK (category IN ('formats', 'editing_styles', 'visual_hooks', 'signature_series')),
    created_by   uuid REFERENCES users(id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, name)
);

CREATE TABLE collection_items (
    collection_id   uuid NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    content_item_id uuid NOT NULL REFERENCES content_items(id) ON DELETE CASCADE,
    added_at        timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (collection_id, content_item_id)
);
CREATE INDEX collection_items_item ON collection_items(content_item_id);

-- The weekly report is worked out when it is opened (stored copies would outlive the platform data in it).
-- Only the notice that it is ready is stored.
ALTER TABLE alerts DROP CONSTRAINT alerts_kind_check;
ALTER TABLE alerts ADD CONSTRAINT alerts_kind_check
    CHECK (kind IN ('opportunity', 'tracked_outlier', 'source_health', 'weekly_report'));
