-- The owner's own price of one verified post. The newest row whose day has come is in force; rows are only added.
-- Starts empty: no price is ever proposed. A signed contract holds its own price and never looks here.
CREATE TABLE rate_card (
    id               uuid PRIMARY KEY,
    workspace_id     uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    unit_price_minor bigint NOT NULL CHECK (unit_price_minor BETWEEN 100 AND 100000000),
    effective_from   date NOT NULL,
    created_by       uuid NOT NULL REFERENCES users(id),
    created_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX rate_card_in_force ON rate_card(workspace_id, effective_from DESC, created_at DESC);
