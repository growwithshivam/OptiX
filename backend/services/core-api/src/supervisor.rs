//! M05 supervisor (ADR 0003): an agent run turns an objective into a bounded DAG
//! of video jobs, starts nodes whose dependencies succeeded, and replans by
//! appending immutable plan versions.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{Acquire, PgPool};
use uuid::Uuid;

use crate::auth::{AuthCtx, Role};
use crate::config::Config;
use crate::error::ApiError;
use crate::jobs::{self, CreateJob};

pub const MAX_NODES: usize = 30;
pub const MAX_DEPENDENTS: usize = 10;
pub const MAX_DEPTH: usize = 10;
pub const MAX_PLAN_VERSIONS: i32 = 5;

fn default_seconds() -> i32 {
    45
}
fn default_parallel() -> i32 {
    2
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NodeSpec {
    pub key: String,
    pub topic: String,
    #[serde(default = "default_seconds")]
    pub target_seconds: i32,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct CreateRun {
    pub objective: String,
    pub brand_id: Uuid,
    pub nodes: Vec<NodeSpec>,
    #[serde(default = "default_parallel")]
    pub max_parallel: i32,
    #[serde(default)]
    pub platforms: Vec<String>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ReplanReq {
    pub nodes: Vec<NodeSpec>,
    pub reason: String,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct NodeView {
    pub key: String,
    pub topic: String,
    pub target_seconds: i32,
    pub depends_on: Vec<String>,
    pub status: String,
    pub job_id: Option<Uuid>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct PlanVersionView {
    pub version: i32,
    pub reason: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct RunView {
    pub id: Uuid,
    pub objective: String,
    pub brand_id: Uuid,
    pub status: String,
    pub plan_version: i32,
    pub max_parallel: i32,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Nodes of the current plan version.
    pub nodes: Vec<NodeView>,
    pub versions: Vec<PlanVersionView>,
}

/// Validate a plan and return its keys in a dependency-respecting order.
/// Rejects duplicates, unknown or self dependencies, cycles, and plans that are
/// too big, too wide or too deep (spec §5: bounded DAGs, no unbounded fan-out).
pub fn validate_plan(nodes: &[NodeSpec]) -> Result<Vec<String>, String> {
    if nodes.is_empty() {
        return Err("a plan needs at least one node".into());
    }
    if nodes.len() > MAX_NODES {
        return Err(format!("a plan may have at most {MAX_NODES} nodes"));
    }
    let mut keys = HashSet::new();
    for n in nodes {
        let k = n.key.as_str();
        let ok_key = (1..=40).contains(&k.len())
            && k.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_');
        if !ok_key {
            return Err(format!(
                "node key '{k}' must be 1–40 chars of a-z, 0-9, '-' or '_'"
            ));
        }
        if !keys.insert(k) {
            return Err(format!("duplicate node key '{k}'"));
        }
        let t = n.topic.trim().chars().count();
        if !(3..=200).contains(&t) {
            return Err(format!("node '{k}': topic must be 3–200 characters"));
        }
        if !(15..=180).contains(&n.target_seconds) {
            return Err(format!("node '{k}': target_seconds must be 15–180"));
        }
    }
    let mut dependents: HashMap<&str, usize> = HashMap::new();
    for n in nodes {
        for d in &n.depends_on {
            if d == &n.key {
                return Err(format!("node '{}' depends on itself", n.key));
            }
            if !keys.contains(d.as_str()) {
                return Err(format!("node '{}' depends on unknown node '{d}'", n.key));
            }
            *dependents.entry(d.as_str()).or_default() += 1;
        }
    }
    if let Some((k, _)) = dependents.iter().find(|(_, c)| **c > MAX_DEPENDENTS) {
        return Err(format!(
            "node '{k}' has more than {MAX_DEPENDENTS} dependents"
        ));
    }
    // Kahn's algorithm: topological order, cycle detection and depth in one pass.
    let mut indegree: HashMap<&str, usize> = nodes
        .iter()
        .map(|n| (n.key.as_str(), n.depends_on.len()))
        .collect();
    let mut depth: HashMap<&str, usize> = HashMap::new();
    let mut ready: Vec<&str> = nodes
        .iter()
        .filter(|n| n.depends_on.is_empty())
        .map(|n| n.key.as_str())
        .collect();
    let mut order = vec![];
    while let Some(k) = ready.pop() {
        let dk = *depth.entry(k).or_insert(1);
        if dk > MAX_DEPTH {
            return Err(format!("the plan is deeper than {MAX_DEPTH} levels"));
        }
        order.push(k.to_string());
        for n in nodes.iter().filter(|n| n.depends_on.iter().any(|d| d == k)) {
            let e = depth.entry(n.key.as_str()).or_insert(0);
            *e = (*e).max(dk + 1);
            let deg = indegree.get_mut(n.key.as_str()).unwrap();
            *deg -= 1;
            if *deg == 0 {
                ready.push(n.key.as_str());
            }
        }
    }
    if order.len() != nodes.len() {
        return Err("the plan has a dependency cycle".into());
    }
    Ok(order)
}

const RUN_COLS: &str =
    "id, objective, brand_id, status, plan_version, max_parallel, last_error, created_at, updated_at";

#[derive(sqlx::FromRow)]
struct RunRow {
    id: Uuid,
    objective: String,
    brand_id: Uuid,
    status: String,
    plan_version: i32,
    max_parallel: i32,
    last_error: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;

async fn current_nodes(
    tx: &mut Tx<'_>,
    run_id: Uuid,
    version: i32,
) -> Result<Vec<NodeView>, sqlx::Error> {
    sqlx::query_as(
        "SELECT key, topic, target_seconds, depends_on, status, job_id FROM plan_nodes
          WHERE run_id=$1 AND plan_version=$2 ORDER BY created_at, key",
    )
    .bind(run_id)
    .bind(version)
    .fetch_all(&mut **tx)
    .await
}

/// Insert a plan version and its nodes. `carried` keeps the state of nodes whose
/// work is reused from the previous version (key -> (status, job)).
async fn insert_plan(
    tx: &mut Tx<'_>,
    run_id: Uuid,
    version: i32,
    reason: &str,
    nodes: &[NodeSpec],
    carried: &HashMap<String, (String, Option<Uuid>)>,
    actor: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO plan_versions (id, run_id, version, reason, nodes, created_by) VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(Uuid::new_v4())
    .bind(run_id)
    .bind(version)
    .bind(reason)
    .bind(json!(nodes))
    .bind(actor)
    .execute(&mut **tx)
    .await?;
    for n in nodes {
        let (status, job) = carried
            .get(&n.key)
            .cloned()
            .unwrap_or_else(|| ("pending".to_string(), None));
        sqlx::query(
            "INSERT INTO plan_nodes (id, run_id, plan_version, key, topic, target_seconds, depends_on, status, job_id)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        )
        .bind(Uuid::new_v4())
        .bind(run_id)
        .bind(version)
        .bind(&n.key)
        .bind(n.topic.trim())
        .bind(n.target_seconds)
        .bind(&n.depends_on)
        .bind(status)
        .bind(job)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn audit(
    tx: &mut Tx<'_>,
    ctx: &AuthCtx,
    action: &str,
    run_id: Uuid,
    meta: serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,'agent_run',$5,$6)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(format!("user:{}", ctx.user_id))
    .bind(action)
    .bind(run_id)
    .bind(meta)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn lock_run(tx: &mut Tx<'_>, ctx: &AuthCtx, id: Uuid) -> Result<RunRow, ApiError> {
    sqlx::query_as::<_, RunRow>(&format!(
        "SELECT {RUN_COLS} FROM agent_runs WHERE id=$1 AND workspace_id=$2 FOR UPDATE"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(ApiError::not_found)
}

pub async fn create(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    req: CreateRun,
) -> Result<RunView, ApiError> {
    let mut tx = pool.begin().await?;
    let id = create_in(&mut tx, cfg, ctx, req).await?;
    tx.commit().await?;
    get(pool, ctx, id).await
}

/// Create a run inside the caller's transaction (a result contract starts its
/// run atomically with its own state change). Returns the run id.
pub async fn create_in(
    tx: &mut Tx<'_>,
    cfg: &Config,
    ctx: &AuthCtx,
    req: CreateRun,
) -> Result<Uuid, ApiError> {
    ctx.require_write()?;
    let objective = req.objective.trim();
    if !(3..=300).contains(&objective.chars().count()) {
        return Err(ApiError::bad_request("objective must be 3–300 characters"));
    }
    if !(1..=10).contains(&req.max_parallel) {
        return Err(ApiError::bad_request("max_parallel must be 1–10"));
    }
    if let Some(p) = req
        .platforms
        .iter()
        .find(|p| !jobs::PLATFORMS.contains(&p.as_str()))
    {
        return Err(ApiError::bad_request(format!("unsupported platform '{p}'")));
    }
    validate_plan(&req.nodes).map_err(ApiError::bad_request)?;
    let need = req.nodes.len() as i64 * cfg.default_job_budget_minor;
    let cap = cfg.workspace_budget_minor(ctx.workspace_id);
    if need > cap {
        return Err(ApiError::bad_request(format!(
            "{} jobs need {need} minor units of budget, more than the monthly cap of {cap}",
            req.nodes.len()
        )));
    }
    let brand: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM brands WHERE id=$1 AND workspace_id=$2")
            .bind(req.brand_id)
            .bind(ctx.workspace_id)
            .fetch_optional(&mut **tx)
            .await?;
    brand.ok_or_else(|| ApiError::bad_request("brand_id not found in this workspace"))?;
    crate::agents::require_full_coverage(tx, ctx.workspace_id).await?;
    let level = crate::governance::autonomy_level(&mut **tx, ctx.workspace_id).await?;
    let status = status_for_level(level)?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO agent_runs (id, workspace_id, brand_id, objective, status, plan_version, max_parallel,
                                 platforms, created_by)
         VALUES ($1,$2,$3,$4,$8,1,$5,$6,$7)",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(req.brand_id)
    .bind(objective)
    .bind(req.max_parallel)
    .bind(&req.platforms)
    .bind(ctx.user_id)
    .bind(status)
    .execute(&mut **tx)
    .await?;
    if status == "awaiting_approval" {
        crate::governance::open_request(
            tx,
            ctx.workspace_id,
            "run.dispatch",
            id,
            &plan_digest(id, 1, &req.nodes),
            objective,
        )
        .await?;
    }
    insert_plan(
        tx,
        id,
        1,
        "initial plan",
        &req.nodes,
        &HashMap::new(),
        ctx.user_id,
    )
    .await?;
    audit(tx, ctx, "run.create", id, json!({"nodes": req.nodes.len()})).await?;
    Ok(id)
}

pub async fn get(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<RunView, ApiError> {
    let r: RunRow = sqlx::query_as(&format!(
        "SELECT {RUN_COLS} FROM agent_runs WHERE id=$1 AND workspace_id=$2"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(ApiError::not_found)?;
    let mut tx = pool.begin().await?;
    let nodes = current_nodes(&mut tx, r.id, r.plan_version).await?;
    let versions: Vec<PlanVersionView> = sqlx::query_as(
        "SELECT version, reason, created_at FROM plan_versions WHERE run_id=$1 ORDER BY version",
    )
    .bind(r.id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(RunView {
        id: r.id,
        objective: r.objective,
        brand_id: r.brand_id,
        status: r.status,
        plan_version: r.plan_version,
        max_parallel: r.max_parallel,
        last_error: r.last_error,
        created_at: r.created_at,
        updated_at: r.updated_at,
        nodes,
        versions,
    })
}

pub async fn list(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<RunView>, ApiError> {
    let ids: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM agent_runs WHERE workspace_id=$1 ORDER BY created_at DESC LIMIT 50",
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

/// Append plan version N+1. Unchanged nodes keep finished or running work; the
/// jobs of running nodes the new plan drops are cancelled.
pub async fn replan(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    req: ReplanReq,
) -> Result<RunView, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let to_cancel = replan_in(&mut tx, ctx, id, req, false).await?;
    tx.commit().await?;
    for job in to_cancel {
        // Best effort: the job may already have finished or been cancelled.
        let _ = jobs::cancel(pool, ctx, job).await;
    }
    get(pool, ctx, id).await
}

/// Append one node to a run's current plan as a new plan version, reopening a
/// completed run (an optimization experiment, ADR 0009). Returns the new version.
pub async fn add_node_in(
    tx: &mut Tx<'_>,
    ctx: &AuthCtx,
    run_id: Uuid,
    node: NodeSpec,
    reason: &str,
) -> Result<i32, ApiError> {
    let run = lock_run(tx, ctx, run_id).await?;
    let mut nodes: Vec<NodeSpec> = current_nodes(tx, run.id, run.plan_version)
        .await?
        .into_iter()
        .map(|n| NodeSpec {
            key: n.key,
            topic: n.topic,
            target_seconds: n.target_seconds,
            depends_on: n.depends_on,
        })
        .collect();
    nodes.push(node);
    let req = ReplanReq {
        nodes,
        reason: reason.into(),
    };
    // Every existing node is carried unchanged, so nothing is cancelled.
    replan_in(tx, ctx, run_id, req, true).await?;
    Ok(run.plan_version + 1)
}

/// Replan inside `tx`; returns jobs to cancel after commit. `reopen` also
/// accepts a completed run.
async fn replan_in(
    tx: &mut Tx<'_>,
    ctx: &AuthCtx,
    id: Uuid,
    req: ReplanReq,
    reopen: bool,
) -> Result<Vec<Uuid>, ApiError> {
    let reason = req.reason.trim();
    if !(1..=500).contains(&reason.chars().count()) {
        return Err(ApiError::bad_request("reason must be 1–500 characters"));
    }
    validate_plan(&req.nodes).map_err(ApiError::bad_request)?;
    let run = lock_run(tx, ctx, id).await?;
    if !(LIVE.contains(&run.status.as_str()) || reopen && run.status == "completed") {
        return Err(ApiError::conflict(
            "illegal_transition",
            format!("a {} run cannot be replanned", run.status),
        ));
    }
    let level = crate::governance::autonomy_level(&mut **tx, ctx.workspace_id).await?;
    let status = status_for_level(level)?;
    if run.plan_version >= MAX_PLAN_VERSIONS {
        return Err(ApiError::conflict(
            "replan_limit",
            format!("a run may have at most {MAX_PLAN_VERSIONS} plan versions"),
        ));
    }
    let current = current_nodes(tx, run.id, run.plan_version).await?;
    let mut carried = HashMap::new();
    for n in &req.nodes {
        if let Some(c) = current.iter().find(|c| c.key == n.key) {
            let same = c.topic == n.topic.trim() && c.target_seconds == n.target_seconds;
            if same && (c.status == "succeeded" || c.status == "running") {
                carried.insert(n.key.clone(), (c.status.clone(), c.job_id));
            }
        }
    }
    let to_cancel: Vec<Uuid> = current
        .iter()
        .filter(|c| c.status == "running" && !carried.contains_key(&c.key))
        .filter_map(|c| c.job_id)
        .collect();
    let next = run.plan_version + 1;
    insert_plan(tx, run.id, next, reason, &req.nodes, &carried, ctx.user_id).await?;
    sqlx::query(
        "UPDATE agent_runs SET plan_version=$2, status=$3, last_error=NULL, updated_at=now() WHERE id=$1",
    )
    .bind(run.id)
    .bind(next)
    .bind(status)
    .execute(&mut **tx)
    .await?;
    if status == "awaiting_approval" {
        // Supersedes the request for the previous plan: its digest no longer matches.
        crate::governance::open_request(
            tx,
            ctx.workspace_id,
            "run.dispatch",
            run.id,
            &plan_digest(run.id, next, &req.nodes),
            &run.objective,
        )
        .await?;
    } else {
        crate::governance::supersede_requests(tx, run.id).await?;
    }
    audit(
        tx,
        ctx,
        "run.replan",
        run.id,
        json!({"version": next, "reason": reason}),
    )
    .await?;
    Ok(to_cancel)
}

pub async fn cancel(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<RunView, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let run = lock_run(&mut tx, ctx, id).await?;
    if !LIVE.contains(&run.status.as_str()) {
        return Err(ApiError::conflict(
            "illegal_transition",
            format!("a {} run cannot be cancelled", run.status),
        ));
    }
    crate::governance::supersede_requests(&mut tx, run.id).await?;
    let running: Vec<(Uuid,)> = sqlx::query_as(
        "UPDATE plan_nodes SET status='cancelled', updated_at=now()
          WHERE run_id=$1 AND plan_version=$2 AND status IN ('pending','running') RETURNING job_id",
    )
    .bind(run.id)
    .bind(run.plan_version)
    .fetch_all(&mut *tx)
    .await
    .map(|rows: Vec<(Option<Uuid>,)>| {
        rows.into_iter()
            .filter_map(|(j,)| j.map(|j| (j,)))
            .collect()
    })?;
    sqlx::query("UPDATE agent_runs SET status='cancelled', updated_at=now() WHERE id=$1")
        .bind(run.id)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        ctx,
        "run.cancel",
        run.id,
        json!({"jobs": running.len()}),
    )
    .await?;
    tx.commit().await?;
    for (job,) in running {
        let _ = jobs::cancel(pool, ctx, job).await;
    }
    get(pool, ctx, id).await
}

#[derive(sqlx::FromRow)]
struct TickRow {
    workspace_id: Uuid,
    brand_id: Uuid,
    language: String,
    status: String,
    plan_version: i32,
    max_parallel: i32,
    platforms: Vec<String>,
    created_by: Uuid,
}

/// One supervisor pass over live runs: sync node states from their jobs, block
/// or complete runs, and start ready nodes within each run's `max_parallel`.
/// Returns how many jobs it started. Safe to run from several processes: each
/// run is locked with SKIP LOCKED.
pub async fn tick(pool: &PgPool, cfg: &Config) -> Result<usize, ApiError> {
    let ids: Vec<(Uuid,)> = sqlx::query_as(
        // Runs of stopped workspaces are left out, and the 50 looked at go to the back of the line.
        "UPDATE agent_runs SET checked_at = now() WHERE id IN (
            SELECT r.id FROM agent_runs r
             WHERE r.status IN ('active','blocked')
               AND NOT EXISTS (SELECT 1 FROM workspace_controls wc
                                WHERE wc.workspace_id = r.workspace_id AND wc.emergency_stop)
               AND NOT module_is_off(r.workspace_id, 'runs') AND NOT module_is_off(r.workspace_id, 'videos')
             ORDER BY r.checked_at NULLS FIRST, r.created_at LIMIT 50 FOR UPDATE SKIP LOCKED)
         RETURNING id",
    )
    .fetch_all(pool)
    .await?;
    let mut started = 0;
    for (run_id,) in ids {
        let mut tx = pool.begin().await?;
        let row: Option<TickRow> = sqlx::query_as(
            "SELECT r.workspace_id, r.brand_id, b.language, r.status, r.plan_version, r.max_parallel,
                    r.platforms, r.created_by
               FROM agent_runs r JOIN brands b ON b.id = r.brand_id
              WHERE r.id=$1 AND r.status IN ('active','blocked')
                AND NOT (SELECT emergency_stop FROM system_controls WHERE id = 1)
                AND NOT EXISTS (SELECT 1 FROM workspace_controls wc
                                 WHERE wc.workspace_id = r.workspace_id AND wc.emergency_stop)
                AND NOT module_is_off(r.workspace_id, 'runs') AND NOT module_is_off(r.workspace_id, 'videos')
              FOR UPDATE OF r SKIP LOCKED",
        )
        .bind(run_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(r) = row else {
            continue;
        };
        // A job that produced its video (waiting for review or later) is a succeeded node.
        sqlx::query(
            "UPDATE plan_nodes n SET updated_at=now(), status = CASE
                 WHEN j.status IN ('AWAITING_APPROVAL','APPROVED','SCHEDULED','PUBLISHED','PUBLISH_UNKNOWN') THEN 'succeeded'
                 WHEN j.status = 'FAILED' THEN 'failed'
                 WHEN j.status = 'CANCELLED' THEN 'cancelled'
                 ELSE 'running' END
               FROM content_jobs j
              WHERE n.job_id = j.id AND n.run_id=$1 AND n.plan_version=$2 AND n.status='running'",
        )
        .bind(run_id)
        .bind(r.plan_version)
        .execute(&mut *tx)
        .await?;
        let nodes = current_nodes(&mut tx, run_id, r.plan_version).await?;
        let next_status = if nodes
            .iter()
            .any(|n| n.status == "failed" || n.status == "cancelled")
        {
            "blocked"
        } else if nodes.iter().all(|n| n.status == "succeeded") {
            "completed"
        } else {
            "active"
        };
        if next_status != r.status {
            sqlx::query("UPDATE agent_runs SET status=$2, updated_at=now() WHERE id=$1")
                .bind(run_id)
                .bind(next_status)
                .execute(&mut *tx)
                .await?;
        }
        if next_status == "active" {
            let done: HashSet<&str> = nodes
                .iter()
                .filter(|n| n.status == "succeeded")
                .map(|n| n.key.as_str())
                .collect();
            let running = nodes.iter().filter(|n| n.status == "running").count() as i32;
            let slots = (r.max_parallel - running).max(0) as usize;
            let ready: Vec<&NodeView> = nodes
                .iter()
                .filter(|n| {
                    n.status == "pending" && n.depends_on.iter().all(|d| done.contains(d.as_str()))
                })
                .take(slots)
                .collect();
            // The run acts with its creator's workspace, never with more than write access.
            let ctx = AuthCtx {
                workspace_id: r.workspace_id,
                user_id: r.created_by,
                role: Role::Editor,
            };
            for n in ready {
                let req = CreateJob {
                    brand_id: r.brand_id,
                    topic: n.topic.clone(),
                    format: "short".into(),
                    language: r.language.clone(),
                    target_seconds: n.target_seconds,
                    platforms: r.platforms.clone(),
                    budget_minor: None,
                    simulate: None,
                    reference_id: None,
                    style_kit_id: None,
                };
                // Savepoint: a refused job (budget cap, missing agent) leaves no half-written rows.
                let mut sp = (&mut tx).begin().await?;
                match jobs::create_in(&mut sp, cfg, &ctx, req).await {
                    Ok(job) => {
                        sp.commit().await?;
                        sqlx::query(
                            "UPDATE plan_nodes SET status='running', job_id=$4, updated_at=now()
                              WHERE run_id=$1 AND plan_version=$2 AND key=$3",
                        )
                        .bind(run_id)
                        .bind(r.plan_version)
                        .bind(&n.key)
                        .bind(job)
                        .execute(&mut *tx)
                        .await?;
                        started += 1;
                    }
                    Err(e) => {
                        drop(sp);
                        sqlx::query(
                            "UPDATE agent_runs SET last_error=$2, updated_at=now() WHERE id=$1",
                        )
                        .bind(run_id)
                        .bind(format!("{}: {}", e.code, e.message))
                        .execute(&mut *tx)
                        .await?;
                        break; // retry on a later tick (e.g. once budget frees up)
                    }
                }
            }
        }
        tx.commit().await?;
    }
    Ok(started)
}

/// Pause or resume dispatch of a run (used by result contracts). A paused run is
/// skipped by the supervisor tick; a blocked run stays blocked.
pub async fn set_paused(tx: &mut Tx<'_>, run_id: Uuid, paused: bool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE agent_runs SET status = CASE WHEN $2 THEN 'paused' ELSE 'active' END, updated_at = now()
          WHERE id = $1 AND status = CASE WHEN $2 THEN 'active' ELSE 'paused' END",
    )
    .bind(run_id)
    .bind(paused)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Run states that can still be replanned or cancelled.
const LIVE: [&str; 5] = [
    "proposed",
    "awaiting_approval",
    "active",
    "paused",
    "blocked",
];

/// What a new or replanned run may do at each autonomy level (ADR 0004).
fn status_for_level(level: i32) -> Result<&'static str, ApiError> {
    match level {
        0 => Err(ApiError::conflict(
            "autonomy_level",
            "autonomy level 0 (manual) does not allow supervised runs",
        )),
        1 => Ok("proposed"),
        2 => Ok("awaiting_approval"),
        _ => Ok("active"),
    }
}

/// Digest of exactly what a dispatch approval authorises: this run, this plan
/// version, these nodes.
pub fn plan_digest(run_id: Uuid, version: i32, nodes: &[NodeSpec]) -> String {
    let body = serde_json::to_string(nodes).unwrap_or_default();
    hex::encode(Sha256::digest(
        format!("{run_id}|{version}|{body}").as_bytes(),
    ))
}

/// Apply an approval decision for `run.dispatch`, rechecking the digest against
/// the run's current plan before anything is dispatched.
pub async fn apply_dispatch_decision(
    tx: &mut Tx<'_>,
    workspace_id: Uuid,
    run_id: Uuid,
    digest: &str,
    approved: bool,
) -> Result<(), ApiError> {
    let row: Option<(String, i32, serde_json::Value)> = sqlx::query_as(
        "SELECT r.status, r.plan_version, v.nodes FROM agent_runs r
           JOIN plan_versions v ON v.run_id = r.id AND v.version = r.plan_version
          WHERE r.id=$1 AND r.workspace_id=$2 FOR UPDATE OF r",
    )
    .bind(run_id)
    .bind(workspace_id)
    .fetch_optional(&mut **tx)
    .await?;
    let (status, version, nodes) = row.ok_or_else(ApiError::not_found)?;
    if status != "awaiting_approval" {
        return Err(ApiError::conflict(
            "request_closed",
            format!("the run is {status}, not awaiting approval"),
        ));
    }
    let nodes: Vec<NodeSpec> = serde_json::from_value(nodes).map_err(|_| {
        ApiError::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "bad stored plan",
        )
    })?;
    if plan_digest(run_id, version, &nodes) != digest {
        return Err(ApiError::conflict(
            "digest_mismatch",
            "the plan changed since this request was opened",
        ));
    }
    sqlx::query("UPDATE agent_runs SET status=$2, updated_at=now() WHERE id=$1")
        .bind(run_id)
        .bind(if approved { "active" } else { "cancelled" })
        .execute(&mut **tx)
        .await?;
    if !approved {
        sqlx::query(
            "UPDATE plan_nodes SET status='cancelled', updated_at=now()
              WHERE run_id=$1 AND plan_version=$2 AND status='pending'",
        )
        .bind(run_id)
        .bind(version)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(key: &str, deps: &[&str]) -> NodeSpec {
        NodeSpec {
            key: key.into(),
            topic: format!("Topic {key}"),
            target_seconds: 45,
            depends_on: deps.iter().map(|d| d.to_string()).collect(),
        }
    }

    #[test]
    fn a_diamond_is_ordered_by_its_dependencies() {
        let order = validate_plan(&[
            n("d", &["b", "c"]),
            n("b", &["a"]),
            n("c", &["a"]),
            n("a", &[]),
        ])
        .unwrap();
        let pos = |k: &str| order.iter().position(|x| x == k).unwrap();
        assert!(pos("a") < pos("b") && pos("a") < pos("c"));
        assert!(pos("b") < pos("d") && pos("c") < pos("d"));
    }

    #[test]
    fn invalid_plans_are_rejected_with_a_reason() {
        let cases: Vec<(Vec<NodeSpec>, &str)> = vec![
            (vec![], "at least one"),
            (vec![n("a", &["b"]), n("b", &["a"])], "cycle"),
            (vec![n("a", &["a"])], "itself"),
            (vec![n("a", &["zz"])], "unknown"),
            (vec![n("a", &[]), n("a", &[])], "duplicate"),
            (vec![n("A B", &[])], "key"),
        ];
        for (plan, why) in cases {
            let e = validate_plan(&plan).unwrap_err();
            assert!(e.contains(why), "{why}: {e}");
        }
    }

    #[test]
    fn size_width_and_depth_are_bounded() {
        let too_many: Vec<NodeSpec> = (0..=MAX_NODES).map(|i| n(&format!("n{i}"), &[])).collect();
        assert!(validate_plan(&too_many).unwrap_err().contains("at most"));

        let mut wide = vec![n("root", &[])];
        wide.extend((0..=MAX_DEPENDENTS).map(|i| n(&format!("w{i}"), &["root"])));
        assert!(validate_plan(&wide).unwrap_err().contains("dependents"));

        let chain: Vec<NodeSpec> = (0..=MAX_DEPTH)
            .map(|i| {
                let prev = format!("c{}", i.saturating_sub(1));
                n(
                    &format!("c{i}"),
                    if i == 0 {
                        &[]
                    } else {
                        std::slice::from_ref(&prev)
                    }
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .as_slice(),
                )
            })
            .collect();
        assert!(validate_plan(&chain).unwrap_err().contains("deeper"));
    }
}
