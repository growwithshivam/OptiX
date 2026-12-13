//! Slice VI1 (ADR 0014): the source registry. A source is something the
//! ingest-worker may collect from. Sources start disabled; enabling one is an
//! owner action that must point at a recorded terms review (`permitted_use`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;

pub const CONNECTORS: [&str; 4] = ["mock", "youtube_data", "vidiq", "web"];
pub const SOURCE_TYPES: [&str; 5] = ["search", "channel", "playlist", "page", "feed"];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateSource {
    #[serde(default)]
    pub brand_id: Option<Uuid>,
    pub connector: String,
    pub source_type: String,
    pub source_key: String,
    pub display_name: String,
    #[serde(default)]
    pub canonical_url: Option<String>,
    #[serde(default)]
    pub configuration: Option<Value>,
    #[serde(default)]
    pub permitted_use: Option<String>,
    #[serde(default)]
    pub reliability: Option<f64>,
    #[serde(default)]
    pub interval_minutes: Option<i32>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct PatchSource {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub permitted_use: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub configuration: Option<Value>,
    #[serde(default)]
    pub reliability: Option<f64>,
    #[serde(default)]
    pub interval_minutes: Option<i32>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct SourceView {
    pub id: Uuid,
    pub brand_id: Option<Uuid>,
    pub connector: String,
    pub source_type: String,
    pub source_key: String,
    pub display_name: String,
    pub canonical_url: Option<String>,
    pub configuration: Value,
    pub permitted_use: String,
    pub reliability: f64,
    pub enabled: bool,
    pub interval_minutes: i32,
    pub next_run_at: DateTime<Utc>,
    pub backoff_until: Option<DateTime<Utc>>,
    pub consecutive_failures: i32,
    pub last_run_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    /// Health, computed on read.
    pub last_status: Option<String>,
    pub last_success_at: Option<DateTime<Utc>>,
    pub items: i64,
}

const SELECT: &str = "SELECT s.id, s.brand_id, s.connector, s.source_type, s.source_key, s.display_name,
       s.canonical_url, s.configuration, s.permitted_use, s.reliability, s.enabled, s.interval_minutes,
       s.next_run_at, s.backoff_until, s.consecutive_failures, s.last_run_at, s.created_at,
       (SELECT r.status FROM ingestion_runs r WHERE r.source_id = s.id ORDER BY r.started_at DESC LIMIT 1) AS last_status,
       (SELECT max(r.finished_at) FROM ingestion_runs r WHERE r.source_id = s.id
           AND r.status IN ('succeeded','degraded')) AS last_success_at,
       (SELECT count(*) FROM content_items c WHERE c.source_id = s.id) AS items
  FROM sources s";

fn bad(m: impl Into<String>) -> ApiError {
    ApiError::bad_request(m)
}

fn check_text(name: &str, v: &str, max: usize) -> Result<(), ApiError> {
    let n = v.trim().chars().count();
    if n == 0 || n > max || v.chars().any(|c| c.is_control()) {
        return Err(bad(format!("{name} must be 1–{max} characters")));
    }
    Ok(())
}

fn check_reliability(r: Option<f64>) -> Result<(), ApiError> {
    match r {
        Some(x) if !(0.0..=1.0).contains(&x) || !x.is_finite() => {
            Err(bad("reliability must be between 0 and 1"))
        }
        _ => Ok(()),
    }
}

fn check_interval(i: Option<i32>) -> Result<(), ApiError> {
    match i {
        Some(x) if !(15..=10080).contains(&x) => {
            Err(bad("interval_minutes must be between 15 and 10080"))
        }
        _ => Ok(()),
    }
}

fn check_config(c: &Option<Value>) -> Result<(), ApiError> {
    match c {
        Some(v) if !v.is_object() => Err(bad("configuration must be a JSON object")),
        Some(v) if v.to_string().len() > 20_000 => Err(bad("configuration is too large")),
        _ => Ok(()),
    }
}

async fn audit(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ctx: &AuthCtx,
    action: &str,
    id: Uuid,
    meta: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,'source',$5,$6)",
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

pub async fn get(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<SourceView, ApiError> {
    sqlx::query_as(&format!("{SELECT} WHERE s.id=$1 AND s.workspace_id=$2"))
        .bind(id)
        .bind(ctx.workspace_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(ApiError::not_found)
}

pub async fn list(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<SourceView>, ApiError> {
    Ok(sqlx::query_as(&format!(
        "{SELECT} WHERE s.workspace_id=$1 ORDER BY s.enabled DESC, s.created_at DESC LIMIT 500"
    ))
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

pub async fn create(
    pool: &PgPool,
    ctx: &AuthCtx,
    req: CreateSource,
) -> Result<SourceView, ApiError> {
    ctx.require_write()?;
    if !CONNECTORS.contains(&req.connector.as_str()) {
        return Err(bad(format!("connector must be one of {CONNECTORS:?}")));
    }
    if !SOURCE_TYPES.contains(&req.source_type.as_str()) {
        return Err(bad(format!("source_type must be one of {SOURCE_TYPES:?}")));
    }
    check_text("source_key", &req.source_key, 500)?;
    check_text("display_name", &req.display_name, 200)?;
    if let Some(p) = &req.permitted_use {
        if p.chars().count() > 500 {
            return Err(bad("permitted_use must be at most 500 characters"));
        }
    }
    check_reliability(req.reliability)?;
    check_interval(req.interval_minutes)?;
    check_config(&req.configuration)?;
    if req.connector == "web" {
        crate::ingestion::canonical_url(req.source_key.trim())
            .map_err(|_| bad("a web source_key must be an http(s) URL"))?;
    }
    let canonical = match &req.canonical_url {
        Some(u) => Some(
            crate::ingestion::canonical_url(u)
                .map_err(|_| bad("canonical_url is not a valid http(s) URL"))?,
        ),
        None => None,
    };
    let mut tx = pool.begin().await?;
    if let Some(b) = req.brand_id {
        let ok: Option<(Uuid,)> =
            sqlx::query_as("SELECT id FROM brands WHERE id=$1 AND workspace_id=$2")
                .bind(b)
                .bind(ctx.workspace_id)
                .fetch_optional(&mut *tx)
                .await?;
        ok.ok_or_else(|| bad("brand_id not found in this workspace"))?;
    }
    let id = Uuid::new_v4();
    let inserted = sqlx::query(
        "INSERT INTO sources (id, workspace_id, brand_id, connector, source_type, source_key, display_name,
                              canonical_url, configuration, permitted_use, reliability, interval_minutes, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)
         ON CONFLICT (workspace_id, connector, source_type, source_key) DO NOTHING",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(req.brand_id)
    .bind(&req.connector)
    .bind(&req.source_type)
    .bind(req.source_key.trim())
    .bind(req.display_name.trim())
    .bind(canonical)
    .bind(req.configuration.unwrap_or_else(|| json!({})))
    .bind(req.permitted_use.as_deref().unwrap_or("").trim())
    .bind(req.reliability.unwrap_or(if req.connector == "mock" { 1.0 } else { 0.7 }))
    .bind(req.interval_minutes.unwrap_or(1440))
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(ApiError::conflict(
            "duplicate_source",
            "this source already exists",
        ));
    }
    audit(
        &mut tx,
        ctx,
        "source.created",
        id,
        json!({"connector": req.connector}),
    )
    .await?;
    tx.commit().await?;
    get(pool, ctx, id).await
}

pub async fn patch(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    req: PatchSource,
) -> Result<SourceView, ApiError> {
    ctx.require_write()?;
    // Turning collection on or off, or changing the terms reference, is an owner decision.
    if req.enabled.is_some() || req.permitted_use.is_some() {
        ctx.require_owner()?;
    }
    if let Some(n) = &req.display_name {
        check_text("display_name", n, 200)?;
    }
    if let Some(p) = &req.permitted_use {
        if p.chars().count() > 500 {
            return Err(bad("permitted_use must be at most 500 characters"));
        }
    }
    check_reliability(req.reliability)?;
    check_interval(req.interval_minutes)?;
    check_config(&req.configuration)?;
    let mut tx = pool.begin().await?;
    let cur: Option<(String, bool)> = sqlx::query_as(
        "SELECT permitted_use, enabled FROM sources WHERE id=$1 AND workspace_id=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (cur_use, cur_enabled) = cur.ok_or_else(ApiError::not_found)?;
    let permitted = req
        .permitted_use
        .as_deref()
        .map(str::trim)
        .unwrap_or(&cur_use)
        .to_string();
    let enabled = req.enabled.unwrap_or(cur_enabled);
    if enabled && permitted.is_empty() {
        return Err(ApiError::conflict(
            "terms_review_required",
            "record the terms review in permitted_use before enabling this source",
        ));
    }
    sqlx::query(
        "UPDATE sources SET enabled=$3, permitted_use=$4,
                display_name=COALESCE($5, display_name), configuration=COALESCE($6, configuration),
                reliability=COALESCE($7, reliability), interval_minutes=COALESCE($8, interval_minutes),
                consecutive_failures = CASE WHEN $3 AND NOT enabled THEN 0 ELSE consecutive_failures END,
                backoff_until = CASE WHEN $3 AND NOT enabled THEN NULL ELSE backoff_until END
          WHERE id=$1 AND workspace_id=$2",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(enabled)
    .bind(&permitted)
    .bind(req.display_name.as_deref().map(str::trim))
    .bind(req.configuration)
    .bind(req.reliability)
    .bind(req.interval_minutes)
    .execute(&mut *tx)
    .await?;
    if enabled != cur_enabled {
        let action = if enabled {
            "source.enabled"
        } else {
            "source.disabled"
        };
        audit(
            &mut tx,
            ctx,
            action,
            id,
            json!({"permitted_use": permitted}),
        )
        .await?;
    } else if permitted != cur_use {
        audit(
            &mut tx,
            ctx,
            "source.terms_updated",
            id,
            json!({"permitted_use": permitted}),
        )
        .await?;
    }
    tx.commit().await?;
    get(pool, ctx, id).await
}

/// Make a source due now (clears any backoff). It still has to be enabled to run.
pub async fn run_now(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<SourceView, ApiError> {
    ctx.require_write()?;
    let n = sqlx::query(
        "UPDATE sources SET next_run_at=now(), backoff_until=NULL WHERE id=$1 AND workspace_id=$2",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .execute(pool)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ApiError::not_found());
    }
    get(pool, ctx, id).await
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct RunView {
    pub id: Uuid,
    pub source_id: Uuid,
    pub kind: String,
    pub status: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub seen: i32,
    pub saved: i32,
    pub deduplicated: i32,
    pub rejected: i32,
    pub snapshots: i32,
    pub quota_units: i32,
    pub error: Option<Value>,
    pub synthetic: bool,
}

pub async fn runs(
    pool: &PgPool,
    ctx: &AuthCtx,
    source_id: Option<Uuid>,
) -> Result<Vec<RunView>, ApiError> {
    Ok(sqlx::query_as(
        "SELECT id, source_id, kind, status, started_at, finished_at, seen, saved, deduplicated, rejected,
                snapshots, quota_units, error, synthetic
           FROM ingestion_runs WHERE workspace_id=$1 AND ($2::uuid IS NULL OR source_id=$2)
          ORDER BY started_at DESC LIMIT 100",
    )
    .bind(ctx.workspace_id)
    .bind(source_id)
    .fetch_all(pool)
    .await?)
}

/// Ingestion health (plan §12): per connector, sources on, runs in the last
/// 24 h, success rate, freshness and today's metered quota.
#[allow(clippy::type_complexity)]
pub async fn health(pool: &PgPool, ctx: &AuthCtx) -> Result<Value, ApiError> {
    let rows: Vec<(String, i64, i64, i64, i64, Option<DateTime<Utc>>, i64)> = sqlx::query_as(
        "SELECT s.connector,
                count(*) FILTER (WHERE s.enabled),
                (SELECT count(*) FROM ingestion_runs r JOIN sources x ON x.id = r.source_id
                  WHERE x.workspace_id = $1 AND x.connector = s.connector AND r.started_at > now() - interval '24 hours'),
                (SELECT count(*) FROM ingestion_runs r JOIN sources x ON x.id = r.source_id
                  WHERE x.workspace_id = $1 AND x.connector = s.connector AND r.started_at > now() - interval '24 hours'
                    AND r.status = 'succeeded'),
                (SELECT count(*) FROM ingestion_runs r JOIN sources x ON x.id = r.source_id
                  WHERE x.workspace_id = $1 AND x.connector = s.connector AND r.started_at > now() - interval '24 hours'
                    AND r.status = 'degraded'),
                (SELECT max(r.finished_at) FROM ingestion_runs r JOIN sources x ON x.id = r.source_id
                  WHERE x.workspace_id = $1 AND x.connector = s.connector AND r.status IN ('succeeded', 'degraded')),
                count(*) FILTER (WHERE s.enabled AND NOT EXISTS (
                    SELECT 1 FROM ingestion_runs r WHERE r.source_id = s.id AND r.status IN ('succeeded', 'degraded')
                       AND r.finished_at > now() - interval '48 hours'))
           FROM sources s WHERE s.workspace_id = $1 GROUP BY s.connector ORDER BY s.connector",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::new();
    for (connector, enabled, runs, ok, degraded, last, stale) in rows {
        let cap = crate::ingestion::daily_cap(&connector);
        let used = match cap {
            Some(_) => Some(crate::ingestion::quota_used(pool, &connector).await?),
            None => None,
        };
        out.push(json!({
            "connector": connector, "sources_enabled": enabled, "runs_24h": runs, "succeeded_24h": ok,
            "degraded_24h": degraded, "success_rate_24h": (runs > 0).then(|| (ok + degraded) as f64 / runs as f64),
            "last_success_at": last, "stale_sources": stale, "quota_used_today": used, "quota_cap": cap,
        }));
    }
    Ok(json!({"connectors": out}))
}
