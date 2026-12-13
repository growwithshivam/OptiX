//! Slice VI1 (ADR 0014): ingestion. Rust leases due sources to the
//! ingest-worker, then validates, canonicalises, de-duplicates and stores
//! what comes back. Workers report raw observations only; nothing here trusts
//! a worker's identity keys or arithmetic.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::ApiError;

pub const LEASE_SECONDS: f64 = 600.0;
pub const SNAPSHOT_LEASE_SECONDS: f64 = 300.0;
pub const MAX_ITEMS: usize = 200;
pub const MAX_OBSERVATIONS: usize = 20;
/// Snapshot checkpoints by content age (plan §8): 1 h, 6 h, 24 h, 72 h, 7 d, then weekly to 30 d.
pub const CHECKPOINT_HOURS: [i64; 9] = [1, 6, 24, 72, 168, 336, 504, 672, 720];
/// Three blocked/forbidden failures in a row disable a source (plan §10).
pub const BLOCKED_DISABLE_AFTER: i32 = 3;
/// Units a YouTube collect run may spend (one capped search plus videos and
/// channels lists); a claim needs this much headroom under the daily cap.
pub const YT_COLLECT_RESERVE: i64 = 150;

/// Daily unit cap for a metered provider (`YT_DAILY_UNITS`, default 8000 of
/// the default 10000, leaving 20% headroom). Unmetered providers return None.
pub fn daily_cap(provider: &str) -> Option<i64> {
    match provider {
        "youtube_data" => Some(
            std::env::var("YT_DAILY_UNITS")
                .ok()
                .and_then(|v| v.parse().ok())
                .filter(|v: &i64| *v >= 0)
                .unwrap_or(8000),
        ),
        // vidIQ credits per UTC day (`VIDIQ_DAILY_CREDITS`, default 60, about 6 collect runs).
        "vidiq" => Some(
            std::env::var("VIDIQ_DAILY_CREDITS")
                .ok()
                .and_then(|v| v.parse().ok())
                .filter(|v: &i64| *v >= 0)
                .unwrap_or(60),
        ),
        _ => None,
    }
}

/// Units a collect run may spend, reserved as headroom before a claim:
/// YouTube one capped search plus lists; vidIQ two research calls at 5 credits.
pub fn collect_reserve(provider: &str) -> i64 {
    match provider {
        "vidiq" => 10,
        _ => YT_COLLECT_RESERVE,
    }
}

/// Units used today (UTC) by a provider.
pub async fn quota_used<'e, E: sqlx::PgExecutor<'e>>(
    ex: E,
    provider: &str,
) -> Result<i64, sqlx::Error> {
    let r: Option<(i64,)> = sqlx::query_as(
        "SELECT units FROM provider_quota_usage WHERE provider=$1 AND day=(now() AT TIME ZONE 'UTC')::date",
    )
    .bind(provider)
    .fetch_optional(ex)
    .await?;
    Ok(r.map(|x| x.0).unwrap_or(0))
}

async fn record_quota(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    provider: &str,
    units: i32,
) -> Result<(), sqlx::Error> {
    if units <= 0 || daily_cap(provider).is_none() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO provider_quota_usage (provider, day, units) VALUES ($1, (now() AT TIME ZONE 'UTC')::date, $2)
         ON CONFLICT (provider, day) DO UPDATE SET units = provider_quota_usage.units + EXCLUDED.units",
    )
    .bind(provider)
    .bind(units as i64)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Provider spend for a run, as an `actual` usage_ledger row (0 is a no-op).
