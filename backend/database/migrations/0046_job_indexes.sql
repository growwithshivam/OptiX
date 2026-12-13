-- The video page reads its costs and approvals by video; both tables only had other indexes.
CREATE INDEX usage_ledger_job ON usage_ledger(job_id);
CREATE INDEX approvals_job ON approvals(job_id);
