//! M06 governance (ADR 0004): emergency stops, autonomy levels L0–L4,
//! digest-bound approval requests and scoped agent memory.

use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::config::Config;
use crate::error::ApiError;

/// Bumped when approval rules change; requests opened under an older policy
/// can no longer be approved.
pub const POLICY_VERSION: &str = "policy-v1";
pub const APPROVAL_TTL_HOURS: i32 = 24;
/// Conservative default until an owner configures otherwise (spec §11).
pub const DEFAULT_AUTONOMY: i32 = 2;

#[derive(Debug, Serialize)]
pub struct Controls {
    pub autonomy_level: i32,
    pub workspace_stop: bool,
    pub workspace_stop_reason: Option<String>,
    pub global_stop: bool,
    pub global_stop_reason: Option<String>,
    pub policy_version: &'static str,
}

async fn read_controls<'e>(
    db: impl PgExecutor<'e>,
    workspace_id: Uuid,
) -> Result<Controls, sqlx::Error> {
    let (level, ws_stop, ws_reason, g_stop, g_reason): (Option<i32>, Option<bool>, Option<String>, bool, Option<String>) =
        sqlx::query_as(
            "SELECT wc.autonomy_level, wc.emergency_stop, wc.stop_reason, s.emergency_stop, s.stop_reason
               FROM system_controls s
               LEFT JOIN workspace_controls wc ON wc.workspace_id = $1
              WHERE s.id = 1",
        )
        .bind(workspace_id)
        .fetch_one(db)
        .await?;
    Ok(Controls {
        autonomy_level: level.unwrap_or(DEFAULT_AUTONOMY),
        workspace_stop: ws_stop.unwrap_or(false),
        workspace_stop_reason: ws_reason,
        global_stop: g_stop,
        global_stop_reason: g_reason,
        policy_version: POLICY_VERSION,
    })
}

pub async fn controls(pool: &PgPool, ctx: &AuthCtx) -> Result<Controls, ApiError> {
    Ok(read_controls(pool, ctx.workspace_id).await?)
}

pub async fn autonomy_level<'e>(
    db: impl PgExecutor<'e>,
    workspace_id: Uuid,
) -> Result<i32, sqlx::Error> {
    Ok(read_controls(db, workspace_id).await?.autonomy_level)
}

/// Refuse with 423 `emergency_stop` while the workspace or the whole system is stopped.
pub async fn require_not_stopped<'e>(
    db: impl PgExecutor<'e>,
    workspace_id: Uuid,
) -> Result<(), ApiError> {
    let c = read_controls(db, workspace_id).await?;
    if c.global_stop || c.workspace_stop {
        let why = if c.global_stop {
            c.global_stop_reason
        } else {
            c.workspace_stop_reason
        };
        return Err(ApiError::new(
            StatusCode::LOCKED,
            "emergency_stop",
            format!(
                "{} emergency stop is on{}",
                if c.global_stop {
                    "the global"
                } else {
                    "this workspace's"
                },
                why.map(|w| format!(": {w}")).unwrap_or_default()
            ),
        ));
    }
    Ok(())
}

async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Option<Uuid>,
    actor: &str,
    action: &str,
    entity: &str,
    entity_id: Option<Uuid>,
    meta: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(Uuid::new_v4())
    .bind(workspace_id)
    .bind(actor)
    .bind(action)
    .bind(entity)
    .bind(entity_id)
    .bind(meta)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn reason_ok(reason: &str) -> Result<&str, ApiError> {
    let r = reason.trim();
    if (1..=300).contains(&r.chars().count()) {
        Ok(r)
    } else {
        Err(ApiError::bad_request("reason must be 1–300 characters"))
    }
}

