//! Slice 14 (ADR 0007): publishing approved videos to channel accounts. Only
//! mock channels exist until live OAuth is approved. Every post carries a stable
//! operation id; ambiguous results are reconciled by lookup, never reposted.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateAccount {
    pub platform: String,
    pub label: String,
    pub mode: String,
    #[serde(default)]
    pub mock_behavior: Option<String>,
}

#[derive(Debug, Serialize, sqlx::FromRow, Clone)]
pub struct Account {
    pub id: Uuid,
    pub platform: String,
    pub label: String,
    pub mode: String,
    pub mock_behavior: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulePost {
    pub account_id: Uuid,
    pub scheduled_at: DateTime<Utc>,
    /// Instagram Trial Reel: shown to non-followers first (roadmap R4).
    #[serde(default)]
    pub trial: bool,
}

#[derive(Debug, Serialize, sqlx::FromRow, Clone)]
pub struct QueueItem {
    pub id: Uuid,
    pub job_id: Uuid,
    pub job_version: i32,
    pub platform: String,
    pub account_id: Uuid,
    pub scheduled_at: DateTime<Utc>,
    pub status: String,
    pub operation_id: Uuid,
    pub attempts: i32,
    pub last_error: Option<String>,
    pub external_id: Option<String>,
    pub url: Option<String>,
    pub synthetic: Option<bool>,
    pub published_at: Option<DateTime<Utc>>,
    pub trial: bool,
}

#[derive(Debug, Serialize, PartialEq, Eq, Default)]
pub struct TickOutcome {
    pub published: usize,
    pub unknown: usize,
    pub reconciled: usize,
    pub requeued: usize,
    pub failed: usize,
    pub cancelled: usize,
}

const PLATFORMS: [&str; 4] = ["youtube", "instagram", "linkedin", "facebook"];
const BEHAVIORS: [&str; 4] = [
    "ok",
    "ambiguous_then_found",
    "ambiguous_then_missing",
    "fail",
];

type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;

/// Connect a channel. Owner-only. Live channels need OAuth, which is not
/// approved yet, so only mock channels can be created (ADR 0007).
pub async fn create_account(
    pool: &PgPool,
    ctx: &AuthCtx,
    req: CreateAccount,
) -> Result<Account, ApiError> {
    ctx.require_owner()?;
    if !PLATFORMS.contains(&req.platform.as_str()) {
        return Err(ApiError::bad_request(format!(
            "unsupported platform '{}'",
            req.platform
        )));
    }
    let label = req.label.trim();
    if !(1..=80).contains(&label.chars().count()) {
        return Err(ApiError::bad_request("label must be 1–80 characters"));
    }
    match req.mode.as_str() {
        "mock" => {}
        "live" => {
            return Err(ApiError::conflict(
                "live_publishing_blocked",
                "live channels need OAuth, which hasn't been approved for this workspace yet",
            ))
        }
        _ => return Err(ApiError::bad_request("mode must be 'mock' or 'live'")),
    }
    let behavior = req.mock_behavior.as_deref().unwrap_or("ok");
    if !BEHAVIORS.contains(&behavior) {
        return Err(ApiError::bad_request("unknown mock_behavior"));
    }
    Ok(sqlx::query_as(
        "INSERT INTO channel_accounts (id, workspace_id, platform, label, mode, mock_behavior, created_by)
         VALUES ($1,$2,$3,$4,'mock',$5,$6)
         RETURNING id, platform, label, mode, mock_behavior, created_at",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(&req.platform)
    .bind(label)
    .bind(behavior)
    .bind(ctx.user_id)
    .fetch_one(pool)
    .await?)
}

pub async fn accounts(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<Account>, ApiError> {
    Ok(sqlx::query_as(
        "SELECT id, platform, label, mode, mock_behavior, created_at FROM channel_accounts
          WHERE workspace_id=$1 ORDER BY created_at",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

const ITEM_SELECT: &str =
    "SELECT q.id, q.job_id, q.job_version, q.platform, q.account_id, q.scheduled_at, q.status,
        q.operation_id, q.attempts, q.last_error, p.external_id, p.url, p.synthetic, p.published_at, q.trial
   FROM publishing_queue q LEFT JOIN published_posts p ON p.queue_id = q.id";

async fn item(db: &PgPool, id: Uuid) -> Result<QueueItem, sqlx::Error> {
    sqlx::query_as(&format!("{ITEM_SELECT} WHERE q.id=$1"))
        .bind(id)
        .fetch_one(db)
        .await
}

async fn approved(
    tx: &mut Tx<'_>,
    job: Uuid,
    version: i32,
    hash: &str,
) -> Result<bool, sqlx::Error> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM approvals WHERE job_id=$1 AND version=$2 AND artifact_hash=$3 AND decision='approved'",
    )
    .bind(job)
    .bind(version)
    .bind(hash)
    .fetch_one(&mut **tx)
    .await?;
    Ok(n > 0)
}

/// Schedule the exact approved version of a job to one channel.
pub async fn schedule(
    pool: &PgPool,
    ctx: &AuthCtx,
    job_id: Uuid,
    req: SchedulePost,
) -> Result<QueueItem, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let job: Option<(String, i32, Option<String>)> = sqlx::query_as(
        "SELECT status, version, artifact_hash FROM content_jobs WHERE id=$1 AND workspace_id=$2 FOR UPDATE",
    )
    .bind(job_id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (status, version, hash) = job.ok_or_else(ApiError::not_found)?;
    let hash = hash.unwrap_or_default();
    if !["APPROVED", "SCHEDULED"].contains(&status.as_str())
        || !approved(&mut tx, job_id, version, &hash).await?
    {
        return Err(ApiError::conflict(
            "not_approved",
            format!(
                "only a video whose current version a person approved can be scheduled (this one is {status})"
            ),
        ));
    }
    let account: Option<(String,)> =
        sqlx::query_as("SELECT platform FROM channel_accounts WHERE id=$1 AND workspace_id=$2")
            .bind(req.account_id)
            .bind(ctx.workspace_id)
            .fetch_optional(&mut *tx)
            .await?;
    let (platform,) = account
        .ok_or_else(|| ApiError::bad_request("account_id is not a channel in this workspace"))?;
    if req.trial && platform != "instagram" {
        return Err(ApiError::bad_request(
            "trial reels are an Instagram feature; turn trial off for other platforms",
        ));
    }
    let (live,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM publishing_queue WHERE job_id=$1 AND platform=$2 AND status NOT IN ('cancelled','failed')",
    )
    .bind(job_id)
    .bind(&platform)
    .fetch_one(&mut *tx)
    .await?;
    if live > 0 {
        return Err(ApiError::conflict(
            "already_scheduled",
            format!("this video is already scheduled to {platform}"),
        ));
    }
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO publishing_queue (id, workspace_id, job_id, job_version, artifact_hash, platform, account_id,
                                       scheduled_at, status, operation_id, created_by, trial)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'queued',$9,$10,$11)",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(job_id)
    .bind(version)
    .bind(&hash)
    .bind(&platform)
    .bind(req.account_id)
    .bind(req.scheduled_at)
    .bind(Uuid::new_v4())
    .bind(ctx.user_id)
    .bind(req.trial)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE content_jobs SET status='SCHEDULED', updated_at=now() WHERE id=$1")
        .bind(job_id)
        .execute(&mut *tx)
        .await?;
    crate::queue::insert_event(
        &mut tx,
        ctx.workspace_id,
        job_id,
        None,
        "job.scheduled",
        json!({"platform": platform, "scheduled_at": req.scheduled_at, "version": version}),
    )
    .await?;
    tx.commit().await?;
    Ok(item(pool, id).await?)
}

pub async fn queue_for_job(
    pool: &PgPool,
    ctx: &AuthCtx,
    job_id: Uuid,
) -> Result<Vec<QueueItem>, ApiError> {
    Ok(sqlx::query_as(&format!(
        "{ITEM_SELECT} WHERE q.job_id=$1 AND q.workspace_id=$2 ORDER BY q.created_at"
    ))
    .bind(job_id)
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

/// Job status follows its posts: all done → PUBLISHED, any unknown →
/// PUBLISH_UNKNOWN, anything still pending → SCHEDULED, nothing live → APPROVED.
async fn settle_job(tx: &mut Tx<'_>, job_id: Uuid) -> Result<(), sqlx::Error> {
    let (pending, unknown, published): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE status IN ('queued','publishing')),
                count(*) FILTER (WHERE status = 'unknown'),
                count(*) FILTER (WHERE status = 'published')
           FROM publishing_queue WHERE job_id=$1",
    )
    .bind(job_id)
    .fetch_one(&mut **tx)
    .await?;
    let status = if unknown > 0 {
        "PUBLISH_UNKNOWN"
    } else if pending > 0 {
        "SCHEDULED"
    } else if published > 0 {
        "PUBLISHED"
    } else {
        "APPROVED"
    };
    sqlx::query(
        "UPDATE content_jobs SET status=$2, updated_at=now()
          WHERE id=$1 AND status IN ('APPROVED','SCHEDULED','PUBLISH_UNKNOWN','PUBLISHED')",
    )
    .bind(job_id)
    .bind(status)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn cancel(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<QueueItem, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    // The video first, then its post: the same order as cancelling the video.
    sqlx::query(
        "SELECT 1 FROM content_jobs WHERE workspace_id=$2
            AND id = (SELECT job_id FROM publishing_queue WHERE id=$1) FOR UPDATE",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .execute(&mut *tx)
    .await?;
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT job_id, status FROM publishing_queue WHERE id=$1 AND workspace_id=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (job_id, status) = row.ok_or_else(ApiError::not_found)?;
    if status != "queued" {
        return Err(ApiError::conflict(
            "illegal_transition",
            format!("a {status} post can't be cancelled"),
        ));
    }
    sqlx::query("UPDATE publishing_queue SET status='cancelled', last_error='cancelled by a person', updated_at=now() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    settle_job(&mut tx, job_id).await?;
    tx.commit().await?;
    Ok(item(pool, id).await?)
}

// ---------------- the mock platform (stand-in for a real API) ----------------

enum PublishResult {
    Published(String),
    Ambiguous,
    Failed(String),
}

fn external_id(op: Uuid) -> String {
    format!("mock-{}", &op.simple().to_string()[..12])
}

/// Like a real platform API: idempotent on the operation id.
async fn mock_publish(
    pool: &PgPool,
    behavior: &str,
    op: Uuid,
    platform: &str,
    attempt: i32,
) -> Result<PublishResult, sqlx::Error> {
    let land = || async {
        sqlx::query(
            "INSERT INTO mock_platform_posts (operation_id, platform, external_id) VALUES ($1,$2,$3)
             ON CONFLICT (operation_id) DO NOTHING",
        )
        .bind(op)
        .bind(platform)
        .bind(external_id(op))
        .execute(pool)
        .await
    };
    Ok(match (behavior, attempt) {
        ("fail", _) => PublishResult::Failed("mock platform rejected the upload".into()),
        ("ambiguous_then_found", 1) => {
            land().await?; // it landed, but the response was lost
            PublishResult::Ambiguous
        }
        ("ambiguous_then_missing", 1) => PublishResult::Ambiguous, // it never landed
        _ => {
            land().await?;
            PublishResult::Published(external_id(op))
        }
    })
}

async fn mock_lookup(pool: &PgPool, op: Uuid) -> Result<Option<String>, sqlx::Error> {
    Ok(sqlx::query_as::<_, (String,)>(
        "SELECT external_id FROM mock_platform_posts WHERE operation_id=$1",
    )
    .bind(op)
    .fetch_optional(pool)
    .await?
    .map(|(e,)| e))
}

async fn record_published(
    tx: &mut Tx<'_>,
    q: &DueRow,
    ext: &str,
    at: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO published_posts (id, workspace_id, queue_id, job_id, platform, external_id, url, synthetic, published_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,true,$8) ON CONFLICT (queue_id) DO NOTHING",
    )
    .bind(Uuid::new_v4())
    .bind(q.workspace_id)
    .bind(q.id)
    .bind(q.job_id)
    .bind(&q.platform)
    .bind(ext)
    .bind(format!("mock://{}/{ext}", q.platform))
    .bind(at)
    .execute(&mut **tx)
    .await?;
    sqlx::query("UPDATE publishing_queue SET status='published', last_error=NULL, updated_at=now() WHERE id=$1")
        .bind(q.id)
        .execute(&mut **tx)
        .await?;
    crate::queue::insert_event(
        tx,
        q.workspace_id,
        q.job_id,
        None,
        "publication.confirmed",
        json!({"platform": q.platform, "external_id": ext, "synthetic": true}),
    )
    .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct DueRow {
    id: Uuid,
    workspace_id: Uuid,
    job_id: Uuid,
    job_version: i32,
    artifact_hash: String,
    platform: String,
    status: String,
    operation_id: Uuid,
    attempts: i32,
    mock_behavior: String,
}

/// One publisher pass at `now`. Order of work per item, each step committed:
/// claim → recheck approval → mark publishing (intent persisted) → call the
/// platform → record the result. Unknown results are reconciled by lookup on
/// a later pass. Stopped workspaces are skipped.
pub async fn tick(pool: &PgPool, now: DateTime<Utc>) -> Result<TickOutcome, ApiError> {
    let mut out = TickOutcome::default();
    // A crash mid-call leaves 'publishing'; treat it as unknown and reconcile.
    sqlx::query(
        "UPDATE publishing_queue SET status='unknown', updated_at=now()
                  WHERE status='publishing' AND updated_at < now() - interval '5 minutes'",
    )
    .execute(pool)
    .await?;
    let ids: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT q.id FROM publishing_queue q
          WHERE ((q.status = 'queued' AND q.scheduled_at <= $1) OR q.status = 'unknown')
            AND NOT (SELECT emergency_stop FROM system_controls WHERE id = 1)
            AND NOT EXISTS (SELECT 1 FROM workspace_controls wc
                             WHERE wc.workspace_id = q.workspace_id AND wc.emergency_stop)
          ORDER BY q.scheduled_at LIMIT 20",
    )
    .bind(now)
    .fetch_all(pool)
    .await?;
    for (id,) in ids {
        let mut tx = pool.begin().await?;
        let row: Option<DueRow> = sqlx::query_as(
            "SELECT q.id, q.workspace_id, q.job_id, q.job_version, q.artifact_hash, q.platform, q.status,
                    q.operation_id, q.attempts, a.mock_behavior
               FROM publishing_queue q JOIN channel_accounts a ON a.id = q.account_id
               JOIN content_jobs j ON j.id = q.job_id
              WHERE q.id=$1 AND q.status IN ('queued','unknown') FOR UPDATE OF q, j SKIP LOCKED",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(q) = row else { continue };

        if q.status == "unknown" {
            // Never repost blindly: ask the platform whether the operation landed.
            match mock_lookup(pool, q.operation_id).await? {
                Some(ext) => {
                    record_published(&mut tx, &q, &ext, now).await?;
                    out.reconciled += 1;
                }
                None => {
                    sqlx::query("UPDATE publishing_queue SET status='queued', last_error='not found on the platform; retrying with the same operation id', updated_at=now() WHERE id=$1")
                        .bind(q.id)
                        .execute(&mut *tx)
                        .await?;
                    out.requeued += 1;
                }
            }
            settle_job(&mut tx, q.job_id).await?;
            tx.commit().await?;
            continue;
        }

        // Recheck before any external effect: the exact approved artifact must still be current.
        let current: (i32, Option<String>, String) =
            sqlx::query_as("SELECT version, artifact_hash, status FROM content_jobs WHERE id=$1")
                .bind(q.job_id)
                .fetch_one(&mut *tx)
                .await?;
        let still_ok = ["APPROVED", "SCHEDULED", "PUBLISHED", "PUBLISH_UNKNOWN"]
            .contains(&current.2.as_str())
            && current.0 == q.job_version
            && current.1.as_deref() == Some(q.artifact_hash.as_str())
            && approved(&mut tx, q.job_id, q.job_version, &q.artifact_hash).await?;
        if !still_ok {
            sqlx::query("UPDATE publishing_queue SET status='cancelled', last_error='the video was cancelled or changed after approval', updated_at=now() WHERE id=$1")
                .bind(q.id)
                .execute(&mut *tx)
                .await?;
            settle_job(&mut tx, q.job_id).await?;
            tx.commit().await?;
            out.cancelled += 1;
            continue;
        }
        sqlx::query("UPDATE publishing_queue SET status='publishing', attempts=attempts+1, updated_at=now() WHERE id=$1")
            .bind(q.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;

        let attempt = q.attempts + 1;
        let result =
            mock_publish(pool, &q.mock_behavior, q.operation_id, &q.platform, attempt).await?;
        let mut tx = pool.begin().await?;
        match result {
            PublishResult::Published(ext) => {
                record_published(&mut tx, &q, &ext, now).await?;
                out.published += 1;
            }
            PublishResult::Ambiguous => {
                sqlx::query("UPDATE publishing_queue SET status='unknown', last_error='no confirmation from the platform; will check before retrying', updated_at=now() WHERE id=$1")
                    .bind(q.id)
                    .execute(&mut *tx)
                    .await?;
                out.unknown += 1;
            }
            PublishResult::Failed(msg) => {
                sqlx::query("UPDATE publishing_queue SET status='failed', last_error=$2, updated_at=now() WHERE id=$1")
                    .bind(q.id)
                    .bind(&msg)
                    .execute(&mut *tx)
                    .await?;
                out.failed += 1;
            }
        }
        settle_job(&mut tx, q.job_id).await?;
        tx.commit().await?;
    }
    Ok(out)
}
