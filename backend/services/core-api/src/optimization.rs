//! M13 bounded optimization (ADR 0009): compare a contract's actuals with its
//! targets, add one experiment video to its run, evaluate it on the next call,
//! and stop on end of window, budget, met targets, no improvement or max cycles.

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::config::Config;
use crate::error::ApiError;
use crate::{contracts, governance, supervisor};

pub const MAX_CYCLES: usize = 3;
/// Relative lift an experiment must show to justify another one.
pub const MIN_IMPROVEMENT: f64 = 0.05;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Cycle {
    pub id: Uuid,
    pub contract_id: Uuid,
    pub cycle: i32,
    pub status: String,
    pub stop_reason: Option<String>,
    pub hypothesis: Option<String>,
    pub plan_version: Option<i32>,
    pub experiment_key: Option<String>,
    pub evaluation: Value,
    pub created_at: DateTime<Utc>,
    pub evaluated_at: Option<DateTime<Utc>>,
}

const COLS: &str =
    "id, contract_id, cycle, status, stop_reason, hypothesis, plan_version, experiment_key,
                    evaluation, created_at, evaluated_at";

type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;

#[derive(sqlx::FromRow)]
struct ContractRow {
    status: String,
    version: i32,
    run_id: Option<Uuid>,
    ended: bool,
}

fn conflict(code: &'static str, msg: impl Into<String>) -> ApiError {
    ApiError::conflict(code, msg)
}

async fn latest(
    tx: &mut Tx<'_>,
    contract: Uuid,
    metric: &str,
) -> Result<Option<(f64, DateTime<Utc>)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT value, observed_at FROM result_metrics WHERE contract_id=$1 AND metric=$2
          ORDER BY observed_at DESC, created_at DESC LIMIT 1",
    )
    .bind(contract)
    .bind(metric)
    .fetch_optional(&mut **tx)
    .await
}

#[allow(clippy::too_many_arguments)]
async fn insert(
    tx: &mut Tx<'_>,
    ctx: &AuthCtx,
    contract: Uuid,
    cycle: i32,
    status: &str,
    stop_reason: Option<&str>,
    hypothesis: Option<&str>,
    plan: Option<(i32, &str)>,
    evaluation: Value,
) -> Result<Cycle, ApiError> {
    let row: Cycle = sqlx::query_as(&format!(
        "INSERT INTO optimization_cycles (id, workspace_id, contract_id, cycle, status, stop_reason, hypothesis,
                                          plan_version, experiment_key, evaluation)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING {COLS}"
    ))
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(contract)
    .bind(cycle)
    .bind(status)
    .bind(stop_reason)
    .bind(hypothesis)
    .bind(plan.map(|p| p.0))
    .bind(plan.map(|p| p.1))
    .bind(&evaluation)
    .fetch_one(&mut **tx)
    .await?;
    contracts::audit(
        tx,
        ctx,
        "optimization.cycle",
        contract,
        json!({"cycle": cycle, "status": status, "stop_reason": stop_reason}),
    )
    .await?;
    Ok(row)
}

