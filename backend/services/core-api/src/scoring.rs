//! Slice VI2 (ADR 0015): deterministic trend and outlier scoring, version
//! `opp-v1`. Pure functions only: no I/O, no clock. Every stored score records
//! `SCORING_VERSION` and its components so any number shown can be explained
//! and reproduced. A missing input is `None` and is never treated as zero.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const SCORING_VERSION: &str = "opp-v1";
/// Pairs closer than this are dropped from velocity (noise dominates).
pub const MIN_PAIR_MINUTES: i64 = 30;
/// Standard ages for age-matched comparison (hours).
pub const STANDARD_AGES_H: [f64; 3] = [24.0, 72.0, 168.0];
pub const MIN_BASELINE_N: usize = 5;
pub const MIN_COHORT_N: usize = 20;
/// log2 of the outlier ratio is capped here (32×).
pub const OUTLIER_CAP_LOG2: f64 = 5.0;

/// opp-v1 component weights (plan §7.5). Configurable only by a new version.
pub const WEIGHTS: Weights = Weights {
    outlier_strength: 0.30,
    velocity: 0.25,
    acceleration: 0.15,
    niche_relevance: 0.15,
    cross_source: 0.10,
    freshness: 0.05,
};

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Weights {
    pub outlier_strength: f64,
    pub velocity: f64,
    pub acceleration: f64,
    pub niche_relevance: f64,
    pub cross_source: f64,
    pub freshness: f64,
}

/// One stored observation of a metric.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub t: DateTime<Utc>,
    pub v: Option<i64>,
    pub corrected: bool,
}

fn hours(a: DateTime<Utc>, b: DateTime<Utc>) -> f64 {
    (b - a).num_milliseconds() as f64 / 3_600_000.0
}

/// §7.1: time-ordered, known, uncorrected values; pairs under 30 min apart
/// keep only the earlier point.
pub fn clean(points: &[Point]) -> Vec<(DateTime<Utc>, f64)> {
    let mut ps: Vec<&Point> = points
        .iter()
        .filter(|p| p.v.is_some() && !p.corrected)
        .collect();
    ps.sort_by_key(|p| p.t);
    let mut out: Vec<(DateTime<Utc>, f64)> = Vec::with_capacity(ps.len());
    for p in ps {
        if let Some((last, _)) = out.last() {
            if (p.t - *last).num_minutes() < MIN_PAIR_MINUTES {
                continue;
            }
        }
        out.push((p.t, p.v.unwrap() as f64));
    }
    out
}

/// §7.2 log-velocity between consecutive points: ln(1 + Δv / Δh), at the end time.
/// A decrease counts as zero growth (corrections are already removed).
pub fn log_velocities(series: &[(DateTime<Utc>, f64)]) -> Vec<(DateTime<Utc>, f64)> {
    series
        .windows(2)
        .map(|w| {
            let dh = hours(w[0].0, w[1].0);
            (w[1].0, (1.0 + (w[1].1 - w[0].1).max(0.0) / dh).ln())
        })
        .collect()
}

/// Latest log-velocity, or None with fewer than two points.
pub fn latest_log_velocity(series: &[(DateTime<Utc>, f64)]) -> Option<f64> {
    log_velocities(series).last().map(|x| x.1)
}

/// §7.2 scale-free acceleration from the last three points, per hour.
pub fn acceleration(series: &[(DateTime<Utc>, f64)]) -> Option<f64> {
    if series.len() < 3 {
        return None;
    }
    let n = series.len();
    let lv = log_velocities(&series[n - 3..]);
    let span = hours(series[n - 3].0, series[n - 1].0) / 2.0;
    (span > 0.0).then(|| (lv[1].1 - lv[0].1) / span)
}

/// §7.2 views at a standard age, interpolated linearly in ln(age) between the
/// two points that bracket it. No extrapolation.
pub fn value_at_age(
    series: &[(DateTime<Utc>, f64)],
    published: DateTime<Utc>,
    age_h: f64,
) -> Option<f64> {
    let aged: Vec<(f64, f64)> = series
        .iter()
        .map(|(t, v)| (hours(published, *t).max(1.0 / 60.0), *v))
        .collect();
    if let Some((_, v)) = aged.iter().find(|(a, _)| (a - age_h).abs() < 1e-9) {
        return Some(*v);
    }
    aged.windows(2)
        .find(|w| w[0].0 < age_h && age_h < w[1].0)
        .map(|w| {
            let (a1, v1) = w[0];
            let (a2, v2) = w[1];
            let f = (age_h.ln() - a1.ln()) / (a2.ln() - a1.ln());
            v1 + f * (v2 - v1)
        })
}

