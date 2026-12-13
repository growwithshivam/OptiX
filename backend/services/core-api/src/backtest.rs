//! VI10 (plan §7.9): backtest `opp-v1` against naive baselines. The Radar is
//! replayed "as of" each past day with the same loader and scoring code (only
//! data published and captured by then), and each group's score is compared
//! with its outcome `horizon` days later: the median cohort velocity
//! percentile of the cluster's items. Correlation, not causation.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::error::ApiError;
use crate::radar::{self, group_stats, load, score_items, velocity_percentiles, ItemRow};
use crate::scoring;

/// An outcome above this percentile counts as a hit (plan §7.9).
pub const HIT: f64 = 0.7;
pub const LABELS: [&str; 4] = ["insufficient", "low", "medium", "high"];

type Key = (Uuid, Option<Uuid>, String);

#[derive(Debug, Clone)]
struct Snapshot {
    score: f64,
    label: &'static str,
    velocity: Option<f64>,
    views: f64,
    median_ratio: Option<f64>,
    n: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Prediction {
    pub as_of: DateTime<Utc>,
    pub cluster_id: Uuid,
    pub score: f64,
    pub label: &'static str,
    pub outcome: f64,
    pub views: f64,
    pub median_ratio: Option<f64>,
    pub n_items: usize,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Metrics {
    pub spearman: Option<f64>,
    pub precision_at_10: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub scoring_version: &'static str,
    pub days: i64,
    pub horizon_days: i64,
    pub predictions: usize,
    pub opp_v1: Metrics,
    pub baselines: BTreeMap<&'static str, Metrics>,
    /// Hit rate per confidence label (None when the label never occurs).
    pub calibration: BTreeMap<&'static str, Option<f64>>,
    pub calibration_monotonic: bool,
    /// How many of (spearman, precision@10, calibration) opp-v1 wins against every baseline.
    pub metrics_won: usize,
    pub note: &'static str,
}

/// Mid-ranks (ties share the average rank).
pub fn ranks(xs: &[f64]) -> Vec<f64> {
    let mut idx: Vec<usize> = (0..xs.len()).collect();
    idx.sort_by(|a, b| xs[*a].partial_cmp(&xs[*b]).unwrap());
    let mut r = vec![0.0; xs.len()];
    let mut i = 0;
    while i < idx.len() {
        let mut j = i;
        while j + 1 < idx.len() && xs[idx[j + 1]] == xs[idx[i]] {
            j += 1;
        }
        for k in i..=j {
            r[idx[k]] = (i + j) as f64 / 2.0 + 1.0;
        }
        i = j + 1;
    }
    r
}

/// Spearman rank correlation; None with fewer than 3 pairs or no variance.
pub fn spearman(xs: &[f64], ys: &[f64]) -> Option<f64> {
    if xs.len() < 3 || xs.len() != ys.len() {
        return None;
    }
    let (rx, ry) = (ranks(xs), ranks(ys));
    let n = rx.len() as f64;
    let (mx, my) = (rx.iter().sum::<f64>() / n, ry.iter().sum::<f64>() / n);
    let cov: f64 = rx.iter().zip(&ry).map(|(a, b)| (a - mx) * (b - my)).sum();
    let vx: f64 = rx.iter().map(|a| (a - mx).powi(2)).sum();
    let vy: f64 = ry.iter().map(|b| (b - my).powi(2)).sum();
    (vx > 0.0 && vy > 0.0).then(|| cov / (vx * vy).sqrt())
}

/// Mean over days of the hit rate among each day's top-k by `key`.
fn precision_at_k(preds: &[Prediction], key: impl Fn(&Prediction) -> f64, k: usize) -> Option<f64> {
    let mut by_day: BTreeMap<DateTime<Utc>, Vec<&Prediction>> = BTreeMap::new();
    for p in preds {
        by_day.entry(p.as_of).or_default().push(p);
    }
    let rates: Vec<f64> = by_day
        .into_values()
        .map(|mut v| {
            v.sort_by(|a, b| key(b).partial_cmp(&key(a)).unwrap());
            let top = &v[..v.len().min(k)];
            top.iter().filter(|p| p.outcome > HIT).count() as f64 / top.len() as f64
        })
        .collect();
    (!rates.is_empty()).then(|| rates.iter().sum::<f64>() / rates.len() as f64)
}

fn metrics(preds: &[Prediction], key: impl Fn(&Prediction) -> f64 + Copy) -> Metrics {
    let xs: Vec<f64> = preds.iter().map(key).collect();
    let ys: Vec<f64> = preds.iter().map(|p| p.outcome).collect();
    Metrics {
        spearman: spearman(&xs, &ys),
        precision_at_10: precision_at_k(preds, key, 10),
    }
}

/// Hit rate per label, and whether it never falls as the label rises.
pub fn calibration(preds: &[Prediction]) -> (BTreeMap<&'static str, Option<f64>>, bool) {
    let mut out = BTreeMap::new();
    let mut seen = Vec::new();
    for l in LABELS {
        let v: Vec<&Prediction> = preds.iter().filter(|p| p.label == l).collect();
        let rate = (!v.is_empty())
            .then(|| v.iter().filter(|p| p.outcome > HIT).count() as f64 / v.len() as f64);
        if let Some(r) = rate {
            seen.push(r);
        }
        out.insert(l, rate);
    }
    let monotonic = seen.windows(2).all(|w| w[1] >= w[0]);
    (out, monotonic)
}

/// Pure scoring of the report from predictions (tested without a database).
pub fn evaluate(preds: &[Prediction], days: i64, horizon_days: i64) -> Report {
    let opp = metrics(preds, |p| p.score);
    let mut baselines = BTreeMap::new();
    baselines.insert("recent_views", metrics(preds, |p| p.views));
    baselines.insert(
        "creator_median_ratio",
        metrics(preds, |p| p.median_ratio.unwrap_or(0.0)),
    );
    baselines.insert("item_count", metrics(preds, |p| p.n_items as f64));
    let (calibration, calibration_monotonic) = calibration(preds);
    // A tie is not a win: opp-v1 must do strictly better than every baseline.
    let beats = |a: Option<f64>, b: Option<f64>| a.is_some() && a > b;
    let mut won = 0;
    if baselines.values().all(|b| beats(opp.spearman, b.spearman)) {
        won += 1;
    }
    if baselines
        .values()
        .all(|b| beats(opp.precision_at_10, b.precision_at_10))
    {
        won += 1;
    }
    if calibration_monotonic && calibration.values().filter(|v| v.is_some()).count() >= 2 {
        won += 1;
    }
    Report {
        scoring_version: scoring::SCORING_VERSION,
        days,
        horizon_days,
        predictions: preds.len(),
        opp_v1: opp,
        baselines,
        calibration,
        calibration_monotonic,
        metrics_won: won,
        note: "Correlation, not causation. A new scoring version ships only after a backtest over ≥ 4 weeks of live \
               data beats the current one on 2 of the 3 metrics.",
    }
}

/// Every (cluster, creator, platform) group as the Radar would have seen it at `as_of`.
async fn snapshot_at(
    pool: &sqlx::PgPool,
    ws: Uuid,
    as_of: DateTime<Utc>,
) -> Result<HashMap<Key, Snapshot>, ApiError> {
    let Some(l) = load(pool, ws, as_of).await? else {
        return Ok(HashMap::new());
    };
    let scores = score_items(&l.items, &l.snaps, as_of);
    let start = as_of - Duration::days(radar::WINDOW_DAYS);
    let in_window = |it: &ItemRow| it.published_at.is_some_and(|p| p > start);
    let window: Vec<&ItemRow> = l.items.iter().filter(|i| in_window(i)).collect();
    let pct = velocity_percentiles(&window, &scores);
    let by_id: HashMap<Uuid, &ItemRow> = l.items.iter().map(|i| (i.id, i)).collect();
    let mut groups: BTreeMap<Key, Vec<(&ItemRow, Option<f64>)>> = BTreeMap::new();
    for link in &l.links {
        if let Some(it) = by_id.get(&link.content_item_id).filter(|it| in_window(it)) {
            groups
                .entry((link.cluster_id, it.brand_id, it.platform.clone()))
                .or_default()
                .push((it, link.relevance));
        }
    }
    Ok(groups
        .into_iter()
        .map(|(k, members)| {
            let st = group_stats(&members, &scores, &pct, as_of);
            let views = members
                .iter()
                .filter_map(|(it, _)| scores.get(&it.id)?.latest_views)
                .sum();
            let ratios: Vec<f64> = members
                .iter()
                .filter_map(|(it, _)| scores.get(&it.id)?.ratio)
                .collect();
            let snap = Snapshot {
                score: if st.coverage > 0.0 { st.score } else { 0.0 },
                label: st.label,
                velocity: st.velocity,
                views,
                median_ratio: scoring::median(&ratios),
                n: st.n,
            };
            (k, snap)
        })
        .collect())
}

/// Replay `days` daily as-of points ending `horizon_days` before `end`.
pub async fn run(
    pool: &sqlx::PgPool,
    ws: Uuid,
    end: DateTime<Utc>,
    days: i64,
    horizon_days: i64,
) -> Result<Report, ApiError> {
    let days = days.clamp(1, 120);
    let horizon_days = horizon_days.clamp(1, 30);
    let mut cache: HashMap<i64, HashMap<Key, Snapshot>> = HashMap::new();
    let mut preds = Vec::new();
    for d in 0..days {
        let back = horizon_days + days - 1 - d;
        let as_of = end - Duration::days(back);
        for b in [back, back - horizon_days] {
            if let std::collections::hash_map::Entry::Vacant(e) = cache.entry(b) {
                e.insert(snapshot_at(pool, ws, end - Duration::days(b)).await?);
            }
        }
        let (now_s, later) = (&cache[&back], &cache[&(back - horizon_days)]);
        for (k, s) in now_s {
            if let Some(outcome) = later.get(k).and_then(|l| l.velocity) {
                preds.push(Prediction {
                    as_of,
                    cluster_id: k.0,
                    score: s.score,
                    label: s.label,
                    outcome,
                    views: s.views,
                    median_ratio: s.median_ratio,
                    n_items: s.n,
                });
            }
        }
    }
    Ok(evaluate(&preds, days, horizon_days))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(day: i64, score: f64, label: &'static str, outcome: f64) -> Prediction {
        Prediction {
            as_of: DateTime::from_timestamp(day * 86_400, 0).unwrap(),
            cluster_id: Uuid::nil(),
            score,
            label,
            outcome,
            views: 100.0 - score,
            median_ratio: Some(1.0),
            n_items: 3,
        }
    }

    #[test]
    fn spearman_and_ranks() {
        assert_eq!(ranks(&[3.0, 1.0, 1.0]), vec![3.0, 1.5, 1.5]);
        assert!(
            (spearman(&[1.0, 2.0, 3.0, 4.0], &[10.0, 20.0, 30.0, 40.0]).unwrap() - 1.0).abs()
                < 1e-9
        );
        assert!(
            (spearman(&[1.0, 2.0, 3.0, 4.0], &[4.0, 3.0, 2.0, 1.0]).unwrap() + 1.0).abs() < 1e-9
        );
        assert_eq!(spearman(&[1.0, 1.0, 1.0], &[1.0, 2.0, 3.0]), None);
    }

    #[test]
    fn a_score_that_orders_outcomes_beats_inverted_baselines() {
        let preds: Vec<Prediction> = (0..12)
            .map(|i| {
                let label = if i < 4 {
                    "low"
                } else if i < 8 {
                    "medium"
                } else {
                    "high"
                };
                p(i % 3, i as f64 * 8.0, label, i as f64 / 12.0)
            })
            .collect();
        let r = evaluate(&preds, 3, 7);
        assert!(r.opp_v1.spearman.unwrap() > 0.9);
        assert!(r.baselines["recent_views"].spearman.unwrap() < 0.0);
        assert!(r.calibration_monotonic);
        assert_eq!(r.calibration["insufficient"], None);
        assert!(r.metrics_won >= 2, "{r:?}");
    }

    #[test]
    fn calibration_that_falls_is_flagged() {
        let preds = vec![
            p(0, 1.0, "low", 0.9),
            p(0, 2.0, "high", 0.1),
            p(0, 3.0, "high", 0.2),
        ];
        assert!(!calibration(&preds).1);
    }
}