pub(crate) async fn record_cost(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    ws: Uuid,
    provider: &str,
    cost_minor: i64,
) -> Result<(), ApiError> {
    if cost_minor == 0 {
        return Ok(());
    }
    if !(0..=10_000_000).contains(&cost_minor) {
        return Err(ApiError::bad_request("cost_minor must be 0–10000000"));
    }
    sqlx::query(
        "INSERT INTO usage_ledger (id, workspace_id, kind, provider, amount_minor) VALUES ($1,$2,'actual',$3,$4)",
    )
    .bind(Uuid::new_v4())
    .bind(ws)
    .bind(provider)
    .bind(cost_minor)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Connectors that have headroom today for a collect run.
async fn connectors_with_headroom(
    pool: &PgPool,
    connectors: &[String],
) -> Result<Vec<String>, sqlx::Error> {
    let mut out = Vec::new();
    for c in connectors {
        match daily_cap(c) {
            Some(cap) if quota_used(pool, c).await? + collect_reserve(c) > cap => {
                tracing::warn!(connector = %c, cap, "daily quota headroom exhausted; collect claims paused");
            }
            _ => out.push(c.clone()),
        }
    }
    Ok(out)
}

const TRACKING: [&str; 6] = ["fbclid", "gclid", "si", "igshid", "mc_cid", "mc_eid"];

/// Canonical form of an http(s) URL used for identity: lowercase scheme and
/// host, no userinfo, default port and fragment dropped, tracking parameters
/// removed, remaining parameters sorted, no trailing slash.
pub fn canonical_url(raw: &str) -> Result<String, &'static str> {
    let raw = raw.trim();
    if raw.len() > 2000 || raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("invalid url");
    }
    let (scheme, rest) = raw.split_once("://").ok_or("missing scheme")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("only http(s)");
    }
    let rest = rest.split('#').next().unwrap_or("");
    let (authority, path_q) = match rest.find(['/', '?']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    // IP-literal v6 hosts are refused: collection never needs them.
    if authority.is_empty() || authority.contains('@') || authority.contains('[') {
        return Err("invalid host");
    }
    let authority = authority.to_ascii_lowercase();
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => {
            if p.is_empty() || p.len() > 5 || !p.chars().all(|c| c.is_ascii_digit()) {
                return Err("invalid port");
            }
            (h.to_string(), Some(p.to_string()))
        }
        None => (authority.clone(), None),
    };
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
    {
        return Err("invalid host");
    }
    let host = host.trim_end_matches('.').to_string();
    let port = match port.as_deref() {
        Some("80") if scheme == "http" => None,
        Some("443") if scheme == "https" => None,
        p => p.map(str::to_string),
    };
    let (path, query) = match path_q.split_once('?') {
        Some((p, q)) => (p, q),
        None => (path_q, ""),
    };
    let mut path = path.to_string();
    while path.len() > 1 && path.ends_with('/') {
        path.pop();
    }
    if path == "/" {
        path.clear();
    }
    let mut params: Vec<&str> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .filter(|p| {
            let k = p.split('=').next().unwrap_or("").to_ascii_lowercase();
            !k.starts_with("utm_") && !TRACKING.contains(&k.as_str())
        })
        .collect();
    params.sort_unstable();
    let mut out = format!("{scheme}://{host}");
    if let Some(p) = port {
        out.push(':');
        out.push_str(&p);
    }
    out.push_str(&path);
    if !params.is_empty() {
        out.push('?');
        out.push_str(&params.join("&"));
    }
    Ok(out)
}

pub fn url_hash(canonical: &str) -> String {
    crate::auth::sha256_hex(canonical)
}

/// The next snapshot time for an item, or None when it needs no more.
/// Items without a publish time (web pages) have no metric series.
pub fn next_snapshot_at(
    published_at: Option<DateTime<Utc>>,
    last_captured: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    let p = published_at?;
    let floor = last_captured.max(now) + Duration::minutes(15);
    CHECKPOINT_HOURS
        .iter()
        .map(|h| p + Duration::hours(*h))
        .find(|t| *t > last_captured)
        .map(|t| t.max(floor))
        .filter(|t| {
            *t <= p + Duration::hours(*CHECKPOINT_HOURS.last().unwrap()) + Duration::hours(1)
        })
}

// ---------------------------------------------------------------- claims

#[derive(Debug, Serialize, Clone)]
pub struct DueSource {
    pub run_id: Uuid,
    pub source_id: Uuid,
    pub workspace_id: Uuid,
    pub lease_token: Uuid,
    pub connector: String,
    pub source_type: String,
    pub source_key: String,
    pub configuration: Value,
    pub brand: Option<Value>,
}

#[derive(sqlx::FromRow)]
struct DueRow {
    source_id: Uuid,
    workspace_id: Uuid,
    lease_token: Uuid,
    connector: String,
    source_type: String,
    source_key: String,
    configuration: Value,
    brand: Option<Value>,
}

/// How much of a shared daily allowance one workspace may use while others want it too.
fn workspace_share(provider: &str) -> i64 {
    daily_cap(provider).map_or(i64::MAX, |cap| (cap / 4).max(1))
}

const STOP_FILTER: &str = "NOT (SELECT emergency_stop FROM system_controls WHERE id = 1)
               AND NOT EXISTS (SELECT 1 FROM workspace_controls wc
                                WHERE wc.workspace_id = s.workspace_id AND wc.emergency_stop)
               AND NOT module_is_off(s.workspace_id, 'radar')";

