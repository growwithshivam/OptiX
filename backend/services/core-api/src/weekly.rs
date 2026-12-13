//! The weekly report: what beat its usual, what repeats, who else is worth watching and how own posts did.
//! Worked out on request from stored readings, so it holds no AI text and nothing outlives retention.
//! An in-app alert says when a week is complete. Weeks run Monday to Sunday in IST.

use std::collections::HashMap;

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::analytics::{self, PostAnalytics};
use crate::auth::AuthCtx;
use crate::collections::{videos, Video};
use crate::error::ApiError;

const IST: Duration = Duration::minutes(330);

/// Monday of the IST week that `now` falls in.
fn this_monday(now: DateTime<Utc>) -> NaiveDate {
    let day = (now + IST).date_naive();
    day - Duration::days(i64::from(day.weekday().num_days_from_monday()))
}

fn bounds(monday: NaiveDate) -> (DateTime<Utc>, DateTime<Utc>) {
    let from = monday.and_hms_opt(0, 0, 0).unwrap().and_utc() - IST;
    (from, from + Duration::days(7))
}

/// Every video of the week that beat its creator's usual, biggest first.
async fn outliers(
    pool: &PgPool,
    ws: Uuid,
    monday: NaiveDate,
    now: DateTime<Utc>,
) -> Result<Vec<Video>, ApiError> {
    let (from, to) = bounds(monday);
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM content_items WHERE workspace_id=$1 AND creator_id IS NOT NULL
            AND published_at >= $2 AND published_at < $3",
    )
    .bind(ws)
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?;
    let mut all = videos(pool, ws, &ids, now).await?;
    all.retain(|v| v.outlier);
    Ok(all)
}

/// Choices that two or more of the videos share, most used first. Letter case is ignored.
fn recurring(videos: &[Video], variable: &str) -> Vec<Value> {
    let mut seen: HashMap<String, (String, usize)> = HashMap::new();
    for v in videos {
        let text = v.variables.get(variable).map_or("", |t| t.trim());
        if !text.is_empty() {
            seen.entry(text.to_lowercase())
                .or_insert_with(|| (text.to_string(), 0))
                .1 += 1;
        }
    }
    let mut rows: Vec<_> = seen.into_values().filter(|(_, n)| *n > 1).collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.into_iter()
        .take(5)
        .map(|(value, n)| json!({"value": value, "videos": n}))
        .collect()
}

/// Creators outside the watchlist with the most outliers this week.
fn worth_watching(videos: &[Video]) -> Vec<Value> {
    let mut by: HashMap<Uuid, (&Video, usize)> = HashMap::new();
    for v in videos.iter().filter(|v| !v.watched) {
        if let Some(c) = v.creator_id {
            by.entry(c).or_insert((v, 0)).1 += 1; // videos come biggest first
        }
    }
    let mut rows: Vec<_> = by.into_iter().collect();
    rows.sort_by(|(_, a), (_, b)| {
        b.1.cmp(&a.1).then_with(|| {
            b.0.ratio
                .unwrap_or(0.0)
                .total_cmp(&a.0.ratio.unwrap_or(0.0))
        })
    });
    rows.into_iter()
        .take(5)
        .map(|(id, (best, n))| {
            json!({"id": id, "name": best.creator, "platform": best.platform, "outliers": n, "best": best})
        })
        .collect()
}

/// The newest window that could be compared: its name and views against the creator's usual.
fn against_usual(p: &PostAnalytics) -> Option<(&str, f64)> {
    p.baselines
        .iter()
        .rev()
        .find_map(|b| Some((b.window.as_str(), b.vs_typical?)))
}

