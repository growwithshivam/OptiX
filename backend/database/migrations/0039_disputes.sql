-- Optivon AIx slice S6 (ADR 0026): a dispute freezes one verified post, and one place adds up campaign money.
-- Only wider checks and a view; no row changes.
ALTER TABLE campaign_creators DROP CONSTRAINT campaign_creators_status_check;
ALTER TABLE campaign_creators ADD CONSTRAINT campaign_creators_status_check CHECK (status IN (
    'shortlisted', 'removed', 'offered', 'declined', 'expired', 'drafting', 'submitted', 'changes_requested',
    'approved', 'published', 'verified', 'disputed', 'failed_verification', 'dropped', 'paid'));

-- 'returned' takes the pay and the fee of one post back after a lost dispute. Lines are still never changed.
-- If the campaign has already ended, a refund line for that post sends the same amount to the brand.
-- At the end: hold + returned = creator_pay + platform_fee + refund.
ALTER TABLE campaign_ledger DROP CONSTRAINT campaign_ledger_kind_check;
ALTER TABLE campaign_ledger ADD CONSTRAINT campaign_ledger_kind_check
    CHECK (kind IN ('hold', 'creator_pay', 'platform_fee', 'returned', 'refund'));
ALTER TABLE campaign_ledger DROP CONSTRAINT campaign_ledger_check;
ALTER TABLE campaign_ledger ADD CONSTRAINT campaign_ledger_check
    CHECK (kind = 'refund' OR (campaign_creator_id IS NULL) = (kind = 'hold'));

-- Pay and fee without the posts that lost a dispute, so at the end: hold = creator_pay + platform_fee + refund.
CREATE VIEW campaign_money AS
SELECT l.campaign_id,
       COALESCE(sum(l.amount_minor) FILTER (WHERE l.kind = 'hold'), 0)::bigint AS hold,
       COALESCE(sum(l.amount_minor) FILTER (WHERE l.kind = 'creator_pay' AND NOT r.back), 0)::bigint AS creator_pay,
       COALESCE(sum(l.amount_minor) FILTER (WHERE l.kind = 'platform_fee' AND NOT r.back), 0)::bigint AS platform_fee,
       COALESCE(sum(l.amount_minor) FILTER (WHERE l.kind = 'refund'), 0)::bigint AS refund,
       COALESCE(sum(l.amount_minor) FILTER (WHERE l.kind IN ('creator_pay', 'platform_fee') AND x.status = 'disputed'),
                0)::bigint AS frozen
  FROM campaign_ledger l
  LEFT JOIN campaign_creators x ON x.id = l.campaign_creator_id
 CROSS JOIN LATERAL (SELECT EXISTS (SELECT 1 FROM campaign_ledger b
                                     WHERE b.campaign_id = l.campaign_id AND b.kind = 'returned'
                                       AND b.campaign_creator_id = l.campaign_creator_id) AS back) r
 GROUP BY l.campaign_id;
