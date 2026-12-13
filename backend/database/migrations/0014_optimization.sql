-- M13 (slice 16): bounded optimization cycles for result contracts. See docs/adr/0009-optimization.md.
-- One experiment at a time per contract; a stopped cycle ends optimization for that contract.
CREATE TABLE optimization_cycles (
    id             uuid PRIMARY KEY,
    workspace_id   uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    contract_id    uuid NOT NULL REFERENCES result_contracts(id) ON DELETE CASCADE,
    cycle          integer NOT NULL,
    status         text NOT NULL CHECK (status IN ('running', 'evaluated', 'stopped')),
    stop_reason    text CHECK (stop_reason IN ('contract_ended', 'budget_exhausted', 'targets_met',
                                               'insufficient_improvement', 'max_cycles')),
    hypothesis     text,
    plan_version   integer,
    experiment_key text,
    evaluation     jsonb NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    evaluated_at   timestamptz,
    UNIQUE (contract_id, cycle),
    CHECK ((status = 'stopped') = (stop_reason IS NOT NULL))
);
CREATE INDEX optimization_cycles_ws ON optimization_cycles(workspace_id, contract_id);
