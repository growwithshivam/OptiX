-- Slice VI3 (ADR 0014): provider quota is per API key, not per workspace, so it
-- is metered globally per UTC day. Rust refuses a claim that would pass the cap.
CREATE TABLE provider_quota_usage (
    provider text NOT NULL,
    day      date NOT NULL,
    units    bigint NOT NULL DEFAULT 0 CHECK (units >= 0),
    PRIMARY KEY (provider, day)
);