/// Stopping is open to anyone who can write (stopping should never be hard);
/// resuming is owner-only.
pub async fn set_workspace_stop(
    pool: &PgPool,
    ctx: &AuthCtx,
    stop: bool,
    reason: &str,
) -> Result<Controls, ApiError> {
    if stop {
        ctx.require_write()?;
    } else {
        ctx.require_owner()?;
    }
    let reason = reason_ok(reason)?;
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO workspace_controls (workspace_id, emergency_stop, stop_reason, updated_by)
         VALUES ($1,$2,$3,$4)
         ON CONFLICT (workspace_id) DO UPDATE SET emergency_stop=$2, stop_reason=$3, updated_by=$4, updated_at=now()",
    )
    .bind(ctx.workspace_id)
    .bind(stop)
    .bind(if stop { Some(reason) } else { None })
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?;
    let action = if stop {
        "emergency_stop.on"
    } else {
        "emergency_stop.off"
    };
    audit(
        &mut tx,
        Some(ctx.workspace_id),
        &format!("user:{}", ctx.user_id),
        action,
        "workspace",
        Some(ctx.workspace_id),
        json!({"reason": reason}),
    )
    .await?;
    tx.commit().await?;
    controls(pool, ctx).await
}

pub async fn set_autonomy(pool: &PgPool, ctx: &AuthCtx, level: i32) -> Result<Controls, ApiError> {
    ctx.require_owner()?;
    if !(0..=4).contains(&level) {
        return Err(ApiError::bad_request("autonomy_level must be 0–4"));
    }
    let mut tx = pool.begin().await?;
    let from = autonomy_level(&mut *tx, ctx.workspace_id).await?;
    sqlx::query(
        "INSERT INTO workspace_controls (workspace_id, autonomy_level, updated_by) VALUES ($1,$2,$3)
         ON CONFLICT (workspace_id) DO UPDATE SET autonomy_level=$2, updated_by=$3, updated_at=now()",
    )
    .bind(ctx.workspace_id)
    .bind(level)
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        Some(ctx.workspace_id),
        &format!("user:{}", ctx.user_id),
        "autonomy.set",
        "workspace",
        Some(ctx.workspace_id),
        json!({"from": from, "to": level}),
    )
    .await?;
    tx.commit().await?;
    controls(pool, ctx).await
}

