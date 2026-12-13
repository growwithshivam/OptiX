//! Public job operations. Every query is scoped by the caller's workspace.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::config::Config;
use crate::error::ApiError;
use crate::pipeline::{self, JobStatus, STAGES};
use crate::queue;
use crate::references::{self, Reference};

pub const PLATFORMS: [&str; 4] = ["youtube", "instagram", "linkedin", "facebook"];
pub const FORMATS: [&str; 1] = ["short"];

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Simulate {
    pub fail_stage: String,
    #[serde(default = "one")]
    pub fail_times: u32,
    #[serde(default)]
    pub permanent: bool,
}
fn one() -> u32 {
    1
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct CreateJob {
    pub brand_id: Uuid,
    pub topic: String,
    pub format: String,
    pub language: String,
    pub target_seconds: i32,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub budget_minor: Option<i64>,
    #[serde(default)]
    pub simulate: Option<Simulate>,
    /// Swipe-file reference to remix (slice R1).
    #[serde(default)]
    pub reference_id: Option<Uuid>,
    /// Style kit to snapshot into the job (slice R3).
    #[serde(default)]
    pub style_kit_id: Option<Uuid>,
}

impl CreateJob {
    pub fn validate(&mut self, cfg: &Config) -> Result<(), ApiError> {
        self.topic = self.topic.trim().to_string();
        let n = self.topic.chars().count();
        if !(3..=200).contains(&n) {
            return Err(ApiError::bad_request("topic must be 3–200 characters"));
        }
        if !FORMATS.contains(&self.format.as_str()) {
            return Err(ApiError::bad_request("format must be 'short'"));
        }
        let lang_ok = (2..=5).contains(&self.language.len())
            && self
                .language
                .chars()
                .all(|c| c.is_ascii_alphabetic() || c == '-');
        if !lang_ok {
            return Err(ApiError::bad_request(
                "language must be a 2–5 char code like 'en' or 'hi'",
            ));
        }
        if !(15..=180).contains(&self.target_seconds) {
            return Err(ApiError::bad_request("target_seconds must be 15–180"));
        }
        self.platforms.sort();
        self.platforms.dedup();
        if let Some(p) = self
            .platforms
            .iter()
            .find(|p| !PLATFORMS.contains(&p.as_str()))
        {
            return Err(ApiError::bad_request(format!("unsupported platform '{p}'")));
        }
        if let Some(b) = self.budget_minor {
            if b < 0 || b > cfg.monthly_budget_minor {
                return Err(ApiError::bad_request(
                    "budget_minor must be between 0 and the monthly cap",
                ));
            }
        }
        if let Some(s) = &self.simulate {
            if !cfg.mock_providers {
                return Err(ApiError::bad_request(
                    "simulate is only allowed when MOCK_PROVIDERS=true",
                ));
            }
            if pipeline::stage(&s.fail_stage).is_none() {
                return Err(ApiError::bad_request(
                    "simulate.fail_stage is not a pipeline stage",
                ));
            }
            if s.fail_times > 10 {
                return Err(ApiError::bad_request("simulate.fail_times must be <= 10"));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct JobSummary {
    pub id: Uuid,
    pub brand_id: Uuid,
    pub topic: String,
    pub format: String,
    pub language: String,
    pub target_seconds: i32,
    pub platforms: Vec<String>,
    pub status: String,
    pub version: i32,
    pub artifact_hash: Option<String>,
    pub budget_minor: i64,
    pub currency: String,
    pub error: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct TaskView {
    pub id: Uuid,
    pub stage: String,
    pub capability: String,
    pub status: String,
    pub attempt: i32,
    pub max_attempts: i32,
    pub run_after: DateTime<Utc>,
    pub output: Option<Value>,
    pub error: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct Costs {
    pub reserved_minor: i64,
    pub actual_minor: i64,
    pub currency: &'static str,
}

#[derive(Debug, Serialize)]
pub struct JobDetail {
    #[serde(flatten)]
    pub job: JobSummary,
    pub stages: Vec<&'static str>,
    pub tasks: Vec<TaskView>,
    pub assets: Vec<AssetView>,
    pub costs: Costs,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct AssetView {
    pub id: Uuid,
    pub job_version: i32,
    pub scene_id: Option<String>,
    pub kind: String,
    pub object_key: String,
    pub checksum: String,
    pub mime: String,
    pub bytes: i64,
    pub duration_seconds: Option<f64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub provenance: Value,
    pub created_at: DateTime<Utc>,
}

const JOB_COLS: &str =
    "id, brand_id, topic, format, language, target_seconds, platforms, status, version,
    artifact_hash, budget_minor, currency, error, created_at, updated_at";

async fn audit(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ctx: &AuthCtx,
    action: &str,
    entity_id: Uuid,
    metadata: Value,
) -> Result<(), sqlx::Error> {
    audit_entity(tx, ctx, action, "content_job", entity_id, metadata).await
}

pub(crate) async fn audit_entity(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ctx: &AuthCtx,
    action: &str,
    entity: &str,
    entity_id: Uuid,
    metadata: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(format!("user:{}", ctx.user_id))
    .bind(action)
    .bind(entity)
    .bind(entity_id)
    .bind(metadata)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Committed spend this UTC month (the `month_spend` view).
/// Creator Studios spending follows each creator's own plan instead (ADR 0029).
async fn committed_this_month<'e>(
    db: impl sqlx::PgExecutor<'e>,
    workspace_id: Uuid,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COALESCE(sum(committed_minor), 0)::bigint FROM month_spend WHERE workspace_id=$1 AND studio_run IS NULL",
    )
    .bind(workspace_id)
    .fetch_one(db)
    .await
}

/// What a live agent run is expected to cost, in paise. Its real cost is known only at the end, so every
/// run still going counts with this much. Practice runs cost nothing.
const AGENT_RUN_MINOR: i64 = 1000;

fn over_budget(code: &'static str, message: String) -> ApiError {
    ApiError::new(axum::http::StatusCode::PAYMENT_REQUIRED, code, message)
}

/// Refuse with 402 when `amount` more would pass this month's workspace or server limit.
/// Holds both budget locks until the transaction ends, so two requests cannot pass on the same money.
async fn require_room(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    cfg: &Config,
    workspace_id: Uuid,
    amount: i64,
) -> Result<(), ApiError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
        .bind(workspace_id)
        .execute(&mut **tx)
        .await?;
    let committed = committed_this_month(&mut **tx, workspace_id).await?
        + runs_in_progress(tx, cfg, Some(workspace_id)).await?;
    let cap = cfg.workspace_budget_minor(workspace_id);
    if committed + amount > cap {
        return Err(over_budget(
            "budget_exceeded",
            format!(
                "monthly cap {} minor units would be exceeded (committed {}, requested {})",
                cap, committed, amount
            ),
        ));
    }
    require_server_room(tx, cfg, amount).await
}

/// The limit for every workspace together, voice-overs included: each new sign-up gets a workspace of its own.
pub(crate) async fn require_server_room(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    cfg: &Config,
    amount: i64,
) -> Result<(), ApiError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('server-budget'))")
        .execute(&mut **tx)
        .await?;
    let (all,): (i64,) =
        sqlx::query_as("SELECT COALESCE(sum(committed_minor), 0)::bigint FROM month_spend")
            .fetch_one(&mut **tx)
            .await?;
    if all + runs_in_progress(tx, cfg, None).await? + amount > cfg.server_monthly_budget_minor {
        tracing::warn!(
            committed = all,
            cap = cfg.server_monthly_budget_minor,
            "server budget used up"
        );
        return Err(over_budget(
            "server_budget_exceeded",
            "this server has reached its spending limit for the month".into(),
        ));
    }
    Ok(())
}

async fn runs_in_progress(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    cfg: &Config,
    workspace_id: Option<Uuid>,
) -> Result<i64, ApiError> {
    if cfg.mock_providers {
        return Ok(0);
    }
    let (n,): (i64,) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM skill_runs WHERE status IN ('queued','running') AND capability='ai'
                    AND ($1::uuid IS NULL OR workspace_id=$1))
              + (SELECT count(*) FROM analysis_runs WHERE status IN ('queued','running')
                    AND ($1::uuid IS NULL OR workspace_id=$1))",
    )
    .bind(workspace_id)
    .fetch_one(&mut **tx)
    .await?;
    Ok(n * AGENT_RUN_MINOR)
}

/// Room for `runs` more agent runs.
pub(crate) async fn require_budget_left(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    cfg: &Config,
    workspace_id: Uuid,
    runs: i64,
) -> Result<(), ApiError> {
    // At least 1, so a limit that is used up stops practice runs too.
    let amount = if cfg.mock_providers {
        1
    } else {
        runs * AGENT_RUN_MINOR
    };
    require_room(tx, cfg, workspace_id, amount).await
}

/// Reserve `amount` for a job under the workspace budget lock, or refuse with 402.
async fn reserve_budget(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    cfg: &Config,
    workspace_id: Uuid,
    job_id: Uuid,
    amount: i64,
) -> Result<(), ApiError> {
    require_room(tx, cfg, workspace_id, amount).await?;
    // The creator's own cap, when it has one (plan step B4). The workspace lock covers it.
    let own: Option<(Option<i64>, i64)> = sqlx::query_as(&format!(
        "SELECT b.monthly_budget_minor, {} FROM content_jobs j JOIN brands b ON b.id = j.brand_id WHERE j.id=$1",
        crate::creators::COMMITTED
    ))
    .bind(job_id)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some((Some(cap), used)) = own {
        if used + amount > cap {
            return Err(ApiError::new(
                axum::http::StatusCode::PAYMENT_REQUIRED,
                "creator_budget_exceeded",
                format!("this creator's monthly cap {cap} minor units would be exceeded (committed {used}, requested {amount})"),
            ));
        }
    }
    sqlx::query(
        "INSERT INTO usage_ledger (id, workspace_id, job_id, kind, provider, amount_minor)
         VALUES ($1,$2,$3,'reservation','budget',$4)",
    )
    .bind(Uuid::new_v4())
    .bind(workspace_id)
    .bind(job_id)
    .bind(amount)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct BrandProfile {
    pub name: String,
    pub language: String,
    pub audience: String,
    pub voice: String,
    pub style: String,
    pub policy: Value,
}

pub fn job_input(req: &CreateJob, brand: &BrandProfile, reference: Option<&Reference>) -> Value {
    let mut v = json!({
        "brand": brand,
        "topic": req.topic,
        "format": req.format,
        "language": req.language,
        "target_seconds": req.target_seconds,
        "platforms": req.platforms,
        "simulate": req.simulate,
    });
    if let Some(r) = reference {
        v["reference"] = r.snapshot();
    }
    v
}

pub async fn create(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    req: CreateJob,
) -> Result<JobSummary, ApiError> {
    let mut tx = pool.begin().await?;
    let id = create_in(&mut tx, cfg, ctx, req).await?;
    tx.commit().await?;
    get_summary(pool, ctx, id).await
}

/// Room for one more video in production: not stopped, within the workspace's limit, and the shared queue is
/// not too deep. Every way of starting a video goes through here.
/// Quotas and backpressure (ADR 0010), under the workspace budget lock so
/// concurrent creates can't both take the last slot.
async fn require_slot(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    cfg: &Config,
    workspace_id: Uuid,
) -> Result<(), ApiError> {
    crate::governance::require_not_stopped(&mut **tx, workspace_id).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
        .bind(workspace_id)
        .execute(&mut **tx)
        .await?;
    // Work of a stopped workspace waits without being picked up, so it must not count against the others.
    let (active, max_active, queued): (i64, i32, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM content_jobs WHERE workspace_id = $1
                  AND status IN ('DRAFT','RESEARCH','SCRIPT','STORYBOARD','ASSETS','RENDER','QC')),
                (SELECT max_active_jobs FROM workspaces WHERE id = $1),
                (SELECT count(*) FROM tasks t WHERE status = 'queued'
                    AND NOT EXISTS (SELECT 1 FROM workspace_controls c
                                     WHERE c.workspace_id = t.workspace_id AND c.emergency_stop))",
    )
    .bind(workspace_id)
    .fetch_one(&mut **tx)
    .await?;
    // shortcut: the global queue depth is read without a lock, so it can overshoot by
    // the number of concurrent creates; fine for a soft brake.
    if queued >= cfg.max_queue_depth {
        return Err(ApiError::new(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "backpressure",
            format!("{queued} tasks are waiting; try again shortly"),
        )
        .retry_after(30));
    }
    if active >= i64::from(max_active) {
        return Err(ApiError::new(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            "quota_exceeded",
            format!(
                "this workspace already has {active} videos in production (limit {max_active})"
            ),
        )
        .retry_after(60));
    }
    Ok(())
}

/// Create a job inside the caller's transaction (the supervisor uses this so a
/// plan node and its job are written atomically). Returns the job id.
pub async fn create_in(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    cfg: &Config,
    ctx: &AuthCtx,
    mut req: CreateJob,
) -> Result<Uuid, ApiError> {
    ctx.require_write()?;
    req.validate(cfg)?;
    let brand: Option<BrandProfile> = sqlx::query_as(
        "SELECT name, language, audience, voice, style, policy FROM brands WHERE id=$1 AND workspace_id=$2",
    )
    .bind(req.brand_id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(mut brand) = brand else {
        return Err(ApiError::bad_request(
            "brand_id not found in this workspace",
        ));
    };
    // The video keeps the guideline version it was made with (slice U2). The
    // creator's banned phrases are what the script check enforces.
    if let Some(g) = crate::guidelines::latest(&mut **tx, req.brand_id).await? {
        if !brand.policy.is_object() {
            brand.policy = json!({});
        }
        brand.policy["guidelines_version"] = json!(g.version);
        brand.policy["guidelines"] = json!(g.as_text());
        if !g.banned_phrases.is_empty() {
            brand.policy["banned_phrases"] = json!(g.banned_phrases);
        }
    }
    // A paused or archived creator takes no new work (slice U1).
    let (creator_status,): (String,) = sqlx::query_as("SELECT status FROM brands WHERE id=$1")
        .bind(req.brand_id)
        .fetch_one(&mut **tx)
        .await?;
    if creator_status != "active" {
        return Err(ApiError::conflict(
            "creator_inactive",
            format!("this creator is {creator_status}; restore it before making new videos"),
        ));
    }
    let reference = match req.reference_id {
        None => None,
        Some(rid) => Some(
            references::find(&mut **tx, ctx.workspace_id, rid)
                .await?
                .ok_or_else(|| ApiError::bad_request("reference_id not found in this workspace"))?,
        ),
    };
    require_slot(tx, cfg, ctx.workspace_id).await?;
    let mut input = job_input(&req, &brand, reference.as_ref());
    if let Some(kit_id) = req.style_kit_id {
        let kit = crate::style_kits::find(&mut **tx, ctx.workspace_id, kit_id)
            .await?
            .ok_or_else(|| ApiError::bad_request("style_kit_id not found in this workspace"))?;
        input["style"] = kit.snapshot();
    }
    let budget = req.budget_minor.unwrap_or(cfg.default_job_budget_minor);
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO content_jobs (id, workspace_id, brand_id, topic, format, language, target_seconds,
                                   platforms, status, budget_minor, simulate, created_by, input,
                                   reference_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'DRAFT',$9,$10,$11,$12,$13)",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(req.brand_id)
    .bind(&req.topic)
    .bind(&req.format)
    .bind(&req.language)
    .bind(req.target_seconds)
    .bind(&req.platforms)
    .bind(budget)
    .bind(req.simulate.as_ref().map(|s| serde_json::to_value(s).unwrap_or(Value::Null)))
    .bind(ctx.user_id)
    .bind(&input)
    .bind(req.reference_id)
    .execute(&mut **tx)
    .await?;
    reserve_budget(tx, cfg, ctx.workspace_id, id, budget).await?;
    queue::insert_event(
        tx,
        ctx.workspace_id,
        id,
        None,
        "job.created",
        json!({"budget_minor": budget}),
    )
    .await?;
    // Every stage must have an enabled agent before any work starts (ADR 0002).
    crate::agents::require_full_coverage(tx, ctx.workspace_id).await?;
    queue::enqueue_stage(tx, ctx.workspace_id, id, 1, &STAGES[0], input).await?;
    audit(tx, ctx, "job.create", id, json!({"topic": req.topic})).await?;
    Ok(id)
}

pub async fn get_summary(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<JobSummary, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {JOB_COLS} FROM content_jobs WHERE id=$1 AND workspace_id=$2"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(ApiError::not_found)
}

pub async fn list(
    pool: &PgPool,
    ctx: &AuthCtx,
    limit: i64,
    offset: i64,
    creator: Option<Uuid>,
) -> Result<(Vec<JobSummary>, i64), ApiError> {
    let limit = limit.clamp(1, 100);
    let offset = offset.max(0);
    let rows = sqlx::query_as(&format!(
        "SELECT {JOB_COLS} FROM content_jobs WHERE workspace_id=$1 AND ($4::uuid IS NULL OR brand_id=$4)
          ORDER BY created_at DESC, id LIMIT $2 OFFSET $3"
    ))
    .bind(ctx.workspace_id)
    .bind(limit)
    .bind(offset)
    .bind(creator)
    .fetch_all(pool)
    .await?;
    let (total,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM content_jobs WHERE workspace_id=$1 AND ($2::uuid IS NULL OR brand_id=$2)",
    )
    .bind(ctx.workspace_id)
    .bind(creator)
    .fetch_one(pool)
    .await?;
    Ok((rows, total))
}

pub async fn job_costs(pool: &PgPool, job_id: Uuid) -> Result<Costs, sqlx::Error> {
    let (reserved, actual): (i64, i64) = sqlx::query_as(
        "SELECT (COALESCE(SUM(amount_minor) FILTER (WHERE kind='reservation'),0)
               - COALESCE(SUM(amount_minor) FILTER (WHERE kind='release'),0)
               - COALESCE(SUM(amount_minor) FILTER (WHERE kind='actual'),0))::bigint,
                COALESCE(SUM(amount_minor) FILTER (WHERE kind='actual'),0)::bigint
           FROM usage_ledger WHERE job_id=$1",
    )
    .bind(job_id)
    .fetch_one(pool)
    .await?;
    Ok(Costs {
        reserved_minor: reserved.max(0),
        actual_minor: actual,
        currency: "INR",
    })
}

pub async fn detail(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<JobDetail, ApiError> {
    let job = get_summary(pool, ctx, id).await?;
    let tasks: Vec<TaskView> = sqlx::query_as(
        "SELECT id, stage, capability, status, attempt, max_attempts, run_after, output, error,
                created_at, updated_at, completed_at
           FROM tasks WHERE job_id=$1 AND workspace_id=$2 ORDER BY created_at",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let assets: Vec<AssetView> = sqlx::query_as(
        "SELECT id, job_version, scene_id, kind, object_key, checksum, mime, bytes, duration_seconds,
                width, height, provenance, created_at
           FROM assets WHERE job_id=$1 AND workspace_id=$2 ORDER BY scene_id NULLS LAST, kind",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let costs = job_costs(pool, id).await?;
    Ok(JobDetail {
        job,
        stages: STAGES.iter().map(|s| s.name).collect(),
        tasks,
        assets,
        costs,
    })
}

async fn lock_job(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ctx: &AuthCtx,
    id: Uuid,
) -> Result<(JobStatus, i32, Option<String>), ApiError> {
    let row: Option<(String, i32, Option<String>)> = sqlx::query_as(
        "SELECT status, version, artifact_hash FROM content_jobs WHERE id=$1 AND workspace_id=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut **tx)
    .await?;
    let (s, v, h) = row.ok_or_else(ApiError::not_found)?;
    let s = JobStatus::parse(&s).ok_or_else(|| {
        ApiError::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "bad status",
        )
    })?;
    Ok((s, v, h))
}

fn illegal(from: JobStatus, to: JobStatus) -> ApiError {
    ApiError::conflict(
        "illegal_transition",
        format!("cannot move job from {} to {}", from.as_str(), to.as_str()),
    )
}

pub async fn cancel(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<JobSummary, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let (status, _, _) = lock_job(&mut tx, ctx, id).await?;
    if !pipeline::can_transition(status, JobStatus::Cancelled) {
        return Err(illegal(status, JobStatus::Cancelled));
    }
    let (posting,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM publishing_queue WHERE job_id=$1 AND status IN ('publishing','unknown'))",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if posting {
        return Err(ApiError::conflict(
            "post_in_progress",
            "this video is being posted right now; wait for the result before cancelling",
        ));
    }
    let posts = sqlx::query(
        "UPDATE publishing_queue SET status='cancelled', last_error='the video was cancelled', updated_at=now()
          WHERE job_id=$1 AND status='queued'",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query("UPDATE content_jobs SET status='CANCELLED', updated_at=now() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    // Running tasks lose their lease: heartbeats/completions get 409 and the
    // worker stops cooperatively.
    let n = sqlx::query(
        "UPDATE tasks SET status='cancelled', lease_until=NULL, updated_at=now(), completed_at=now()
          WHERE job_id=$1 AND status IN ('queued','running')",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    queue::release_remaining(&mut tx, ctx.workspace_id, id).await?;
    queue::insert_event(
        &mut tx,
        ctx.workspace_id,
        id,
        None,
        "job.cancelled",
        json!({"from": status.as_str(), "tasks_cancelled": n, "posts_cancelled": posts}),
    )
    .await?;
    audit(
        &mut tx,
        ctx,
        "job.cancel",
        id,
        json!({"from": status.as_str()}),
    )
    .await?;
    tx.commit().await?;
    get_summary(pool, ctx, id).await
}

pub async fn retry(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
) -> Result<JobSummary, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let (status, _, _) = lock_job(&mut tx, ctx, id).await?;
    if status != JobStatus::Failed {
        return Err(ApiError::conflict(
            "not_retryable",
            "only FAILED jobs can be retried",
        ));
    }
    let failed: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT id, stage FROM tasks WHERE job_id=$1 AND status='failed' ORDER BY updated_at DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    // With no agent for a stage there is no task yet, so the error names the stage.
    let (version, input, stopped_at): (i32, Value, Option<String>) = sqlx::query_as(
        "SELECT version, input, CASE WHEN error->>'code'='no_agent' THEN error->>'stage' END
           FROM content_jobs WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let (task_id, stage_name) = match (stopped_at, failed) {
        (Some(stage), _) => (None, stage),
        (None, Some((task, stage))) => (Some(task), stage),
        _ => return Err(ApiError::conflict("not_retryable", "no failed stage")),
    };
    let stage = pipeline::stage(&stage_name)
        .ok_or_else(|| ApiError::conflict("not_retryable", "unknown stage"))?;
    if !pipeline::can_transition(status, stage.job_status) {
        return Err(illegal(status, stage.job_status));
    }
    let (budget, spent): (i64, i64) = sqlx::query_as(
        "SELECT budget_minor, COALESCE((SELECT sum(amount_minor) FROM usage_ledger
                                         WHERE job_id=$1 AND kind='actual'), 0)::bigint
           FROM content_jobs WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if spent > budget {
        return Err(ApiError::conflict(
            "budget_exhausted",
            "this video has spent its whole budget; make it again with a higher one",
        ));
    }
    require_slot(&mut tx, cfg, ctx.workspace_id).await?;
    reserve_budget(&mut tx, cfg, ctx.workspace_id, id, budget).await?;
    // Resume the failed stage only; successful stages keep their outputs.
    let task_id = match task_id {
        Some(t) => t,
        None => queue::enqueue_stage(&mut tx, ctx.workspace_id, id, version, stage, input).await?,
    };
    sqlx::query(
        "UPDATE tasks SET status='queued', run_after=now(), lease_token=NULL, lease_until=NULL,
                max_attempts = attempt + 3, completed_at=NULL, updated_at=now()
          WHERE id=$1",
    )
    .bind(task_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE content_jobs SET status=$2, error=NULL, updated_at=now() WHERE id=$1")
        .bind(id)
        .bind(stage.job_status.as_str())
        .execute(&mut *tx)
        .await?;
    queue::insert_event(
        &mut tx,
        ctx.workspace_id,
        id,
        Some(task_id),
        "job.retried",
        json!({"stage": stage_name}),
    )
    .await?;
    audit(&mut tx, ctx, "job.retry", id, json!({"stage": stage_name})).await?;
    tx.commit().await?;
    get_summary(pool, ctx, id).await
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApproveReq {
    pub version: i32,
    pub artifact_hash: String,
}

pub async fn approve(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    req: ApproveReq,
) -> Result<JobSummary, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let (status, version, hash) = lock_job(&mut tx, ctx, id).await?;
    if !pipeline::can_transition(status, JobStatus::Approved) {
        return Err(illegal(status, JobStatus::Approved));
    }
    if req.version != version || hash.as_deref() != Some(req.artifact_hash.as_str()) {
        return Err(ApiError::conflict(
            "artifact_mismatch",
            "version or artifact hash does not match the current artifact",
        ));
    }
    sqlx::query("UPDATE content_jobs SET status='APPROVED', updated_at=now() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO approvals (id, workspace_id, job_id, version, artifact_hash, actor, decision)
         VALUES ($1,$2,$3,$4,$5,$6,'approved')",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(id)
    .bind(version)
    .bind(&req.artifact_hash)
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?;
    queue::insert_event(
        &mut tx,
        ctx.workspace_id,
        id,
        None,
        "job.approved",
        json!({"version": version, "artifact_hash": req.artifact_hash}),
    )
    .await?;
    audit(
        &mut tx,
        ctx,
        "job.approve",
        id,
        json!({"version": version, "artifact_hash": req.artifact_hash}),
    )
    .await?;
    tx.commit().await?;
    get_summary(pool, ctx, id).await
}

#[derive(Debug, Serialize)]
pub struct UsageSummary {
    pub month_start_utc: DateTime<Utc>,
    pub monthly_cap_minor: i64,
    pub committed_minor: i64,
    pub reserved_minor: i64,
    pub actual_minor: i64,
    pub currency: &'static str,
}

pub async fn usage(pool: &PgPool, cfg: &Config, ctx: &AuthCtx) -> Result<UsageSummary, ApiError> {
    let (start, res, rel, act): (DateTime<Utc>, i64, i64, i64) = sqlx::query_as(
        "WITH m AS (SELECT date_trunc('month', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' AS start)
         SELECT m.start,
                COALESCE(SUM(l.amount_minor) FILTER (WHERE l.kind='reservation'),0)::bigint,
                COALESCE(SUM(l.amount_minor) FILTER (WHERE l.kind='release'),0)::bigint,
                COALESCE(SUM(l.amount_minor) FILTER (WHERE l.kind='actual'),0)::bigint
           FROM m LEFT JOIN usage_ledger l ON l.workspace_id=$1 AND l.studio_user IS NULL AND l.created_at >= m.start
          GROUP BY m.start",
    )
    .bind(ctx.workspace_id)
    .fetch_one(pool)
    .await?;
    Ok(UsageSummary {
        month_start_utc: start,
        monthly_cap_minor: cfg.workspace_budget_minor(ctx.workspace_id),
        committed_minor: committed_this_month(pool, ctx.workspace_id).await?,
        reserved_minor: (res - rel - act).max(0),
        actual_minor: act,
        currency: "INR",
    })
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct EventRow {
    pub id: i64,
    pub job_id: Uuid,
    pub task_id: Option<Uuid>,
    pub event_type: String,
    pub payload: Value,
    pub created_at: DateTime<Utc>,
}

/// Asks for the membership each time: a stream stays open after the person was removed.
pub async fn events_after(
    pool: &PgPool,
    workspace_id: Uuid,
    job_id: Uuid,
    after: i64,
    user_id: Uuid,
) -> Result<Vec<EventRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, job_id, task_id, event_type, payload, created_at FROM job_events
          WHERE job_id=$1 AND workspace_id=$2 AND id > $3
            AND EXISTS (SELECT 1 FROM memberships WHERE workspace_id=$2 AND user_id=$4)
          ORDER BY id LIMIT 200",
    )
    .bind(job_id)
    .bind(workspace_id)
    .bind(after)
    .bind(user_id)
    .fetch_all(pool)
    .await
}

#[derive(Debug, Serialize)]
pub struct PreviewUrl {
    pub asset_id: Uuid,
    pub kind: String,
    pub mime: String,
    pub url: String,
    pub expires_at: DateTime<Utc>,
}

/// Short-lived signed GET URL for one asset of a job in the caller's workspace.
pub async fn preview_url(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    job_id: Uuid,
    asset_id: Uuid,
) -> Result<PreviewUrl, ApiError> {
    let presigner = cfg.s3.as_ref().ok_or_else(|| {
        ApiError::new(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "storage_not_configured",
            "object storage preview is not configured",
        )
    })?;
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT object_key, kind, mime FROM assets WHERE id=$1 AND job_id=$2 AND workspace_id=$3",
    )
    .bind(asset_id)
    .bind(job_id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?;
    let (key, kind, mime) = row.ok_or_else(ApiError::not_found)?;
    let ttl = cfg.preview_ttl_secs.clamp(30, 3600);
    let now = Utc::now();
    Ok(PreviewUrl {
        asset_id,
        kind,
        mime,
        url: presigner.presign_get(&key, now, ttl),
        expires_at: now + chrono::Duration::seconds(i64::from(ttl)),
    })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RejectReq {
    pub version: i32,
    pub artifact_hash: String,
    pub reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviseReq {
    pub from_stage: String,
}

pub async fn reject(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    req: RejectReq,
) -> Result<JobSummary, ApiError> {
    ctx.require_write()?;
    let reason = req.reason.trim();
    if !(1..=500).contains(&reason.chars().count()) {
        return Err(ApiError::bad_request("reason must be 1–500 characters"));
    }
    let mut tx = pool.begin().await?;
    let (status, version, hash) = lock_job(&mut tx, ctx, id).await?;
    if !pipeline::can_transition(status, JobStatus::RevisionRequired) {
        return Err(illegal(status, JobStatus::RevisionRequired));
    }
    if req.version != version || hash.as_deref() != Some(req.artifact_hash.as_str()) {
        return Err(ApiError::conflict(
            "artifact_mismatch",
            "version or artifact hash does not match the current artifact",
        ));
    }
    sqlx::query("UPDATE content_jobs SET status='REVISION_REQUIRED', updated_at=now() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO approvals (id, workspace_id, job_id, version, artifact_hash, actor, decision, reason)
         VALUES ($1,$2,$3,$4,$5,$6,'rejected',$7)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(id)
    .bind(version)
    .bind(&req.artifact_hash)
    .bind(ctx.user_id)
    .bind(reason)
    .execute(&mut *tx)
    .await?;
    let meta = json!({"version": version, "artifact_hash": req.artifact_hash, "reason": reason});
    queue::insert_event(
        &mut tx,
        ctx.workspace_id,
        id,
        None,
        "job.rejected",
        meta.clone(),
    )
    .await?;
    audit(&mut tx, ctx, "job.reject", id, meta).await?;
    tx.commit().await?;
    get_summary(pool, ctx, id).await
}

/// Re-run a rejected job from `from_stage` as version N+1. Earlier stages keep
/// their outputs; that stage and later ones are superseded, so the new artifact
/// hash differs and any approval of the old version cannot be reused.
pub async fn revise(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
    req: ReviseReq,
) -> Result<JobSummary, ApiError> {
    ctx.require_write()?;
    let from = pipeline::stage_index(&req.from_stage)
        .ok_or_else(|| ApiError::bad_request("from_stage is not a pipeline stage"))?;
    let stage = &STAGES[from];
    let mut tx = pool.begin().await?;
    let (status, version, _) = lock_job(&mut tx, ctx, id).await?;
    if status != JobStatus::RevisionRequired {
        return Err(illegal(status, stage.job_status));
    }
    let redo: Vec<&str> = STAGES[from..].iter().map(|s| s.name).collect();
    sqlx::query(
        "UPDATE tasks SET status='superseded', updated_at=now()
          WHERE job_id=$1 AND status='succeeded' AND stage = ANY($2)",
    )
    .bind(id)
    .bind(&redo)
    .execute(&mut *tx)
    .await?;
    let new_version = version + 1;
    let (budget, input): (i64, Value) = sqlx::query_as(
        "UPDATE content_jobs SET version=$2, artifact_hash=NULL, error=NULL, updated_at=now()
          WHERE id=$1 RETURNING budget_minor, input",
    )
    .bind(id)
    .bind(new_version)
    .fetch_one(&mut *tx)
    .await?;
    require_slot(&mut tx, cfg, ctx.workspace_id).await?;
    reserve_budget(&mut tx, cfg, ctx.workspace_id, id, budget).await?;
    crate::agents::require_full_coverage(&mut tx, ctx.workspace_id).await?;
    queue::enqueue_stage(&mut tx, ctx.workspace_id, id, new_version, stage, input).await?;
    let meta = json!({"from_stage": stage.name, "version": new_version});
    queue::insert_event(
        &mut tx,
        ctx.workspace_id,
        id,
        None,
        "job.revised",
        meta.clone(),
    )
    .await?;
    audit(&mut tx, ctx, "job.revise", id, meta).await?;
    tx.commit().await?;
    get_summary(pool, ctx, id).await
}

/// Approval inbox: jobs in this workspace waiting for a human decision, oldest first.
pub async fn pending_approvals(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<JobSummary>, ApiError> {
    Ok(sqlx::query_as(&format!(
        "SELECT {JOB_COLS} FROM content_jobs
          WHERE workspace_id=$1 AND status='AWAITING_APPROVAL' ORDER BY updated_at LIMIT 100"
    ))
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct LedgerRow {
    pub id: Uuid,
    pub kind: String,
    pub provider: String,
    pub amount_minor: i64,
    pub currency: String,
    pub created_at: DateTime<Utc>,
    pub job_id: Option<Uuid>,
    pub job_topic: Option<String>,
    pub stage: Option<String>,
}

/// This UTC month's budget ledger, newest first (max 500 rows): reservations,
/// actual provider spend and releases, each with its job and stage.
pub async fn ledger(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<LedgerRow>, ApiError> {
    Ok(sqlx::query_as(
        "SELECT l.id, l.kind, l.provider, l.amount_minor, l.currency, l.created_at, l.job_id,
                j.topic AS job_topic, t.stage
           FROM usage_ledger l
           LEFT JOIN content_jobs j ON j.id = l.job_id
           LEFT JOIN tasks t ON t.id = l.task_id
          WHERE l.workspace_id = $1
            AND l.created_at >= date_trunc('month', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC'
          ORDER BY l.created_at DESC, l.id LIMIT 500",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}