/// Lease up to `limit` enabled, due sources whose connector the worker runs.
/// Runs whose lease lapsed are closed as `expired` first.
pub async fn claim_due(
    pool: &PgPool,
    connectors: &[String],
    limit: i64,
) -> Result<Vec<DueSource>, ApiError> {
    let connectors = connectors_with_headroom(pool, connectors).await?;
    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE ingestion_runs r SET status='expired', finished_at=now()
           FROM sources s WHERE r.source_id=s.id AND r.status='running'
            AND (s.lease_token IS DISTINCT FROM r.lease_token OR s.lease_until < now())",
    )
    .execute(&mut *tx)
    .await?;
    let rows: Vec<DueRow> = sqlx::query_as(&format!(
        "WITH due AS (
            SELECT s.id FROM sources s
             WHERE s.enabled AND s.connector = ANY($1) AND s.next_run_at <= now()
               AND (s.backoff_until IS NULL OR s.backoff_until <= now())
               AND (s.lease_until IS NULL OR s.lease_until < now())
               AND {STOP_FILTER}
               AND ((SELECT COALESCE(sum(CASE WHEN r.status = 'running' THEN ($5::bigint[])[array_position($1::text[], s.connector)]
                                             ELSE r.quota_units END), 0) FROM ingestion_runs r JOIN sources o ON o.id = r.source_id
                      WHERE r.workspace_id = s.workspace_id AND o.connector = s.connector
                        AND r.started_at >= date_trunc('day', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC')
                      < ($4::bigint[])[array_position($1::text[], s.connector)]
                    OR NOT EXISTS (SELECT 1 FROM sources o WHERE o.connector = s.connector AND o.enabled
                                      AND o.workspace_id <> s.workspace_id))
               -- A metered allowance is handed out one source at a time, so that each is counted.
               AND (($4::bigint[])[array_position($1::text[], s.connector)] = 9223372036854775807
                    OR s.id = (SELECT o.id FROM sources o
                                WHERE o.workspace_id = s.workspace_id AND o.connector = s.connector AND o.enabled
                                  AND o.next_run_at <= now() AND (o.backoff_until IS NULL OR o.backoff_until <= now())
                                  AND (o.lease_until IS NULL OR o.lease_until < now())
                                ORDER BY o.next_run_at, o.id LIMIT 1))
             -- Workspaces that had fewer turns in the last hour go first.
             ORDER BY (SELECT count(*) FROM ingestion_runs r WHERE r.workspace_id = s.workspace_id
                          AND r.started_at > now() - interval '1 hour'), s.next_run_at
             LIMIT $2
             FOR UPDATE OF s SKIP LOCKED)
         UPDATE sources s SET lease_token = gen_random_uuid(),
                lease_until = now() + make_interval(secs => $3::float8)
           FROM due WHERE s.id = due.id
         RETURNING s.id AS source_id, s.workspace_id, s.lease_token, s.connector, s.source_type, s.source_key,
                   s.configuration,
                   (SELECT jsonb_build_object('id', b.id, 'name', b.name, 'niche', b.niche, 'audience', b.audience,
                                              'language', b.language)
                      FROM brands b WHERE b.id = s.brand_id) AS brand"
    ))
    .bind(&connectors)
    .bind(limit.clamp(1, 20))
    .bind(LEASE_SECONDS)
    .bind(connectors.iter().map(|c| workspace_share(c)).collect::<Vec<_>>())
    .bind(connectors.iter().map(|c| collect_reserve(c)).collect::<Vec<_>>())
    .fetch_all(&mut *tx)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let run_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO ingestion_runs (id, workspace_id, source_id, kind, status, lease_token, synthetic)
             VALUES ($1,$2,$3,'collect','running',$4,$5)",
        )
        .bind(run_id)
        .bind(r.workspace_id)
        .bind(r.source_id)
        .bind(r.lease_token)
        .bind(r.connector == "mock")
        .execute(&mut *tx)
        .await?;
        out.push(DueSource {
            run_id,
            source_id: r.source_id,
            workspace_id: r.workspace_id,
            lease_token: r.lease_token,
            connector: r.connector,
            source_type: r.source_type,
            source_key: r.source_key,
            configuration: r.configuration,
            brand: r.brand,
        });
    }
    tx.commit().await?;
    Ok(out)
}

