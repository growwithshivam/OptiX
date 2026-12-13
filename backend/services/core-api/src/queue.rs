//! Durable PostgreSQL task queue with leases and fencing tokens.
//!
//! Lock order everywhere: content_jobs row, then tasks row. Claim only locks
//! task rows (SKIP LOCKED) and never waits on a job row.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::pipeline::{self, JobStatus};

pub const SCHEMA_VERSION: i32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum QueueError {
    #[error("task not found")]
    NotFound,
    #[error("stale lease")]
    StaleLease,
    #[error("invalid result: {0}")]
    Invalid(String),
    #[error("no enabled agent for stage {0}")]
    NoAgent(&'static str),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// Task envelope handed to workers (spec §6).
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TaskEnvelope {
    pub schema_version: i32,
    pub task_id: Uuid,
    pub job_id: Uuid,
    pub workspace_id: Uuid,
    pub stage: String,
    pub capability: String,
    pub attempt: i32,
    pub lease_token: Uuid,
    pub lease_until: DateTime<Utc>,
    pub input: Value,
    pub idempotency_key: String,
    /// Agent version pinned at enqueue (ADR 0002). None for pre-registry tasks.
    pub agent: Option<AgentRef>,
}

/// What a worker needs to know about the pinned agent. Never secrets.
#[derive(Debug, Serialize, Deserialize, Clone, sqlx::FromRow)]
pub struct AgentRef {
    pub version_id: Uuid,
    pub agent_id: Uuid,
    pub slug: String,
    pub version: i32,
    pub allowed_tools: Vec<String>,
    pub prompt_versions: Value,
    pub timeout_seconds: i32,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct Usage {
    pub provider: String,
    #[serde(default)]
    pub units: f64,
    #[serde(default)]
    pub cost_minor: i64,
    #[serde(default = "default_currency")]
    pub currency: String,
}

fn default_currency() -> String {
    "INR".into()
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct TaskFailure {
    pub code: String,
    pub message: String,
    pub retryable: bool,
    #[serde(default)]
    pub retry_after_seconds: Option<f64>,
    /// What the stage spent before it failed. It goes to the ledger, not into the stored error.
    #[serde(default, skip_serializing)]
    pub usage: Vec<Usage>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CompleteOutcome {
    Advanced { next_stage: String },
    AwaitingApproval { artifact_hash: String },
    AlreadyCompleted,
    JobInactive,
    BudgetExhausted,
    NoAgent,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum FailOutcome {
    RetryScheduled { run_after: DateTime<Utc> },
    Failed,
}

pub async fn insert_event(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
    job_id: Uuid,
    task_id: Option<Uuid>,
    event_type: &str,
    payload: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO job_events (workspace_id, job_id, task_id, event_type, payload) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(workspace_id)
    .bind(job_id)
    .bind(task_id)
    .bind(event_type)
    .bind(payload)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub fn idempotency_key(job_id: Uuid, version: i32, stage: &str) -> String {
    format!("{job_id}-v{version}-{stage}")
}

/// Enqueue a stage task, pinned to the agent version that will run it, and move
/// the job into that stage's status.
pub async fn enqueue_stage(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
    job_id: Uuid,
    version: i32,
    stage: &pipeline::Stage,
    input: Value,
) -> Result<Uuid, QueueError> {
    let agent = crate::agents::pick_for_stage(tx, workspace_id, stage.name)
        .await?
        .ok_or(QueueError::NoAgent(stage.name))?;
    let id = Uuid::new_v4();
    let key = idempotency_key(job_id, version, stage.name);
    // ON CONFLICT keeps enqueueing idempotent per job version and stage.
    let inserted: Option<(Uuid,)> = sqlx::query_as(
        "INSERT INTO tasks (id, workspace_id, job_id, stage, capability, input, idempotency_key, agent_version_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
         ON CONFLICT (idempotency_key) DO NOTHING RETURNING id",
    )
    .bind(id)
    .bind(workspace_id)
    .bind(job_id)
    .bind(stage.name)
    .bind(stage.capability.as_str())
    .bind(input)
    .bind(&key)
    .bind(agent)
    .fetch_optional(&mut **tx)
    .await?;
    let task_id = match inserted {
        Some((id,)) => id,
        None => {
            let (id,): (Uuid,) = sqlx::query_as("SELECT id FROM tasks WHERE idempotency_key=$1")
                .bind(&key)
                .fetch_one(&mut **tx)
                .await?;
            id
        }
    };
    sqlx::query("UPDATE content_jobs SET status=$2, updated_at=now() WHERE id=$1")
        .bind(job_id)
        .bind(stage.job_status.as_str())
        .execute(&mut **tx)
        .await?;
    insert_event(
        tx,
        workspace_id,
        job_id,
        Some(task_id),
        "task.queued",
        json!({"stage": stage.name, "job_status": stage.job_status.as_str()}),
    )
    .await?;
    Ok(task_id)
}

#[derive(sqlx::FromRow)]
struct ClaimedRow {
    id: Uuid,
    job_id: Uuid,
    workspace_id: Uuid,
    stage: String,
    capability: String,
    attempt: i32,
    lease_token: Uuid,
    lease_until: DateTime<Utc>,
    input: Value,
    idempotency_key: String,
    agent_version_id: Option<Uuid>,
}

/// Atomically claim one ready task for the given capabilities.
pub async fn claim(
    pool: &PgPool,
    capabilities: &[String],
    worker_id: &str,
    lease_seconds: i64,
) -> Result<Option<TaskEnvelope>, QueueError> {
    let mut tx = pool.begin().await?;
    let token = Uuid::new_v4();
    let row: Option<ClaimedRow> = sqlx::query_as(
        "WITH c AS (
            SELECT t.id FROM tasks t
              JOIN content_jobs j ON j.id = t.job_id
              LEFT JOIN agent_versions av ON av.id = t.agent_version_id
             WHERE t.status = 'queued' AND t.run_after <= now()
               AND t.capability = ANY($1)
               AND j.status NOT IN ('CANCELLED', 'FAILED')
               -- Emergency stops (ADR 0004): nothing new is handed out while stopped.
               AND NOT (SELECT emergency_stop FROM system_controls WHERE id = 1)
               AND NOT EXISTS (SELECT 1 FROM workspace_controls wc
                                WHERE wc.workspace_id = t.workspace_id AND wc.emergency_stop)
               -- Pre-filters only; exact checks under per-workspace and per-version locks follow below.
               AND (SELECT count(*) FROM tasks r WHERE r.workspace_id = t.workspace_id AND r.status = 'running')
                   < (SELECT w.max_running_tasks FROM workspaces w WHERE w.id = t.workspace_id)
               AND (av.id IS NULL OR (SELECT count(*) FROM tasks r
                                       WHERE r.agent_version_id = av.id AND r.status = 'running')
                                      < av.concurrency_limit)
             ORDER BY t.run_after, t.created_at
             LIMIT 1
             FOR UPDATE OF t SKIP LOCKED)
         UPDATE tasks t
            SET status = 'running', lease_token = $2,
                lease_until = now() + make_interval(secs => $3::float8),
                attempt = t.attempt + 1, worker_id = $4, updated_at = now()
           FROM c WHERE t.id = c.id
         RETURNING t.id, t.job_id, t.workspace_id, t.stage, t.capability, t.attempt,
                   t.lease_token, t.lease_until,
                   t.input, t.idempotency_key, t.agent_version_id",
    )
    .bind(capabilities)
    .bind(token)
    .bind(lease_seconds as f64)
    .bind(worker_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(r) = row else {
        tx.commit().await?;
        return Ok(None);
    };
    // Exact per-tenant running quota (ADR 0010), so one workspace can't take every
    // worker. Lock order is always workspace, then agent version.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 3))")
        .bind(r.workspace_id)
        .execute(&mut *tx)
        .await?;
    let (running, quota): (i64, i32) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM tasks WHERE workspace_id = $1 AND status = 'running'),
                max_running_tasks FROM workspaces WHERE id = $1",
    )
    .bind(r.workspace_id)
    .fetch_one(&mut *tx)
    .await?;
    if running > i64::from(quota) {
        tx.rollback().await?;
        return Ok(None);
    }
    // Exact agent concurrency limit: serialize claims per agent version and
    // recount (this claim included). Concurrent claims each saw the pre-filter
    // pass, so without this every one of them could take a slot.
    if let Some(av) = r.agent_version_id {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 2))")
            .bind(av)
            .execute(&mut *tx)
            .await?;
        let (running, limit): (i64, i32) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM tasks WHERE agent_version_id = $1 AND status = 'running'),
                    concurrency_limit FROM agent_versions WHERE id = $1",
        )
        .bind(av)
        .fetch_one(&mut *tx)
        .await?;
        if running > i64::from(limit) {
            tx.rollback().await?;
            return Ok(None);
        }
    }
    // Attach upstream outputs so workers stay stateless.
    let upstream: Vec<(String, Value)> = sqlx::query_as(
        "SELECT stage, output FROM tasks WHERE job_id=$1 AND status='succeeded' AND output IS NOT NULL",
    )
    .bind(r.job_id)
    .fetch_all(&mut *tx)
    .await?;
    let agent: Option<AgentRef> = match r.agent_version_id {
        None => None,
        Some(v) => Some(
            sqlx::query_as(
                "SELECT av.id AS version_id, a.id AS agent_id, a.slug, av.version, av.allowed_tools,
                        av.prompt_versions, av.timeout_seconds
                   FROM agent_versions av JOIN agents a ON a.id = av.agent_id WHERE av.id = $1",
            )
            .bind(v)
            .fetch_one(&mut *tx)
            .await?,
        ),
    };
    let mut input = r.input;
    if let Value::Object(m) = &mut input {
        let up: serde_json::Map<String, Value> = upstream.into_iter().collect();
        m.insert("upstream".into(), Value::Object(up));
    }
    insert_event(
        &mut tx,
        r.workspace_id,
        r.job_id,
        Some(r.id),
        "task.claimed",
        json!({"stage": r.stage, "attempt": r.attempt, "worker_id": worker_id}),
    )
    .await?;
    tx.commit().await?;
    Ok(Some(TaskEnvelope {
        schema_version: SCHEMA_VERSION,
        task_id: r.id,
        job_id: r.job_id,
        workspace_id: r.workspace_id,
        stage: r.stage,
        capability: r.capability,
        attempt: r.attempt,
        lease_token: r.lease_token,
        lease_until: r.lease_until,
        input,
        idempotency_key: r.idempotency_key,
        agent,
    }))
}

pub async fn heartbeat(
    pool: &PgPool,
    task_id: Uuid,
    lease_token: Uuid,
    lease_seconds: i64,
) -> Result<DateTime<Utc>, QueueError> {
    let row: Option<(DateTime<Utc>,)> = sqlx::query_as(
        "UPDATE tasks SET lease_until = now() + make_interval(secs => $3::float8), updated_at = now()
          WHERE id=$1 AND lease_token=$2 AND status='running'
          RETURNING lease_until",
    )
    .bind(task_id)
    .bind(lease_token)
    .bind(lease_seconds as f64)
    .fetch_optional(pool)
    .await?;
    match row {
        Some((until,)) => Ok(until),
        None => {
            let exists: Option<(Uuid,)> = sqlx::query_as("SELECT id FROM tasks WHERE id=$1")
                .bind(task_id)
                .fetch_optional(pool)
                .await?;
            Err(if exists.is_some() {
                QueueError::StaleLease
            } else {
                QueueError::NotFound
            })
        }
    }
}

#[derive(sqlx::FromRow)]
struct LockedTask {
    workspace_id: Uuid,
    job_id: Uuid,
    stage: String,
    status: String,
    lease_token: Option<Uuid>,
    attempt: i32,
    max_attempts: i32,
}

/// Lock job then task (consistent lock order). Returns (task, job_status, job_version).
async fn lock_job_and_task(
    tx: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
) -> Result<(LockedTask, String, i32, Value), QueueError> {
    let job_id: Option<(Uuid,)> = sqlx::query_as("SELECT job_id FROM tasks WHERE id=$1")
        .bind(task_id)
        .fetch_optional(&mut **tx)
        .await?;
    let (job_id,) = job_id.ok_or(QueueError::NotFound)?;
    let (job_status, version, job_input): (String, i32, Value) =
        sqlx::query_as("SELECT status, version, input FROM content_jobs WHERE id=$1 FOR UPDATE")
            .bind(job_id)
            .fetch_one(&mut **tx)
            .await?;
    let t: LockedTask = sqlx::query_as(
        "SELECT workspace_id, job_id, stage, status, lease_token, attempt, max_attempts
           FROM tasks WHERE id=$1 FOR UPDATE",
    )
    .bind(task_id)
    .fetch_one(&mut **tx)
    .await?;
    Ok((t, job_status, version, job_input))
}

/// Asset record reported by a worker inside `output.assets`.
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct AssetIn {
    #[serde(default)]
    pub scene_id: Option<String>,
    pub kind: String,
    pub object_key: String,
    pub checksum: String,
    pub mime: String,
    pub bytes: i64,
    #[serde(default)]
    pub duration_seconds: Option<f64>,
    #[serde(default)]
    pub width: Option<i32>,
    #[serde(default)]
    pub height: Option<i32>,
    pub provenance: Value,
}

const ASSET_KINDS: [&str; 5] = ["audio", "image", "video", "captions", "thumbnail"];

/// Validate worker-reported assets. Keys must live under the job's own prefix
/// so one tenant's worker output can never point at another job's objects.
pub fn parse_assets(output: &Value, job_id: Uuid) -> Result<Vec<AssetIn>, QueueError> {
    let Some(raw) = output.get("assets") else {
        return Ok(vec![]);
    };
    let assets: Vec<AssetIn> = serde_json::from_value(raw.clone())
        .map_err(|e| QueueError::Invalid(format!("assets: {e}")))?;
    let prefix = format!("jobs/{job_id}/");
    for a in &assets {
        let bad = |m: &str| QueueError::Invalid(format!("asset {}: {m}", a.object_key));
        if !a.object_key.starts_with(&prefix)
            || a.object_key.contains("..")
            || a.object_key.contains("//")
            || a.object_key.len() > 512
        {
            return Err(bad(
                "object_key must be under jobs/<job_id>/ with no traversal",
            ));
        }
        if !ASSET_KINDS.contains(&a.kind.as_str()) {
            return Err(bad("unknown kind"));
        }
        let hex = a.checksum.strip_prefix("sha256:").unwrap_or("");
        if hex.len() != 64
            || !hex
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(bad("checksum must be sha256:<64 lowercase hex>"));
        }
        if a.bytes <= 0 {
            return Err(bad("bytes must be positive"));
        }
        if let Some(d) = a.duration_seconds {
            if !d.is_finite() || d <= 0.0 {
                return Err(bad("duration must be positive"));
            }
        }
        if !a.provenance.is_object() {
            return Err(bad("provenance must be an object"));
        }
    }
    Ok(assets)
}

