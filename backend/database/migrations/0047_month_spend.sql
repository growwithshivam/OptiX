-- This UTC month's spending per video, and per voice-over run. One definition for every limit and report.
-- Per item it is the larger of the open reservation (reserved - released) and the actual cost, so overspend counts.
-- Agent runs outside a video have no item of their own, so they share the row without one.
CREATE VIEW month_spend AS
SELECT workspace_id, job_id, studio_run,
       GREATEST(COALESCE(sum(amount_minor) FILTER (WHERE kind = 'reservation'), 0)
                  - COALESCE(sum(amount_minor) FILTER (WHERE kind = 'release'), 0),
                COALESCE(sum(amount_minor) FILTER (WHERE kind = 'actual'), 0))::bigint AS committed_minor
  FROM usage_ledger
 WHERE created_at >= date_trunc('month', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC'
 GROUP BY workspace_id, job_id, studio_run;

-- The supervisor looks at the longest unvisited runs first, so old blocked runs cannot keep new ones waiting.
ALTER TABLE agent_runs ADD COLUMN checked_at timestamptz;
