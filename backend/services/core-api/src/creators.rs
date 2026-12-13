//! Slice U1 (ADR 0013): multi-creator foundation. A creator is a `brands` row
//! with a profile and a status, so every job is already owned by one. Reading
//! is open to the workspace; adding and changing creators is owner-only.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;

pub const TYPES: [&str; 7] = [
    "individual",
    "brand",
    "company",
    "show",
    "podcast",
    "channel",
    "client",
];
pub const STATUSES: [&str; 3] = ["active", "paused", "archived"];

fn default_type() -> String {
    "individual".into()
}
fn default_lang() -> String {
    "en".into()
}
fn default_tz() -> String {
    "Asia/Kolkata".into()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatorIn {
    pub name: String,
    #[serde(default)]
    pub handle: Option<String>,
    #[serde(default = "default_type")]
    pub creator_type: String,
    #[serde(default)]
    pub niche: String,
    #[serde(default)]
    pub bio: String,
    #[serde(default = "default_lang")]
    pub language: String,
    #[serde(default = "default_tz")]
    pub timezone: String,
    #[serde(default)]
    pub audience: String,
    #[serde(default)]
    pub voice: String,
    #[serde(default)]
    pub style: String,
}

/// Any field left out stays as it is.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatorPatch {
    pub name: Option<String>,
    pub handle: Option<String>,
    pub creator_type: Option<String>,
    pub status: Option<String>,
    pub niche: Option<String>,
    pub bio: Option<String>,
    pub language: Option<String>,
    pub timezone: Option<String>,
    pub audience: Option<String>,
    pub voice: Option<String>,
    pub style: Option<String>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Creator {
    pub id: Uuid,
    pub name: String,
    pub handle: Option<String>,
    pub creator_type: String,
    pub status: String,
    pub niche: String,
    pub bio: String,
    pub language: String,
    pub timezone: String,
    pub audience: String,
    pub voice: String,
    pub style: String,
    /// Videos somewhere between draft and quality check.
    pub in_production: i64,
    pub awaiting_approval: i64,
    pub published: i64,
    /// This creator's own monthly cap, if it has one (plan step B4).
    pub monthly_budget_minor: Option<i64>,
    /// Committed this UTC month by this creator's videos.
    pub committed_minor: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The month's committed spend of creator `b`: the per-job formula the workspace cap uses.
pub(crate) const COMMITTED: &str =
    "(SELECT COALESCE(sum(s.committed_minor), 0)::bigint FROM month_spend s JOIN content_jobs cj ON cj.id = s.job_id
          WHERE cj.brand_id = b.id AND s.workspace_id = b.workspace_id)";

const SELECT: &str = "SELECT b.id, b.name, b.handle, b.creator_type, b.status, b.niche, b.bio, b.language,
        b.timezone, b.audience, b.voice, b.style, b.created_at, b.updated_at, b.monthly_budget_minor,
        (SELECT COALESCE(sum(s.committed_minor), 0)::bigint FROM month_spend s JOIN content_jobs cj ON cj.id = s.job_id
          WHERE cj.brand_id = b.id AND s.workspace_id = b.workspace_id) AS committed_minor,
        count(j.id) FILTER (WHERE j.status IN ('DRAFT','RESEARCH','SCRIPT','STORYBOARD','ASSETS','RENDER','QC')) AS in_production,
        count(j.id) FILTER (WHERE j.status = 'AWAITING_APPROVAL') AS awaiting_approval,
        count(j.id) FILTER (WHERE j.status = 'PUBLISHED') AS published
   FROM brands b LEFT JOIN content_jobs j ON j.brand_id = b.id";

fn text(what: &str, v: &str, max: usize) -> Result<(), ApiError> {
    if v.chars().count() > max || v.chars().any(|c| c.is_control() && c != '\n') {
        return Err(ApiError::bad_request(format!(
            "{what} must be at most {max} characters"
        )));
    }
    Ok(())
}

async fn validate(pool: &PgPool, c: &CreatorIn, status: &str) -> Result<(), ApiError> {
    if !(1..=80).contains(&c.name.chars().count()) || c.name.chars().any(char::is_control) {
        return Err(ApiError::bad_request("name must be 1–80 characters"));
    }
    if let Some(h) = &c.handle {
        let ok = (1..=30).contains(&h.len())
            && h.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_');
        if !ok {
            return Err(ApiError::bad_request(
                "handle must be 1–30 letters, digits, dots or underscores, without the @",
            ));
        }
    }
    if !TYPES.contains(&c.creator_type.as_str()) {
        return Err(ApiError::bad_request(format!(
            "creator_type must be one of {}",
            TYPES.join(", ")
        )));
    }
    if !STATUSES.contains(&status) {
        return Err(ApiError::bad_request(format!(
            "status must be one of {}",
            STATUSES.join(", ")
        )));
    }
    if !(2..=8).contains(&c.language.len()) || !c.language.is_ascii() {
        return Err(ApiError::bad_request(
            "language must be a language code such as en or hi",
        ));
    }
    text("niche", &c.niche, 120)?;
    text("bio", &c.bio, 1000)?;
    text("audience", &c.audience, 500)?;
    text("voice", &c.voice, 500)?;
    text("style", &c.style, 500)?;
    // Postgres holds the timezone list the scheduler will use, so it decides what is valid.
    let (known,): (bool,) =
        sqlx::query_as("SELECT EXISTS (SELECT 1 FROM pg_timezone_names WHERE name = $1)")
            .bind(&c.timezone)
            .fetch_one(pool)
            .await?;
    if !known {
        return Err(ApiError::bad_request(
            "timezone must be an IANA name such as Asia/Kolkata",
        ));
    }
    Ok(())
}

fn conflict(e: sqlx::Error) -> ApiError {
    match &e {
        sqlx::Error::Database(d) if d.constraint() == Some("brands_ws_name") => ApiError::conflict(
            "creator_exists",
            "this workspace already has a creator with that name",
        ),
        _ => e.into(),
    }
}

async fn audit(
    db: impl sqlx::PgExecutor<'_>,
    ctx: &AuthCtx,
    action: &str,
    id: Uuid,
    metadata: serde_json::Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,'creator',$5,$6)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(format!("user:{}", ctx.user_id))
    .bind(action)
    .bind(id)
    .bind(metadata)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn list(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<Creator>, ApiError> {
    Ok(sqlx::query_as(&format!(
        "{SELECT} WHERE b.workspace_id = $1 GROUP BY b.id ORDER BY b.created_at, b.name"
    ))
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

pub async fn get(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Creator, ApiError> {
    sqlx::query_as(&format!(
        "{SELECT} WHERE b.workspace_id = $1 AND b.id = $2 GROUP BY b.id"
    ))
    .bind(ctx.workspace_id)
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(ApiError::not_found)
}

pub async fn create(pool: &PgPool, ctx: &AuthCtx, mut c: CreatorIn) -> Result<Creator, ApiError> {
    ctx.require_owner()?;
    c.name = c.name.trim().to_string();
    validate(pool, &c, "active").await?;
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO brands (id, workspace_id, name, handle, creator_type, niche, bio, language, timezone,
                             audience, voice, style)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(&c.name)
    .bind(&c.handle)
    .bind(&c.creator_type)
    .bind(&c.niche)
    .bind(&c.bio)
    .bind(&c.language)
    .bind(&c.timezone)
    .bind(&c.audience)
    .bind(&c.voice)
    .bind(&c.style)
    .execute(&mut *tx)
    .await
    .map_err(conflict)?;
    audit(
        &mut *tx,
        ctx,
        "creator.created",
        id,
        json!({"name": c.name}),
    )
    .await?;
    tx.commit().await?;
    get(pool, ctx, id).await
}

/// Change a profile, or pause, archive and restore a creator.
/// Set or clear (None) a creator's monthly cap. Owner only.
pub async fn set_budget(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    monthly_budget_minor: Option<i64>,
) -> Result<Creator, ApiError> {
    ctx.require_owner()?;
    if monthly_budget_minor.is_some_and(|v| v < 0) {
        return Err(ApiError::bad_request("the budget cannot be negative"));
    }
    let mut tx = pool.begin().await?;
    let done = sqlx::query(
        "UPDATE brands SET monthly_budget_minor=$3, updated_at=now() WHERE id=$1 AND workspace_id=$2",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(monthly_budget_minor)
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    audit(
        &mut *tx,
        ctx,
        "creator.budget",
        id,
        json!({"monthly_budget_minor": monthly_budget_minor}),
    )
    .await?;
    tx.commit().await?;
    get(pool, ctx, id).await
}

pub async fn update(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    p: CreatorPatch,
) -> Result<Creator, ApiError> {
    ctx.require_owner()?;
    let cur = get(pool, ctx, id).await?;
    let status = p.status.unwrap_or(cur.status.clone());
    let c = CreatorIn {
        name: p.name.map(|n| n.trim().to_string()).unwrap_or(cur.name),
        handle: p.handle.filter(|h| !h.is_empty()).or(cur.handle),
        creator_type: p.creator_type.unwrap_or(cur.creator_type),
        niche: p.niche.unwrap_or(cur.niche),
        bio: p.bio.unwrap_or(cur.bio),
        language: p.language.unwrap_or(cur.language),
        timezone: p.timezone.unwrap_or(cur.timezone),
        audience: p.audience.unwrap_or(cur.audience),
        voice: p.voice.unwrap_or(cur.voice),
        style: p.style.unwrap_or(cur.style),
    };
    validate(pool, &c, &status).await?;
    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE brands SET name=$3, handle=$4, creator_type=$5, status=$6, niche=$7, bio=$8, language=$9,
                           timezone=$10, audience=$11, voice=$12, style=$13, updated_at=now()
          WHERE id=$1 AND workspace_id=$2",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(&c.name)
    .bind(&c.handle)
    .bind(&c.creator_type)
    .bind(&status)
    .bind(&c.niche)
    .bind(&c.bio)
    .bind(&c.language)
    .bind(&c.timezone)
    .bind(&c.audience)
    .bind(&c.voice)
    .bind(&c.style)
    .execute(&mut *tx)
    .await
    .map_err(conflict)?;
    audit(
        &mut *tx,
        ctx,
        "creator.updated",
        id,
        json!({"status": status, "was": cur.status}),
    )
    .await?;
    tx.commit().await?;
    get(pool, ctx, id).await
}