/// The largest standard age the item has reached and that its series brackets.
pub fn matched_age(
    series: &[(DateTime<Utc>, f64)],
    published: DateTime<Utc>,
) -> Option<(f64, f64)> {
    STANDARD_AGES_H
        .iter()
        .rev()
        .find_map(|a| value_at_age(series, published, *a).map(|v| (*a, v)))
}

pub fn engagement_rate(
    views: Option<i64>,
    likes: Option<i64>,
    comments: Option<i64>,
) -> Option<f64> {
    let (v, l, c) = (views?, likes?, comments?);
    (v >= 100).then(|| (l + c) as f64 / v as f64)
}

pub fn median(xs: &[f64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    let mut s: Vec<f64> = xs.iter().copied().filter(|x| x.is_finite()).collect();
    if s.is_empty() {
        return None;
    }
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let m = s.len() / 2;
    Some(if s.len() % 2 == 1 {
        s[m]
    } else {
        (s[m - 1] + s[m]) / 2.0
    })
}

/// §7.3 creator baseline: median of comparable items, None below the minimum sample.
pub fn baseline(comparables: &[f64], min_n: usize) -> Option<f64> {
    (comparables.len() >= min_n)
        .then(|| median(comparables))
        .flatten()
}

/// §7.3 outlier ratio with a scale-aware epsilon.
pub fn outlier_ratio(value: f64, baseline: f64) -> f64 {
    let eps = (0.01 * baseline).max(10.0);
    (value + eps) / (baseline + eps)
}

/// §7.3 strength in 0..=1: log2 of the ratio, floored at 0, capped at 32×.
pub fn outlier_strength(ratio: f64) -> f64 {
    (ratio.log2().clamp(0.0, OUTLIER_CAP_LOG2)) / OUTLIER_CAP_LOG2
}

/// §7.3 robust z of ln(value+1) against ln(comparable+1); None when MAD is 0.
pub fn robust_z(value: f64, comparables: &[f64]) -> Option<f64> {
    let logs: Vec<f64> = comparables.iter().map(|c| (c + 1.0).ln()).collect();
    let med = median(&logs)?;
    let dev: Vec<f64> = logs.iter().map(|l| (l - med).abs()).collect();
    let mad = median(&dev)? * 1.4826;
    (mad > 1e-9).then(|| ((value + 1.0).ln() - med) / mad)
}

/// An item counts as an outlier only when it is both large and unusual.
pub fn is_outlier(ratio: f64, z: Option<f64>) -> bool {
    ratio >= 2.0 && z.is_none_or(|z| z >= 2.0)
}

/// §7.4 mid-rank percentile of `x` within `cohort` (0..=1).
pub fn percentile_rank(x: f64, cohort: &[f64]) -> Option<f64> {
    if cohort.is_empty() {
        return None;
    }
    let below = cohort.iter().filter(|c| **c < x).count() as f64;
    let equal = cohort.iter().filter(|c| **c == x).count() as f64;
    Some((below + 0.5 * equal) / cohort.len() as f64)
}

/// The scoring view of one content item, computed from its snapshots.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ItemScore {
    pub latest_views: Option<f64>,
    pub log_velocity: Option<f64>,
    pub acceleration: Option<f64>,
    pub matched_age_h: Option<f64>,
    pub baseline: Option<f64>,
    pub ratio: Option<f64>,
    pub strength: Option<f64>,
    pub z: Option<f64>,
    pub age_matched: bool,
    pub outlier: bool,
    pub snapshots: usize,
}

