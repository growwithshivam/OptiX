//! Optivon AIx slice S1b: demo requests from the public page, and the inbox that holds them.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::{AuthCtx, RateLimiter, Role};
use crate::config::Config;
use crate::error::ApiError;

const PER_MINUTE: u32 = 10;
const PER_DAY: i64 = 200;
/// D2C is served first, the others after it. Names are in frontend/src/lib/industries.ts.
pub const INDUSTRIES: [&str; 15] = [
    "d2c",
    "beauty",
    "fashion",
    "fmcg",
    "food",
    "electronics",
    "retail",
    "health",
    "education",
    "finance",
    "travel",
    "automotive",
    "real_estate",
    "entertainment",
    "agriculture",
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    name: String,
    email: String,
    company: String,
    industry: String,
    goal: String,
    consent: bool,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Request {
    id: Uuid,
    name: String,
    email: String,
    company: String,
    industry: String,
    goal: String,
    status: String,
    consent_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    status: String,
}

fn text(what: &str, v: &str, max: usize) -> Result<String, ApiError> {
    let v = v.trim();
    if v.is_empty() || v.chars().count() > max || v.chars().any(|c| c.is_control() && c != '\n') {
        return Err(ApiError::bad_request(format!(
            "{what} must be 1 to {max} characters"
        )));
    }
    Ok(v.into())
}

fn email(v: &str) -> Result<String, ApiError> {
    let v = text("email", v, 254)?.to_lowercase();
    let ok = v.split_once('@').is_some_and(|(a, d)| {
        !a.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.')
    }) && v.matches('@').count() == 1
        && !v.contains(char::is_whitespace);
    if ok {
        Ok(v)
    } else {
        Err(ApiError::bad_request("enter a valid email address"))
    }
}

/// Anyone may call this. The answer is the same for a new and a repeated request.
/// shortcut: the limits count all visitors together, because callers arrive through the web proxy
/// without a trusted address; limit by address once the hosting sets one.
pub async fn ask(
    pool: &PgPool,
    cfg: &Config,
    limiter: &RateLimiter,
    r: Ask,
) -> Result<(), ApiError> {
    let (name, mail) = (text("name", &r.name, 80)?, email(&r.email)?);
    let (company, goal) = (
        text("company", &r.company, 120)?,
        text("goal", &r.goal.replace("\r\n", "\n"), 1000)?,
    );
    if !INDUSTRIES.contains(&r.industry.as_str()) {
        return Err(ApiError::bad_request("choose an industry from the list"));
    }
    if !r.consent {
        return Err(ApiError::bad_request(
            "agree to be contacted, or we cannot answer",
        ));
    }
    let busy = |wait| {
        ApiError::new(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "too many requests right now; please try again later",
        )
        .retry_after(wait)
    };
    // Workspace ids are random, so the nil id is free for the public form.
    limiter.check(Uuid::nil(), PER_MINUTE).map_err(busy)?;
    let ws = cfg.home_workspace();
    let (exists, today): (bool, i64) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM workspaces WHERE id=$1),
                (SELECT count(*) FROM demo_requests
                  WHERE workspace_id=$1 AND created_at > now() - interval '1 day')",
    )
    .bind(ws)
    .fetch_one(pool)
    .await?;
    if !exists {
        return Err(ApiError::new(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "not_available",
            "demo requests are not set up on this server",
        ));
    }
    if today >= PER_DAY {
        return Err(busy(3600));
    }
    sqlx::query(
        "INSERT INTO demo_requests (id, workspace_id, name, email, company, industry, goal, consent_at)
         VALUES ($1,$2,$3,$4,$5,$7,$6,now())
         ON CONFLICT (workspace_id, email) WHERE status = 'new'
         DO UPDATE SET name=$3, company=$5, industry=$7, goal=$6, consent_at=now(), updated_at=now()",
    )
    .bind(Uuid::new_v4())
    .bind(ws)
    .bind(name)
    .bind(mail)
    .bind(company)
    .bind(goal)
    .bind(&r.industry)
    .execute(pool)
    .await?;
    Ok(())
}

pub fn can_read(cfg: &Config, ctx: &AuthCtx) -> bool {
    ctx.role == Role::Owner && ctx.workspace_id == cfg.home_workspace()
}

fn require(cfg: &Config, ctx: &AuthCtx) -> Result<(), ApiError> {
    if can_read(cfg, ctx) {
        Ok(())
    } else {
        Err(ApiError::not_found())
    }
}

pub async fn list(pool: &PgPool, cfg: &Config, ctx: &AuthCtx) -> Result<Value, ApiError> {
    require(cfg, ctx)?;
    let items: Vec<Request> = sqlx::query_as(
        "SELECT id, name, email, company, industry, goal, status, consent_at, created_at FROM demo_requests
          WHERE workspace_id=$1 ORDER BY (status='new') DESC, created_at DESC LIMIT 200",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    Ok(json!({ "items": items }))
}

pub async fn set_status(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
    m: Move,
) -> Result<(), ApiError> {
    require(cfg, ctx)?;
    if !["new", "contacted", "closed"].contains(&m.status.as_str()) {
        return Err(ApiError::bad_request(
            "status must be new, contacted or closed",
        ));
    }
    let done = sqlx::query(
        "UPDATE demo_requests SET status=$3, updated_at=now() WHERE id=$1 AND workspace_id=$2",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(&m.status)
    .execute(pool)
    .await;
    let n = match done {
        Ok(r) => r.rows_affected(),
        // The same person asked again meanwhile, so an open request already exists.
        Err(e)
            if e.as_database_error()
                .is_some_and(|d| d.is_unique_violation()) =>
        {
            return Err(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "already_open",
                "this person has a newer open request",
            ))
        }
        Err(e) => return Err(e.into()),
    };
    changed(pool, ctx, id, n, &m.status).await
}

pub async fn remove(pool: &PgPool, cfg: &Config, ctx: &AuthCtx, id: Uuid) -> Result<(), ApiError> {
    require(cfg, ctx)?;
    let n = sqlx::query("DELETE FROM demo_requests WHERE id=$1 AND workspace_id=$2")
        .bind(id)
        .bind(ctx.workspace_id)
        .execute(pool)
        .await?
        .rows_affected();
    changed(pool, ctx, id, n, "deleted").await
}

async fn changed(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    rows: u64,
    to: &str,
) -> Result<(), ApiError> {
    if rows == 0 {
        return Err(ApiError::not_found());
    }
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,'demo_request.changed','demo_request',$4,$5)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(format!("user:{}", ctx.user_id))
    .bind(id)
    .bind(json!({ "to": to }))
    .execute(pool)
    .await?;
    Ok(())
}