pub async fn report(
    pool: &PgPool,
    ctx: &AuthCtx,
    week: Option<NaiveDate>,
    now: DateTime<Utc>,
) -> Result<Value, ApiError> {
    let current = this_monday(now);
    let monday = week.unwrap_or(current - Duration::days(7));
    if monday.weekday() != chrono::Weekday::Mon
        || monday > current
        || monday < current - Duration::days(364)
    {
        return Err(ApiError::bad_request(
            "week must be a Monday of the last 52 weeks",
        ));
    }
    let ws = ctx.workspace_id;
    let found = outliers(pool, ws, monday, now).await?;
    let (watching, analytics_off): (bool, bool) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM external_creators WHERE workspace_id=$1 AND (tracked OR cardinality(lists) > 0)),
                module_is_off($1, 'analytics')",
    )
    .bind(ws)
    .fetch_one(pool)
    .await?;
    // Without a watchlist the report covers everyone collected.
    let top: Vec<&Video> = found
        .iter()
        .filter(|v| v.watched || !watching)
        .take(10)
        .collect();

    let posts = if analytics_off {
        vec![]
    } else {
        analytics::posts(pool, ctx).await?
    };
    let jobs: Vec<Uuid> = posts.iter().map(|p| p.job_id).collect();
    let hooks: HashMap<Uuid, (Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT job_id, hook_template, hooks->>0 FROM ideas WHERE workspace_id=$1 AND job_id = ANY($2)",
    )
    .bind(ws)
    .bind(&jobs)
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|(j, t, h): (Uuid, Option<String>, Option<String>)| (j, (t, h)))
    .collect();
    let (from, to) = bounds(monday);
    let own: Vec<Value> = posts
        .iter()
        .filter(|p| p.published_at >= from && p.published_at < to)
        .map(|p| {
            let (template, hook) = hooks.get(&p.job_id).cloned().unwrap_or_default();
            let against = against_usual(p);
            json!({
                "job_id": p.job_id, "topic": p.topic, "platform": p.platform, "published_at": p.published_at,
                "views": p.snapshots.iter().rev().find_map(|s| s.metrics.get("views").and_then(Value::as_f64)),
                "vs_usual": against.map(|a| a.1), "window": against.map(|a| a.0),
                "hook_template": template, "hook": hook, "synthetic": p.synthetic,
            })
        })
        .collect();
    // All own posts, not only this week's: one week is too few to compare hook templates.
    let mut by_template: HashMap<&str, Vec<f64>> = HashMap::new();
    for p in &posts {
        if let (Some((Some(t), _)), Some((_, r))) = (hooks.get(&p.job_id), against_usual(p)) {
            by_template.entry(t).or_default().push(r);
        }
    }
    let mut templates: Vec<(f64, Value)> = by_template
        .into_iter()
        .filter_map(|(t, mut r)| {
            let posts = r.len();
            let usual = analytics::median(&mut r)?;
            Some((
                usual,
                json!({"hook_template": t, "posts": posts, "vs_usual": usual}),
            ))
        })
        .collect();
    templates.sort_by(|a, b| b.0.total_cmp(&a.0));

    Ok(json!({
        "week": monday, "complete": monday < current,
        "watchlist_only": watching,
        "outliers": top, "outliers_total": found.len(),
        "patterns": {
            "hook_format": recurring(&found, "hook_format"),
            "story_format": recurring(&found, "story_format"),
            "visual_format": recurring(&found, "visual_format"),
        },
        "creators": worth_watching(&found),
        "own_posts": own,
        "hook_templates": templates.into_iter().take(10).map(|t| t.1).collect::<Vec<_>>(),
        "synthetic": found.iter().any(|v| v.synthetic) || own.iter().any(|p| p["synthetic"] == true),
    }))
}

/// Say once per workspace that last week's report is ready. Returns alerts raised.
pub async fn notify(pool: &PgPool, now: DateTime<Utc>) -> Result<usize, ApiError> {
    let monday = this_monday(now) - Duration::days(7);
    let (from, to) = bounds(monday);
    let due: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT w.id FROM workspaces w
          WHERE NOT module_is_off(w.id, 'radar')
            AND NOT EXISTS (SELECT 1 FROM alerts a WHERE a.workspace_id = w.id AND a.dedup_key = $3)
            AND (EXISTS (SELECT 1 FROM content_items c WHERE c.workspace_id = w.id AND c.creator_id IS NOT NULL
                          AND c.published_at >= $1 AND c.published_at < $2)
              OR EXISTS (SELECT 1 FROM published_posts p WHERE p.workspace_id = w.id
                          AND p.published_at >= $1 AND p.published_at < $2))",
    )
    .bind(from)
    .bind(to)
    .bind(format!("weekly:{monday}"))
    .fetch_all(pool)
    .await?;
    let mut raised = 0;
    for (ws,) in due {
        let found = outliers(pool, ws, monday, now).await?;
        let body = match found.len() {
            0 => "No collected video beat its creator's usual.".to_string(),
            1 => "1 collected video beat its creator's usual.".to_string(),
            n => format!("{n} collected videos beat their creators' usual."),
        };
        raised += crate::alerts::raise(
            pool,
            ws,
            "weekly_report",
            None,
            ws,
            (
                format!("Weekly report: week of {}", monday.format("%-d %B %Y")),
                body,
                format!("/radar/weekly?week={monday}"),
            ),
            format!("weekly:{monday}"),
            found.iter().any(|v| v.synthetic),
        )
        .await? as usize;
    }
    Ok(raised)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weeks_start_on_monday_midnight_in_india() {
        let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        let monday = |s: &str| s.parse::<NaiveDate>().unwrap();
        // Sunday 18:29 UTC is still Sunday 23:59 IST; a minute later it is Monday.
        assert_eq!(
            this_monday(at("2026-12-13T18:29:00Z")),
            monday("2026-12-07")
        );
        assert_eq!(
            this_monday(at("2026-12-13T18:30:00Z")),
            monday("2026-12-14")
        );
        assert_eq!(
            bounds(monday("2026-12-07")),
            (at("2026-12-06T18:30:00Z"), at("2026-12-13T18:30:00Z"))
        );
    }
}
