//! M17 operations (ADR 0011): Prometheus gauges computed from Postgres at
//! scrape time. Postgres is the queue and the ledger, so it is also the
//! source of truth for queue age, worker health, budget and reconciliation.
//! Cross-tenant aggregates only, behind the ops token.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::future::Future;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use sqlx::PgPool;

use crate::config::Config;

/// When a background loop last finished a pass, in Unix seconds (0: not yet).
pub struct LastPass(AtomicI64);

impl LastPass {
    pub fn mark(&self) {
        self.0
            .store(chrono::Utc::now().timestamp(), Ordering::Relaxed);
    }

    fn age(&self) -> Option<i64> {
        match self.0.load(Ordering::Relaxed) {
            0 => None,
            at => Some((chrono::Utc::now().timestamp() - at).max(0)),
        }
    }
}

pub static REAPER_PASS: LastPass = LastPass(AtomicI64::new(0));
/// Publishing, offers, alerts and agent runs all depend on this one.
pub static SUPERVISOR_PASS: LastPass = LastPass(AtomicI64::new(0));

/// Seconds since each loop's last pass, for /ready and /metrics.
pub fn loop_ages() -> BTreeMap<&'static str, Option<i64>> {
    BTreeMap::from([
        ("lease_reaper", REAPER_PASS.age()),
        ("supervisor", SUPERVISOR_PASS.age()),
    ])
}

/// Runs a background loop and starts it again when it ends, which only a crash does.
pub fn keep_running<F, Fut>(name: &'static str, start: F)
where
    F: Fn() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        loop {
            let end = tokio::spawn(start()).await;
            tracing::error!(name, ?end, "background loop stopped; starting it again");
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

const CAPABILITIES: [&str; 2] = ["ai", "media"];

fn gauge(out: &mut String, name: &str, help: &str, samples: &[(String, f64)]) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} gauge");
    for (labels, v) in samples {
        let _ = writeln!(out, "{name}{labels} {v}");
    }
}

fn one(v: f64) -> Vec<(String, f64)> {
    vec![(String::new(), v)]
}