/// Record a terminal stop; a running experiment is closed without a result.
async fn stop(
    mut tx: Tx<'_>,
    ctx: &AuthCtx,
    contract: Uuid,
    cycle: i32,
    reason: &str,
    evaluation: Value,
) -> Result<Cycle, ApiError> {
    sqlx::query(
        "UPDATE optimization_cycles SET status='evaluated', evaluated_at=now()
          WHERE contract_id=$1 AND status='running'",
    )
    .bind(contract)
    .execute(&mut *tx)
    .await?;
    let row = insert(
        &mut tx,
        ctx,
        contract,
        cycle,
        "stopped",
        Some(reason),
        None,
        None,
        evaluation,
    )
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// One bounded optimization step for an active contract (see module docs).
pub async fn optimize(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
) -> Result<Cycle, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    // The row lock serializes optimization of one contract.
    let c: ContractRow = sqlx::query_as(
        "SELECT status, COALESCE(approved_version, current_version) AS version, run_id,
                COALESCE(ends_at <= now(), false) AS ended
           FROM result_contracts WHERE id=$1 AND workspace_id=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    if c.status != "active" {
        return Err(conflict(
            "illegal_transition",
            format!("a {} contract cannot be optimized", c.status),
        ));
    }
    governance::require_not_stopped(&mut *tx, ctx.workspace_id).await?;
    let cycles: Vec<Cycle> = sqlx::query_as(&format!(
        "SELECT {COLS} FROM optimization_cycles WHERE contract_id=$1 ORDER BY cycle"
    ))
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    if let Some(s) = cycles.iter().find(|x| x.status == "stopped") {
        return Err(conflict(
            "optimization_stopped",
            format!(
                "optimization stopped: {}",
                s.stop_reason.as_deref().unwrap_or("")
            ),
        ));
    }
    let next = cycles.iter().map(|x| x.cycle).max().unwrap_or(0) + 1;
    let Some(run_id) = c.run_id else {
        return Err(conflict("illegal_transition", "the contract has no run"));
    };
    if c.ended {
        return stop(tx, ctx, id, next, "contract_ended", json!({})).await;
    }

    // Compare actuals with targets. No observation is unknown, never zero.
    let spec = contracts::spec_of(&mut tx, id, c.version).await?;
    let mut observed = vec![];
    for t in &spec.targets {
        if let Some((value, at)) = latest(&mut tx, id, &t.metric).await? {
            observed.push((t, value, at));
        }
    }
    if observed.is_empty() {
        return Err(conflict(
            "no_observations",
            "record a measurement for a target before optimizing",
        ));
    }
    let snapshot: Vec<Value> = observed
        .iter()
        .map(|(t, v, _)| json!({"metric": t.metric, "observed": v, "target": t.target}))
        .collect();
    if observed.len() == spec.targets.len() && observed.iter().all(|(t, v, _)| *v >= t.target) {
        return stop(
            tx,
            ctx,
            id,
            next,
            "targets_met",
            json!({"targets": snapshot}),
        )
        .await;
    }
    // The furthest-behind measured target is the one to work on.
    let Some(&(target, value, observed_at)) = observed
        .iter()
        .filter(|(t, v, _)| *v < t.target)
        .min_by(|a, b| (a.1 / a.0.target).total_cmp(&(b.1 / b.0.target)))
    else {
        return Err(conflict(
            "no_observations",
            "the unmet targets have no measurement yet",
        ));
    };

    // Evaluate the experiment in flight before starting another.
    if let Some(prev) = cycles.iter().find(|x| x.status == "running") {
        let node: Option<(String,)> = sqlx::query_as(
            "SELECT n.status FROM plan_nodes n JOIN agent_runs r ON r.id = n.run_id AND n.plan_version = r.plan_version
              WHERE r.id=$1 AND n.key=$2",
        )
        .bind(run_id)
        .bind(&prev.experiment_key)
        .fetch_optional(&mut *tx)
        .await?;
        let result = match node.as_ref().map(|n| n.0.as_str()) {
            Some("pending") | Some("running") => {
                return Err(conflict(
                    "experiment_running",
                    format!("experiment {} is still being made", next - 1),
                ))
            }
            Some("succeeded") => {
                let metric = prev.evaluation["metric"].as_str().unwrap_or_default();
                let before = prev.evaluation["observed"].as_f64().unwrap_or(0.0);
                let now = match latest(&mut tx, id, metric).await? {
                    Some((v, at)) if at > prev.created_at => v,
                    _ => {
                        return Err(conflict(
                            "awaiting_metrics",
                            format!(
                                "no new {metric} measurement since experiment {} started",
                                prev.cycle
                            ),
                        ))
                    }
                };
                let improvement = if before > 0.0 {
                    (now - before) / before
                } else if now > 0.0 {
                    1.0
                } else {
                    0.0
                };
                json!({"outcome": "measured", "observed": now, "improvement": improvement})
            }
            // Replanned away, failed or cancelled: no evidence either way.
            _ => json!({"outcome": "not_completed"}),
        };
        sqlx::query(
            "UPDATE optimization_cycles SET status='evaluated', evaluated_at=now(),
                    evaluation = evaluation || jsonb_build_object('result', $2::jsonb)
              WHERE id=$1",
        )
        .bind(prev.id)
        .bind(&result)
        .execute(&mut *tx)
        .await?;
        if let Some(lift) = result["improvement"].as_f64() {
            if lift < MIN_IMPROVEMENT {
                return stop(
                    tx,
                    ctx,
                    id,
                    next,
                    "insufficient_improvement",
                    json!({"experiment_cycle": prev.cycle, "improvement": lift, "min_improvement": MIN_IMPROVEMENT}),
                )
                .await;
            }
        }
    }

    // Budget: what the contract's videos committed, against one more video.
    let (committed,): (i64,) = sqlx::query_as(
        "SELECT COALESCE(SUM(GREATEST(res - rel, act)), 0)::bigint FROM (
            SELECT COALESCE(SUM(amount_minor) FILTER (WHERE kind='reservation'),0) AS res,
                   COALESCE(SUM(amount_minor) FILTER (WHERE kind='release'),0) AS rel,
                   COALESCE(SUM(amount_minor) FILTER (WHERE kind='actual'),0) AS act
              FROM usage_ledger
             WHERE job_id IN (SELECT job_id FROM plan_nodes WHERE run_id=$1 AND job_id IS NOT NULL)
             GROUP BY job_id) per_job",
    )
    .bind(run_id)
    .fetch_one(&mut *tx)
    .await?;
    let remaining = spec.budget_limit_minor - committed;
    let cost = cfg.default_job_budget_minor;
    if remaining < cost {
        return stop(
            tx,
            ctx,
            id,
            next,
            "budget_exhausted",
            json!({"remaining_budget_minor": remaining, "cost_estimate_minor": cost}),
        )
        .await;
    }
    if cycles.len() >= MAX_CYCLES {
        return stop(
            tx,
            ctx,
            id,
            next,
            "max_cycles",
            json!({"max_cycles": MAX_CYCLES}),
        )
        .await;
    }

    // A failed or paused run would have its failed nodes silently retried by a replan.
    let (run_status,): (String,) = sqlx::query_as("SELECT status FROM agent_runs WHERE id=$1")
        .bind(run_id)
        .fetch_one(&mut *tx)
        .await?;
    if run_status != "active" && run_status != "completed" {
        return Err(conflict(
            "run_not_ready",
            format!("the contract's run is {run_status}"),
        ));
    }
    // Experiment: a new hook on the best-performing delivered topic.
    let best: Option<(String,)> = sqlx::query_as(
        "SELECT n.topic FROM plan_nodes n JOIN agent_runs r ON r.id = n.run_id AND n.plan_version = r.plan_version
           LEFT JOIN LATERAL (SELECT (s.metrics->>'views')::float8 AS views FROM analytics_snapshots s
                               WHERE s.job_id = n.job_id ORDER BY s.observed_at DESC LIMIT 1) a ON true
          WHERE r.id=$1 AND n.status='succeeded' AND n.key NOT LIKE 'x%'
          ORDER BY a.views DESC NULLS LAST, n.key LIMIT 1",
    )
    .bind(run_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((best,)) = best else {
        return Err(conflict(
            "nothing_delivered",
            "no finished video to learn from yet",
        ));
    };
    let base: String = best.chars().take(170).collect();
    let key = format!("x{next}");
    let hypothesis = format!(
        "A new hook on \"{base}\" lifts {} from {value} toward {}.",
        target.metric, target.target
    );
    let reason: String = format!("optimization cycle {next}: {hypothesis}")
        .chars()
        .take(500)
        .collect();
    let node = supervisor::NodeSpec {
        key: key.clone(),
        topic: format!("{base} (new hook {next})"),
        target_seconds: 45,
        depends_on: vec![],
    };
    let version = supervisor::add_node_in(&mut tx, ctx, run_id, node, &reason).await?;
    let evaluation = json!({
        "metric": target.metric, "observed": value, "observed_at": observed_at, "target": target.target,
        "gap": target.target - value, "targets": snapshot,
        "remaining_budget_minor": remaining, "cost_estimate_minor": cost,
    });
    let row = insert(
        &mut tx,
        ctx,
        id,
        next,
        "running",
        None,
        Some(&hypothesis),
        Some((version, &key)),
        evaluation,
    )
    .await?;
    tx.commit().await?;
    Ok(row)
}

pub async fn list(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Vec<Cycle>, ApiError> {
    let found: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM result_contracts WHERE id=$1 AND workspace_id=$2")
            .bind(id)
            .bind(ctx.workspace_id)
            .fetch_optional(pool)
            .await?;
    if found.is_none() {
        return Err(ApiError::not_found());
    }
    Ok(sqlx::query_as(&format!(
        "SELECT {COLS} FROM optimization_cycles WHERE contract_id=$1 ORDER BY cycle"
    ))
    .bind(id)
    .fetch_all(pool)
    .await?)
}