// ---------------------------------------------------------------- results

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub captured_at: DateTime<Utc>,
    #[serde(default)]
    pub views: Option<i64>,
    #[serde(default)]
    pub likes: Option<i64>,
    #[serde(default)]
    pub comments: Option<i64>,
    #[serde(default)]
    pub shares: Option<i64>,
    #[serde(default)]
    pub saves: Option<i64>,
    #[serde(default)]
    pub source_metrics: Option<Value>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct CreatorIn {
    pub platform: String,
    pub external_id: String,
    #[serde(default)]
    pub handle: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub profile_url: Option<String>,
    #[serde(default)]
    pub followers: Option<i64>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ItemIn {
    pub platform: String,
    #[serde(default)]
    pub external_id: Option<String>,
    pub url: String,
    #[serde(default)]
    pub creator_external_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub published_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub duration_seconds: Option<i32>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub raw_fields: Option<Value>,
    #[serde(default)]
    pub extraction_confidence: Option<f64>,
    #[serde(default)]
    pub observations: Vec<Observation>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submission {
    pub lease_token: Uuid,
    #[serde(default)]
    pub creators: Vec<CreatorIn>,
    #[serde(default)]
    pub items: Vec<ItemIn>,
    #[serde(default)]
    pub quota_units: i32,
    /// The worker saw fewer usable rows than usual (e.g. selector drift).
    #[serde(default)]
    pub degraded: bool,
    #[serde(default)]
    pub rejected: i32,
    /// Provider spend in paise (vidIQ credits × price), recorded as an `actual` ledger row.
    #[serde(default)]
    pub cost_minor: i64,
}

#[derive(Debug, Serialize, PartialEq, Eq, Default)]
pub struct SubmitOutcome {
    pub saved: i32,
    pub deduplicated: i32,
    pub rejected: i32,
    pub snapshots: i32,
}

pub const PLATFORMS: [&str; 4] = ["youtube", "instagram", "tiktok", "web"];
const FORMATS: [&str; 5] = ["short", "long", "reel", "article", "other"];

fn clip(s: &Option<String>, max: usize) -> Option<String> {
    s.as_ref()
        .map(|v| {
            v.chars()
                .filter(|c| !c.is_control() || *c == '\n')
                .take(max)
                .collect::<String>()
        })
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn ok_count(v: Option<i64>) -> bool {
    v.is_none_or(|x| x >= 0)
}

fn valid_obs(o: &Observation, published_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    o.captured_at <= now + Duration::minutes(5)
        && published_at.is_none_or(|p| o.captured_at >= p - Duration::minutes(1))
        && ok_count(o.views)
        && ok_count(o.likes)
        && ok_count(o.comments)
        && ok_count(o.shares)
        && ok_count(o.saves)
        && o.source_metrics
            .as_ref()
            .is_none_or(|m| m.is_object() && m.to_string().len() <= 4000)
}

/// Store one observation; a count that drops by more than 1% against the
/// previous snapshot is a platform correction and is flagged, never hidden.
async fn insert_observation(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    workspace_id: Uuid,
    item_id: Uuid,
    run_id: Option<Uuid>,
    o: &Observation,
) -> Result<bool, sqlx::Error> {
    let r = sqlx::query(
        "INSERT INTO content_metric_snapshots
            (id, workspace_id, content_item_id, captured_at, run_id, views, likes, comments, shares, saves,
             source_metrics, corrected)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,
            COALESCE($6 < 0.99 * (SELECT p.views FROM content_metric_snapshots p
                                   WHERE p.content_item_id=$3 AND p.captured_at < $4 AND p.views IS NOT NULL
                                   ORDER BY p.captured_at DESC LIMIT 1), false))
         ON CONFLICT (content_item_id, captured_at) DO NOTHING",
    )
    .bind(Uuid::new_v4())
    .bind(workspace_id)
    .bind(item_id)
    .bind(o.captured_at)
    .bind(run_id)
    .bind(o.views)
    .bind(o.likes)
    .bind(o.comments)
    .bind(o.shares)
    .bind(o.saves)
    .bind(o.source_metrics.clone().unwrap_or_else(|| json!({})))
    .execute(&mut **tx)
    .await?;
    Ok(r.rows_affected() == 1)
}

async fn reschedule_snapshot(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    item_id: Uuid,
    now: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    let row: (Option<DateTime<Utc>>, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT c.published_at, (SELECT max(captured_at) FROM content_metric_snapshots s WHERE s.content_item_id=c.id)
           FROM content_items c WHERE c.id=$1",
    )
    .bind(item_id)
    .fetch_one(&mut **tx)
    .await?;
    let next = match row {
        (p, Some(last)) => next_snapshot_at(p, last, now),
        _ => None,
    };
    sqlx::query(
        "UPDATE content_items SET next_snapshot_at=$2, snapshot_lease_token=NULL, snapshot_lease_until=NULL,
                refreshed_at=now() WHERE id=$1",
    )
    .bind(item_id)
    .bind(next)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Accept a collect run's results for a leased source.
pub async fn submit(
    pool: &PgPool,
    run_id: Uuid,
    sub: Submission,
) -> Result<SubmitOutcome, ApiError> {
    if sub.items.len() > MAX_ITEMS || sub.creators.len() > MAX_ITEMS {
        return Err(ApiError::bad_request(format!(
            "at most {MAX_ITEMS} items and creators per run"
        )));
    }
    if !(0..=100_000).contains(&sub.quota_units) || !(0..=100_000).contains(&sub.rejected) {
        return Err(ApiError::bad_request(
            "quota_units and rejected must be 0–100000",
        ));
    }
    let now = Utc::now();
    let mut tx = pool.begin().await?;
    let lease: Option<(Uuid, Uuid, String, String, i32)> = sqlx::query_as(
        "SELECT s.id, s.workspace_id, s.permitted_use, s.connector, s.interval_minutes
           FROM ingestion_runs r JOIN sources s ON s.id = r.source_id
          WHERE r.id=$1 AND r.status='running' AND r.lease_token=$2
            AND s.lease_token=$2 AND s.lease_until > now()
          FOR UPDATE OF s",
    )
    .bind(run_id)
    .bind(sub.lease_token)
    .fetch_optional(&mut *tx)
    .await?;
    let (source_id, ws, permitted_use, connector, interval) = lease.ok_or_else(|| {
        ApiError::conflict("stale_lease", "this ingestion lease is no longer held")
    })?;
    let synthetic = connector == "mock";
    let mut out = SubmitOutcome {
        rejected: sub.rejected,
        ..Default::default()
    };

    for c in &sub.creators {
        if !PLATFORMS.contains(&c.platform.as_str())
            || c.external_id.trim().is_empty()
            || c.external_id.len() > 200
            || !ok_count(c.followers)
        {
            out.rejected += 1;
            continue;
        }
        let profile = c.profile_url.as_deref().and_then(|u| canonical_url(u).ok());
        sqlx::query(
            "INSERT INTO external_creators (id, workspace_id, platform, external_id, handle, display_name,
                                            profile_url, followers, synthetic)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
             ON CONFLICT (workspace_id, platform, external_id) DO UPDATE SET
                handle = COALESCE(EXCLUDED.handle, external_creators.handle),
                display_name = COALESCE(EXCLUDED.display_name, external_creators.display_name),
                profile_url = COALESCE(EXCLUDED.profile_url, external_creators.profile_url),
                followers = COALESCE(EXCLUDED.followers, external_creators.followers),
                refreshed_at = now()",
        )
        .bind(Uuid::new_v4())
        .bind(ws)
        .bind(&c.platform)
        .bind(c.external_id.trim())
        .bind(clip(&c.handle, 200))
        .bind(clip(&c.display_name, 200))
        .bind(profile)
        .bind(c.followers)
        .bind(synthetic)
        .execute(&mut *tx)
        .await?;
    }

    for it in &sub.items {
        let Ok(canon) = canonical_url(&it.url) else {
            out.rejected += 1;
            continue;
        };
        let ext = it
            .external_id
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty());
        let fmt_ok = it.format.as_deref().is_none_or(|f| FORMATS.contains(&f));
        let raw_ok = it
            .raw_fields
            .as_ref()
            .is_none_or(|r| r.is_object() && r.to_string().len() <= 8000);
        let conf_ok = it
            .extraction_confidence
            .is_none_or(|c| (0.0..=1.0).contains(&c));
        if !PLATFORMS.contains(&it.platform.as_str())
            || ext.is_some_and(|e| e.len() > 200)
            || !fmt_ok
            || !raw_ok
            || !conf_ok
            || it.duration_seconds.is_some_and(|d| d < 0)
            || it.observations.len() > MAX_OBSERVATIONS
            || it
                .published_at
                .is_some_and(|p| p > now + Duration::minutes(5))
        {
            out.rejected += 1;
            continue;
        }
        let creator_id: Option<(Uuid,)> = match &it.creator_external_id {
            Some(cx) => sqlx::query_as(
                "SELECT id FROM external_creators WHERE workspace_id=$1 AND platform=$2 AND external_id=$3",
            )
            .bind(ws)
            .bind(&it.platform)
            .bind(cx.trim())
            .fetch_optional(&mut *tx)
            .await?,
            None => None,
        };
        let conflict = if ext.is_some() {
            "(workspace_id, platform, external_id) WHERE external_id IS NOT NULL"
        } else {
            "(workspace_id, source_id, url_hash) WHERE external_id IS NULL"
        };
        let (item_id, inserted): (Uuid, bool) = sqlx::query_as(&format!(
            "INSERT INTO content_items (id, workspace_id, source_id, platform, external_id, canonical_url, url_hash,
                    creator_id, title, description, published_at, duration_seconds, format, language, region,
                    raw_fields, extraction_confidence, permitted_use, synthetic)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19)
             ON CONFLICT {conflict} DO UPDATE SET
                title = COALESCE(EXCLUDED.title, content_items.title),
                description = COALESCE(EXCLUDED.description, content_items.description),
                published_at = COALESCE(content_items.published_at, EXCLUDED.published_at),
                duration_seconds = COALESCE(EXCLUDED.duration_seconds, content_items.duration_seconds),
                format = COALESCE(EXCLUDED.format, content_items.format),
                creator_id = COALESCE(EXCLUDED.creator_id, content_items.creator_id),
                raw_fields = EXCLUDED.raw_fields,
                last_seen_at = now(), refreshed_at = now()
             RETURNING id, (xmax = 0)"
        ))
        .bind(Uuid::new_v4())
        .bind(ws)
        .bind(source_id)
        .bind(&it.platform)
        .bind(ext)
        .bind(&canon)
        .bind(url_hash(&canon))
        .bind(creator_id.map(|c| c.0))
        .bind(clip(&it.title, 500))
        .bind(clip(&it.description, 5000))
        .bind(it.published_at)
        .bind(it.duration_seconds)
        .bind(&it.format)
        .bind(clip(&it.language, 20))
        .bind(clip(&it.region, 20))
        .bind(it.raw_fields.clone().unwrap_or_else(|| json!({})))
        .bind(it.extraction_confidence)
        .bind(&permitted_use)
        .bind(synthetic)
        .fetch_one(&mut *tx)
        .await?;
        if inserted {
            out.saved += 1;
        } else {
            out.deduplicated += 1;
        }
        let mut stored_any = false;
        for o in &it.observations {
            if !valid_obs(o, it.published_at, now) {
                continue;
            }
            if insert_observation(&mut tx, ws, item_id, Some(run_id), o).await? {
                out.snapshots += 1;
                stored_any = true;
            }
        }
        if stored_any || inserted {
            reschedule_snapshot(&mut tx, item_id, now).await?;
        }
    }

    record_quota(&mut tx, &connector, sub.quota_units).await?;
    record_cost(&mut tx, ws, &connector, sub.cost_minor).await?;
    let status = if sub.degraded {
        "degraded"
    } else {
        "succeeded"
    };
    sqlx::query(
        "UPDATE ingestion_runs SET status=$2, finished_at=now(), seen=$3, saved=$4, deduplicated=$5, rejected=$6,
                snapshots=$7, quota_units=$8 WHERE id=$1",
    )
    .bind(run_id)
    .bind(status)
    .bind((sub.items.len() + sub.creators.len()) as i32)
    .bind(out.saved)
    .bind(out.deduplicated)
    .bind(out.rejected)
    .bind(out.snapshots)
    .bind(sub.quota_units)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE sources SET lease_token=NULL, lease_until=NULL, last_run_at=now(), consecutive_failures=0,
                backoff_until=NULL, next_run_at = now() + make_interval(mins => $2) WHERE id=$1",
    )
    .bind(source_id)
    .bind(interval)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(out)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunFailure {
    pub lease_token: Uuid,
    pub code: String,
    pub message: String,
    pub retryable: bool,
    #[serde(default)]
    pub retry_after_seconds: Option<i64>,
    #[serde(default)]
    pub quota_units: i32,
    /// A failed paid call may still be billed (plan invariant: cancelled calls are not free).
    #[serde(default)]
    pub cost_minor: i64,
}

