//! Slice 15 (ADR 0008): post analytics. Snapshots at D1/D3/D7/D30 with
//! provenance; unavailable metrics stay absent (never zero); leads attributed
//! by UTM campaign; per-brand median baselines ("vs your typical reel", R5).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;

/// Snapshot windows and their age in days.
pub const WINDOWS: [(&str, i64); 4] = [("d1", 1), ("d3", 3), ("d7", 7), ("d30", 30)];
/// Fewer comparable posts than this and the baseline says "not enough history".
pub const MIN_BASELINE_POSTS: usize = 3;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeadIn {
    pub utm_campaign: String,
    #[serde(default)]
    pub utm_source: Option<String>,
    pub occurred_at: DateTime<Utc>,
    /// The CRM or form's own id for the lead; makes recording idempotent.
    pub external_ref: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct LeadOutcome {
    pub attributed_job: Option<Uuid>,
    pub duplicate: bool,
}

#[derive(Debug, Serialize, Clone)]
pub struct Snapshot {
    pub window: String,
    pub observed_at: DateTime<Utc>,
    pub metrics: Value,
    pub source: String,
    pub evidence_ref: Option<String>,
    pub synthetic: bool,
}

#[derive(Debug, Serialize, Clone)]
pub struct Baseline {
    pub window: String,
    /// Median views of the brand's *other* posts at this window; None = not enough history.
    pub median_views: Option<f64>,
    pub sample: usize,
    /// This post's views divided by the median; None when either side is unknown.
    pub vs_typical: Option<f64>,
}

#[derive(Debug, Serialize, Clone)]
pub struct PostAnalytics {
    pub post_id: Uuid,
    pub job_id: Uuid,
    pub topic: String,
    pub platform: String,
    pub url: String,
    pub published_at: DateTime<Utc>,
    pub synthetic: bool,
    pub utm: Value,
    pub snapshots: Vec<Snapshot>,
    pub baselines: Vec<Baseline>,
    pub leads: i64,
}

/// Median of a list (sorted in place); None when empty.
pub fn median(v: &mut [f64]) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}

/// Deterministic stand-in for a platform analytics API. Metrics a platform
/// doesn't expose are simply not in the map (absent, never 0).
fn mock_metrics(external_id: &str, platform: &str, days: i64) -> Value {
    let h = Sha256::digest(external_id.as_bytes());
    let base = 200.0 + f64::from(u16::from_be_bytes([h[0], h[1]]) % 3000);
    let growth = match days {
        1 => 1.0,
        3 => 1.7,
        7 => 2.3,
        _ => 3.0,
    };
    let views = (base * growth).round();
    let mut m = serde_json::Map::new();
    m.insert("views".into(), json!(views));
    m.insert(
        "likes".into(),
        json!((views * (0.03 + f64::from(h[2] % 5) / 100.0)).round()),
    );
    m.insert("comments".into(), json!((views * 0.004).round()));
    m.insert("shares".into(), json!((views * 0.006).round()));
    if platform != "linkedin" {
        m.insert("avg_view_seconds".into(), json!(8 + i64::from(h[3] % 15)));
    }
    if platform == "instagram" || platform == "facebook" {
        m.insert("saves".into(), json!((views * 0.01).round()));
    }
    Value::Object(m)
}

/// Take every due snapshot at `now`: one per post per window, only for posts
/// with an analytics adapter (mock posts today; live posts need OAuth).
pub async fn collect(pool: &PgPool, now: DateTime<Utc>) -> Result<usize, ApiError> {
    let mut taken = 0;
    for (window, days) in WINDOWS {
        let due: Vec<(Uuid, Uuid, Uuid, String, String)> = sqlx::query_as(
            "SELECT p.id, p.workspace_id, p.job_id, p.platform, p.external_id FROM published_posts p
              WHERE p.synthetic AND p.published_at + make_interval(days => $2) <= $1
                AND NOT EXISTS (SELECT 1 FROM analytics_snapshots s
                                 WHERE s.post_id = p.id AND s.snapshot_window = $3)
              LIMIT 200",
        )
        .bind(now)
        .bind(days as i32)
        .bind(window)
        .fetch_all(pool)
        .await?;
        for (post, ws, job, platform, ext) in due {
            let n = sqlx::query(
                "INSERT INTO analytics_snapshots (id, workspace_id, post_id, job_id, platform, snapshot_window,
                                                  observed_at, metrics, source, evidence_ref, synthetic)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'mock-analytics',$9,true)
                 ON CONFLICT (post_id, snapshot_window) DO NOTHING",
            )
            .bind(Uuid::new_v4())
            .bind(ws)
            .bind(post)
            .bind(job)
            .bind(&platform)
            .bind(window)
            .bind(now)
            .bind(mock_metrics(&ext, &platform, days))
            .bind(format!("mock://analytics/{ext}/{window}"))
            .execute(pool)
            .await?
            .rows_affected();
            taken += n as usize;
        }
    }
    Ok(taken)
}

