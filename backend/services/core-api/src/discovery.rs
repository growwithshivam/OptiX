//! Slice 13 (ADR 0006): topic discovery. Rust schedules and leases per-brand
//! discovery to a worker, then validates, scores (spec weights) and
//! de-duplicates what comes back.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;

/// Spec §7 scoring weights (sum to 1.0). Each dimension is scored 0–10.
pub const WEIGHTS: [(&str, f64); 6] = [
    ("relevance", 0.25),
    ("business", 0.20),
    ("momentum", 0.15),
    ("originality", 0.15),
    ("feasibility", 0.10),
    ("monetization", 0.15),
];
pub const INTERVAL_HOURS: i32 = 24;
pub const LEASE_SECONDS: i64 = 300;
pub const MAX_CANDIDATES: usize = 50;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct BrandBrief {
    pub name: String,
    pub language: String,
    pub audience: String,
    pub voice: String,
    pub style: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct DueBrand {
    pub brand_id: Uuid,
    pub workspace_id: Uuid,
    pub lease_token: Uuid,
    pub brand: BrandBrief,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SourceRef {
    pub url: String,
    pub title: String,
    pub source_name: String,
    #[serde(default)]
    pub published_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Scores {
    pub relevance: f64,
    pub business: f64,
    pub momentum: f64,
    pub originality: f64,
    pub feasibility: f64,
    pub monetization: f64,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub title: String,
    pub sources: Vec<SourceRef>,
    pub scores: Scores,
    #[serde(default)]
    pub rationale: String,
    pub synthetic: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submission {
    pub lease_token: Uuid,
    pub topics: Vec<Candidate>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct SubmitOutcome {
    pub inserted: usize,
    pub merged: usize,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct TopicView {
    pub id: Uuid,
    pub brand_id: Uuid,
    pub title: String,
    pub sources: Value,
    pub scores: Value,
    pub score: f64,
    pub rationale: String,
    pub synthetic: bool,
    pub status: String,
    pub discovered_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

/// The de-duplication key: case, punctuation and spacing don't make a new topic.
pub fn dedup_key(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Weighted 0–100 score from 0–10 dimension scores, rounded to one decimal.
pub fn weighted(s: &Scores) -> f64 {
    let v = [
        s.relevance,
        s.business,
        s.momentum,
        s.originality,
        s.feasibility,
        s.monetization,
    ];
    let total: f64 = WEIGHTS.iter().zip(v).map(|((_, w), x)| w * x).sum::<f64>() * 10.0;
    (total * 10.0).round() / 10.0
}

fn validate(c: &Candidate) -> Result<(), ApiError> {
    let t = c.title.trim().chars().count();
    if !(3..=200).contains(&t) || dedup_key(&c.title).is_empty() {
        return Err(ApiError::bad_request(
            "each topic title must be 3–200 characters",
        ));
    }
    let s = &c.scores;
    let all = [
        s.relevance,
        s.business,
        s.momentum,
        s.originality,
        s.feasibility,
        s.monetization,
    ];
    if all
        .iter()
        .any(|x| !x.is_finite() || !(0.0..=10.0).contains(x))
    {
        return Err(ApiError::bad_request(format!(
            "scores for '{}' must each be 0–10",
            c.title
        )));
    }
    if c.sources.is_empty() || c.sources.len() > 10 {
        return Err(ApiError::bad_request("each topic needs 1–10 sources"));
    }
    for src in &c.sources {
        let ok_url = (src.url.starts_with("https://") || src.url.starts_with("http://"))
            && src.url.len() <= 500;
        if !ok_url || src.title.chars().count() > 300 || src.source_name.chars().count() > 80 {
            return Err(ApiError::bad_request(format!(
                "source '{}' is not a valid http(s) reference",
                src.url
            )));
        }
    }
    if c.rationale.chars().count() > 1000 {
        return Err(ApiError::bad_request(
            "rationale must be at most 1000 characters",
        ));
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct DueRow {
    brand_id: Uuid,
    workspace_id: Uuid,
    lease_token: Uuid,
    name: String,
    language: String,
    audience: String,
    voice: String,
    style: String,
}

/// Lease up to `limit` brands whose discovery is due. Brands of stopped
/// workspaces (or during a global stop) are skipped.
pub async fn claim_due(pool: &PgPool, limit: i64) -> Result<Vec<DueBrand>, ApiError> {
    let mut tx = pool.begin().await?;
    // Every brand gets a schedule row on first sight (due immediately).
    sqlx::query(
        "INSERT INTO brand_discovery (brand_id, workspace_id) SELECT id, workspace_id FROM brands
         ON CONFLICT (brand_id) DO NOTHING",
    )
    .execute(&mut *tx)
    .await?;
    let rows: Vec<DueRow> = sqlx::query_as(
        "WITH due AS (
            SELECT d.brand_id FROM brand_discovery d
             WHERE d.enabled AND d.next_run_at <= now()
               AND (d.lease_until IS NULL OR d.lease_until < now())
               AND NOT (SELECT emergency_stop FROM system_controls WHERE id = 1)
               AND NOT EXISTS (SELECT 1 FROM workspace_controls wc
                                WHERE wc.workspace_id = d.workspace_id AND wc.emergency_stop)
               AND NOT module_is_off(d.workspace_id, 'research')
             ORDER BY d.next_run_at LIMIT $1
             FOR UPDATE OF d SKIP LOCKED)
         UPDATE brand_discovery d SET lease_token = gen_random_uuid(),
                lease_until = now() + make_interval(secs => $2::float8)
           FROM due, brands b
          WHERE d.brand_id = due.brand_id AND b.id = d.brand_id
         RETURNING d.brand_id, d.workspace_id, d.lease_token, b.name, b.language, b.audience, b.voice, b.style",
    )
    .bind(limit.clamp(1, 50))
    .bind(LEASE_SECONDS as f64)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows
        .into_iter()
        .map(|r| DueBrand {
            brand_id: r.brand_id,
            workspace_id: r.workspace_id,
            lease_token: r.lease_token,
            brand: BrandBrief {
                name: r.name,
                language: r.language,
                audience: r.audience,
                voice: r.voice,
                style: r.style,
            },
        })
        .collect())
}

/// Accept a worker's scored candidates for a leased brand: validate, compute
/// the weighted score and de-duplicate here, then schedule the next run.
pub async fn submit(
    pool: &PgPool,
    brand_id: Uuid,
    sub: Submission,
) -> Result<SubmitOutcome, ApiError> {
    if sub.topics.len() > MAX_CANDIDATES {
        return Err(ApiError::bad_request(format!(
            "at most {MAX_CANDIDATES} topics per run"
        )));
    }
    for c in &sub.topics {
        validate(c)?;
    }
    let mut tx = pool.begin().await?;
    let lease: Option<(Uuid,)> = sqlx::query_as(
        "SELECT workspace_id FROM brand_discovery
          WHERE brand_id=$1 AND lease_token=$2 AND lease_until > now() FOR UPDATE",
    )
    .bind(brand_id)
    .bind(sub.lease_token)
    .fetch_optional(&mut *tx)
    .await?;
    let (workspace_id,) = lease.ok_or_else(|| {
        ApiError::conflict("stale_lease", "this discovery lease is no longer held")
    })?;
    let mut out = SubmitOutcome {
        inserted: 0,
        merged: 0,
    };
    for c in &sub.topics {
        let (inserted,): (bool,) = sqlx::query_as(
            "INSERT INTO topics (id, workspace_id, brand_id, title, dedup_key, sources, scores, score, rationale, synthetic)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
             ON CONFLICT (workspace_id, brand_id, dedup_key) DO UPDATE SET
                sources = (SELECT jsonb_agg(DISTINCT s) FROM jsonb_array_elements(topics.sources || EXCLUDED.sources) s),
                last_seen_at = now()
             RETURNING (xmax = 0)",
        )
        .bind(Uuid::new_v4())
        .bind(workspace_id)
        .bind(brand_id)
        .bind(c.title.trim())
        .bind(dedup_key(&c.title))
        .bind(serde_json::to_value(&c.sources).unwrap_or(Value::Null))
        .bind(serde_json::to_value(&c.scores).unwrap_or(Value::Null))
        .bind(weighted(&c.scores))
        .bind(c.rationale.trim())
        .bind(c.synthetic)
        .fetch_one(&mut *tx)
        .await?;
        if inserted {
            out.inserted += 1;
        } else {
            out.merged += 1;
        }
    }
    sqlx::query(
        "UPDATE brand_discovery SET lease_token=NULL, lease_until=NULL, last_run_at=now(),
                next_run_at = now() + make_interval(hours => $2) WHERE brand_id=$1",
    )
    .bind(brand_id)
    .bind(INTERVAL_HOURS)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(out)
}

const TOPIC_COLS: &str =
    "id, brand_id, title, sources, scores, score, rationale, synthetic, status, discovered_at, last_seen_at";

/// Topics of this workspace, best first.
pub async fn list_topics(
    pool: &PgPool,
    ctx: &AuthCtx,
    status: Option<&str>,
) -> Result<Vec<TopicView>, ApiError> {
    Ok(sqlx::query_as(&format!(
        "SELECT {TOPIC_COLS} FROM topics WHERE workspace_id=$1 AND ($2::text IS NULL OR status=$2)
          ORDER BY score DESC, discovered_at DESC LIMIT 200"
    ))
    .bind(ctx.workspace_id)
    .bind(status)
    .fetch_all(pool)
    .await?)
}

/// Reject a new topic, or restore a rejected one.
pub async fn set_topic_status(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    status: &str,
) -> Result<TopicView, ApiError> {
    ctx.require_write()?;
    let from = match status {
        "rejected" => "new",
        "new" => "rejected",
        _ => return Err(ApiError::bad_request("status must be 'rejected' or 'new'")),
    };
    let row: Option<TopicView> = sqlx::query_as(&format!(
        "UPDATE topics SET status=$3 WHERE id=$1 AND workspace_id=$2 AND status=$4 RETURNING {TOPIC_COLS}"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(status)
    .bind(from)
    .fetch_optional(pool)
    .await?;
    if let Some(t) = row {
        return Ok(t);
    }
    let exists: Option<(String,)> =
        sqlx::query_as("SELECT status FROM topics WHERE id=$1 AND workspace_id=$2")
            .bind(id)
            .bind(ctx.workspace_id)
            .fetch_optional(pool)
            .await?;
    match exists {
        None => Err(ApiError::not_found()),
        Some((s,)) => Err(ApiError::conflict(
            "illegal_transition",
            format!("a {s} topic cannot become {status}"),
        )),
    }
}
