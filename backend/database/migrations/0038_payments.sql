-- ADR 0025: payment links in test mode, Razorpay first and Cashfree when it does not answer.
-- Additive only. Real money needs the owner's approval; that change drops the check on mode.
CREATE TABLE payments (
    -- Also the reference the provider gets, so a repeated request finds the same link.
    id            uuid PRIMARY KEY,
    workspace_id  uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    campaign_id   uuid,
    purpose       text NOT NULL CHECK (char_length(purpose) BETWEEN 3 AND 200),
    amount_minor  bigint NOT NULL CHECK (amount_minor BETWEEN 100 AND 50000000),
    currency      text NOT NULL DEFAULT 'INR' CHECK (currency = 'INR'),
    mode          text NOT NULL DEFAULT 'test' CHECK (mode = 'test'),
    status        text NOT NULL DEFAULT 'preparing' CHECK (status IN (
                      'preparing', 'waiting', 'cancelling', 'paid', 'cancelled', 'expired', 'failed', 'review')),
    provider      text CHECK (provider IN ('razorpay', 'cashfree')),
    link_id       text,
    url           text,
    provider_payment_id text,
    -- Encrypted; only Cashfree asks for it. Removed as soon as the link exists or the payment ends.
    payer_phone   bytea,
    note          text,
    attempts      integer NOT NULL DEFAULT 0,
    next_check_at timestamptz NOT NULL DEFAULT now(),
    lease_token   uuid,
    lease_until   timestamptz,
    created_by    uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    paid_at       timestamptz,
    FOREIGN KEY (workspace_id, campaign_id) REFERENCES campaigns(workspace_id, id) ON DELETE CASCADE,
    CHECK (status <> 'waiting' OR (provider IS NOT NULL AND link_id IS NOT NULL AND url IS NOT NULL)),
    CHECK ((status = 'paid') = (paid_at IS NOT NULL))
);
CREATE INDEX payments_ws ON payments(workspace_id, created_at DESC);
CREATE INDEX payments_due ON payments(next_check_at) WHERE status IN ('preparing', 'waiting', 'cancelling');
-- One live payment for the hold of a campaign.
CREATE UNIQUE INDEX payments_one_per_campaign ON payments(campaign_id)
    WHERE status IN ('preparing', 'waiting', 'cancelling', 'paid', 'review');

-- Every message a provider sent, once. Add only.
CREATE TABLE payment_events (
    provider    text NOT NULL CHECK (provider IN ('razorpay', 'cashfree')),
    event_id    text NOT NULL,
    payment_id  uuid REFERENCES payments(id) ON DELETE CASCADE,
    kind        text NOT NULL,
    received_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (provider, event_id)
);