#[derive(Debug, Serialize)]
pub struct FailOutcome {
    pub disabled: bool,
    pub backoff_until: DateTime<Utc>,
}

/// Backoff after `failures` consecutive failures: 15 min doubling, capped at 24 h.
pub fn backoff(failures: i32) -> Duration {
    let mins = 15i64.saturating_mul(1i64 << failures.clamp(0, 7));
    Duration::minutes(mins.min(24 * 60))
}

/// Record a failed run. Quota exhaustion waits for the next UTC day; access
/// denial (401/403/CAPTCHA) three times in a row disables the source.
pub async fn fail(pool: &PgPool, run_id: Uuid, f: RunFailure) -> Result<FailOutcome, ApiError> {
    let code: String = f.code.chars().take(64).collect();
    let message: String = f.message.chars().take(500).collect();
    let mut tx = pool.begin().await?;
    let lease: Option<(Uuid, Uuid, i32, String)> = sqlx::query_as(
        "SELECT s.id, s.workspace_id, s.consecutive_failures, s.connector FROM ingestion_runs r JOIN sources s ON s.id = r.source_id
          WHERE r.id=$1 AND r.status='running' AND r.lease_token=$2 AND s.lease_token=$2 AND s.lease_until > now()
          FOR UPDATE OF s",
    )
    .bind(run_id)
    .bind(f.lease_token)
    .fetch_optional(&mut *tx)
    .await?;
    let (source_id, ws, prior, connector) = lease.ok_or_else(|| {
        ApiError::conflict("stale_lease", "this ingestion lease is no longer held")
    })?;
    record_quota(&mut tx, &connector, f.quota_units.clamp(0, 100_000)).await?;
    record_cost(&mut tx, ws, &connector, f.cost_minor).await?;
    let failures = prior + 1;
    let now = Utc::now();
    let until = if code == "quota_exhausted" {
        (now + Duration::days(1))
            .date_naive()
            .and_hms_opt(0, 5, 0)
            .unwrap()
            .and_utc()
    } else if let Some(s) = f.retry_after_seconds.filter(|s| *s > 0) {
        now + Duration::seconds(s.min(86_400)).max(backoff(failures - 1))
    } else {
        now + backoff(failures - 1)
    };
    let disable = (code == "access_denied" && failures >= BLOCKED_DISABLE_AFTER)
        || (!f.retryable && code == "invalid_source");
    sqlx::query("UPDATE ingestion_runs SET status='failed', finished_at=now(), error=$2, quota_units=$3 WHERE id=$1")
        .bind(run_id)
        .bind(json!({"code": code, "message": message, "retryable": f.retryable}))
        .bind(f.quota_units.clamp(0, 100_000))
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE sources SET lease_token=NULL, lease_until=NULL, last_run_at=now(), consecutive_failures=$2,
                backoff_until=$3, next_run_at=GREATEST(next_run_at, $3), enabled = enabled AND NOT $4 WHERE id=$1",
    )
    .bind(source_id)
    .bind(failures)
    .bind(until)
    .bind(disable)
    .execute(&mut *tx)
    .await?;
    if disable {
        sqlx::query(
            "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
             VALUES ($1,$2,'system:ingestion','source.disabled','source',$3,$4)",
        )
        .bind(Uuid::new_v4())
        .bind(ws)
        .bind(source_id)
        .bind(json!({"reason": code, "failures": failures}))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(FailOutcome {
        disabled: disable,
        backoff_until: until,
    })
}

