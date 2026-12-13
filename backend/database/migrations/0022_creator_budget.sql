-- Plan step B4: an optional monthly spending cap per creator, inside the workspace cap.
-- NULL means no cap of its own.
ALTER TABLE brands ADD COLUMN monthly_budget_minor bigint
    CHECK (monthly_budget_minor IS NULL OR monthly_budget_minor >= 0);
