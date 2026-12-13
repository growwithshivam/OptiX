-- M07 (slice 11): RaaS result contracts. See docs/adr/0005-result-contracts.md.
-- Targets (what is promised) live in immutable contract versions; actuals
-- (what was observed) are separate rows. Missing actuals mean "unknown".

CREATE TABLE result_contracts (
    id              uuid PRIMARY KEY,
    workspace_id    uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    owner_id        uuid NOT NULL REFERENCES users(id),
    title           text NOT NULL,
    status          text NOT NULL CHECK (status IN ('draft', 'approved', 'active', 'paused', 'completed',
                                                    'partially_achieved', 'failed', 'cancelled')),
    current_version integer NOT NULL DEFAULT 1,
    approved_version integer,
    run_id          uuid REFERENCES agent_runs(id),
    started_at      timestamptz,
    ends_at         timestamptz,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX result_contracts_ws ON result_contracts(workspace_id, created_at DESC);

CREATE TABLE contract_versions (
    id          uuid PRIMARY KEY,
    contract_id uuid NOT NULL REFERENCES result_contracts(id) ON DELETE CASCADE,
    version     integer NOT NULL,
    spec        jsonb NOT NULL,
    reason      text NOT NULL,
    created_by  uuid NOT NULL REFERENCES users(id),
    created_at  timestamptz NOT NULL DEFAULT now(),
    approved_by uuid REFERENCES users(id),
    approved_at timestamptz,
    UNIQUE (contract_id, version)
);

-- Observed actuals. `synthetic` marks mock/test data so it is never shown as real.
CREATE TABLE result_metrics (
    id           uuid PRIMARY KEY,
    contract_id  uuid NOT NULL REFERENCES result_contracts(id) ON DELETE CASCADE,
    metric       text NOT NULL,
    value        double precision NOT NULL,
    observed_at  timestamptz NOT NULL,
    source       text NOT NULL,
    evidence_ref text,
    synthetic    boolean NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX result_metrics_latest ON result_metrics(contract_id, metric, observed_at DESC);

CREATE TABLE result_verifications (
    id               uuid PRIMARY KEY,
    contract_id      uuid NOT NULL REFERENCES result_contracts(id) ON DELETE CASCADE,
    contract_version integer NOT NULL,
    check_id         text NOT NULL,
    check_version    integer NOT NULL,
    outcome          text NOT NULL CHECK (outcome IN ('pass', 'fail', 'unknown')),
    evidence         jsonb NOT NULL,
    created_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX result_verifications_contract ON result_verifications(contract_id, created_at);

-- A paused contract pauses its supervised run.
ALTER TABLE agent_runs DROP CONSTRAINT agent_runs_status_check;
ALTER TABLE agent_runs ADD CONSTRAINT agent_runs_status_check
    CHECK (status IN ('proposed', 'awaiting_approval', 'active', 'paused', 'blocked', 'completed', 'cancelled'));
