//! V1-a (plan §3.3): watchlists and in-app alerts. Rules fire when an
//! opportunity crosses a score with enough confidence; tracked external
//! creators alert on a new outlier; failing or drifting sources alert once a
//! day. Evaluation is idempotent (`alerts.dedup_key`). n8n delivery stays optional
//! and is not wired.

// SQLx row tuples read clearer inline than as one-off type aliases.
#![allow(clippy::type_complexity)]

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;

const CONFIDENCE: [&str; 3] = ["low", "medium", "high"];

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Rule {
    pub id: Uuid,
    pub brand_id: Option<Uuid>,
    pub name: String,
    pub min_score: f64,
    pub min_confidence: String,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleIn {
    #[serde(default)]
    pub brand_id: Option<Uuid>,
    pub name: String,
    pub min_score: f64,
    #[serde(default)]
    pub min_confidence: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Alert {
    pub id: Uuid,
    pub kind: String,
    pub rule_id: Option<Uuid>,
    pub subject_id: Uuid,
    pub title: String,
    pub body: String,
    pub link: String,
    pub synthetic: bool,
    pub created_at: DateTime<Utc>,
    pub read_at: Option<DateTime<Utc>>,
}

fn bad(m: impl Into<String>) -> ApiError {
    ApiError::bad_request(m)
}

fn check_rule(r: &RuleIn) -> Result<(), ApiError> {
    if !(1..=120).contains(&r.name.trim().chars().count()) {
        return Err(bad("name must be 1–120 characters"));
    }
    if !(0.0..=100.0).contains(&r.min_score) {
        return Err(bad("min_score must be 0–100"));
    }
    if r.min_confidence
        .as_deref()
        .is_some_and(|c| !CONFIDENCE.contains(&c))
    {
        return Err(bad("min_confidence must be low, medium or high"));
    }
    Ok(())
}

async fn check_brand(pool: &PgPool, ctx: &AuthCtx, b: Option<Uuid>) -> Result<(), ApiError> {
    if let Some(b) = b {
        let ok: Option<(Uuid,)> =
            sqlx::query_as("SELECT id FROM brands WHERE id=$1 AND workspace_id=$2")
                .bind(b)
                .bind(ctx.workspace_id)
                .fetch_optional(pool)
                .await?;
        ok.ok_or_else(|| bad("brand_id not found in this workspace"))?;
    }
    Ok(())
}

const RULE_COLS: &str = "id, brand_id, name, min_score, min_confidence, enabled, created_at";

pub async fn rules(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<Rule>, ApiError> {
    Ok(sqlx::query_as(&format!(
        "SELECT {RULE_COLS} FROM alert_rules WHERE workspace_id=$1 ORDER BY created_at"
    ))
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

pub async fn create_rule(pool: &PgPool, ctx: &AuthCtx, r: RuleIn) -> Result<Rule, ApiError> {
    ctx.require_write()?;
    check_rule(&r)?;
    check_brand(pool, ctx, r.brand_id).await?;
    Ok(sqlx::query_as(&format!(
        "INSERT INTO alert_rules (id, workspace_id, brand_id, name, min_score, min_confidence, enabled, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING {RULE_COLS}"
    ))
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(r.brand_id)
    .bind(r.name.trim())
    .bind(r.min_score)
    .bind(r.min_confidence.as_deref().unwrap_or("medium"))
    .bind(r.enabled.unwrap_or(true))
    .bind(ctx.user_id)
    .fetch_one(pool)
    .await?)
}

pub async fn update_rule(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    r: RuleIn,
) -> Result<Rule, ApiError> {
    ctx.require_write()?;
    check_rule(&r)?;
    check_brand(pool, ctx, r.brand_id).await?;
    sqlx::query_as(&format!(
        "UPDATE alert_rules SET brand_id=$3, name=$4, min_score=$5, min_confidence=$6, enabled=$7
          WHERE id=$1 AND workspace_id=$2 RETURNING {RULE_COLS}"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(r.brand_id)
    .bind(r.name.trim())
    .bind(r.min_score)
    .bind(r.min_confidence.as_deref().unwrap_or("medium"))
    .bind(r.enabled.unwrap_or(true))
    .fetch_optional(pool)
    .await?
    .ok_or_else(ApiError::not_found)
}

pub async fn delete_rule(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<(), ApiError> {
    ctx.require_write()?;
    let n = sqlx::query("DELETE FROM alert_rules WHERE id=$1 AND workspace_id=$2")
        .bind(id)
        .bind(ctx.workspace_id)
        .execute(pool)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError::not_found());
    }
    Ok(())
}

pub async fn list(pool: &PgPool, ctx: &AuthCtx, unread_only: bool) -> Result<Vec<Alert>, ApiError> {
    Ok(sqlx::query_as(
        "SELECT id, kind, rule_id, subject_id, title, body, link, synthetic, created_at, read_at FROM alerts
          WHERE workspace_id=$1 AND (NOT $2 OR read_at IS NULL) ORDER BY created_at DESC LIMIT 200",
    )
    .bind(ctx.workspace_id)
    .bind(unread_only)
    .fetch_all(pool)
    .await?)
}

/// Mark one alert (or all, with `id = None`) read for the whole workspace. Returns how many changed.
pub async fn mark_read(pool: &PgPool, ctx: &AuthCtx, id: Option<Uuid>) -> Result<u64, ApiError> {
    ctx.require_write()?;
    Ok(sqlx::query(
        "UPDATE alerts SET read_at=now() WHERE workspace_id=$1 AND read_at IS NULL AND ($2::uuid IS NULL OR id=$2)",
    )
    .bind(ctx.workspace_id)
    .bind(id)
    .execute(pool)
    .await?
    .rows_affected())
}

// ---------- watchlist ----------

pub async fn external_creators(
    pool: &PgPool,
    ctx: &AuthCtx,
    tracked: Option<bool>,
) -> Result<Vec<Value>, ApiError> {
    let rows: Vec<(Uuid, String, String, Option<String>, Option<String>, Option<String>, Option<i64>, bool, Vec<String>, bool, i64)> =
        sqlx::query_as(
            "SELECT e.id, e.platform, e.external_id, e.handle, e.display_name, e.profile_url, e.followers, e.tracked,
                    e.lists, e.synthetic, (SELECT count(*) FROM content_items c WHERE c.creator_id = e.id)
               FROM external_creators e WHERE e.workspace_id=$1 AND ($2::bool IS NULL OR (e.tracked OR cardinality(e.lists) > 0)=$2)
              ORDER BY e.tracked DESC, e.display_name NULLS LAST LIMIT 500",
        )
        .bind(ctx.workspace_id)
        .bind(tracked)
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, p, x, h, n, u, f, t, l, s, items)| {
            json!({"id": id, "platform": p, "external_id": x, "handle": h, "display_name": n, "profile_url": u,
                   "followers": f, "tracked": t, "lists": l, "synthetic": s, "items": items})
        })
        .collect())
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WatchIn {
    #[serde(default)]
    pub tracked: Option<bool>,
    /// Every watchlist the creator is on; the named lists exist only here.
    #[serde(default)]
    pub lists: Option<Vec<String>>,
}

pub async fn watch(pool: &PgPool, ctx: &AuthCtx, id: Uuid, w: WatchIn) -> Result<Value, ApiError> {
    ctx.require_write()?;
    let lists = w.lists.map(crate::references::clean_tags).transpose()?;
    let row: Option<(bool, Vec<String>)> = sqlx::query_as(
        "UPDATE external_creators SET tracked=COALESCE($3,tracked), lists=COALESCE($4,lists)
          WHERE id=$1 AND workspace_id=$2 RETURNING tracked, lists",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(w.tracked)
    .bind(lists)
    .fetch_optional(pool)
    .await?;
    let (tracked, lists) = row.ok_or_else(ApiError::not_found)?;
    Ok(json!({"id": id, "tracked": tracked, "lists": lists}))
}

// ---------- evaluation ----------

#[allow(clippy::too_many_arguments)]
pub(crate) async fn raise(
    pool: &PgPool,
    ws: Uuid,
    kind: &str,
    rule: Option<Uuid>,
    subject: Uuid,
    (title, body, link): (String, String, String),
    dedup: String,
    synthetic: bool,
) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query(
        "INSERT INTO alerts (id, workspace_id, kind, rule_id, subject_id, title, body, link, dedup_key, synthetic)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT (workspace_id, dedup_key) DO NOTHING",
    )
    .bind(Uuid::new_v4())
    .bind(ws)
    .bind(kind)
    .bind(rule)
    .bind(subject)
    .bind(title.chars().take(200).collect::<String>())
    .bind(body.chars().take(1000).collect::<String>())
    .bind(link)
    .bind(dedup)
    .bind(synthetic)
    .execute(pool)
    .await?
    .rows_affected()
        == 1)
}

/// Evaluate every rule, tracked creator and source. Returns alerts raised.
pub async fn evaluate(pool: &PgPool, now: DateTime<Utc>) -> Result<usize, ApiError> {
    let mut raised = 0;
    // Opportunity rules: measured in the last day, still new.
    let hits: Vec<(Uuid, Uuid, Uuid, String, f64, String, Option<String>, bool)> = sqlx::query_as(
        "SELECT r.workspace_id, r.id, t.id, t.title, t.opportunity_score, t.confidence_label, t.lifecycle, t.synthetic
           FROM alert_rules r JOIN topics t ON t.workspace_id = r.workspace_id
          WHERE r.enabled AND t.status = 'new' AND t.opportunity_score >= r.min_score AND t.measured_at > $1
            AND (r.brand_id IS NULL OR t.brand_id = r.brand_id)
            AND array_position(ARRAY['low','medium','high'], t.confidence_label)
                >= array_position(ARRAY['low','medium','high'], r.min_confidence)",
    )
    .bind(now - Duration::hours(24))
    .fetch_all(pool)
    .await?;
    for (ws, rule, topic, title, score, conf, lc, syn) in hits {
        let body = format!(
            "Scored {score:.0}/100 with {conf} confidence{}.",
            lc.map(|l| format!(", {l}")).unwrap_or_default()
        );
        raised += raise(
            pool,
            ws,
            "opportunity",
            Some(rule),
            topic,
            (
                format!("Opportunity: {title}"),
                body,
                format!("/radar/{topic}"),
            ),
            format!("opp:{rule}:{topic}"),
            syn,
        )
        .await? as usize;
    }
    // Tracked creators: a new outlier in the last 7 days.
    let tracked: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT c.workspace_id, c.id FROM content_items c JOIN external_creators e ON e.id = c.creator_id
          WHERE e.tracked AND c.published_at > $1",
    )
    .bind(now - Duration::days(7))
    .fetch_all(pool)
    .await?;
    let mut by_ws: std::collections::HashMap<Uuid, Vec<Uuid>> = std::collections::HashMap::new();
    for (w, id) in tracked {
        by_ws.entry(w).or_default().push(id);
    }
    for (ws, ids) in by_ws {
        for s in crate::radar::scored_items(pool, ws, &ids, now)
            .await?
            .values()
        {
            if !s.score.outlier {
                continue;
            }
            let ratio = s
                .score
                .ratio
                .map(|r| format!("{r:.1}× its creator's usual"))
                .unwrap_or_default();
            raised += raise(pool, ws, "tracked_outlier", None, s.id,
                (format!("Tracked creator outlier: {}", s.title.as_deref().unwrap_or(&s.url)),
                 format!("Performed {ratio}. Performed above baseline is an observation, not a cause."),
                 format!("/radar/content/{}", s.id)),
                format!("outlier:{}", s.id), s.synthetic)
                .await? as usize;
        }
    }
    // Sources: repeated failures, or two degraded runs in a row (selector drift).
    let sick: Vec<(Uuid, Uuid, String, i32, Vec<String>)> = sqlx::query_as(
        "SELECT s.workspace_id, s.id, s.display_name, s.consecutive_failures,
                ARRAY(SELECT r.status FROM ingestion_runs r WHERE r.source_id = s.id ORDER BY r.started_at DESC LIMIT 2)
           FROM sources s WHERE s.enabled",
    )
    .fetch_all(pool)
    .await?;
    let day = now.format("%Y-%m-%d");
    for (ws, id, name, fails, last) in sick {
        let drift = last.len() == 2 && last.iter().all(|x| x == "degraded");
        if fails < 2 && !drift {
            continue;
        }
        let body = if drift {
            "The last two runs returned partial data. The page template may have changed; check its selectors.".to_string()
        } else {
            format!("{fails} failed runs in a row. It backs off automatically and is turned off after repeated access denials.")
        };
        raised += raise(
            pool,
            ws,
            "source_health",
            None,
            id,
            (
                format!("Source needs attention: {name}"),
                body,
                "/sources".into(),
            ),
            format!("source:{id}:{day}"),
            false,
        )
        .await? as usize;
    }
    Ok(raised)
}