pub fn artifact_hash(outputs: &[(String, Value)]) -> String {
    let mut sorted: Vec<&(String, Value)> = outputs.iter().collect();
    sorted.sort_by_key(|(s, _)| pipeline::stage_index(s).unwrap_or(usize::MAX));
    let mut h = Sha256::new();
    for (stage, out) in sorted {
        h.update(stage.as_bytes());
        h.update([0u8]);
        // serde_json::Map is a BTreeMap here, so serialization is canonical.
        h.update(serde_json::to_vec(out).unwrap_or_default());
        h.update([0u8]);
    }
    hex::encode(h.finalize())
}

/// Release any unspent reservation for a job (idempotent: computes remainder).
pub async fn release_remaining(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
    job_id: Uuid,
) -> Result<i64, sqlx::Error> {
    let (reserved, released, actual): (i64, i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(amount_minor) FILTER (WHERE kind='reservation'),0)::bigint,
                COALESCE(SUM(amount_minor) FILTER (WHERE kind='release'),0)::bigint,
                COALESCE(SUM(amount_minor) FILTER (WHERE kind='actual'),0)::bigint
           FROM usage_ledger WHERE job_id=$1",
    )
    .bind(job_id)
    .fetch_one(&mut **tx)
    .await?;
    let remaining = reserved - released - actual;
    if remaining > 0 {
        sqlx::query(
            "INSERT INTO usage_ledger (id, workspace_id, job_id, kind, provider, amount_minor)
             VALUES ($1,$2,$3,'release','budget',$4)",
        )
        .bind(Uuid::new_v4())
        .bind(workspace_id)
        .bind(job_id)
        .bind(remaining)
        .execute(&mut **tx)
        .await?;
    }
    Ok(remaining.max(0))
}

