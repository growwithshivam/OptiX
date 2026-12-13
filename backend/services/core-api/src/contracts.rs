//! M07 RaaS result contracts (ADR 0005): versioned objectives with deliverables,
//! targets and budget; separate observed actuals; evidence-backed verification.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::config::Config;
use crate::error::ApiError;
use crate::{jobs, supervisor};

pub const METRICS: [&str; 4] = ["views", "subscribers_gained", "watch_time_hours", "leads"];
pub const CHECK_VERSION: i32 = 1;

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub metric: String,
    pub target: f64,
    pub unit: String,
    #[serde(default)]
    pub baseline: Option<f64>,
    pub source: String,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ContractSpec {
    pub objective: String,
    pub brand_id: Uuid,
    /// Each topic becomes one video in the contract's supervised run.
    pub topics: Vec<String>,
    pub duration_days: i32,
    /// Deliverable: videos that reach human approval.
    pub approved_videos: i32,
    #[serde(default)]
    pub targets: Vec<Target>,
    pub budget_limit_minor: i64,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default = "two")]
    pub max_parallel: i32,
}
fn two() -> i32 {
    2
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateContract {
    pub title: String,
    pub spec: ContractSpec,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviseContract {
    pub spec: ContractSpec,
    pub reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordMetric {
    pub metric: String,
    pub value: f64,
    pub observed_at: DateTime<Utc>,
    pub source: String,
    #[serde(default)]
    pub evidence_ref: Option<String>,
    pub synthetic: bool,
}

#[derive(Debug, Serialize, Clone)]
pub struct VersionView {
    pub version: i32,
    pub spec: ContractSpec,
    pub reason: String,
    pub created_at: DateTime<Utc>,
    pub approved_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, Clone)]
pub struct CheckResult {
    pub check_id: String,
    pub outcome: String,
    pub evidence: Value,
}

#[derive(Debug, Serialize, Clone)]
pub struct Verification {
    /// Controllable work: did the agreed deliverables get produced and approved?
    pub delivery: CheckResult,
    /// Externally influenced outcomes, reported separately from delivery.
    pub targets: Vec<CheckResult>,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct ContractView {
    pub id: Uuid,
    pub title: String,
    pub status: String,
    pub current_version: i32,
    pub approved_version: Option<i32>,
    pub run_id: Option<Uuid>,
    pub started_at: Option<DateTime<Utc>>,
    pub ends_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub versions: Vec<VersionView>,
}

type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;

fn bad(m: impl Into<String>) -> ApiError {
    ApiError::bad_request(m)
}

fn illegal(status: &str, action: &str) -> ApiError {
    ApiError::conflict(
        "illegal_transition",
        format!("a {status} contract cannot {action}"),
    )
}

fn validate(cfg: &Config, ws: Uuid, s: &ContractSpec) -> Result<(), ApiError> {
    if !(3..=300).contains(&s.objective.trim().chars().count()) {
        return Err(bad("objective must be 3–300 characters"));
    }
    if s.topics.is_empty() || s.topics.len() > supervisor::MAX_NODES {
        return Err(bad(format!(
            "topics must list 1–{} videos",
            supervisor::MAX_NODES
        )));
    }
    if let Some(t) = s
        .topics
        .iter()
        .find(|t| !(3..=200).contains(&t.trim().chars().count()))
    {
        return Err(bad(format!("topic '{t}' must be 3–200 characters")));
    }
    if !(1..=90).contains(&s.duration_days) {
        return Err(bad("duration_days must be 1–90"));
    }
    if s.approved_videos < 1 || s.approved_videos as usize > s.topics.len() {
        return Err(bad(
            "approved_videos must be between 1 and the number of topics",
        ));
    }
    if s.targets.len() > 10 {
        return Err(bad("at most 10 targets"));
    }
    for t in &s.targets {
        if !METRICS.contains(&t.metric.as_str()) {
            return Err(bad(format!(
                "unknown metric '{}' (allowed: {})",
                t.metric,
                METRICS.join(", ")
            )));
        }
        if !t.target.is_finite()
            || t.target <= 0.0
            || t.baseline.is_some_and(|b| !b.is_finite() || b < 0.0)
        {
            return Err(bad(format!(
                "target for '{}' must be positive (baseline >= 0)",
                t.metric
            )));
        }
        if !(1..=20).contains(&t.unit.len()) || !(1..=80).contains(&t.source.len()) {
            return Err(bad(
                "each target needs a unit (1–20 chars) and a metric source (1–80 chars)",
            ));
        }
    }
    if let Some(p) = s
        .platforms
        .iter()
        .find(|p| !jobs::PLATFORMS.contains(&p.as_str()))
    {
        return Err(bad(format!("unsupported platform '{p}'")));
    }
    let need = s.topics.len() as i64 * cfg.default_job_budget_minor;
    if s.budget_limit_minor < need {
        return Err(bad(format!(
            "budget_limit_minor {} can't cover {} videos at {} each ({need})",
            s.budget_limit_minor,
            s.topics.len(),
            cfg.default_job_budget_minor
        )));
    }
    if s.budget_limit_minor > cfg.workspace_budget_minor(ws) {
        return Err(bad("budget_limit_minor is above the monthly budget cap"));
    }
    Ok(())
}

async fn require_brand(tx: &mut Tx<'_>, ctx: &AuthCtx, brand: Uuid) -> Result<(), ApiError> {
    let found: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM brands WHERE id=$1 AND workspace_id=$2")
            .bind(brand)
            .bind(ctx.workspace_id)
            .fetch_optional(&mut **tx)
            .await?;
    found
        .map(|_| ())
        .ok_or_else(|| bad("brand_id not found in this workspace"))
}

pub(crate) async fn audit(
    tx: &mut Tx<'_>,
    ctx: &AuthCtx,
    action: &str,
    id: Uuid,
    meta: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,'result_contract',$5,$6)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(format!("user:{}", ctx.user_id))
    .bind(action)
    .bind(id)
    .bind(meta)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct VersionRow {
    version: i32,
    spec: Value,
    reason: String,
    created_at: DateTime<Utc>,
    approved_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct Observation {
    value: f64,
    observed_at: DateTime<Utc>,
    source: String,
    evidence_ref: Option<String>,
    synthetic: bool,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    title: String,
    status: String,
    current_version: i32,
    approved_version: Option<i32>,
    run_id: Option<Uuid>,
    started_at: Option<DateTime<Utc>>,
    ends_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

const COLS: &str =
    "id, title, status, current_version, approved_version, run_id, started_at, ends_at, created_at";

async fn lock(tx: &mut Tx<'_>, ctx: &AuthCtx, id: Uuid) -> Result<Row, ApiError> {
    sqlx::query_as::<_, Row>(&format!(
        "SELECT {COLS} FROM result_contracts WHERE id=$1 AND workspace_id=$2 FOR UPDATE"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(ApiError::not_found)
}

pub(crate) async fn spec_of(
    tx: &mut Tx<'_>,
    id: Uuid,
    version: i32,
) -> Result<ContractSpec, ApiError> {
    let (v,): (Value,) =
        sqlx::query_as("SELECT spec FROM contract_versions WHERE contract_id=$1 AND version=$2")
            .bind(id)
            .bind(version)
            .fetch_one(&mut **tx)
            .await?;
    serde_json::from_value(v).map_err(|_| {
        ApiError::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "bad stored spec",
        )
    })
}

async fn insert_version(
    tx: &mut Tx<'_>,
    id: Uuid,
    version: i32,
    spec: &ContractSpec,
    reason: &str,
    actor: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO contract_versions (id, contract_id, version, spec, reason, created_by)
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(Uuid::new_v4())
    .bind(id)
    .bind(version)
    .bind(serde_json::to_value(spec).unwrap_or(Value::Null))
    .bind(reason)
    .bind(actor)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn create(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    req: CreateContract,
) -> Result<ContractView, ApiError> {
    ctx.require_write()?;
    let title = req.title.trim();
    if !(3..=120).contains(&title.chars().count()) {
        return Err(bad("title must be 3–120 characters"));
    }
    validate(cfg, ctx.workspace_id, &req.spec)?;
    let mut tx = pool.begin().await?;
    require_brand(&mut tx, ctx, req.spec.brand_id).await?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO result_contracts (id, workspace_id, owner_id, title, status) VALUES ($1,$2,$3,$4,'draft')",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(ctx.user_id)
    .bind(title)
    .execute(&mut *tx)
    .await?;
    insert_version(&mut tx, id, 1, &req.spec, "initial contract", ctx.user_id).await?;
    audit(&mut tx, ctx, "contract.create", id, json!({"version": 1})).await?;
    tx.commit().await?;
    get(pool, ctx, id).await
}

pub async fn get(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<ContractView, ApiError> {
    let r: Row = sqlx::query_as(&format!(
        "SELECT {COLS} FROM result_contracts WHERE id=$1 AND workspace_id=$2"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(ApiError::not_found)?;
    let rows: Vec<VersionRow> = sqlx::query_as(
        "SELECT version, spec, reason, created_at, approved_at FROM contract_versions
          WHERE contract_id=$1 ORDER BY version",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let mut versions = vec![];
    for r in rows {
        let spec = serde_json::from_value(r.spec).map_err(|_| {
            ApiError::new(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "bad stored spec",
            )
        })?;
        versions.push(VersionView {
            version: r.version,
            spec,
            reason: r.reason,
            created_at: r.created_at,
            approved_at: r.approved_at,
        });
    }
    Ok(ContractView {
        id: r.id,
        title: r.title,
        status: r.status,
        current_version: r.current_version,
        approved_version: r.approved_version,
        run_id: r.run_id,
        started_at: r.started_at,
        ends_at: r.ends_at,
        created_at: r.created_at,
        versions,
    })
}

pub async fn list(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<ContractView>, ApiError> {
    let ids: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM result_contracts WHERE workspace_id=$1 ORDER BY created_at DESC LIMIT 50",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let mut out = vec![];
    for (id,) in ids {
        out.push(get(pool, ctx, id).await?);
    }
    Ok(out)
}

/// A material change: append version N+1 and require approval again.
pub async fn revise(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
    req: ReviseContract,
) -> Result<ContractView, ApiError> {
    ctx.require_write()?;
    let reason = req.reason.trim();
    if !(1..=500).contains(&reason.chars().count()) {
        return Err(bad("reason must be 1–500 characters"));
    }
    validate(cfg, ctx.workspace_id, &req.spec)?;
    let mut tx = pool.begin().await?;
    let c = lock(&mut tx, ctx, id).await?;
    if !["draft", "approved"].contains(&c.status.as_str()) {
        return Err(illegal(&c.status, "be revised"));
    }
    require_brand(&mut tx, ctx, req.spec.brand_id).await?;
    let next = c.current_version + 1;
    insert_version(&mut tx, id, next, &req.spec, reason, ctx.user_id).await?;
    sqlx::query(
        "UPDATE result_contracts SET current_version=$2, status='draft', approved_version=NULL, updated_at=now()
          WHERE id=$1",
    )
    .bind(id)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        ctx,
        "contract.revise",
        id,
        json!({"version": next, "reason": reason}),
    )
    .await?;
    tx.commit().await?;
    get(pool, ctx, id).await
}

/// Owner approves the exact current version (it commits budget).
pub async fn approve(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    version: i32,
) -> Result<ContractView, ApiError> {
    ctx.require_owner()?;
    let mut tx = pool.begin().await?;
    let c = lock(&mut tx, ctx, id).await?;
    if c.status != "draft" {
        return Err(illegal(&c.status, "be approved"));
    }
    if version != c.current_version {
        return Err(ApiError::conflict(
            "version_mismatch",
            format!(
                "version {version} is not the current version {}",
                c.current_version
            ),
        ));
    }
    sqlx::query("UPDATE contract_versions SET approved_by=$3, approved_at=now() WHERE contract_id=$1 AND version=$2")
        .bind(id)
        .bind(version)
        .bind(ctx.user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE result_contracts SET status='approved', approved_version=$2, updated_at=now() WHERE id=$1")
        .bind(id)
        .bind(version)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        ctx,
        "contract.approve",
        id,
        json!({"version": version}),
    )
    .await?;
    tx.commit().await?;
    get(pool, ctx, id).await
}

/// Start an approved contract: its supervised run is created in the same
/// transaction (subject to autonomy and agent coverage).
pub async fn start(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
) -> Result<ContractView, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let c = lock(&mut tx, ctx, id).await?;
    if c.status != "approved" {
        return Err(illegal(&c.status, "start"));
    }
    let version = c.approved_version.unwrap_or(c.current_version);
    let spec = spec_of(&mut tx, id, version).await?;
    let nodes = spec
        .topics
        .iter()
        .enumerate()
        .map(|(i, t)| supervisor::NodeSpec {
            key: format!("v{}", i + 1),
            topic: t.trim().to_string(),
            target_seconds: 45,
            depends_on: vec![],
        })
        .collect();
    let run_id = supervisor::create_in(
        &mut tx,
        cfg,
        ctx,
        supervisor::CreateRun {
            objective: spec.objective.clone(),
            brand_id: spec.brand_id,
            nodes,
            max_parallel: spec.max_parallel,
            platforms: spec.platforms.clone(),
        },
    )
    .await?;
    sqlx::query(
        "UPDATE result_contracts SET status='active', run_id=$2, started_at=now(),
                ends_at = now() + make_interval(days => $3), updated_at=now() WHERE id=$1",
    )
    .bind(id)
    .bind(run_id)
    .bind(spec.duration_days)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        ctx,
        "contract.start",
        id,
        json!({"version": version, "run_id": run_id}),
    )
    .await?;
    tx.commit().await?;
    get(pool, ctx, id).await
}

pub async fn set_paused(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    paused: bool,
) -> Result<ContractView, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let c = lock(&mut tx, ctx, id).await?;
    let (from, to) = if paused {
        ("active", "paused")
    } else {
        ("paused", "active")
    };
    if c.status != from {
        return Err(illegal(&c.status, if paused { "pause" } else { "resume" }));
    }
    if let Some(run) = c.run_id {
        supervisor::set_paused(&mut tx, run, paused).await?;
    }
    sqlx::query("UPDATE result_contracts SET status=$2, updated_at=now() WHERE id=$1")
        .bind(id)
        .bind(to)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        ctx,
        if paused {
            "contract.pause"
        } else {
            "contract.resume"
        },
        id,
        json!({}),
    )
    .await?;
    tx.commit().await?;
    get(pool, ctx, id).await
}

pub async fn cancel(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<ContractView, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let c = lock(&mut tx, ctx, id).await?;
    if !["draft", "approved", "active", "paused"].contains(&c.status.as_str()) {
        return Err(illegal(&c.status, "be cancelled"));
    }
    sqlx::query("UPDATE result_contracts SET status='cancelled', updated_at=now() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    audit(&mut tx, ctx, "contract.cancel", id, json!({})).await?;
    tx.commit().await?;
    if let Some(run) = c.run_id {
        // The run may already be finished; that is fine.
        let _ = supervisor::cancel(pool, ctx, run).await;
    }
    get(pool, ctx, id).await
}

/// Record one observed actual. Actuals never overwrite targets.
pub async fn record_metric(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    m: RecordMetric,
) -> Result<(), ApiError> {
    ctx.require_write()?;
    let found: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM result_contracts WHERE id=$1 AND workspace_id=$2")
            .bind(id)
            .bind(ctx.workspace_id)
            .fetch_optional(pool)
            .await?;
    found.ok_or_else(ApiError::not_found)?;
    if !METRICS.contains(&m.metric.as_str()) {
        return Err(bad(format!("unknown metric '{}'", m.metric)));
    }
    if !m.value.is_finite() || m.value < 0.0 {
        return Err(bad("value must be a finite number >= 0"));
    }
    if !(1..=80).contains(&m.source.trim().len()) {
        return Err(bad("source must be 1–80 characters"));
    }
    sqlx::query(
        "INSERT INTO result_metrics (id, contract_id, metric, value, observed_at, source, evidence_ref, synthetic)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(Uuid::new_v4())
    .bind(id)
    .bind(&m.metric)
    .bind(m.value)
    .bind(m.observed_at)
    .bind(m.source.trim())
    .bind(&m.evidence_ref)
    .bind(m.synthetic)
    .execute(pool)
    .await?;
    Ok(())
}

/// Evidence-backed verification. Delivery (controllable) and targets (external)
/// are judged separately; no observation means `unknown`, never zero.
pub async fn verify(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Verification, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let c = lock(&mut tx, ctx, id).await?;
    if ["draft", "approved", "cancelled"].contains(&c.status.as_str()) {
        return Err(illegal(&c.status, "be verified"));
    }
    let version = c.approved_version.unwrap_or(c.current_version);
    let spec = spec_of(&mut tx, id, version).await?;
    let (ended,): (bool,) = sqlx::query_as(
        "SELECT COALESCE(ends_at <= now(), false) FROM result_contracts WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let (approved,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM agent_runs r
           JOIN plan_nodes n ON n.run_id = r.id AND n.plan_version = r.plan_version
           JOIN content_jobs j ON j.id = n.job_id
          WHERE r.id = $1 AND j.status IN ('APPROVED','SCHEDULED','PUBLISHED')",
    )
    .bind(c.run_id)
    .fetch_one(&mut *tx)
    .await?;
    let judge = |met: bool| -> &'static str {
        if met {
            "pass"
        } else if ended {
            "fail"
        } else {
            "unknown"
        }
    };
    let delivery = CheckResult {
        check_id: "delivery.approved_videos".into(),
        outcome: judge(approved >= spec.approved_videos as i64).into(),
        evidence: json!({"approved": approved, "required": spec.approved_videos, "window_ended": ended}),
    };
    let mut targets = vec![];
    for t in &spec.targets {
        let obs: Option<Observation> = sqlx::query_as(
            "SELECT value, observed_at, source, evidence_ref, synthetic FROM result_metrics
              WHERE contract_id=$1 AND metric=$2 ORDER BY observed_at DESC, created_at DESC LIMIT 1",
        )
        .bind(id)
        .bind(&t.metric)
        .fetch_optional(&mut *tx)
        .await?;
        let base = json!({"metric": t.metric, "target": t.target, "unit": t.unit, "baseline": t.baseline,
                          "metric_source": t.source, "window_ended": ended});
        let (outcome, evidence) = match obs {
            // No data is unknown even after the window: absence is not a measured zero.
            None => ("unknown", json!({"observed": null, "detail": base})),
            Some(Observation {
                value,
                observed_at,
                source,
                evidence_ref,
                synthetic,
            }) => (
                judge(value >= t.target),
                json!({"observed": value, "observed_at": observed_at, "source": source,
                       "evidence_ref": evidence_ref, "synthetic": synthetic, "detail": base}),
            ),
        };
        targets.push(CheckResult {
            check_id: format!("target.{}", t.metric),
            outcome: outcome.into(),
            evidence,
        });
    }
    for check in std::iter::once(&delivery).chain(targets.iter()) {
        sqlx::query(
            "INSERT INTO result_verifications (id, contract_id, contract_version, check_id, check_version, outcome, evidence)
             VALUES ($1,$2,$3,$4,$5,$6,$7)",
        )
        .bind(Uuid::new_v4())
        .bind(id)
        .bind(version)
        .bind(&check.check_id)
        .bind(CHECK_VERSION)
        .bind(&check.outcome)
        .bind(&check.evidence)
        .execute(&mut *tx)
        .await?;
    }
    let all_targets_pass = targets.iter().all(|t| t.outcome == "pass");
    let status = if delivery.outcome == "pass" && all_targets_pass {
        "completed"
    } else if ended && delivery.outcome == "pass" {
        "partially_achieved"
    } else if ended {
        "failed"
    } else {
        c.status.as_str()
    };
    if status != c.status {
        sqlx::query("UPDATE result_contracts SET status=$2, updated_at=now() WHERE id=$1")
            .bind(id)
            .bind(status)
            .execute(&mut *tx)
            .await?;
        audit(
            &mut tx,
            ctx,
            "contract.verified",
            id,
            json!({"from": c.status, "to": status}),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Verification {
        delivery,
        targets,
        status: status.into(),
    })
}
