-- Optivon AIx slices S1 and S2 (docs/optivon-plan.md): teammates with duties, invitations, and the
-- directory of nano and micro creators that campaigns draw on. Additive only.
-- A "creator" here is an outside influencer. The app's own channels stay rows in brands (ADR 0013).

ALTER TABLE memberships ADD COLUMN duties text[] NOT NULL DEFAULT '{}'
    CHECK (duties <@ ARRAY['creator_ops']);

CREATE TABLE invitations (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    token_sha256 text NOT NULL UNIQUE,
    role         text NOT NULL CHECK (role IN ('owner', 'editor', 'viewer')),
    duties       text[] NOT NULL DEFAULT '{}' CHECK (duties <@ ARRAY['creator_ops']),
    note         text NOT NULL,
    created_by   uuid NOT NULL REFERENCES users(id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    expires_at   timestamptz NOT NULL,
    accepted_by  uuid REFERENCES users(id),
    accepted_at  timestamptz
);
CREATE INDEX invitations_ws ON invitations(workspace_id, created_at DESC);

CREATE TABLE creator_imports (
    id            uuid PRIMARY KEY,
    workspace_id  uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    filename      text NOT NULL,
    mapping       jsonb NOT NULL,
    consent_basis text,
    demo          boolean NOT NULL,
    total         integer NOT NULL,
    inserted      integer NOT NULL,
    merged        integer NOT NULL,
    rejected      integer NOT NULL,
    created_by    uuid NOT NULL REFERENCES users(id),
    created_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, id)
);
CREATE INDEX creator_imports_ws ON creator_imports(workspace_id, created_at DESC);

-- Only rows with something to report. They never hold the row's contents, which may be personal data.
CREATE TABLE creator_import_rows (
    import_id uuid NOT NULL REFERENCES creator_imports(id) ON DELETE CASCADE,
    row_no    integer NOT NULL,
    rejected  boolean NOT NULL,
    notes     text[] NOT NULL,
    PRIMARY KEY (import_id, row_no)
);

CREATE TABLE creators (
    id             uuid PRIMARY KEY,
    workspace_id   uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    display_name   text NOT NULL,
    city           text,
    state          text,
    pin_code       text CHECK (pin_code ~ '^[1-9][0-9]{5}$'),
    languages      text[] NOT NULL DEFAULT '{}',
    niches         text[] NOT NULL DEFAULT '{}',
    followers      bigint CHECK (followers >= 0), -- the largest account
    tier           text CHECK (tier IN ('nano', 'micro', 'mid', 'macro')),
    rate_text      text,
    rate_min_minor bigint CHECK (rate_min_minor >= 0),
    rate_max_minor bigint CHECK (rate_max_minor >= rate_min_minor),
    status         text NOT NULL DEFAULT 'pending_review'
                   CHECK (status IN ('pending_review', 'active', 'paused', 'blocked')),
    consent_basis  text,
    consent_at     timestamptz,
    demo           boolean NOT NULL,
    import_id      uuid REFERENCES creator_imports(id) ON DELETE SET NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, id),
    CHECK ((consent_basis IS NULL) = (consent_at IS NULL)),
    CHECK (status <> 'active' OR consent_at IS NOT NULL) -- nobody is contacted without consent
);
CREATE INDEX creators_ws ON creators(workspace_id, followers DESC NULLS LAST, id);

CREATE TABLE creator_accounts (
    workspace_id uuid NOT NULL,
    creator_id   uuid NOT NULL,
    platform     text NOT NULL CHECK (platform IN ('instagram', 'youtube', 'facebook')),
    handle       text NOT NULL,
    followers    bigint CHECK (followers >= 0),
    PRIMARY KEY (workspace_id, platform, handle),
    FOREIGN KEY (workspace_id, creator_id) REFERENCES creators(workspace_id, id) ON DELETE CASCADE
);
CREATE INDEX creator_accounts_creator ON creator_accounts(creator_id);

-- Encrypted by core-api (AES-256-GCM). The keyed hashes only find the same person again.
CREATE TABLE creator_contacts (
    creator_id   uuid PRIMARY KEY,
    workspace_id uuid NOT NULL,
    phone_enc    bytea,
    phone_hash   text,
    email_enc    bytea,
    email_hash   text,
    FOREIGN KEY (workspace_id, creator_id) REFERENCES creators(workspace_id, id) ON DELETE CASCADE
);
CREATE INDEX creator_contacts_phone ON creator_contacts(workspace_id, phone_hash);
CREATE INDEX creator_contacts_email ON creator_contacts(workspace_id, email_hash);
