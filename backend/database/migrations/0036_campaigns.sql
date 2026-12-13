-- Optivon AIx slice S4 (ADR 0023): one brand campaign from brief to report, with practice money.
-- Additive only. The human gates are ordinary approval_requests; there is no second gate table.

ALTER TABLE approval_requests ADD COLUMN reason text;

CREATE TABLE campaigns (
    id           uuid PRIMARY KEY,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    brand_id     uuid NOT NULL,
    name         text NOT NULL,
    -- What the brand wants: industry, goal, product, platform, languages, niches, places, budget.
    intent       jsonb NOT NULL,
    status       text NOT NULL DEFAULT 'draft_intent' CHECK (status IN (
                     'draft_intent', 'contract_pending', 'planning', 'plan_pending', 'matching', 'briefing',
                     'brief_pending', 'outreach', 'in_production', 'review_pending', 'live', 'measuring',
                     'settling', 'closed', 'paused', 'cancelled')),
    paused_from  text,
    brief_run_id uuid REFERENCES skill_runs(id) ON DELETE SET NULL,
    -- Only practice campaigns until the owner approves real payments; that change drops this check.
    demo         boolean NOT NULL DEFAULT true CHECK (demo),
    created_by   uuid NOT NULL REFERENCES users(id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, id),
    FOREIGN KEY (workspace_id, brand_id) REFERENCES brands(workspace_id, id) ON DELETE CASCADE,
    CHECK ((status = 'paused') = (paused_from IS NOT NULL))
);
CREATE INDEX campaigns_ws ON campaigns(workspace_id, created_at DESC);

-- The contract (G1), the plan (G2) and the master brief (G3). A change is a new version, never an edit.
CREATE TABLE campaign_documents (
    campaign_id uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    kind        text NOT NULL CHECK (kind IN ('contract', 'plan', 'brief')),
    version     integer NOT NULL CHECK (version > 0),
    body        jsonb NOT NULL,
    digest      text NOT NULL CHECK (digest ~ '^[0-9a-f]{64}$'),
    approved_at timestamptz,
    created_by  uuid NOT NULL REFERENCES users(id),
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (campaign_id, kind, version)
);

-- One creator in one campaign, who owes one post.
CREATE TABLE campaign_creators (
    id               uuid PRIMARY KEY,
    workspace_id     uuid NOT NULL,
    campaign_id      uuid NOT NULL,
    -- Empty once the person is deleted from the directory: the money lines stay, the name does not.
    creator_id       uuid,
    score            integer NOT NULL CHECK (score BETWEEN 0 AND 100),
    reasons          text[] NOT NULL,
    status           text NOT NULL DEFAULT 'shortlisted' CHECK (status IN (
                         'shortlisted', 'removed', 'offered', 'declined', 'expired', 'drafting', 'submitted',
                         'changes_requested', 'approved', 'published', 'verified', 'failed_verification',
                         'dropped', 'paid')),
    offer_expires_at timestamptz,
    post_url         text,
    published_at     timestamptz,
    checked_at       timestamptz,
    check_note       text,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (workspace_id, campaign_id) REFERENCES campaigns(workspace_id, id) ON DELETE CASCADE,
    FOREIGN KEY (workspace_id, creator_id) REFERENCES creators(workspace_id, id) ON DELETE SET NULL (creator_id),
    UNIQUE (campaign_id, creator_id)
);
-- The same post can never be counted twice, not even by two campaigns.
CREATE UNIQUE INDEX campaign_creators_post ON campaign_creators(workspace_id, post_url);
CREATE INDEX campaign_creators_open_offers ON campaign_creators(offer_expires_at) WHERE status = 'offered';

CREATE TABLE campaign_drafts (
    campaign_creator_id uuid NOT NULL REFERENCES campaign_creators(id) ON DELETE CASCADE,
    version             integer NOT NULL CHECK (version > 0),
    body                jsonb NOT NULL, -- caption and media link
    digest              text NOT NULL CHECK (digest ~ '^[0-9a-f]{64}$'),
    problems            text[] NOT NULL, -- what the automatic check found; empty means it may go to a person
    approved_at         timestamptz,
    created_by          uuid NOT NULL REFERENCES users(id),
    created_at          timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (campaign_creator_id, version)
);

-- Every change of state of a campaign or of one creator in it. No person means the platform did it.
CREATE TABLE campaign_events (
    id                  bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    campaign_id         uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    campaign_creator_id uuid REFERENCES campaign_creators(id) ON DELETE CASCADE,
    from_status         text,
    to_status           text NOT NULL,
    reason              text NOT NULL,
    actor               uuid REFERENCES users(id),
    at                  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX campaign_events_campaign ON campaign_events(campaign_id, id);

-- Practice money in paise, add only. hold = creator_pay + platform_fee + refund once a campaign has ended.
CREATE TABLE campaign_ledger (
    id                  uuid PRIMARY KEY,
    campaign_id         uuid NOT NULL REFERENCES campaigns(id) ON DELETE CASCADE,
    campaign_creator_id uuid REFERENCES campaign_creators(id) ON DELETE CASCADE,
    kind                text NOT NULL CHECK (kind IN ('hold', 'creator_pay', 'platform_fee', 'refund')),
    amount_minor        bigint NOT NULL CHECK (amount_minor >= 0),
    currency            text NOT NULL DEFAULT 'INR',
    created_at          timestamptz NOT NULL DEFAULT now(),
    CHECK ((campaign_creator_id IS NULL) = (kind IN ('hold', 'refund')))
);
-- A repeated check or a second close can not add a line twice.
CREATE UNIQUE INDEX campaign_ledger_once ON campaign_ledger(campaign_id, campaign_creator_id, kind) NULLS NOT DISTINCT;