/// Add actual spend to a task, one row per provider. A failed attempt and the next one add up, so every
/// caller gives up its lease (or finishes the task) in the same transaction: a repeated report must not count twice.
async fn insert_usage(
    tx: &mut Transaction<'_, Postgres>,
    t: &LockedTask,
    task_id: Uuid,
    usage: &[Usage],
) -> Result<(), sqlx::Error> {
    for u in usage {
        sqlx::query(
            "INSERT INTO usage_ledger (id, workspace_id, job_id, task_id, kind, provider, units, amount_minor, currency)
             VALUES ($1,$2,$3,$4,'actual',$5,$6,$7,$8)
             ON CONFLICT (task_id, provider) WHERE kind = 'actual'
             DO UPDATE SET units = usage_ledger.units + EXCLUDED.units,
                           amount_minor = usage_ledger.amount_minor + EXCLUDED.amount_minor",
        )
        .bind(Uuid::new_v4())
        .bind(t.workspace_id)
        .bind(t.job_id)
        .bind(task_id)
        .bind(&u.provider)
        .bind(u.units)
        .bind(u.cost_minor.max(0))
        .bind(&u.currency)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// The limit this attempt broke, as the job's error: the video's budget for everything spent on it, or the
/// agent's limit (ADR 0004) for this one attempt, so a paid retry that works is not thrown away for the try before it.
async fn over_limit(
    tx: &mut Transaction<'_, Postgres>,
    t: &LockedTask,
    task_id: Uuid,
    usage: &[Usage],
) -> Result<Option<Value>, sqlx::Error> {
    let (budget, actual): (i64, i64) = sqlx::query_as(
        "SELECT j.budget_minor,
                COALESCE((SELECT SUM(amount_minor) FROM usage_ledger
                           WHERE job_id=j.id AND kind='actual'),0)::bigint
           FROM content_jobs j WHERE j.id=$1",
    )
    .bind(t.job_id)
    .fetch_one(&mut **tx)
    .await?;
    if actual > budget {
        return Ok(Some(json!({"code": "budget_exhausted", "stage": t.stage,
                                "budget_minor": budget, "actual_minor": actual})));
    }
    let agent: Option<(String, i64)> = sqlx::query_as(
        "SELECT a.slug, av.cost_limit_minor
           FROM tasks t JOIN agent_versions av ON av.id = t.agent_version_id
           JOIN agents a ON a.id = av.agent_id WHERE t.id=$1",
    )
    .bind(task_id)
    .fetch_optional(&mut **tx)
    .await?;
    let spent: i64 = usage.iter().map(|u| u.cost_minor.max(0)).sum();
    Ok(agent
        .filter(|(_, limit)| spent > *limit)
        .map(|(slug, limit)| {
            json!({"code": "agent_cost_limit", "stage": t.stage, "agent": slug,
                                "cost_limit_minor": limit, "task_actual_minor": spent})
        }))
}

pub async fn complete(
    pool: &PgPool,
    task_id: Uuid,
    lease_token: Uuid,
    output: Value,
    usage: Vec<Usage>,
) -> Result<CompleteOutcome, QueueError> {
    let mut tx = pool.begin().await?;
    let (t, job_status, version, job_input) = lock_job_and_task(&mut tx, task_id).await?;
    if t.lease_token != Some(lease_token) {
        return Err(QueueError::StaleLease);
    }
    if t.status == "succeeded" {
        // Duplicate completion from the lease holder: idempotent no-op.
        return Ok(CompleteOutcome::AlreadyCompleted);
    }
    if t.status == "cancelled" {
        // Job was cancelled mid-flight: the provider may already have charged us.
        insert_usage(&mut tx, &t, task_id, &usage).await?;
        sqlx::query("UPDATE tasks SET lease_token=NULL WHERE id=$1")
            .bind(task_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(CompleteOutcome::JobInactive);
    }
    if t.status != "running" {
        return Err(QueueError::StaleLease);
    }
    sqlx::query(
        "UPDATE tasks SET status='succeeded', output=$2, error=NULL, lease_until=NULL,
                completed_at=now(), updated_at=now() WHERE id=$1",
    )
    .bind(task_id)
    .bind(&output)
    .execute(&mut *tx)
    .await?;
    let assets = parse_assets(&output, t.job_id)?;
    for a in &assets {
        sqlx::query(
            "INSERT INTO assets (id, workspace_id, job_id, task_id, job_version, scene_id, kind, object_key,
                                 checksum, mime, bytes, duration_seconds, width, height, provenance)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)
             ON CONFLICT (job_id, object_key) DO UPDATE SET
                task_id=EXCLUDED.task_id, checksum=EXCLUDED.checksum, mime=EXCLUDED.mime, bytes=EXCLUDED.bytes,
                duration_seconds=EXCLUDED.duration_seconds, width=EXCLUDED.width, height=EXCLUDED.height,
                provenance=EXCLUDED.provenance, created_at=now()",
        )
        .bind(Uuid::new_v4())
        .bind(t.workspace_id)
        .bind(t.job_id)
        .bind(task_id)
        .bind(version)
        .bind(&a.scene_id)
        .bind(&a.kind)
        .bind(&a.object_key)
        .bind(&a.checksum)
        .bind(&a.mime)
        .bind(a.bytes)
        .bind(a.duration_seconds)
        .bind(a.width)
        .bind(a.height)
        .bind(&a.provenance)
        .execute(&mut *tx)
        .await?;
    }
    insert_usage(&mut tx, &t, task_id, &usage).await?;
    insert_event(
        &mut tx,
        t.workspace_id,
        t.job_id,
        Some(task_id),
        "task.succeeded",
        json!({"stage": t.stage, "attempt": t.attempt}),
    )
    .await?;

    let expected = pipeline::stage(&t.stage).map(|s| s.job_status.as_str());
    if expected != Some(job_status.as_str()) {
        // Job was cancelled/failed/moved meanwhile: record result, do not advance.
        tx.commit().await?;
        return Ok(CompleteOutcome::JobInactive);
    }

    // Never dispatch another (possibly paid) stage past a limit.
    let exhausted = over_limit(&mut tx, &t, task_id, &usage).await?;
    if let Some(err) = exhausted {
        sqlx::query(
            "UPDATE content_jobs SET status='FAILED', error=$2, updated_at=now() WHERE id=$1",
        )
        .bind(t.job_id)
        .bind(&err)
        .execute(&mut *tx)
        .await?;
        release_remaining(&mut tx, t.workspace_id, t.job_id).await?;
        insert_event(
            &mut tx,
            t.workspace_id,
            t.job_id,
            Some(task_id),
            "budget.exhausted",
            err,
        )
        .await?;
        tx.commit().await?;
        return Ok(CompleteOutcome::BudgetExhausted);
    }

    let outcome = match pipeline::next_stage(&t.stage) {
        Some(next) => {
            match enqueue_stage(&mut tx, t.workspace_id, t.job_id, version, next, job_input).await {
                Ok(_) => CompleteOutcome::Advanced {
                    next_stage: next.name.to_string(),
                },
                // A stage that lost its agent fails the job instead of erroring the worker.
                Err(QueueError::NoAgent(stage)) => {
                    let err = json!({"code": "no_agent", "stage": stage,
                                     "message": format!("no enabled agent for stage {stage}")});
                    sqlx::query("UPDATE content_jobs SET status='FAILED', error=$2, updated_at=now() WHERE id=$1")
                        .bind(t.job_id)
                        .bind(&err)
                        .execute(&mut *tx)
                        .await?;
                    release_remaining(&mut tx, t.workspace_id, t.job_id).await?;
                    insert_event(&mut tx, t.workspace_id, t.job_id, None, "job.failed", err)
                        .await?;
                    CompleteOutcome::NoAgent
                }
                Err(e) => return Err(e),
            }
        }
        None => {
            // The job's style-kit snapshot (slice R3) is part of what gets approved;
            // jobs without one hash exactly as before.
            let outputs: Vec<(String, Value)> = sqlx::query_as(
                "SELECT stage, output FROM tasks
                  WHERE job_id=$1 AND status='succeeded' AND output IS NOT NULL
                 UNION ALL
                 SELECT 'style', input->'style' FROM content_jobs WHERE id=$1 AND input ? 'style'",
            )
            .bind(t.job_id)
            .fetch_all(&mut *tx)
            .await?;
            let hash = artifact_hash(&outputs);
            sqlx::query(
                "UPDATE content_jobs SET status=$2, artifact_hash=$3, updated_at=now() WHERE id=$1",
            )
            .bind(t.job_id)
            .bind(JobStatus::AwaitingApproval.as_str())
            .bind(&hash)
            .execute(&mut *tx)
            .await?;
            release_remaining(&mut tx, t.workspace_id, t.job_id).await?;
            insert_event(
                &mut tx,
                t.workspace_id,
                t.job_id,
                None,
                "job.awaiting_approval",
                json!({"version": version, "artifact_hash": hash}),
            )
            .await?;
            CompleteOutcome::AwaitingApproval {
                artifact_hash: hash,
            }
        }
    };
    tx.commit().await?;
    Ok(outcome)
}

pub async fn fail(
    pool: &PgPool,
    task_id: Uuid,
    lease_token: Uuid,
    failure: TaskFailure,
) -> Result<FailOutcome, QueueError> {
    let mut tx = pool.begin().await?;
    let (t, _job_status, _v, _) = lock_job_and_task(&mut tx, task_id).await?;
    if t.lease_token != Some(lease_token) {
        return Err(QueueError::StaleLease);
    }
    if t.status == "cancelled" {
        // Cancelled while the worker was busy: nothing is left to fail, but the money is spent.
        insert_usage(&mut tx, &t, task_id, &failure.usage).await?;
        sqlx::query("UPDATE tasks SET lease_token=NULL WHERE id=$1")
            .bind(task_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(FailOutcome::Failed);
    }
    if t.status != "running" {
        return Err(QueueError::StaleLease);
    }
    let err = serde_json::to_value(&failure).unwrap_or(Value::Null);
    insert_usage(&mut tx, &t, task_id, &failure.usage).await?;
    // Another try costs more money, so a limit that is used up ends it here.
    let exhausted = over_limit(&mut tx, &t, task_id, &failure.usage).await?;
    let outcome = schedule_retry_or_fail(
        &mut tx,
        task_id,
        &t,
        failure.retryable && exhausted.is_none(),
        failure.retry_after_seconds,
        err,
    )
    .await?;
    if let Some(reason) = exhausted {
        // The limit is what stops the video, so that is the reason people see.
        sqlx::query("UPDATE content_jobs SET error=$2 WHERE id=$1 AND status='FAILED'")
            .bind(t.job_id)
            .bind(&reason)
            .execute(&mut *tx)
            .await?;
        insert_event(
            &mut tx,
            t.workspace_id,
            t.job_id,
            Some(task_id),
            "budget.exhausted",
            reason,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(outcome)
}

async fn schedule_retry_or_fail(
    tx: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    t: &LockedTask,
    retryable: bool,
    retry_after: Option<f64>,
    err: Value,
) -> Result<FailOutcome, QueueError> {
    if retryable && t.attempt < t.max_attempts {
        let delay = retry_after
            .filter(|s| s.is_finite() && *s >= 0.0)
            .map(|s| s.min(3600.0))
            .unwrap_or_else(|| pipeline::backoff_seconds(t.attempt, rand::random::<f64>()));
        let (run_after,): (DateTime<Utc>,) = sqlx::query_as(
            "UPDATE tasks SET status='queued', error=$2, lease_token=NULL, lease_until=NULL, worker_id=NULL,
                    run_after = now() + make_interval(secs => $3::float8), updated_at=now()
              WHERE id=$1 RETURNING run_after",
        )
        .bind(task_id)
        .bind(&err)
        .bind(delay)
        .fetch_one(&mut **tx)
        .await?;
        insert_event(
            tx,
            t.workspace_id,
            t.job_id,
            Some(task_id),
            "task.retry_scheduled",
            json!({"stage": t.stage, "attempt": t.attempt, "run_after": run_after, "error": err}),
        )
        .await?;
        Ok(FailOutcome::RetryScheduled { run_after })
    } else {
        sqlx::query(
            "UPDATE tasks SET status='failed', error=$2, lease_until=NULL, completed_at=now(), updated_at=now()
              WHERE id=$1",
        )
        .bind(task_id)
        .bind(&err)
        .execute(&mut **tx)
        .await?;
        sqlx::query(
            "UPDATE content_jobs SET status='FAILED', error=$2, updated_at=now()
              WHERE id=$1 AND status NOT IN ('CANCELLED','FAILED')",
        )
        .bind(t.job_id)
        .bind(json!({"stage": t.stage, "task_id": task_id, "detail": err}))
        .execute(&mut **tx)
        .await?;
        // A failed job must not hold the monthly cap; retry reserves again.
        release_remaining(tx, t.workspace_id, t.job_id).await?;
        insert_event(
            tx,
            t.workspace_id,
            t.job_id,
            Some(task_id),
            "job.failed",
            json!({"stage": t.stage, "attempt": t.attempt, "error": err}),
        )
        .await?;
        Ok(FailOutcome::Failed)
    }
}

/// Requeue (or fail) tasks whose lease expired. Mock stages have no external
/// side effects; real adapters must reconcile before requeue (spec §5).
pub async fn reap_expired(pool: &PgPool) -> Result<usize, QueueError> {
    let ids: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM tasks WHERE status='running' AND lease_until < now() LIMIT 100",
    )
    .fetch_all(pool)
    .await?;
    let mut n = 0;
    for (id,) in ids {
        let mut tx = pool.begin().await?;
        let (t, _, _, _) = match lock_job_and_task(&mut tx, id).await {
            Ok(v) => v,
            Err(QueueError::NotFound) => continue,
            Err(e) => return Err(e),
        };
        // Re-check under lock: a completion may have raced us.
        let still: Option<(Uuid,)> = sqlx::query_as(
            "SELECT id FROM tasks WHERE id=$1 AND status='running' AND lease_until < now()",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        if still.is_none() {
            tx.commit().await?;
            continue;
        }
        let err =
            json!({"code": "lease_expired", "message": "worker lease expired", "retryable": true});
        insert_event(
            &mut tx,
            t.workspace_id,
            t.job_id,
            Some(id),
            "task.lease_expired",
            json!({"stage": t.stage, "attempt": t.attempt}),
        )
        .await?;
        schedule_retry_or_fail(&mut tx, id, &t, true, Some(0.0), err).await?;
        tx.commit().await?;
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_hash_is_order_independent_and_content_sensitive() {
        let a = vec![
            ("script".to_string(), json!({"a":1})),
            ("research".to_string(), json!({"b":2})),
        ];
        let b = vec![
            ("research".to_string(), json!({"b":2})),
            ("script".to_string(), json!({"a":1})),
        ];
        assert_eq!(artifact_hash(&a), artifact_hash(&b));
        let c = vec![
            ("research".to_string(), json!({"b":3})),
            ("script".to_string(), json!({"a":1})),
        ];
        assert_ne!(artifact_hash(&a), artifact_hash(&c));
    }

    #[test]
    fn idempotency_key_format() {
        let id = Uuid::nil();
        assert_eq!(idempotency_key(id, 2, "qc"), format!("{id}-v2-qc"));
    }
}