pub async fn metrics(pool: &PgPool, cfg: &Config) -> Result<String, sqlx::Error> {
    let mut out = String::new();
    gauge(
        &mut out,
        "contentos_up",
        "1 when the API can read its database.",
        &one(1.0),
    );

    let passes: Vec<_> = loop_ages()
        .into_iter()
        .map(|(name, age)| {
            (
                format!("{{loop=\"{name}\"}}"),
                age.map_or(-1.0, |a| a as f64),
            )
        })
        .collect();
    gauge(
        &mut out,
        "contentos_loop_last_pass_age_seconds",
        "Seconds since a background loop last finished a pass (-1: not yet). Growing means publishing, offers or alerts have stopped.",
        &passes,
    );

    let (mut depth, mut age, mut running) = (vec![], vec![], vec![]);
    for cap in CAPABILITIES {
        let (d, a, r): (i64, f64, i64) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE status = 'queued' AND run_after <= now()),
                    COALESCE(EXTRACT(EPOCH FROM now() - min(run_after)
                             FILTER (WHERE status = 'queued' AND run_after <= now())), 0)::float8,
                    count(*) FILTER (WHERE status = 'running')
               FROM tasks WHERE capability = $1",
        )
        .bind(cap)
        .fetch_one(pool)
        .await?;
        let l = format!("{{capability=\"{cap}\"}}");
        depth.push((l.clone(), d as f64));
        age.push((l.clone(), a.max(0.0).round()));
        running.push((l, r as f64));
    }
    gauge(
        &mut out,
        "contentos_queue_depth",
        "Tasks ready to run and waiting for a worker.",
        &depth,
    );
    gauge(
        &mut out,
        "contentos_queue_oldest_age_seconds",
        "How long the oldest ready task has waited (0 when none). Growing means workers are down or saturated.",
        &age,
    );
    gauge(
        &mut out,
        "contentos_tasks_running",
        "Tasks currently leased by a worker.",
        &running,
    );

    let (expired, failures, retries, verif, unknown, pub_failed, ws_stopped, global): (
        i64,
        i64,
        i64,
        i64,
        i64,
        i64,
        i64,
        bool,
    ) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM tasks WHERE status = 'running' AND lease_until < now()),
                (SELECT count(*) FROM tasks WHERE status = 'failed' AND updated_at > now() - interval '1 hour'),
                (SELECT COALESCE(sum(attempt - 1), 0)::bigint FROM tasks
                  WHERE attempt > 1 AND updated_at > now() - interval '1 hour'),
                (SELECT count(*) FROM result_verifications
                  WHERE outcome = 'fail' AND created_at > now() - interval '24 hours'),
                (SELECT count(*) FROM publishing_queue WHERE status = 'unknown'),
                (SELECT count(*) FROM publishing_queue
                  WHERE status = 'failed' AND updated_at > now() - interval '24 hours'),
                (SELECT count(*) FROM workspace_controls WHERE emergency_stop),
                COALESCE((SELECT emergency_stop FROM system_controls WHERE id = 1), false)",
    )
    .fetch_one(pool)
    .await?;
    gauge(
        &mut out,
        "contentos_tasks_lease_expired",
        "Running tasks whose lease lapsed (a worker died); the reaper requeues them.",
        &one(expired as f64),
    );
    gauge(
        &mut out,
        "contentos_task_failures_1h",
        "Tasks that failed for good in the last hour.",
        &one(failures as f64),
    );
    gauge(
        &mut out,
        "contentos_task_retries_1h",
        "Retry attempts on tasks updated in the last hour.",
        &one(retries as f64),
    );
    gauge(
        &mut out,
        "contentos_verification_failures_24h",
        "Result-contract checks that failed in the last 24 hours.",
        &one(verif as f64),
    );
    gauge(
        &mut out,
        "contentos_publish_unknown",
        "Posts with an ambiguous result awaiting reconciliation (never reposted blindly).",
        &one(unknown as f64),
    );
    gauge(
        &mut out,
        "contentos_publish_failed_24h",
        "Posts that failed in the last 24 hours.",
        &one(pub_failed as f64),
    );
    gauge(
        &mut out,
        "contentos_workspaces_stopped",
        "Workspaces with their emergency stop on.",
        &one(ws_stopped as f64),
    );
    gauge(
        &mut out,
        "contentos_emergency_stop",
        "1 when the global emergency stop is on.",
        &one(f64::from(u8::from(global))),
    );

    let jobs: Vec<(String, i64)> =
        sqlx::query_as("SELECT status, count(*) FROM content_jobs GROUP BY status ORDER BY status")
            .fetch_all(pool)
            .await?;
    let jobs: Vec<(String, f64)> = jobs
        .into_iter()
        .map(|(s, n)| (format!("{{status=\"{s}\"}}"), n as f64))
        .collect();
    gauge(
        &mut out,
        "contentos_jobs",
        "Videos by pipeline status.",
        &jobs,
    );

    let (max_committed,): (i64,) = sqlx::query_as(
        "SELECT COALESCE(max(c), 0)::bigint FROM (
            SELECT sum(committed_minor) AS c FROM month_spend WHERE studio_run IS NULL
             GROUP BY workspace_id) per_ws",
    )
    .fetch_one(pool)
    .await?;
    let ratio = if cfg.monthly_budget_minor > 0 {
        max_committed as f64 / cfg.monthly_budget_minor as f64
    } else {
        0.0
    };
    gauge(
        &mut out,
        "contentos_budget_committed_ratio_max",
        "Highest share of the monthly budget committed by any workspace (1 = at the cap).",
        &one((ratio * 1000.0).round() / 1000.0),
    );
    Ok(out)
}