/// §7.3 score one item against its creator's comparable items. `comparables`
/// is a list of (series, published_at) for the same creator and format.
pub fn score_item(
    points: &[Point],
    published: Option<DateTime<Utc>>,
    comparables: &[(Vec<Point>, Option<DateTime<Utc>>)],
    now: DateTime<Utc>,
) -> ItemScore {
    let series = clean(points);
    let latest = series.last().map(|x| x.1);
    let mut s = ItemScore {
        latest_views: latest,
        log_velocity: latest_log_velocity(&series),
        acceleration: acceleration(&series),
        matched_age_h: None,
        baseline: None,
        ratio: None,
        strength: None,
        z: None,
        age_matched: false,
        outlier: false,
        snapshots: series.len(),
    };
    let Some(p) = published else { return s };
    let comp: Vec<_> = comparables
        .iter()
        .filter_map(|(pts, pb)| Some((clean(pts), (*pb)?)))
        .collect();
    // Age-matched first: the largest standard age this item brackets that
    // enough comparables also bracket.
    if let Some((age, value)) = STANDARD_AGES_H
        .iter()
        .rev()
        .find_map(|a| value_at_age(&series, p, *a).map(|v| (*a, v)))
    {
        let vals: Vec<f64> = comp
            .iter()
            .filter_map(|(ser, pb)| value_at_age(ser, *pb, age))
            .collect();
        if let Some(b) = baseline(&vals, MIN_BASELINE_N) {
            s.matched_age_h = Some(age);
            s.baseline = Some(b);
            s.ratio = Some(outlier_ratio(value, b));
            s.z = robust_z(value, &vals);
            s.age_matched = true;
        }
    }
    // Fallback: lifetime views when older than 7 days, against comparables older than 7 days.
    if s.baseline.is_none() && hours(p, now) >= 168.0 {
        if let Some(value) = latest {
            let vals: Vec<f64> = comp
                .iter()
                .filter(|(_, pb)| hours(*pb, now) >= 168.0)
                .filter_map(|(ser, _)| ser.last().map(|x| x.1))
                .collect();
            if let Some(b) = baseline(&vals, MIN_BASELINE_N) {
                s.baseline = Some(b);
                s.ratio = Some(outlier_ratio(value, b));
                s.z = robust_z(value, &vals);
            }
        }
    }
    if let Some(r) = s.ratio {
        s.strength = Some(outlier_strength(r));
        s.outlier = is_outlier(r, s.z);
    }
    s
}

/// The six opportunity components, each in 0..=1 when known.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct Components {
    pub outlier_strength: Option<f64>,
    pub velocity: Option<f64>,
    pub acceleration: Option<f64>,
    pub niche_relevance: Option<f64>,
    pub cross_source: Option<f64>,
    pub freshness: Option<f64>,
}

/// §7.5 weighted score 0..=100 over the known components only, and the
/// coverage (sum of the weights that were known). None when nothing is known.
pub fn opportunity_score(c: &Components) -> Option<(f64, f64)> {
    let w = WEIGHTS;
    let parts = [
        (c.outlier_strength, w.outlier_strength),
        (c.velocity, w.velocity),
        (c.acceleration, w.acceleration),
        (c.niche_relevance, w.niche_relevance),
        (c.cross_source, w.cross_source),
        (c.freshness, w.freshness),
    ];
    let known: Vec<(f64, f64)> = parts
        .iter()
        .filter_map(|(v, w)| v.filter(|x| x.is_finite()).map(|x| (x.clamp(0.0, 1.0), *w)))
        .collect();
    let coverage: f64 = known.iter().map(|(_, w)| w).sum();
    (coverage > 0.0).then(|| {
        let s = known.iter().map(|(v, w)| v * w).sum::<f64>() / coverage * 100.0;
        (
            (s * 10.0).round() / 10.0,
            (coverage * 1000.0).round() / 1000.0,
        )
    })
}

/// §7.5 cross-source confirmation from distinct creators and providers.
pub fn cross_source(distinct_creators: usize, distinct_providers: usize) -> f64 {
    ((distinct_creators + distinct_providers) as f64 - 2.0).clamp(0.0, 4.0) / 4.0
}