/// Global stop for every workspace. Reached only through the ops token (routes).
pub async fn set_global_stop(pool: &PgPool, stop: bool, reason: &str) -> Result<(), ApiError> {
    let reason = reason_ok(reason)?;
    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE system_controls SET emergency_stop=$1, stop_reason=$2, updated_at=now() WHERE id=1",
    )
    .bind(stop)
    .bind(if stop { Some(reason) } else { None })
    .execute(&mut *tx)
    .await?;
    let action = if stop {
        "global_stop.on"
    } else {
        "global_stop.off"
    };
    audit(
        &mut tx,
        None,
        "ops",
        action,
        "system",
        None,
        json!({"reason": reason}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

// ---------------- approval requests ----------------

#[derive(Debug, Serialize, sqlx::FromRow, Clone)]
pub struct ApprovalRequest {
    pub id: Uuid,
    pub action: String,
    pub subject_id: Uuid,
    pub action_digest: String,
    pub policy_version: String,
    pub summary: String,
    pub status: String,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    /// The page that shows what is being approved.
    pub link: String,
}

const REQ_COLS: &str = "r.id, r.action, r.subject_id, r.action_digest, r.policy_version, r.summary, r.status, r.expires_at,
    r.created_at,
    CASE WHEN r.action = 'run.dispatch' THEN '/runs/' || r.subject_id
         WHEN r.action = 'campaign.draft' THEN '/campaigns/' || (SELECT x.campaign_id FROM campaign_creators x WHERE x.id = r.subject_id)
         ELSE '/campaigns/' || r.subject_id END AS link";

/// Open a request for one exact action; any pending request for the same
/// subject is superseded (its digest no longer describes what would run).
pub async fn open_request(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
    action: &str,
    subject_id: Uuid,
    action_digest: &str,
    summary: &str,
) -> Result<Uuid, sqlx::Error> {
    supersede_requests(tx, subject_id).await?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO approval_requests (id, workspace_id, action, subject_id, action_digest, policy_version,
                                        summary, status, expires_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,'pending', now() + make_interval(hours => $8))",
    )
    .bind(id)
    .bind(workspace_id)
    .bind(action)
    .bind(subject_id)
    .bind(action_digest)
    .bind(POLICY_VERSION)
    .bind(summary)
    .bind(APPROVAL_TTL_HOURS)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

pub async fn supersede_requests(
    tx: &mut Transaction<'_, Postgres>,
    subject_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE approval_requests SET status='superseded' WHERE subject_id=$1 AND status='pending'",
    )
    .bind(subject_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The module a request belongs to; while it is off the request waits.
fn module_of(action: &str) -> &'static str {
    if action.starts_with("campaign.") {
        "campaigns"
    } else {
        "runs"
    }
}

pub async fn pending_requests(
    pool: &PgPool,
    ctx: &AuthCtx,
) -> Result<Vec<ApprovalRequest>, ApiError> {
    let mut items: Vec<ApprovalRequest> = sqlx::query_as(&format!(
        "SELECT {REQ_COLS} FROM approval_requests r WHERE r.workspace_id=$1 AND r.status='pending' ORDER BY r.created_at"
    ))
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let off = crate::modules::off(pool, ctx.workspace_id).await?;
    items.retain(|r| !off.contains(&module_of(&r.action)));
    Ok(items)
}

#[derive(sqlx::FromRow)]
struct RequestRow {
    #[sqlx(flatten)]
    r: ApprovalRequest,
    expired: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolveReq {
    pub decision: String,
    pub action_digest: String,
    /// Needed to reject a step of a campaign; kept in the approval log.
    #[serde(default)]
    pub reason: Option<String>,
}

/// Approve or reject one exact action. Rechecks status, expiry, policy version
/// and the digest of what would actually run before anything happens.
pub async fn resolve(
    pool: &PgPool,
    _cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
    req: ResolveReq,
) -> Result<ApprovalRequest, ApiError> {
    let action: Option<String> =
        sqlx::query_scalar("SELECT action FROM approval_requests WHERE id=$1 AND workspace_id=$2")
            .bind(id)
            .bind(ctx.workspace_id)
            .fetch_optional(pool)
            .await?;
    if let Some(a) = &action {
        crate::modules::require(pool, ctx.workspace_id, &[module_of(a)]).await?;
    }
    match action {
        // A brand's own person may only look at the workspace, and still decides on the campaign.
        Some(a) if a.starts_with("campaign.") => {
            crate::campaigns::may_decide(pool, ctx, &a).await?
        }
        _ => ctx.require_write()?,
    }
    let reason = match req.reason.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(r) => Some(reason_ok(r)?),
    };
    let approved = match req.decision.as_str() {
        "approved" => true,
        "rejected" => false,
        _ => {
            return Err(ApiError::bad_request(
                "decision must be 'approved' or 'rejected'",
            ))
        }
    };
    let mut tx = pool.begin().await?;
    let row: Option<RequestRow> = sqlx::query_as(&format!(
        "SELECT {REQ_COLS}, r.expires_at <= now() AS expired
           FROM approval_requests r WHERE r.id=$1 AND r.workspace_id=$2 FOR UPDATE"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut *tx)
    .await?;
    let RequestRow { r, expired } = row.ok_or_else(ApiError::not_found)?;
    if r.status != "pending" {
        return Err(ApiError::conflict(
            "request_closed",
            format!("this request is {}", r.status),
        ));
    }
    if expired {
        return Err(ApiError::conflict(
            "request_expired",
            "this approval request has expired",
        ));
    }
    if r.policy_version != POLICY_VERSION {
        return Err(ApiError::conflict(
            "policy_changed",
            "the approval policy changed; a new request is needed",
        ));
    }
    if req.action_digest != r.action_digest {
        return Err(ApiError::conflict(
            "digest_mismatch",
            "the action changed since this request was opened",
        ));
    }
    match r.action.as_str() {
        "run.dispatch" => {
            crate::supervisor::apply_dispatch_decision(
                &mut tx,
                ctx.workspace_id,
                r.subject_id,
                &r.action_digest,
                approved,
            )
            .await?
        }
        a if a.starts_with("campaign.") => {
            crate::campaigns::apply_decision(
                &mut tx,
                ctx,
                a,
                r.subject_id,
                &r.action_digest,
                approved,
                reason,
            )
            .await?
        }
        other => return Err(ApiError::bad_request(format!("unknown action '{other}'"))),
    }
    let status = if approved { "approved" } else { "rejected" };
    sqlx::query(
        "UPDATE approval_requests SET status=$2, decided_by=$3, decided_at=now(), reason=$4 WHERE id=$1",
    )
    .bind(r.id)
    .bind(status)
    .bind(ctx.user_id)
    .bind(reason)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        Some(ctx.workspace_id),
        &format!("user:{}", ctx.user_id),
        &format!("approval.{status}"),
        "approval_request",
        Some(r.id),
        json!({"action": r.action, "subject_id": r.subject_id,
                                                  "action_digest": r.action_digest}),
    )
    .await?;
    tx.commit().await?;
    Ok(ApprovalRequest {
        status: status.into(),
        ..r
    })
}

// ---------------- approval log ----------------

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct LogEntry {
    pub kind: String,
    pub title: String,
    pub outcome: String,
    pub reason: Option<String>,
    pub decided_by: Option<String>,
    pub at: DateTime<Utc>,
    pub link: String,
}

/// What agents proposed and what people decided. The override rate is the share of decisions that went
/// against the proposal; requests nobody decided are listed and not counted.
pub async fn approval_log(pool: &PgPool, ctx: &AuthCtx, days: i32) -> Result<Value, ApiError> {
    if !(1..=366).contains(&days) {
        return Err(ApiError::bad_request("days must be 1 to 366"));
    }
    let log = format!(
        "WITH log AS (
        SELECT 'video' AS kind, j.topic || ', version ' || a.version AS title, a.decision AS outcome, a.reason,
               u.display_name AS decided_by, a.created_at AS at, '/jobs/' || j.id AS link
          FROM approvals a JOIN content_jobs j ON j.id = a.job_id JOIN users u ON u.id = a.actor
         WHERE a.workspace_id=$1
        UNION ALL
        SELECT r.action, r.summary,
               CASE WHEN r.status = 'pending' AND r.expires_at <= now() THEN 'expired' ELSE r.status END,
               r.reason, u.display_name, COALESCE(r.decided_at, r.created_at), COALESCE(r.link, '/approvals')
          FROM (SELECT {REQ_COLS}, r.reason, r.decided_at, r.decided_by FROM approval_requests r
                 WHERE r.workspace_id=$1) r LEFT JOIN users u ON u.id = r.decided_by)"
    );
    let (decided, reversed): (i64, i64) = sqlx::query_as(&format!(
        "{log} SELECT count(*) FILTER (WHERE outcome IN ('approved', 'rejected')),
                      count(*) FILTER (WHERE outcome = 'rejected')
                 FROM log WHERE at > now() - make_interval(days => $2)"
    ))
    .bind(ctx.workspace_id)
    .bind(days)
    .fetch_one(pool)
    .await?;
    let items: Vec<LogEntry> = sqlx::query_as(&format!(
        "{log} SELECT * FROM log WHERE at > now() - make_interval(days => $2) ORDER BY at DESC LIMIT 200"
    ))
    .bind(ctx.workspace_id)
    .bind(days)
    .fetch_all(pool)
    .await?;
    let rate = (decided > 0).then(|| reversed as f64 * 100.0 / decided as f64);
    Ok(
        json!({"days": days, "decided": decided, "reversed": reversed, "override_rate": rate, "items": items}),
    )
}

// ---------------- scoped memory ----------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PutMemory {
    pub scope: String,
    #[serde(default)]
    pub scope_id: Option<Uuid>,
    pub key: String,
    pub content: String,
    pub provenance: Value,
    #[serde(default)]
    pub ttl_seconds: Option<i64>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct MemoryItem {
    pub id: Uuid,
    pub scope: String,
    pub scope_id: Option<Uuid>,
    pub key: String,
    pub content: String,
    pub provenance: Value,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

const MEM_COLS: &str = "id, scope, scope_id, key, content, provenance, expires_at, created_at";

pub async fn put_memory(
    pool: &PgPool,
    ctx: &AuthCtx,
    req: PutMemory,
) -> Result<MemoryItem, ApiError> {
    ctx.require_write()?;
    match (req.scope.as_str(), req.scope_id) {
        ("workspace", None) => {}
        ("agent", Some(agent)) => {
            let found: Option<(Uuid,)> =
                sqlx::query_as("SELECT id FROM agents WHERE id=$1 AND workspace_id=$2")
                    .bind(agent)
                    .bind(ctx.workspace_id)
                    .fetch_optional(pool)
                    .await?;
            found.ok_or_else(|| {
                ApiError::bad_request("scope_id is not an agent in this workspace")
            })?;
        }
        _ => {
            return Err(ApiError::bad_request(
                "scope must be 'workspace' (no scope_id) or 'agent' (with scope_id)",
            ))
        }
    }
    let key = req.key.trim();
    if !(1..=80).contains(&key.chars().count()) {
        return Err(ApiError::bad_request("key must be 1–80 characters"));
    }
    if !(1..=4000).contains(&req.content.trim().chars().count()) {
        return Err(ApiError::bad_request("content must be 1–4000 characters"));
    }
    let has_source = req
        .provenance
        .get("source")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if !has_source {
        return Err(ApiError::bad_request("provenance.source is required"));
    }
    if let Some(t) = req.ttl_seconds {
        if !(60..=31_536_000).contains(&t) {
            return Err(ApiError::bad_request("ttl_seconds must be 60 s to 1 year"));
        }
    }
    let item: MemoryItem = sqlx::query_as(&format!(
        "INSERT INTO agent_memory (id, workspace_id, scope, scope_id, key, content, provenance, expires_at, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7, CASE WHEN $8::bigint IS NULL THEN NULL
                                            ELSE now() + make_interval(secs => $8::float8) END, $9)
         RETURNING {MEM_COLS}"
    ))
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(&req.scope)
    .bind(req.scope_id)
    .bind(key)
    .bind(req.content.trim())
    .bind(&req.provenance)
    .bind(req.ttl_seconds)
    .bind(ctx.user_id)
    .fetch_one(pool)
    .await?;
    Ok(item)
}

/// Live (unexpired) memory of this workspace.
pub async fn list_memory(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<MemoryItem>, ApiError> {
    Ok(sqlx::query_as(&format!(
        "SELECT {MEM_COLS} FROM agent_memory
          WHERE workspace_id=$1 AND (expires_at IS NULL OR expires_at > now()) ORDER BY created_at"
    ))
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

pub async fn delete_memory(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<(), ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let n = sqlx::query("DELETE FROM agent_memory WHERE id=$1 AND workspace_id=$2")
        .bind(id)
        .bind(ctx.workspace_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError::not_found());
    }
    audit(
        &mut tx,
        Some(ctx.workspace_id),
        &format!("user:{}", ctx.user_id),
        "memory.delete",
        "agent_memory",
        Some(id),
        json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Retention: remove expired memory. Called from the background loop.
pub async fn purge_expired_memory(pool: &PgPool) -> Result<u64, ApiError> {
    Ok(
        sqlx::query(
            "DELETE FROM agent_memory WHERE expires_at IS NOT NULL AND expires_at <= now()",
        )
        .execute(pool)
        .await?
        .rows_affected(),
    )
}
