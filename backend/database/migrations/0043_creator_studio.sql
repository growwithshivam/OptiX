-- Creator Studio upgrade (docs/milestones/slice-creator-studio-upgrade.md): named watchlists, the
-- seven-variable breakdown of a collected video, a remix plan, research notes and a pitch decision on
-- an idea, hook templates in the swipe file, and script history.

-- The named watchlists an outside creator is on. `tracked` still decides who raises alerts.
ALTER TABLE external_creators ADD COLUMN lists text[] NOT NULL DEFAULT '{}';

-- What a person read from the video. It goes with the item when retention deletes it; an idea keeps its own copy.
CREATE TABLE content_breakdowns (
    content_item_id uuid PRIMARY KEY REFERENCES content_items(id) ON DELETE CASCADE,
    workspace_id    uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    variables       jsonb NOT NULL,
    why_it_worked   text NOT NULL DEFAULT '',
    confirmed_by    uuid REFERENCES users(id),
    updated_at      timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE swipe_refs
    ADD COLUMN tags          text[] NOT NULL DEFAULT '{}',
    ADD COLUMN hook_template text;

ALTER TABLE ideas
    ADD COLUMN content_item_id uuid REFERENCES content_items(id) ON DELETE SET NULL,
    ADD COLUMN source_url      text,
    ADD COLUMN variables       jsonb NOT NULL DEFAULT '{}',
    ADD COLUMN research        jsonb NOT NULL DEFAULT '{}',
    ADD COLUMN hook_template   text,
    ADD COLUMN style_ref_id    uuid,
    ADD COLUMN pitch           text CHECK (pitch IN ('go', 'later', 'no_go')),
    ADD COLUMN pitch_note      text NOT NULL DEFAULT '',
    ADD FOREIGN KEY (workspace_id, style_ref_id) REFERENCES swipe_refs(workspace_id, id);

-- The script as it was before each change.
CREATE TABLE idea_versions (
    idea_id    uuid NOT NULL REFERENCES ideas(id) ON DELETE CASCADE,
    version    integer NOT NULL,
    angle      text NOT NULL,
    hooks      jsonb NOT NULL,
    outline    jsonb NOT NULL,
    script     text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (idea_id, version)
);

ALTER TABLE analysis_runs DROP CONSTRAINT analysis_runs_task_check;
ALTER TABLE analysis_runs ADD CONSTRAINT analysis_runs_task_check
    CHECK (task IN ('topic_label', 'content_analysis', 'opportunity_brief', 'idea_generate', 'idea_edit'));