/// §7.5 freshness: exp(−median age / τ), τ = 72 h short-form, 336 h long-form.
pub fn freshness(median_age_h: f64, long_form: bool) -> f64 {
    let tau = if long_form { 336.0 } else { 72.0 };
    (-median_age_h.max(0.0) / tau).exp()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct ConfidenceInputs {
    pub coverage: f64,
    pub n_items: usize,
    pub median_snapshots: f64,
    pub hours_since_collect: f64,
    pub mean_reliability: f64,
    pub any_unmatched_top: bool,
}

/// §7.6 confidence in 0..=1.
pub fn confidence(i: &ConfidenceInputs) -> f64 {
    let f_n = 1.0 - (-(i.n_items as f64) / 5.0).exp();
    let f_snap = (i.median_snapshots / 3.0).clamp(0.0, 1.0);
    let f_rec = (-i.hours_since_collect.max(0.0) / 48.0).exp();
    let f_src = i.mean_reliability.clamp(0.0, 1.0);
    let f_age = if i.any_unmatched_top { 0.8 } else { 1.0 };
    let c = i.coverage.clamp(0.0, 1.0) * f_n * f_snap * f_rec * f_src * f_age;
    (c * 1000.0).round() / 1000.0
}

pub fn confidence_label(c: f64, n_items: usize, has_velocity: bool) -> &'static str {
    if n_items < 3 || !has_velocity {
        "insufficient"
    } else if c >= 0.7 {
        "high"
    } else if c >= 0.4 {
        "medium"
    } else {
        "low"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lifecycle {
    Insufficient,
    Emerging,
    Accelerating,
    Peaking,
    Declining,
    Evergreen,
}

impl Lifecycle {
    pub fn as_str(self) -> &'static str {
        match self {
            Lifecycle::Insufficient => "insufficient",
            Lifecycle::Emerging => "emerging",
            Lifecycle::Accelerating => "accelerating",
            Lifecycle::Peaking => "peaking",
            Lifecycle::Declining => "declining",
            Lifecycle::Evergreen => "evergreen",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "insufficient" => Lifecycle::Insufficient,
            "emerging" => Lifecycle::Emerging,
            "accelerating" => Lifecycle::Accelerating,
            "peaking" => Lifecycle::Peaking,
            "declining" => Lifecycle::Declining,
            "evergreen" => Lifecycle::Evergreen,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct LifecycleInputs {
    pub n_items: usize,
    pub first_seen_days: f64,
    pub count_rising: bool,
    pub median_acc: Option<f64>,
    pub velocity_pct: Option<f64>,
    pub falling_two_windows: bool,
    pub active_days: f64,
    pub weekly_cv: Option<f64>,
}

/// §7.7 the state these inputs point to (first matching rule wins).
pub fn lifecycle_candidate(i: &LifecycleInputs) -> Lifecycle {
    let Some(vp) = i.velocity_pct else {
        return Lifecycle::Insufficient;
    };
    if i.n_items < 3 {
        return Lifecycle::Insufficient;
    }
    let acc = i.median_acc.unwrap_or(0.0);
    if i.first_seen_days <= 7.0 && i.count_rising && acc > 0.0 {
        Lifecycle::Emerging
    } else if vp >= 0.70 && acc > 0.0 {
        Lifecycle::Accelerating
    } else if vp >= 0.70 {
        Lifecycle::Peaking
    } else if vp < 0.40 && i.falling_two_windows {
        Lifecycle::Declining
    } else if i.active_days >= 28.0 && i.weekly_cv.is_some_and(|cv| cv < 0.5) {
        Lifecycle::Evergreen
    } else if vp < 0.40 {
        Lifecycle::Declining
    } else {
        Lifecycle::Peaking
    }
}

/// §7.7 hysteresis: a new state is adopted after winning two evaluations in a
/// row; `insufficient` applies at once. Returns (state, pending, streak).
pub fn apply_hysteresis(
    current: Lifecycle,
    pending: Option<Lifecycle>,
    streak: i32,
    candidate: Lifecycle,
) -> (Lifecycle, Option<Lifecycle>, i32) {
    if candidate == current {
        return (current, None, 0);
    }
    if candidate == Lifecycle::Insufficient || current == Lifecycle::Insufficient {
        return (candidate, None, 0);
    }
    let streak = if pending == Some(candidate) {
        streak + 1
    } else {
        1
    };
    if streak >= 2 {
        (candidate, None, 0)
    } else {
        (current, Some(candidate), streak)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn t0() -> DateTime<Utc> {
        "2026-12-01T00:00:00Z".parse().unwrap()
    }
    fn pt(h: f64, v: i64) -> Point {
        Point {
            t: t0() + Duration::milliseconds((h * 3_600_000.0) as i64),
            v: Some(v),
            corrected: false,
        }
    }
    /// A saturating curve L·(1 − e^(−age/30)) sampled at the given hours.
    fn curve(l: f64, hs: &[f64]) -> Vec<Point> {
        hs.iter()
            .map(|h| pt(*h, (l * (1.0 - (-h / 30.0_f64).exp())) as i64))
            .collect()
    }
    const HS: [f64; 5] = [1.0, 6.0, 24.0, 72.0, 168.0];

    #[test]
    fn cleaning_drops_unknowns_corrections_and_close_pairs_with_irregular_spacing() {
        let mut pts = vec![pt(5.0, 50), pt(1.0, 10), pt(1.2, 11), pt(3.0, 30)];
        pts.push(Point {
            v: None,
            ..pt(4.0, 0)
        });
        pts.push(Point {
            corrected: true,
            ..pt(4.5, 5)
        });
        let c = clean(&pts);
        let hs: Vec<f64> = c.iter().map(|(t, _)| hours(t0(), *t)).collect();
        assert_eq!(hs, vec![1.0, 3.0, 5.0]);
    }

    #[test]
    fn velocity_and_acceleration_use_actual_elapsed_time() {
        // 100 views/h for 2 h, then 400 views/h over an uneven 0.5 h gap.
        let s = clean(&[pt(0.0, 0), pt(2.0, 200), pt(2.5, 400)]);
        let lv = log_velocities(&s);
        assert!((lv[0].1 - (101.0_f64).ln()).abs() < 1e-9);
        assert!((lv[1].1 - (401.0_f64).ln()).abs() < 1e-9);
        let acc = acceleration(&s).unwrap();
        assert!((acc - ((401.0_f64).ln() - (101.0_f64).ln()) / 1.25).abs() < 1e-9);
        assert!(acceleration(&s[..2]).is_none());
        // A slowing series decelerates.
        let slow = clean(&curve(10_000.0, &[1.0, 24.0, 72.0]));
        assert!(acceleration(&slow).unwrap() < 0.0);
    }

    #[test]
    fn value_at_age_interpolates_in_log_age_and_never_extrapolates() {
        let s = clean(&[pt(6.0, 600), pt(48.0, 4800)]);
        let v = value_at_age(&s, t0(), 24.0).unwrap();
        let f = (24.0_f64.ln() - 6.0_f64.ln()) / (48.0_f64.ln() - 6.0_f64.ln());
        assert!((v - (600.0 + f * 4200.0)).abs() < 1e-6);
        assert_eq!(value_at_age(&s, t0(), 6.0), Some(600.0));
        assert_eq!(value_at_age(&s, t0(), 72.0), None);
        assert_eq!(value_at_age(&s, t0(), 1.0), None);
    }

    #[test]
    fn baseline_needs_a_minimum_sample_and_outlier_strength_is_capped() {
        assert_eq!(baseline(&[1.0, 2.0, 3.0, 4.0], MIN_BASELINE_N), None);
        assert_eq!(
            baseline(&[5.0, 1.0, 3.0, 2.0, 4.0], MIN_BASELINE_N),
            Some(3.0)
        );
        assert_eq!(outlier_strength(outlier_ratio(1000.0, 1000.0)), 0.0);
        assert_eq!(
            outlier_strength(outlier_ratio(100.0, 1000.0)),
            0.0,
            "underperformers floor at 0"
        );
        assert_eq!(outlier_strength(1e9), 1.0, "capped at 32×");
        assert!((outlier_strength(8.0) - 0.6).abs() < 1e-12);
        // Epsilon keeps tiny baselines from exploding.
        assert!(outlier_ratio(30.0, 0.0) <= 4.0);
    }

    #[test]
    fn planted_outliers_are_found_and_ordinary_items_are_not() {
        let now = t0() + Duration::hours(200);
        let comps: Vec<(Vec<Point>, Option<DateTime<Utc>>)> =
            [9_000.0, 10_000.0, 11_000.0, 9_500.0, 10_500.0, 12_000.0]
                .iter()
                .map(|l| (curve(*l, &HS), Some(t0())))
                .collect();
        let normal = score_item(&curve(10_200.0, &HS), Some(t0()), &comps, now);
        assert!(normal.age_matched && !normal.outlier, "{normal:?}");
        let spike = score_item(&curve(150_000.0, &HS), Some(t0()), &comps, now);
        assert!(spike.outlier && spike.age_matched, "{spike:?}");
        assert!(spike.strength.unwrap() > 0.7);
        assert_eq!(spike.matched_age_h, Some(168.0));
        // Too few comparables: no baseline, no claim.
        let few = score_item(&curve(150_000.0, &HS), Some(t0()), &comps[..3], now);
        assert_eq!((few.baseline, few.outlier), (None, false));
        // No publish time: velocity only.
        let undated = score_item(&curve(150_000.0, &HS), None, &comps, now);
        assert!(undated.log_velocity.is_some() && undated.ratio.is_none());
    }

    #[test]
    fn old_items_without_matched_ages_fall_back_and_say_so() {
        let now = t0() + Duration::hours(400);
        // Each item seen once, late: no bracketing pair at any standard age.
        let comps: Vec<(Vec<Point>, Option<DateTime<Utc>>)> = (0..6)
            .map(|i| (vec![pt(380.0, 10_000 + i * 100)], Some(t0())))
            .collect();
        let s = score_item(&[pt(390.0, 90_000)], Some(t0()), &comps, now);
        assert!(!s.age_matched);
        assert!(s.baseline.is_some() && s.ratio.unwrap() > 8.0);
    }

    #[test]
    fn robust_z_and_percentiles() {
        assert_eq!(robust_z(5.0, &[3.0, 3.0, 3.0]), None, "zero spread: no z");
        let z = robust_z(1_000.0, &[90.0, 100.0, 110.0, 95.0, 105.0]).unwrap();
        assert!(z > 10.0);
        assert_eq!(percentile_rank(5.0, &[]), None);
        assert_eq!(percentile_rank(5.0, &[1.0, 2.0, 3.0, 4.0]), Some(1.0));
        assert_eq!(percentile_rank(2.0, &[1.0, 2.0, 3.0, 4.0]), Some(0.375));
        // One extreme value doesn't compress everyone else (rank-based).
        let mut cohort: Vec<f64> = (1..=20).map(f64::from).collect();
        let before = percentile_rank(10.0, &cohort).unwrap();
        cohort[19] = 1e12;
        assert_eq!(percentile_rank(10.0, &cohort).unwrap(), before);
    }

    #[test]
    fn missing_components_renormalise_and_lower_coverage() {
        let full = Components {
            outlier_strength: Some(1.0),
            velocity: Some(1.0),
            acceleration: Some(1.0),
            niche_relevance: Some(1.0),
            cross_source: Some(1.0),
            freshness: Some(1.0),
        };
        assert_eq!(opportunity_score(&full), Some((100.0, 1.0)));
        let partial = Components {
            acceleration: None,
            cross_source: None,
            ..full
        };
        let (s, cov) = opportunity_score(&partial).unwrap();
        assert_eq!(s, 100.0, "unknown is not zero");
        assert!((cov - 0.75).abs() < 1e-9);
        let zeros = Components {
            outlier_strength: Some(0.0),
            ..Default::default()
        };
        assert_eq!(
            opportunity_score(&zeros),
            Some((0.0, 0.3)),
            "a measured zero is still zero"
        );
        assert_eq!(opportunity_score(&Components::default()), None);
        // Weights sum to 1.
        let w = WEIGHTS;
        let sum = w.outlier_strength
            + w.velocity
            + w.acceleration
            + w.niche_relevance
            + w.cross_source
            + w.freshness;
        assert!((sum - 1.0).abs() < 1e-12);
    }

    #[test]
    fn score_is_monotonic_in_every_component() {
        let base = Components {
            outlier_strength: Some(0.4),
            velocity: Some(0.4),
            acceleration: Some(0.4),
            niche_relevance: Some(0.4),
            cross_source: Some(0.4),
            freshness: Some(0.4),
        };
        let s0 = opportunity_score(&base).unwrap().0;
        for i in 0..6 {
            let mut c = base;
            let f = [
                &mut c.outlier_strength,
                &mut c.velocity,
                &mut c.acceleration,
                &mut c.niche_relevance,
                &mut c.cross_source,
                &mut c.freshness,
            ];
            *f.into_iter().nth(i).unwrap() = Some(0.9);
            assert!(opportunity_score(&c).unwrap().0 > s0, "component {i}");
        }
    }

    #[test]
    fn helpers_for_cross_source_and_freshness() {
        assert_eq!(cross_source(1, 1), 0.0);
        assert_eq!(cross_source(3, 1), 0.5);
        assert_eq!(cross_source(10, 3), 1.0);
        assert_eq!(freshness(0.0, false), 1.0);
        assert!(freshness(72.0, false) < freshness(72.0, true));
    }

    #[test]
    fn confidence_falls_as_evidence_thins() {
        let rich = ConfidenceInputs {
            coverage: 1.0,
            n_items: 20,
            median_snapshots: 5.0,
            hours_since_collect: 1.0,
            mean_reliability: 1.0,
            any_unmatched_top: false,
        };
        let c = confidence(&rich);
        assert!(c > 0.9, "{c}");
        assert_eq!(confidence_label(c, 20, true), "high");
        let mut prev = c;
        for n in (1..20).rev() {
            let cn = confidence(&ConfidenceInputs { n_items: n, ..rich });
            assert!(cn <= prev, "monotonic as items are removed");
            prev = cn;
        }
        assert!(
            confidence(&ConfidenceInputs {
                hours_since_collect: 96.0,
                ..rich
            }) < 0.2,
            "stale data"
        );
        assert!(
            confidence(&ConfidenceInputs {
                any_unmatched_top: true,
                ..rich
            }) < c
        );
        assert_eq!(confidence_label(0.99, 2, true), "insufficient");
        assert_eq!(confidence_label(0.99, 10, false), "insufficient");
        assert_eq!(confidence_label(0.5, 10, true), "medium");
        assert_eq!(confidence_label(0.1, 10, true), "low");
    }

    #[test]
    fn lifecycle_rules_and_hysteresis() {
        let mut i = LifecycleInputs {
            n_items: 6,
            first_seen_days: 3.0,
            count_rising: true,
            median_acc: Some(0.1),
            velocity_pct: Some(0.9),
            ..Default::default()
        };
        assert_eq!(lifecycle_candidate(&i), Lifecycle::Emerging);
        i.first_seen_days = 20.0;
        assert_eq!(lifecycle_candidate(&i), Lifecycle::Accelerating);
        i.median_acc = Some(-0.1);
        assert_eq!(lifecycle_candidate(&i), Lifecycle::Peaking);
        i.velocity_pct = Some(0.2);
        i.falling_two_windows = true;
        assert_eq!(lifecycle_candidate(&i), Lifecycle::Declining);
        i.falling_two_windows = false;
        i.active_days = 40.0;
        i.weekly_cv = Some(0.2);
        assert_eq!(lifecycle_candidate(&i), Lifecycle::Evergreen);
        assert_eq!(
            lifecycle_candidate(&LifecycleInputs { n_items: 2, ..i }),
            Lifecycle::Insufficient
        );
        assert_eq!(
            lifecycle_candidate(&LifecycleInputs {
                velocity_pct: None,
                ..i
            }),
            Lifecycle::Insufficient
        );

        use Lifecycle::*;
        // One flip is not enough; two in a row is.
        let (s, p, k) = apply_hysteresis(Accelerating, None, 0, Peaking);
        assert_eq!((s, p, k), (Accelerating, Some(Peaking), 1));
        let (s, p, k) = apply_hysteresis(s, p, k, Peaking);
        assert_eq!((s, p, k), (Peaking, None, 0));
        // A flicker resets the streak.
        let (s, p, k) = apply_hysteresis(Accelerating, Some(Peaking), 1, Declining);
        assert_eq!((s, p, k), (Accelerating, Some(Declining), 1));
        // Insufficient applies at once, and leaving it does too.
        assert_eq!(
            apply_hysteresis(Peaking, None, 0, Insufficient).0,
            Insufficient
        );
        assert_eq!(
            apply_hysteresis(Insufficient, None, 0, Emerging).0,
            Emerging
        );
        for l in [
            Insufficient,
            Emerging,
            Accelerating,
            Peaking,
            Declining,
            Evergreen,
        ] {
            assert_eq!(Lifecycle::parse(l.as_str()), Some(l));
        }
    }

    #[test]
    fn confidence_never_rises_as_items_are_removed() {
        let mut last = f64::INFINITY;
        for n in (1..=30).rev() {
            let c = confidence(&ConfidenceInputs {
                coverage: 0.9,
                n_items: n,
                median_snapshots: 5.0,
                hours_since_collect: 2.0,
                mean_reliability: 0.8,
                any_unmatched_top: false,
            });
            assert!(c <= last + 1e-12, "n={n}: {c} > {last}");
            last = c;
        }
    }
}
