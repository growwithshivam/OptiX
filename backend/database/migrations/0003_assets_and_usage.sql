-- Week 4: persisted scene assets and per-provider actual usage.

CREATE TABLE assets (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    job_id       uuid NOT NULL REFERENCES content_jobs(id) ON DELETE CASCADE,
    task_id      uuid NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    job_version  integer NOT NULL,
    scene_id     text,
    kind         text NOT NULL CHECK (kind IN ('audio', 'image', 'video', 'captions', 'thumbnail')),
    object_key   text NOT NULL,
    checksum     text NOT NULL CHECK (checksum ~ '^sha256:[0-9a-f]{64}$'),
    mime         text NOT NULL,
    bytes        bigint NOT NULL CHECK (bytes > 0),
    duration_seconds double precision,
    width        integer,
    height       integer,
    provenance   jsonb NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (job_id, object_key)
);
CREATE INDEX assets_job ON assets(job_id, scene_id);

-- A task may call several providers (e.g. TTS + image); one actual row per provider.
DROP INDEX usage_ledger_task_actual;
CREATE UNIQUE INDEX usage_ledger_task_provider_actual ON usage_ledger(task_id, provider) WHERE kind = 'actual';