/// Record a lead from a form or CRM. Credited to a video only when its
/// `utm_campaign` is `job-<id>` of a job in this workspace; idempotent on
/// `external_ref`.
pub async fn record_lead(pool: &PgPool, ctx: &AuthCtx, l: LeadIn) -> Result<LeadOutcome, ApiError> {
    ctx.require_write()?;
    let campaign = l.utm_campaign.trim();
    if !(1..=120).contains(&campaign.len()) || !(1..=200).contains(&l.external_ref.trim().len()) {
        return Err(ApiError::bad_request(
            "utm_campaign (1–120) and external_ref (1–200) are required",
        ));
    }
    let job = match campaign
        .strip_prefix("job-")
        .and_then(|s| Uuid::parse_str(s).ok())
    {
        None => None,
        Some(id) => sqlx::query_as::<_, (Uuid,)>(
            "SELECT id FROM content_jobs WHERE id=$1 AND workspace_id=$2",
        )
        .bind(id)
        .bind(ctx.workspace_id)
        .fetch_optional(pool)
        .await?
        .map(|(id,)| id),
    };
    let inserted: Option<(Uuid,)> = sqlx::query_as(
        "INSERT INTO lead_events (id, workspace_id, job_id, utm_source, utm_campaign, occurred_at, external_ref)
         VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT (workspace_id, external_ref) DO NOTHING RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(job)
    .bind(l.utm_source.as_deref().map(str::trim))
    .bind(campaign)
    .bind(l.occurred_at)
    .bind(l.external_ref.trim())
    .fetch_optional(pool)
    .await?;
    if inserted.is_some() {
        return Ok(LeadOutcome {
            attributed_job: job,
            duplicate: false,
        });
    }
    let (existing,): (Option<Uuid>,) =
        sqlx::query_as("SELECT job_id FROM lead_events WHERE workspace_id=$1 AND external_ref=$2")
            .bind(ctx.workspace_id)
            .bind(l.external_ref.trim())
            .fetch_one(pool)
            .await?;
    Ok(LeadOutcome {
        attributed_job: existing,
        duplicate: true,
    })
}

#[derive(sqlx::FromRow)]
struct PostRow {
    id: Uuid,
    job_id: Uuid,
    brand_id: Uuid,
    topic: String,
    platform: String,
    url: String,
    published_at: DateTime<Utc>,
    synthetic: bool,
    leads: i64,
}

#[derive(sqlx::FromRow)]
struct SnapRow {
    post_id: Uuid,
    snapshot_window: String,
    observed_at: DateTime<Utc>,
    metrics: Value,
    source: String,
    evidence_ref: Option<String>,
    synthetic: bool,
}

fn window_rank(w: &str) -> usize {
    WINDOWS
        .iter()
        .position(|(x, _)| *x == w)
        .unwrap_or(usize::MAX)
}

/// Every published post of this workspace with its snapshots, UTM tags, leads
/// and per-window baseline against the brand's other posts. Newest first.
pub async fn posts(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<PostAnalytics>, ApiError> {
    posts_for(pool, ctx, None).await
}

/// The same list, for one creator when `creator` is given (plan step A7).
pub async fn posts_for(
    pool: &PgPool,
    ctx: &AuthCtx,
    creator: Option<Uuid>,
) -> Result<Vec<PostAnalytics>, ApiError> {
    let rows: Vec<PostRow> = sqlx::query_as(
        "SELECT p.id, p.job_id, j.brand_id, j.topic, p.platform, p.url, p.published_at, p.synthetic,
                (SELECT count(*) FROM lead_events l WHERE l.job_id = p.job_id) AS leads
           FROM published_posts p JOIN content_jobs j ON j.id = p.job_id
          WHERE p.workspace_id = $1 AND ($2::uuid IS NULL OR j.brand_id = $2)
          ORDER BY p.published_at DESC LIMIT 200",
    )
    .bind(ctx.workspace_id)
    .bind(creator)
    .fetch_all(pool)
    .await?;
    let snaps: Vec<SnapRow> = sqlx::query_as(
        "SELECT post_id, snapshot_window, observed_at, metrics, source, evidence_ref, synthetic
           FROM analytics_snapshots WHERE workspace_id = $1",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let views = |post: Uuid, window: &str| {
        snaps
            .iter()
            .find(|s| s.post_id == post && s.snapshot_window == window)
            .and_then(|s| s.metrics.get("views").and_then(Value::as_f64))
    };
    let mut out = vec![];
    for r in &rows {
        let mut mine: Vec<Snapshot> = snaps
            .iter()
            .filter(|s| s.post_id == r.id)
            .map(|s| Snapshot {
                window: s.snapshot_window.clone(),
                observed_at: s.observed_at,
                metrics: s.metrics.clone(),
                source: s.source.clone(),
                evidence_ref: s.evidence_ref.clone(),
                synthetic: s.synthetic,
            })
            .collect();
        mine.sort_by_key(|s| window_rank(&s.window));
        let baselines = WINDOWS
            .iter()
            .map(|(w, _)| {
                let mut others: Vec<f64> = rows
                    .iter()
                    .filter(|o| o.id != r.id && o.brand_id == r.brand_id)
                    .filter_map(|o| views(o.id, w))
                    .collect();
                let sample = others.len();
                let median_views = if sample >= MIN_BASELINE_POSTS {
                    median(&mut others)
                } else {
                    None
                };
                let vs_typical = match (views(r.id, w), median_views) {
                    (Some(v), Some(m)) if m > 0.0 => Some(v / m),
                    _ => None,
                };
                Baseline {
                    window: (*w).into(),
                    median_views,
                    sample,
                    vs_typical,
                }
            })
            .collect();
        out.push(PostAnalytics {
            post_id: r.id,
            job_id: r.job_id,
            topic: r.topic.clone(),
            platform: r.platform.clone(),
            url: r.url.clone(),
            published_at: r.published_at,
            synthetic: r.synthetic,
            utm: json!({"utm_source": r.platform, "utm_medium": "short_video",
                        "utm_campaign": format!("job-{}", r.job_id)}),
            snapshots: mine,
            baselines,
            leads: r.leads,
        });
    }
    Ok(out)
}