// ---------------------------------------------------------------- retention

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
pub struct PurgeOutcome {
    pub youtube_items: u64,
    pub web_items: u64,
    pub runs: u64,
}

/// Retention (plan §10). YouTube-derived items not refreshed within 30 days
/// are deleted (API Services policy as understood today; re-read the policy
/// before going live). Web items go after 180 days, run logs after 90.
/// Synthetic rows follow the same rules so the path is exercised in mock mode.
pub async fn purge(pool: &PgPool, now: DateTime<Utc>) -> Result<PurgeOutcome, ApiError> {
    let mut tx = pool.begin().await?;
    let yt =
        sqlx::query("DELETE FROM content_items WHERE platform='youtube' AND refreshed_at < $1")
            .bind(now - Duration::days(30))
            .execute(&mut *tx)
            .await?
            .rows_affected();
    let web = sqlx::query("DELETE FROM content_items WHERE platform='web' AND first_seen_at < $1")
        .bind(now - Duration::days(180))
        .execute(&mut *tx)
        .await?
        .rows_affected();
    let runs =
        sqlx::query("DELETE FROM ingestion_runs WHERE started_at < $1 AND status <> 'running'")
            .bind(now - Duration::days(90))
            .execute(&mut *tx)
            .await?
            .rows_affected();
    sqlx::query("DELETE FROM provider_quota_usage WHERE day < ($1 AT TIME ZONE 'UTC')::date - 90")
        .bind(now)
        .execute(&mut *tx)
        .await?;
    let out = PurgeOutcome {
        youtube_items: yt,
        web_items: web,
        runs,
    };
    if out != PurgeOutcome::default() {
        sqlx::query(
            "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
             VALUES ($1, NULL, 'system:retention', 'ingestion.purged', 'content_items', NULL, $2)",
        )
        .bind(Uuid::new_v4())
        .bind(json!(out))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(out)
}

// ---------------------------------------------------------------- snapshots

#[derive(Debug, Serialize, sqlx::FromRow, Clone)]
pub struct SnapshotLease {
    pub item_id: Uuid,
    pub platform: String,
    pub external_id: Option<String>,
    pub canonical_url: String,
}

#[derive(Debug, Serialize)]
pub struct SnapshotBatch {
    pub lease_token: Uuid,
    pub connector: String,
    pub items: Vec<SnapshotLease>,
}

/// Lease up to 50 items due a metric snapshot for one connector (one
/// `videos.list` call takes 50 IDs).
pub async fn claim_snapshots(
    pool: &PgPool,
    connector: &str,
    limit: i64,
) -> Result<SnapshotBatch, ApiError> {
    let token = Uuid::new_v4();
    if let Some(cap) = daily_cap(connector) {
        if quota_used(pool, connector).await? + 1 > cap {
            return Ok(SnapshotBatch {
                lease_token: token,
                connector: connector.to_string(),
                items: vec![],
            });
        }
    }
    let items: Vec<SnapshotLease> = sqlx::query_as(&format!(
        "WITH due AS (
            SELECT c.id FROM content_items c JOIN sources s ON s.id = c.source_id
             WHERE c.next_snapshot_at <= now() AND s.enabled AND s.connector = $1
               AND (c.snapshot_lease_until IS NULL OR c.snapshot_lease_until < now())
               AND {STOP_FILTER}
             ORDER BY c.next_snapshot_at LIMIT $2
             FOR UPDATE OF c SKIP LOCKED)
         UPDATE content_items c SET snapshot_lease_token=$3,
                snapshot_lease_until = now() + make_interval(secs => $4::float8)
           FROM due WHERE c.id = due.id
         RETURNING c.id AS item_id, c.platform, c.external_id, c.canonical_url"
    ))
    .bind(connector)
    .bind(limit.clamp(1, 50))
    .bind(token)
    .bind(SNAPSHOT_LEASE_SECONDS)
    .fetch_all(pool)
    .await?;
    Ok(SnapshotBatch {
        lease_token: token,
        connector: connector.to_string(),
        items,
    })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotResult {
    pub item_id: Uuid,
    /// The platform no longer returns this item (deleted or private): stop snapshotting it.
    #[serde(default)]
    pub missing: bool,
    #[serde(default)]
    pub observation: Option<Observation>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotSubmission {
    pub lease_token: Uuid,
    #[serde(default = "mock_connector")]
    pub connector: String,
    pub results: Vec<SnapshotResult>,
    #[serde(default)]
    pub quota_units: i32,
}

fn mock_connector() -> String {
    "mock".into()
}

#[derive(Debug, Serialize, PartialEq, Eq, Default)]
pub struct SnapshotOutcome {
    pub stored: i32,
    pub stopped: i32,
    pub stale: i32,
}

pub async fn submit_snapshots(
    pool: &PgPool,
    sub: SnapshotSubmission,
) -> Result<SnapshotOutcome, ApiError> {
    if sub.results.len() > 50 {
        return Err(ApiError::bad_request(
            "at most 50 snapshot results per call",
        ));
    }
    let now = Utc::now();
    let mut out = SnapshotOutcome::default();
    let mut tx = pool.begin().await?;
    for r in &sub.results {
        let held: Option<(Uuid, Option<DateTime<Utc>>)> = sqlx::query_as(
            "SELECT workspace_id, published_at FROM content_items
              WHERE id=$1 AND snapshot_lease_token=$2 AND snapshot_lease_until > now() FOR UPDATE",
        )
        .bind(r.item_id)
        .bind(sub.lease_token)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((ws, published)) = held else {
            out.stale += 1;
            continue;
        };
        if r.missing {
            sqlx::query(
                "UPDATE content_items SET next_snapshot_at=NULL, snapshot_lease_token=NULL, snapshot_lease_until=NULL
                  WHERE id=$1",
            )
            .bind(r.item_id)
            .execute(&mut *tx)
            .await?;
            out.stopped += 1;
            continue;
        }
        if let Some(o) = &r.observation {
            if valid_obs(o, published, now)
                && insert_observation(&mut tx, ws, r.item_id, None, o).await?
            {
                out.stored += 1;
            }
        }
        reschedule_snapshot(&mut tx, r.item_id, now).await?;
    }
    if crate::sources::CONNECTORS.contains(&sub.connector.as_str()) {
        record_quota(&mut tx, &sub.connector, sub.quota_units.clamp(0, 100_000)).await?;
    }
    tx.commit().await?;
    if out.stale > 0 && out.stale as usize == sub.results.len() && !sub.results.is_empty() {
        return Err(ApiError::conflict(
            "stale_lease",
            "this snapshot lease is no longer held",
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_urls() {
        let cases = [
            (
                "HTTPS://Example.COM/a/b/?utm_source=x&b=2&a=1#frag",
                "https://example.com/a/b?a=1&b=2",
            ),
            ("https://example.com:443/", "https://example.com"),
            ("http://example.com:80/x", "http://example.com/x"),
            ("http://example.com:8080/x", "http://example.com:8080/x"),
            (
                "https://www.youtube.com/watch?v=abc&si=track&feature=share",
                "https://www.youtube.com/watch?feature=share&v=abc",
            ),
            ("https://example.com?fbclid=1", "https://example.com"),
            ("https://example.com.", "https://example.com"),
        ];
        for (raw, want) in cases {
            assert_eq!(canonical_url(raw).unwrap(), want, "{raw}");
        }
        for bad in [
            "ftp://x.com",
            "https://user:pw@x.com",
            "https://",
            "x.com",
            "https://a b.com",
            "javascript:alert(1)",
        ] {
            assert!(canonical_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn snapshot_schedule_follows_checkpoints() {
        let p: DateTime<Utc> = "2026-12-01T00:00:00Z".parse().unwrap();
        let now = p + Duration::minutes(30);
        // First snapshot at 30 min: next is the 1 h checkpoint.
        assert_eq!(
            next_snapshot_at(Some(p), now, now),
            Some(p + Duration::hours(1))
        );
        // Caught at 7 h: next is 24 h.
        let at = p + Duration::hours(7);
        assert_eq!(
            next_snapshot_at(Some(p), at, at),
            Some(p + Duration::hours(24))
        );
        // Discovered late (a week old): next is the next weekly checkpoint, not the past ones.
        let late = p + Duration::hours(200);
        assert_eq!(
            next_snapshot_at(Some(p), late, late),
            Some(p + Duration::hours(336))
        );
        // Past 30 days: done.
        let old = p + Duration::days(31);
        assert_eq!(next_snapshot_at(Some(p), old, old), None);
        // No publish time (web page): never.
        assert_eq!(next_snapshot_at(None, now, now), None);
        // A checkpoint already past "now" (backfilled mock history) runs soon, not in the past.
        let hist_last = p + Duration::hours(2);
        let later_now = p + Duration::hours(30);
        assert_eq!(
            next_snapshot_at(Some(p), hist_last, later_now),
            Some(later_now + Duration::minutes(15))
        );
    }

    #[test]
    fn backoff_doubles_and_caps() {
        assert_eq!(backoff(0), Duration::minutes(15));
        assert_eq!(backoff(1), Duration::minutes(30));
        assert_eq!(backoff(10), Duration::hours(24));
    }
}
