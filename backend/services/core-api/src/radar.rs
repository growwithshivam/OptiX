//! Slice VI5 (ADR 0015): the Radar. Rust turns stored snapshots into item
//! scores, aggregates them per topic cluster into a versioned trend score with
//! confidence and lifecycle, and keeps one opportunity (`topics` row) per
//! creator and cluster. All arithmetic is `scoring.rs`; this module is data
//! plumbing and explanation.

// SQLx row tuples read clearer inline than as one-off type aliases.
#![allow(clippy::type_complexity)]

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;
use crate::scoring::{
    self, Components, ConfidenceInputs, ItemScore, Lifecycle, LifecycleInputs, Point,
};

pub const WINDOW_DAYS: i64 = 7;
pub const BASELINE_DAYS: i64 = 90;
/// A new trend-score row at most this often per cluster (the latest topic row is always refreshed).
pub const HISTORY_EVERY_MINUTES: i64 = 60;
/// Lifecycle is re-evaluated at most this often, so hysteresis spans real time.
pub const LIFECYCLE_EVERY_HOURS: i64 = 6;

#[derive(sqlx::FromRow, Clone)]
pub(crate) struct ItemRow {
    pub(crate) id: Uuid,
    pub(crate) platform: String,
    pub(crate) format: Option<String>,
    pub(crate) creator_id: Option<Uuid>,
    pub(crate) published_at: Option<DateTime<Utc>>,
    pub(crate) connector: String,
    pub(crate) reliability: f64,
    pub(crate) brand_id: Option<Uuid>,
    pub(crate) synthetic: bool,
    pub(crate) title: Option<String>,
    pub(crate) canonical_url: String,
    pub(crate) last_seen_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct SnapRow {
    content_item_id: Uuid,
    captured_at: DateTime<Utc>,
    views: Option<i64>,
    corrected: bool,
}

#[derive(sqlx::FromRow)]
pub(crate) struct TopicLink {
    pub(crate) content_item_id: Uuid,
    pub(crate) cluster_id: Uuid,
    pub(crate) relevance: Option<f64>,
}

#[derive(sqlx::FromRow)]
struct ClusterRow {
    id: Uuid,
    name: String,
    dedup_key: String,
    lifecycle: String,
    lifecycle_pending: Option<String>,
    lifecycle_streak: i32,
    lifecycle_evaluated_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

fn hours(a: DateTime<Utc>, b: DateTime<Utc>) -> f64 {
    (b - a).num_milliseconds() as f64 / 3_600_000.0
}

fn long_form(format: Option<&str>) -> bool {
    matches!(format, Some("long" | "article"))
}

/// Score every item of one workspace: the scoring view, keyed by item id.
pub(crate) fn score_items(
    items: &[ItemRow],
    snaps: &HashMap<Uuid, Vec<Point>>,
    now: DateTime<Utc>,
) -> HashMap<Uuid, ItemScore> {
    let empty = Vec::new();
    let mut by_creator: HashMap<(Uuid, bool), Vec<&ItemRow>> = HashMap::new();
    for it in items {
        if let Some(c) = it.creator_id {
            by_creator
                .entry((c, long_form(it.format.as_deref())))
                .or_default()
                .push(it);
        }
    }
    items
        .iter()
        .map(|it| {
            let comps: Vec<(Vec<Point>, Option<DateTime<Utc>>)> = it
                .creator_id
                .and_then(|c| by_creator.get(&(c, long_form(it.format.as_deref()))))
                .map(|v| {
                    v.iter()
                        .filter(|o| o.id != it.id)
                        .map(|o| {
                            (
                                snaps.get(&o.id).cloned().unwrap_or_default(),
                                o.published_at,
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            let pts = snaps.get(&it.id).unwrap_or(&empty);
            (
                it.id,
                scoring::score_item(pts, it.published_at, &comps, now),
            )
        })
        .collect()
}

/// Velocity percentile of each in-window item within its cohort:
/// (platform, format) when large enough, else (platform).
pub(crate) fn velocity_percentiles(
    window: &[&ItemRow],
    scores: &HashMap<Uuid, ItemScore>,
) -> HashMap<Uuid, (f64, &'static str)> {
    let mut by_fmt: HashMap<(String, String), Vec<f64>> = HashMap::new();
    let mut by_plat: HashMap<String, Vec<f64>> = HashMap::new();
    for it in window {
        if let Some(lv) = scores.get(&it.id).and_then(|s| s.log_velocity) {
            by_fmt
                .entry((it.platform.clone(), it.format.clone().unwrap_or_default()))
                .or_default()
                .push(lv);
            by_plat.entry(it.platform.clone()).or_default().push(lv);
        }
    }
    let mut out = HashMap::new();
    for it in window {
        let Some(lv) = scores.get(&it.id).and_then(|s| s.log_velocity) else {
            continue;
        };
        let fmt = &by_fmt[&(it.platform.clone(), it.format.clone().unwrap_or_default())];
        let (cohort, kind) = if fmt.len() >= scoring::MIN_COHORT_N {
            (fmt, "format")
        } else {
            (&by_plat[&it.platform], "platform")
        };
        if let Some(p) = scoring::percentile_rank(lv, cohort) {
            out.insert(it.id, (p, kind));
        }
    }
    out
}

/// Components, score and confidence of one (cluster, creator, platform) group (plan §7.5–7.6).
pub(crate) struct GroupStats<'a> {
    pub n: usize,
    item_scores: Vec<(&'a ItemRow, &'a ItemScore)>,
    pub velocity: Option<f64>,
    accs: Vec<f64>,
    creators: HashSet<Uuid>,
    pub comps: Components,
    pub score: f64,
    pub coverage: f64,
    conf_in: ConfidenceInputs,
    last_seen: DateTime<Utc>,
    pub confidence: f64,
    pub label: &'static str,
}

pub(crate) fn group_stats<'a>(
    members: &[(&'a ItemRow, Option<f64>)],
    scores: &'a HashMap<Uuid, ItemScore>,
    pct: &HashMap<Uuid, (f64, &'static str)>,
    now: DateTime<Utc>,
) -> GroupStats<'a> {
    let n = members.len();
    let item_scores: Vec<(&ItemRow, &ItemScore)> = members
        .iter()
        .filter_map(|(it, _)| scores.get(&it.id).map(|s| (*it, s)))
        .collect();

    // Components (plan §7.5).
    let mut strengths: Vec<(f64, bool)> = item_scores
        .iter()
        .filter_map(|(_, s)| s.strength.map(|x| (x, s.age_matched)))
        .collect();
    strengths.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let top: Vec<(f64, bool)> = strengths.iter().take(3).copied().collect();
    let outlier_strength =
        (!top.is_empty()).then(|| top.iter().map(|x| x.0).sum::<f64>() / top.len() as f64);
    let pcts: Vec<f64> = members
        .iter()
        .filter_map(|(it, _)| pct.get(&it.id).map(|p| p.0))
        .collect();
    let velocity = scoring::median(&pcts);
    let accs: Vec<f64> = item_scores
        .iter()
        .filter_map(|(_, s)| s.acceleration)
        .collect();
    let acceleration = (accs.len() >= 3)
        .then(|| accs.iter().filter(|a| **a > 0.0).count() as f64 / accs.len() as f64);
    let rels: Vec<f64> = members.iter().filter_map(|(_, r)| *r).collect();
    let niche_relevance =
        (!rels.is_empty()).then(|| rels.iter().sum::<f64>() / rels.len() as f64 / 10.0);
    let creators: HashSet<Uuid> = members.iter().filter_map(|(it, _)| it.creator_id).collect();
    let connectors: HashSet<&str> = members
        .iter()
        .map(|(it, _)| it.connector.as_str())
        .collect();
    let cross = scoring::cross_source(creators.len().max(1), connectors.len());
    let ages: Vec<f64> = members
        .iter()
        .filter_map(|(it, _)| it.published_at.map(|p| hours(p, now)))
        .collect();
    let long = members
        .iter()
        .filter(|(it, _)| long_form(it.format.as_deref()))
        .count()
        * 2
        > n;
    let freshness = scoring::median(&ages).map(|a| scoring::freshness(a, long));
    let comps = Components {
        outlier_strength,
        velocity,
        acceleration,
        niche_relevance,
        cross_source: Some(cross),
        freshness,
    };
    let (score, coverage) = scoring::opportunity_score(&comps).unwrap_or((0.0, 0.0));
    let snaps_per: Vec<f64> = item_scores
        .iter()
        .map(|(_, s)| s.snapshots as f64)
        .collect();
    let last_seen = members
        .iter()
        .map(|(it, _)| it.last_seen_at)
        .max()
        .unwrap_or(now);
    let reliability = members.iter().map(|(it, _)| it.reliability).sum::<f64>() / n as f64;
    let conf_in = ConfidenceInputs {
        coverage,
        n_items: n,
        median_snapshots: scoring::median(&snaps_per).unwrap_or(0.0),
        hours_since_collect: hours(last_seen, now),
        mean_reliability: reliability,
        any_unmatched_top: top.iter().any(|x| !x.1),
    };
    let confidence = scoring::confidence(&conf_in);
    let label = scoring::confidence_label(confidence, n, velocity.is_some());
    GroupStats {
        n,
        item_scores,
        velocity,
        accs,
        creators,
        comps,
        score,
        coverage,
        conf_in,
        last_seen,
        confidence,
        label,
    }
}

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
pub struct RecomputeOutcome {
    pub workspaces: usize,
    pub opportunities: usize,
    pub history_rows: usize,
}

/// Recompute the Radar for every workspace that has measured content.
pub async fn recompute_all(
    pool: &PgPool,
    now: DateTime<Utc>,
) -> Result<RecomputeOutcome, ApiError> {
    let ws: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT DISTINCT c.workspace_id FROM content_items c JOIN content_topics t ON t.content_item_id = c.id",
    )
    .fetch_all(pool)
    .await?;
    let mut out = RecomputeOutcome::default();
    for (w,) in ws {
        let (o, h) = recompute(pool, w, now).await?;
        out.workspaces += 1;
        out.opportunities += o;
        out.history_rows += h;
    }
    Ok(out)
}

/// Items, snapshots and topic links of one workspace as they were known at
/// `now` (nothing published, first seen or captured later), so a backtest can
/// replay the past with the same code.
pub(crate) struct Loaded {
    pub(crate) items: Vec<ItemRow>,
    pub(crate) snaps: HashMap<Uuid, Vec<Point>>,
    pub(crate) links: Vec<TopicLink>,
}

pub(crate) async fn load(
    pool: &PgPool,
    ws: Uuid,
    now: DateTime<Utc>,
) -> Result<Option<Loaded>, ApiError> {
    let items: Vec<ItemRow> = sqlx::query_as(
        "SELECT c.id, c.platform, c.format, c.creator_id, c.published_at, s.connector, s.reliability,
                s.brand_id, c.synthetic, c.title, c.canonical_url, c.last_seen_at
           FROM content_items c JOIN sources s ON s.id = c.source_id
          WHERE c.workspace_id = $1 AND (c.published_at IS NULL OR c.published_at > $2)
            AND (c.published_at IS NULL OR c.published_at <= $3)",
    )
    .bind(ws)
    .bind(now - Duration::days(BASELINE_DAYS))
    .bind(now)
    .fetch_all(pool)
    .await?;
    if items.is_empty() {
        return Ok(None);
    }
    let ids: Vec<Uuid> = items.iter().map(|i| i.id).collect();
    let snap_rows: Vec<SnapRow> = sqlx::query_as(
        "SELECT content_item_id, captured_at, views, corrected FROM content_metric_snapshots
          WHERE content_item_id = ANY($1) AND captured_at <= $2 ORDER BY content_item_id, captured_at",
    )
    .bind(&ids)
    .bind(now)
    .fetch_all(pool)
    .await?;
    let mut snaps: HashMap<Uuid, Vec<Point>> = HashMap::new();
    for s in snap_rows {
        snaps.entry(s.content_item_id).or_default().push(Point {
            t: s.captured_at,
            v: s.views,
            corrected: s.corrected,
        });
    }
    let links: Vec<TopicLink> = sqlx::query_as(
        "SELECT content_item_id, cluster_id, relevance FROM content_topics WHERE content_item_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(pool)
    .await?;
    Ok(Some(Loaded {
        items,
        snaps,
        links,
    }))
}

/// Recompute one workspace. Returns (opportunities upserted, trend-score rows written).
pub async fn recompute(
    pool: &PgPool,
    ws: Uuid,
    now: DateTime<Utc>,
) -> Result<(usize, usize), ApiError> {
    let Some(Loaded {
        items,
        snaps,
        links,
    }) = load(pool, ws, now).await?
    else {
        return Ok((0, 0));
    };
    let clusters: Vec<ClusterRow> = sqlx::query_as(
        "SELECT id, name, dedup_key, lifecycle, lifecycle_pending, lifecycle_streak, lifecycle_evaluated_at, created_at
           FROM topic_clusters WHERE workspace_id = $1",
    )
    .bind(ws)
    .fetch_all(pool)
    .await?;
    let clusters: HashMap<Uuid, ClusterRow> = clusters.into_iter().map(|c| (c.id, c)).collect();

    let scores = score_items(&items, &snaps, now);
    let by_id: HashMap<Uuid, &ItemRow> = items.iter().map(|i| (i.id, i)).collect();
    let window_start = now - Duration::days(WINDOW_DAYS);
    let in_window = |it: &ItemRow| {
        it.published_at.is_some_and(|p| p > window_start)
            || it.published_at.is_none() && it.last_seen_at > window_start
    };
    let window: Vec<&ItemRow> = items.iter().filter(|i| in_window(i)).collect();
    let pct = velocity_percentiles(&window, &scores);

    // Group: (cluster, brand, platform) → items in the window, plus all-time
    // counts per cluster for lifecycle.
    let mut groups: BTreeMap<(Uuid, Option<Uuid>, String), Vec<(&ItemRow, Option<f64>)>> =
        BTreeMap::new();
    let mut cluster_items: HashMap<Uuid, Vec<&ItemRow>> = HashMap::new();
    for l in &links {
        let Some(it) = by_id.get(&l.content_item_id) else {
            continue;
        };
        cluster_items.entry(l.cluster_id).or_default().push(it);
        if in_window(it) {
            groups
                .entry((l.cluster_id, it.brand_id, it.platform.clone()))
                .or_default()
                .push((it, l.relevance));
        }
    }

    let mut opportunities = 0;
    let mut history = 0;
    let mut lifecycle_done: HashSet<Uuid> = HashSet::new();
    let mut tx = pool.begin().await?;
    for ((cluster_id, brand_id, platform), members) in groups {
        let Some(cluster) = clusters.get(&cluster_id) else {
            continue;
        };
        let GroupStats {
            n,
            item_scores,
            velocity,
            accs,
            creators,
            comps,
            score,
            coverage,
            conf_in,
            last_seen,
            confidence,
            label,
        } = group_stats(&members, &scores, &pct, now);
        // Lifecycle (once per cluster per pass, plan §7.7).
        let mut lifecycle = Lifecycle::parse(&cluster.lifecycle).unwrap_or(Lifecycle::Insufficient);
        if lifecycle_done.insert(cluster_id)
            && cluster
                .lifecycle_evaluated_at
                .is_none_or(|t| now - t >= Duration::hours(LIFECYCLE_EVERY_HOURS))
        {
            let all = cluster_items.get(&cluster_id).cloned().unwrap_or_default();
            let count_in = |from: i64, to: i64| {
                all.iter()
                    .filter(|it| {
                        it.published_at.is_some_and(|p| {
                            p > now - Duration::days(to) && p <= now - Duration::days(from)
                        })
                    })
                    .count()
            };
            let weekly: Vec<f64> = (0..4)
                .map(|w| count_in(7 * w, 7 * (w + 1)) as f64)
                .collect();
            let mean = weekly.iter().sum::<f64>() / 4.0;
            let cv = (mean > 0.0).then(|| {
                (weekly.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / 4.0).sqrt() / mean
            });
            let prior: Vec<(Value,)> = sqlx::query_as(
                "SELECT components FROM trend_scores WHERE cluster_id=$1 ORDER BY computed_at DESC LIMIT 2",
            )
            .bind(cluster_id)
            .fetch_all(&mut *tx)
            .await?;
            let prior_v: Vec<f64> = prior
                .iter()
                .filter_map(|(c,)| c["velocity"].as_f64())
                .collect();
            let falling = velocity
                .is_some_and(|v| prior_v.len() == 2 && v < prior_v[0] && prior_v[0] < prior_v[1]);
            let first_pub = all.iter().filter_map(|it| it.published_at).min();
            let inputs = LifecycleInputs {
                n_items: n,
                first_seen_days: hours(cluster.created_at.min(first_pub.unwrap_or(now)), now)
                    / 24.0,
                count_rising: count_in(0, 7) > count_in(7, 14),
                median_acc: scoring::median(&accs),
                velocity_pct: velocity,
                falling_two_windows: falling,
                active_days: first_pub.map(|p| hours(p, now) / 24.0).unwrap_or(0.0),
                weekly_cv: cv,
            };
            let candidate = scoring::lifecycle_candidate(&inputs);
            let pending = cluster
                .lifecycle_pending
                .as_deref()
                .and_then(Lifecycle::parse);
            let (state, pending, streak) =
                scoring::apply_hysteresis(lifecycle, pending, cluster.lifecycle_streak, candidate);
            lifecycle = state;
            sqlx::query(
                "UPDATE topic_clusters SET lifecycle=$2, lifecycle_pending=$3, lifecycle_streak=$4,
                        lifecycle_evaluated_at=$5 WHERE id=$1",
            )
            .bind(cluster_id)
            .bind(state.as_str())
            .bind(pending.map(|p| p.as_str()))
            .bind(streak)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }

        let components = json!({
            "outlier_strength": comps.outlier_strength, "velocity": comps.velocity,
            "acceleration": comps.acceleration, "niche_relevance": comps.niche_relevance,
            "cross_source": comps.cross_source, "freshness": comps.freshness,
            "coverage": coverage, "weights": scoring::WEIGHTS,
            "confidence_inputs": conf_in,
            "cohort": members.iter().filter_map(|(it, _)| pct.get(&it.id).map(|p| p.1)).next(),
        });
        // History: one row per cluster/brand/platform per HISTORY_EVERY_MINUTES.
        let recent: Option<(Uuid,)> = sqlx::query_as(
            "SELECT id FROM trend_scores WHERE cluster_id=$1 AND brand_id IS NOT DISTINCT FROM $2 AND platform=$3
               AND computed_at > $4 LIMIT 1",
        )
        .bind(cluster_id)
        .bind(brand_id)
        .bind(&platform)
        .bind(now - Duration::minutes(HISTORY_EVERY_MINUTES))
        .fetch_optional(&mut *tx)
        .await?;
        if recent.is_none() {
            sqlx::query(
                "INSERT INTO trend_scores (id, workspace_id, cluster_id, brand_id, platform, window_start, window_end,
                        score, confidence, confidence_label, coverage, lifecycle, components, n_items, scoring_version,
                        computed_at)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)",
            )
            .bind(Uuid::new_v4())
            .bind(ws)
            .bind(cluster_id)
            .bind(brand_id)
            .bind(&platform)
            .bind(window_start)
            .bind(now)
            .bind((coverage > 0.0).then_some(score))
            .bind(confidence)
            .bind(label)
            .bind(coverage)
            .bind(lifecycle.as_str())
            .bind(&components)
            .bind(n as i32)
            .bind(scoring::SCORING_VERSION)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            history += 1;
        }

        // The opportunity (topics row) needs a creator to belong to.
        let Some(brand_id) = brand_id else { continue };
        let mut evidence: Vec<(&ItemRow, &ItemScore)> = item_scores.clone();
        evidence.sort_by(|a, b| {
            let k = |s: &ItemScore| (s.strength.unwrap_or(-1.0), s.latest_views.unwrap_or(0.0));
            k(b.1).partial_cmp(&k(a.1)).unwrap()
        });
        let sources: Vec<Value> = evidence
            .iter()
            .take(10)
            .map(|(it, s)| {
                json!({
                    "url": it.canonical_url,
                    "title": it.title.clone().unwrap_or_else(|| it.canonical_url.clone()).chars().take(300).collect::<String>(),
                    "source_name": format!("{}:{}", it.connector, it.platform),
                    "published_at": it.published_at,
                    "content_item_id": it.id,
                    "views": s.latest_views, "ratio": s.ratio,
                })
            })
            .collect();
        let explanation = explain(&comps, &evidence, creators.len(), n, label);
        let synthetic = members.iter().any(|(it, _)| it.synthetic);
        sqlx::query(
            "INSERT INTO topics (id, workspace_id, brand_id, title, dedup_key, sources, scores, score, rationale, synthetic,
                                 cluster_id, platform, opportunity_score, confidence, confidence_label, lifecycle,
                                 components, scoring_version, evidence_count, explanation, last_collected_at, measured_at)
             VALUES ($1,$2,$3,$4,$5,$6,'{}'::jsonb,$7,'',$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20)
             ON CONFLICT (workspace_id, brand_id, dedup_key) DO UPDATE SET
                cluster_id=EXCLUDED.cluster_id, platform=EXCLUDED.platform,
                opportunity_score=EXCLUDED.opportunity_score, confidence=EXCLUDED.confidence,
                confidence_label=EXCLUDED.confidence_label, lifecycle=EXCLUDED.lifecycle,
                components=EXCLUDED.components, scoring_version=EXCLUDED.scoring_version,
                evidence_count=EXCLUDED.evidence_count, explanation=EXCLUDED.explanation,
                last_collected_at=EXCLUDED.last_collected_at, measured_at=EXCLUDED.measured_at,
                sources=EXCLUDED.sources, synthetic = topics.synthetic OR EXCLUDED.synthetic, last_seen_at=now()",
        )
        .bind(Uuid::new_v4())
        .bind(ws)
        .bind(brand_id)
        .bind(&cluster.name)
        .bind(&cluster.dedup_key)
        .bind(json!(sources))
        .bind(if coverage > 0.0 { score } else { 0.0 })
        .bind(synthetic)
        .bind(cluster_id)
        .bind(&platform)
        .bind((coverage > 0.0).then_some(score))
        .bind(confidence)
        .bind(label)
        .bind(lifecycle.as_str())
        .bind(&components)
        .bind(scoring::SCORING_VERSION)
        .bind(n as i32)
        .bind(&explanation)
        .bind(last_seen)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        opportunities += 1;
    }
    tx.commit().await?;
    Ok((opportunities, history))
}

/// A one-paragraph, measured explanation. Facts only; no causal claims.
fn explain(
    c: &Components,
    evidence: &[(&ItemRow, &ItemScore)],
    creators: usize,
    n: usize,
    label: &str,
) -> String {
    let mut parts = vec![format!(
        "{n} item{} from {creators} creator{} in the last {WINDOW_DAYS} days",
        if n == 1 { "" } else { "s" },
        if creators == 1 { "" } else { "s" }
    )];
    if let Some((it, s)) = evidence.iter().find(|(_, s)| s.ratio.is_some()) {
        let r = s.ratio.unwrap();
        let at = s
            .matched_age_h
            .map(|h| format!(" at {}", age_label(h)))
            .unwrap_or_else(|| " (lifetime, not age-matched)".into());
        parts.push(format!(
            "top item \"{}\" performed {:.1}× its creator's typical video{at}",
            it.title
                .as_deref()
                .unwrap_or("untitled")
                .chars()
                .take(80)
                .collect::<String>(),
            r
        ));
    }
    if let Some(v) = c.velocity {
        parts.push(format!(
            "median velocity in the {}th percentile of its cohort",
            (v * 100.0).round() as i64
        ));
    }
    if let Some(a) = c.acceleration {
        parts.push(format!(
            "{}% of items still accelerating",
            (a * 100.0).round() as i64
        ));
    }
    let mut s = parts.join("; ");
    s.push_str(&format!(
        ". Confidence: {label}. Performed above baseline is an observation, not a cause."
    ));
    s
}

fn age_label(h: f64) -> String {
    if h >= 48.0 {
        format!("{} days", (h / 24.0).round() as i64)
    } else {
        format!("{} h", h.round() as i64)
    }
}

// ---------------------------------------------------------------- reads

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Opportunity {
    pub id: Uuid,
    pub brand_id: Uuid,
    pub cluster_id: Option<Uuid>,
    pub title: String,
    pub platform: Option<String>,
    pub status: String,
    pub opportunity_score: Option<f64>,
    pub editorial_score: f64,
    pub confidence: Option<f64>,
    pub confidence_label: Option<String>,
    pub lifecycle: Option<String>,
    pub components: Option<Value>,
    pub scoring_version: Option<String>,
    pub evidence_count: i32,
    pub explanation: Option<String>,
    pub angle: Option<String>,
    pub sources: Value,
    pub rationale: String,
    pub synthetic: bool,
    pub last_collected_at: Option<DateTime<Utc>>,
    pub measured_at: Option<DateTime<Utc>>,
    pub discovered_at: DateTime<Utc>,
    /// Older than 48 h since collection (plan §3.4).
    pub stale: bool,
}

const OPP_COLS: &str = "id, brand_id, cluster_id, title, platform, status, opportunity_score, score AS editorial_score,
    confidence, confidence_label, lifecycle, components, scoring_version, evidence_count, explanation, angle, sources,
    rationale, synthetic, last_collected_at, measured_at, discovered_at,
    COALESCE(last_collected_at < now() - interval '48 hours', false) AS stale";

#[derive(Debug, Default, serde::Deserialize)]
pub struct RadarQuery {
    pub brand_id: Option<Uuid>,
    pub platform: Option<String>,
    pub lifecycle: Option<String>,
    pub min_confidence: Option<String>,
    pub status: Option<String>,
    pub measured_only: Option<bool>,
}

pub async fn list(
    pool: &PgPool,
    ctx: &AuthCtx,
    q: &RadarQuery,
) -> Result<Vec<Opportunity>, ApiError> {
    let min_conf = match q.min_confidence.as_deref() {
        None | Some("any") => 0.0,
        Some("low") => 0.0001,
        Some("medium") => 0.4,
        Some("high") => 0.7,
        Some(_) => {
            return Err(ApiError::bad_request(
                "min_confidence must be any, low, medium or high",
            ))
        }
    };
    Ok(sqlx::query_as(&format!(
        "SELECT {OPP_COLS} FROM topics
          WHERE workspace_id=$1 AND ($2::uuid IS NULL OR brand_id=$2) AND ($3::text IS NULL OR platform=$3)
            AND ($4::text IS NULL OR lifecycle=$4) AND COALESCE(confidence, 0) >= $5
            AND ($6::text IS NULL OR status=$6) AND (NOT $7 OR opportunity_score IS NOT NULL)
          ORDER BY opportunity_score DESC NULLS LAST, confidence DESC NULLS LAST, score DESC LIMIT 200"
    ))
    .bind(ctx.workspace_id)
    .bind(q.brand_id)
    .bind(&q.platform)
    .bind(&q.lifecycle)
    .bind(min_conf)
    .bind(q.status.as_deref().or(Some("new")).filter(|s| *s != "all"))
    .bind(q.measured_only.unwrap_or(false))
    .fetch_all(pool)
    .await?)
}

pub async fn get(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Value, ApiError> {
    let opp: Opportunity = sqlx::query_as(&format!(
        "SELECT {OPP_COLS} FROM topics WHERE id=$1 AND workspace_id=$2"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(ApiError::not_found)?;
    let history: Vec<(DateTime<Utc>, Option<f64>, f64, String, String)> = match opp.cluster_id {
        Some(c) => sqlx::query_as(
            "SELECT computed_at, score, confidence, confidence_label, lifecycle FROM trend_scores
              WHERE cluster_id=$1 AND workspace_id=$2 AND brand_id=$3 ORDER BY computed_at DESC LIMIT 60",
        )
        .bind(c)
        .bind(ctx.workspace_id)
        .bind(opp.brand_id)
        .fetch_all(pool)
        .await?,
        None => vec![],
    };
    let briefs: Vec<(Uuid, String, Option<Value>, DateTime<Utc>, Option<bool>)> = sqlx::query_as(
        "SELECT id, status, result, created_at, synthetic FROM analysis_runs
          WHERE subject_type='topic' AND subject_id=$1 AND workspace_id=$2 AND task='opportunity_brief'
          ORDER BY created_at DESC LIMIT 5",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    Ok(json!({
        "opportunity": opp,
        "history": history.into_iter().map(|(t, s, c, l, lc)| json!({"computed_at": t, "score": s, "confidence": c,
            "confidence_label": l, "lifecycle": lc})).collect::<Vec<_>>(),
        "briefs": briefs.into_iter().map(|(id, st, r, t, syn)| json!({"id": id, "status": st, "result": r,
            "created_at": t, "synthetic": syn})).collect::<Vec<_>>(),
    }))
}

#[derive(Debug, Default, serde::Deserialize)]
pub struct OutlierQuery {
    pub brand_id: Option<Uuid>,
    pub platform: Option<String>,
    pub window_days: Option<i64>,
    /// Without it only clear outliers are listed; with it, everything at or above this ratio.
    pub min_ratio: Option<f64>,
    pub min_views: Option<f64>,
    /// A share: 0.005 is 0.5%.
    pub min_engagement: Option<f64>,
    /// Text in the title or description.
    pub q: Option<String>,
    pub tracked: Option<bool>,
    /// A named watchlist.
    pub list: Option<String>,
    /// ratio (default) | views | engagement | recent
    pub sort: Option<String>,
}

/// Items performing unusually well against their creator's baseline (plan §7.3).
pub async fn outliers(
    pool: &PgPool,
    ctx: &AuthCtx,
    q: &OutlierQuery,
    now: DateTime<Utc>,
) -> Result<Vec<Value>, ApiError> {
    let days = q.window_days.unwrap_or(14).clamp(1, 90);
    let sort = q.sort.as_deref().unwrap_or("ratio");
    if !["ratio", "views", "engagement", "recent"].contains(&sort) {
        return Err(ApiError::bad_request(
            "sort must be ratio, views, engagement or recent",
        ));
    }
    let text = q.q.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if text.is_some_and(|t| t.chars().count() > 200) {
        return Err(ApiError::bad_request("q must be at most 200 characters"));
    }
    let items: Vec<ItemRow> = sqlx::query_as(
        "SELECT c.id, c.platform, c.format, c.creator_id, c.published_at, s.connector, s.reliability,
                s.brand_id, c.synthetic, c.title, c.canonical_url, c.last_seen_at
           FROM content_items c JOIN sources s ON s.id = c.source_id
          WHERE c.workspace_id=$1 AND c.published_at > $2 AND c.creator_id IS NOT NULL
            AND ($3::uuid IS NULL OR s.brand_id=$3) AND ($4::text IS NULL OR c.platform=$4)",
    )
    .bind(ctx.workspace_id)
    .bind(now - Duration::days(BASELINE_DAYS))
    .bind(q.brand_id)
    .bind(&q.platform)
    .fetch_all(pool)
    .await?;
    let ids: Vec<Uuid> = items.iter().map(|i| i.id).collect();
    let rows: Vec<SnapRow> = sqlx::query_as(
        "SELECT content_item_id, captured_at, views, corrected FROM content_metric_snapshots
          WHERE content_item_id = ANY($1) ORDER BY content_item_id, captured_at",
    )
    .bind(&ids)
    .fetch_all(pool)
    .await?;
    let mut snaps: HashMap<Uuid, Vec<Point>> = HashMap::new();
    for s in rows {
        snaps.entry(s.content_item_id).or_default().push(Point {
            t: s.captured_at,
            v: s.views,
            corrected: s.corrected,
        });
    }
    // Only the creators and items the filters let through; baselines above still use every item.
    let creators: HashMap<Uuid, (Option<String>, Option<String>)> =
        sqlx::query_as::<_, (Uuid, Option<String>, Option<String>)>(
            "SELECT id, display_name, handle FROM external_creators WHERE workspace_id=$1
                AND (NOT $2 OR tracked) AND ($3::text IS NULL OR $3 = ANY(lists))",
        )
        .bind(ctx.workspace_id)
        .bind(q.tracked.unwrap_or(false))
        .bind(&q.list)
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|(id, n, h)| (id, (n, h)))
        .collect();
    let engagement: HashMap<Uuid, Option<f64>> =
        sqlx::query_as::<_, (Uuid, Option<i64>, Option<i64>, Option<i64>)>(
            "SELECT DISTINCT ON (c.id) c.id, m.views, m.likes, m.comments
               FROM content_items c LEFT JOIN content_metric_snapshots m
                 ON m.content_item_id = c.id AND m.views IS NOT NULL
              WHERE c.id = ANY($1) AND ($2::text IS NULL
                    OR strpos(lower(concat_ws(' ', c.title, c.description)), lower($2)) > 0)
              ORDER BY c.id, m.captured_at DESC NULLS LAST",
        )
        .bind(&ids)
        .bind(text)
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|(id, v, l, c)| (id, scoring::engagement_rate(v, l, c)))
        .collect();
    let scores = score_items(&items, &snaps, now);
    let since = now - Duration::days(days);
    let mut out: Vec<(f64, Value)> = items
        .iter()
        .filter(|it| it.published_at.is_some_and(|p| p > since))
        .filter_map(|it| {
            let s = scores.get(&it.id)?;
            let r = s.ratio?;
            let (name, handle) = creators.get(&it.creator_id?)?;
            let eng = *engagement.get(&it.id)?;
            // A number the platform did not report can not pass a minimum set on it.
            let keep = q.min_ratio.map_or(s.outlier, |m| r >= m)
                && q.min_views.is_none_or(|m| s.latest_views.is_some_and(|v| v >= m))
                && q.min_engagement.is_none_or(|m| eng.is_some_and(|e| e >= m));
            keep.then(|| {
                let key = match sort {
                    "views" => s.latest_views,
                    "engagement" => eng,
                    "recent" => it.published_at.map(|p| p.timestamp() as f64),
                    _ => Some(r),
                };
                (key.unwrap_or(f64::MIN), json!({
                    "content_item_id": it.id, "title": it.title, "url": it.canonical_url, "platform": it.platform,
                    "format": it.format, "published_at": it.published_at, "creator": name, "creator_handle": handle,
                    "score": s, "engagement_rate": eng, "synthetic": it.synthetic,
                    // Views over time for the sparkline; unknown points are left out, never drawn as 0.
                    "series": snaps.get(&it.id).map(|p| p.iter().filter_map(|x| x.v.map(|v| json!([x.t, v]))).collect::<Vec<_>>()).unwrap_or_default(),
                }))
            })
        })
        .collect();
    out.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    Ok(out.into_iter().take(100).map(|x| x.1).collect())
}

pub const VARIABLES: [&str; 7] = [
    "topic",
    "angle",
    "hook_format",
    "story_format",
    "visual_format",
    "visuals",
    "audio",
];

/// A variable's name and text as a person typed them.
pub fn check_variable(name: &str, value: &str) -> Result<(), ApiError> {
    if !VARIABLES.contains(&name) {
        return Err(ApiError::bad_request(format!(
            "variables must be among {VARIABLES:?}"
        )));
    }
    if value.chars().count() > 400 || value.chars().any(char::is_control) {
        return Err(ApiError::bad_request(format!(
            "{name} must be one line of at most 400 characters"
        )));
    }
    Ok(())
}

#[derive(Debug, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Breakdown {
    pub variables: BTreeMap<String, String>,
    #[serde(default)]
    pub why_it_worked: String,
}

/// Save the seven variables a person read from a collected video.
pub async fn save_breakdown(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    mut b: Breakdown,
) -> Result<Breakdown, ApiError> {
    ctx.require_write()?;
    for (k, v) in &mut b.variables {
        *v = v.trim().to_string();
        check_variable(k, v)?;
    }
    b.variables.retain(|_, v| !v.is_empty());
    b.why_it_worked = b.why_it_worked.trim().to_string();
    if b.why_it_worked.chars().count() > 2000 || b.why_it_worked.contains('\0') {
        return Err(ApiError::bad_request(
            "why_it_worked must be at most 2000 characters",
        ));
    }
    let n = sqlx::query(
        "INSERT INTO content_breakdowns (content_item_id, workspace_id, variables, why_it_worked, confirmed_by)
         SELECT id, workspace_id, $3, $4, $5 FROM content_items WHERE id=$1 AND workspace_id=$2
         ON CONFLICT (content_item_id) DO UPDATE SET variables=EXCLUDED.variables,
                why_it_worked=EXCLUDED.why_it_worked, confirmed_by=EXCLUDED.confirmed_by, updated_at=now()",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(json!(b.variables))
    .bind(&b.why_it_worked)
    .bind(ctx.user_id)
    .execute(pool)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ApiError::not_found());
    }
    Ok(b)
}

/// One content item with its metric series and score.
pub async fn content(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    now: DateTime<Utc>,
) -> Result<Value, ApiError> {
    let item: Option<ItemRow> = sqlx::query_as(
        "SELECT c.id, c.platform, c.format, c.creator_id, c.published_at, s.connector, s.reliability,
                s.brand_id, c.synthetic, c.title, c.canonical_url, c.last_seen_at
           FROM content_items c JOIN sources s ON s.id = c.source_id WHERE c.id=$1 AND c.workspace_id=$2",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?;
    let item = item.ok_or_else(ApiError::not_found)?;
    let detail: (Option<String>, Option<i32>, Option<String>, String, DateTime<Utc>, Option<String>) = sqlx::query_as(
        "SELECT c.description, c.duration_seconds, c.language, c.permitted_use, c.first_seen_at, e.display_name
           FROM content_items c LEFT JOIN external_creators e ON e.id = c.creator_id WHERE c.id=$1",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    let series: Vec<(DateTime<Utc>, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>, bool)> = sqlx::query_as(
        "SELECT captured_at, views, likes, comments, shares, saves, corrected FROM content_metric_snapshots
          WHERE content_item_id=$1 ORDER BY captured_at",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    // Score against the creator's comparables.
    let comparables: Vec<ItemRow> = match item.creator_id {
        Some(c) => sqlx::query_as(
            "SELECT c.id, c.platform, c.format, c.creator_id, c.published_at, s.connector, s.reliability,
                    s.brand_id, c.synthetic, c.title, c.canonical_url, c.last_seen_at
               FROM content_items c JOIN sources s ON s.id = c.source_id
              WHERE c.creator_id=$1 AND c.published_at > $2",
        )
        .bind(c)
        .bind(now - Duration::days(BASELINE_DAYS))
        .fetch_all(pool)
        .await?,
        None => vec![item.clone()],
    };
    let ids: Vec<Uuid> = comparables.iter().map(|i| i.id).collect();
    let rows: Vec<SnapRow> = sqlx::query_as(
        "SELECT content_item_id, captured_at, views, corrected FROM content_metric_snapshots
          WHERE content_item_id = ANY($1) ORDER BY content_item_id, captured_at",
    )
    .bind(&ids)
    .fetch_all(pool)
    .await?;
    let mut snaps: HashMap<Uuid, Vec<Point>> = HashMap::new();
    for s in rows {
        snaps.entry(s.content_item_id).or_default().push(Point {
            t: s.captured_at,
            v: s.views,
            corrected: s.corrected,
        });
    }
    let score = score_items(&comparables, &snaps, now).remove(&id);
    let topics: Vec<(Uuid, String, f64)> = sqlx::query_as(
        "SELECT k.id, k.name, t.confidence FROM content_topics t JOIN topic_clusters k ON k.id = t.cluster_id
          WHERE t.content_item_id=$1",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let analysis: Option<(Value, i32, bool)> = sqlx::query_as(
        "SELECT result, prompt_version, synthetic FROM content_analyses WHERE content_item_id=$1
          ORDER BY prompt_version DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let breakdown: Option<(Value, String)> = sqlx::query_as(
        "SELECT variables, why_it_worked FROM content_breakdowns WHERE content_item_id=$1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(json!({
        "id": item.id, "platform": item.platform, "format": item.format, "title": item.title,
        "url": item.canonical_url, "published_at": item.published_at, "connector": item.connector,
        "description": detail.0, "duration_seconds": detail.1, "language": detail.2, "permitted_use": detail.3,
        "first_seen_at": detail.4, "creator": detail.5, "synthetic": item.synthetic,
        "metrics": series.into_iter().map(|(t, v, l, c, sh, sa, corr)| json!({"captured_at": t, "views": v,
            "likes": l, "comments": c, "shares": sh, "saves": sa, "corrected": corr})).collect::<Vec<_>>(),
        "score": score, "scoring_version": scoring::SCORING_VERSION,
        "topics": topics.into_iter().map(|(i, n, c)| json!({"id": i, "name": n, "confidence": c})).collect::<Vec<_>>(),
        "analysis": analysis.map(|(r, v, syn)| json!({"result": r, "prompt_version": v, "synthetic": syn})),
        "breakdown": breakdown.map(|(v, w)| json!({"variables": v, "why_it_worked": w})),
    }))
}

pub async fn clusters(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<Value>, ApiError> {
    let rows: Vec<(Uuid, String, String, DateTime<Utc>, i64)> = sqlx::query_as(
        "SELECT k.id, k.name, k.lifecycle, k.created_at, count(t.content_item_id)
           FROM topic_clusters k LEFT JOIN content_topics t ON t.cluster_id = k.id
          WHERE k.workspace_id=$1 GROUP BY k.id ORDER BY count(t.content_item_id) DESC LIMIT 300",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, lc, created, n)| json!({"id": id, "name": name, "lifecycle": lc, "created_at": created, "items": n}))
        .collect())
}

/// Public view of an item for retrieval and evidence packs.
#[derive(Debug, Clone, Serialize)]
pub struct ScoredItem {
    pub id: Uuid,
    pub platform: String,
    pub format: Option<String>,
    pub creator_id: Option<Uuid>,
    pub published_at: Option<DateTime<Utc>>,
    pub title: Option<String>,
    pub url: String,
    pub connector: String,
    pub synthetic: bool,
    pub score: ItemScore,
}

/// Score the workspace's recent items (with their creators' comparables) and
/// return those in `ids`.
pub async fn scored_items(
    pool: &PgPool,
    ws: Uuid,
    ids: &[Uuid],
    now: DateTime<Utc>,
) -> Result<HashMap<Uuid, ScoredItem>, ApiError> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let items: Vec<ItemRow> = sqlx::query_as(
        "SELECT c.id, c.platform, c.format, c.creator_id, c.published_at, s.connector, s.reliability,
                s.brand_id, c.synthetic, c.title, c.canonical_url, c.last_seen_at
           FROM content_items c JOIN sources s ON s.id = c.source_id
          WHERE c.workspace_id=$1 AND (c.id = ANY($2) OR c.creator_id IN
                (SELECT creator_id FROM content_items WHERE id = ANY($2) AND creator_id IS NOT NULL))
            AND (c.id = ANY($2) OR c.published_at > $3)",
    )
    .bind(ws)
    .bind(ids)
    .bind(now - Duration::days(BASELINE_DAYS))
    .fetch_all(pool)
    .await?;
    let all: Vec<Uuid> = items.iter().map(|i| i.id).collect();
    let rows: Vec<SnapRow> = sqlx::query_as(
        "SELECT content_item_id, captured_at, views, corrected FROM content_metric_snapshots
          WHERE content_item_id = ANY($1) ORDER BY content_item_id, captured_at",
    )
    .bind(&all)
    .fetch_all(pool)
    .await?;
    let mut snaps: HashMap<Uuid, Vec<Point>> = HashMap::new();
    for s in rows {
        snaps.entry(s.content_item_id).or_default().push(Point {
            t: s.captured_at,
            v: s.views,
            corrected: s.corrected,
        });
    }
    let mut scores = score_items(&items, &snaps, now);
    let want: HashSet<Uuid> = ids.iter().copied().collect();
    Ok(items
        .into_iter()
        .filter(|i| want.contains(&i.id))
        .filter_map(|i| {
            let score = scores.remove(&i.id)?;
            Some((
                i.id,
                ScoredItem {
                    id: i.id,
                    platform: i.platform,
                    format: i.format,
                    creator_id: i.creator_id,
                    published_at: i.published_at,
                    title: i.title,
                    url: i.canonical_url,
                    connector: i.connector,
                    synthetic: i.synthetic,
                    score,
                },
            ))
        })
        .collect())
}

/// One cluster: its trend-score history across creators and platforms.
pub async fn cluster(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Value, ApiError> {
    let row: Option<(Uuid, String, String, DateTime<Utc>, i64)> = sqlx::query_as(
        "SELECT k.id, k.name, k.lifecycle, k.created_at,
                (SELECT count(*) FROM content_topics t WHERE t.cluster_id = k.id)
           FROM topic_clusters k WHERE k.id=$1 AND k.workspace_id=$2",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?;
    let (id, name, lifecycle, created_at, items) = row.ok_or_else(ApiError::not_found)?;
    let history: Vec<(DateTime<Utc>, Option<Uuid>, String, Option<f64>, String, String, i32)> = sqlx::query_as(
        "SELECT computed_at, brand_id, platform, score, confidence_label, lifecycle, n_items FROM trend_scores
          WHERE cluster_id=$1 AND workspace_id=$2 ORDER BY computed_at DESC LIMIT 200",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let opportunities: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT id, brand_id, status FROM topics WHERE cluster_id=$1 AND workspace_id=$2",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    Ok(json!({
        "id": id, "name": name, "lifecycle": lifecycle, "created_at": created_at, "items": items,
        "history": history.into_iter().map(|(t, b, p, s, c, l, n)| json!({"computed_at": t, "brand_id": b,
            "platform": p, "score": s, "confidence_label": c, "lifecycle": l, "n_items": n})).collect::<Vec<_>>(),
        "opportunities": opportunities.into_iter().map(|(i, b, st)| json!({"id": i, "brand_id": b, "status": st}))
            .collect::<Vec<_>>(),
    }))
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanIn {
    pub slot_date: chrono::NaiveDate,
}

/// Put an opportunity on the calendar (plan §3.4 "Plan").
pub async fn plan(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    p: PlanIn,
    now: DateTime<Utc>,
) -> Result<Value, ApiError> {
    ctx.require_write()?;
    let today = (now + Duration::minutes(330)).date_naive(); // IST
    if p.slot_date < today || p.slot_date > today + Duration::days(92) {
        return Err(ApiError::bad_request(
            "slot_date must be today (IST) or within the next 92 days",
        ));
    }
    let mut tx = pool.begin().await?;
    let t: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT brand_id, status FROM topics WHERE id=$1 AND workspace_id=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (brand, status) = t.ok_or_else(ApiError::not_found)?;
    if status != "new" {
        return Err(ApiError::conflict(
            "not_new",
            format!("this opportunity is already {status}"),
        ));
    }
    let entry = Uuid::new_v4();
    let r = sqlx::query(
        "INSERT INTO calendar_entries (id, workspace_id, brand_id, topic_id, slot_date, planned_by)
         VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING",
    )
    .bind(entry)
    .bind(ctx.workspace_id)
    .bind(brand)
    .bind(id)
    .bind(p.slot_date)
    .bind(format!("user:{}", ctx.user_id))
    .execute(&mut *tx)
    .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::conflict(
            "slot_taken",
            "that day already has a planned video for this creator",
        ));
    }
    sqlx::query("UPDATE topics SET status='planned' WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(json!({"calendar_entry_id": entry, "slot_date": p.slot_date}))
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportIn {
    pub reason: String,
}

/// "Report bad data" on an opportunity or item; kept for a person to review.
pub async fn report(
    pool: &PgPool,
    ctx: &AuthCtx,
    subject_type: &str,
    id: Uuid,
    r: ReportIn,
) -> Result<Value, ApiError> {
    let reason = r.reason.trim();
    if !(3..=1000).contains(&reason.chars().count()) {
        return Err(ApiError::bad_request("reason must be 3–1000 characters"));
    }
    let table = if subject_type == "topic" {
        "topics"
    } else {
        "content_items"
    };
    let ok: Option<(Uuid,)> = sqlx::query_as(&format!(
        "SELECT id FROM {table} WHERE id=$1 AND workspace_id=$2"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?;
    ok.ok_or_else(ApiError::not_found)?;
    let rid = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO data_reports (id, workspace_id, subject_type, subject_id, reason, created_by) VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(rid)
    .bind(ctx.workspace_id)
    .bind(subject_type)
    .bind(id)
    .bind(reason)
    .bind(ctx.user_id)
    .execute(pool)
    .await?;
    Ok(json!({"id": rid, "status": "received"}))
}
