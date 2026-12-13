//! Slice 13 (ADR 0006): the reviewable content calendar. A week is planned from
//! the best unplanned topics (by an operator, or automatically before the week
//! starts); entries can be removed or turned into video jobs.

use chrono::{DateTime, Datelike, Days, NaiveDate, Utc, Weekday};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::config::Config;
use crate::error::ApiError;
use crate::jobs;

pub const AUTO_SLOTS: i32 = 3;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanWeek {
    pub brand_id: Uuid,
    pub week_start: NaiveDate,
    pub slots: i32,
}

#[derive(Debug, Serialize, Clone)]
pub struct EntryView {
    pub id: Uuid,
    pub brand_id: Uuid,
    pub slot_date: NaiveDate,
    pub status: String,
    pub job_id: Option<Uuid>,
    pub planned_by: String,
    pub topic_id: Uuid,
    pub topic_title: String,
    pub topic_score: f64,
}

/// Day offsets from Monday for `slots` videos in a week, spread out.
pub fn slot_days(slots: i32) -> Vec<i64> {
    match slots {
        1 => vec![0],
        2 => vec![0, 3],
        3 => vec![0, 2, 4],
        4 => vec![0, 1, 3, 4],
        5 => vec![0, 1, 2, 3, 4],
        6 => vec![0, 1, 2, 3, 4, 5],
        _ => vec![0, 1, 2, 3, 4, 5, 6],
    }
}

type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;

const ENTRY_SELECT: &str = "SELECT e.id, e.brand_id, e.slot_date, e.status, e.job_id, e.planned_by,
        t.id AS topic_id, t.title AS topic_title, t.score AS topic_score
   FROM calendar_entries e JOIN topics t ON t.id = e.topic_id";

#[derive(sqlx::FromRow)]
struct EntryRow {
    id: Uuid,
    brand_id: Uuid,
    slot_date: NaiveDate,
    status: String,
    job_id: Option<Uuid>,
    planned_by: String,
    topic_id: Uuid,
    topic_title: String,
    topic_score: f64,
}

impl From<EntryRow> for EntryView {
    fn from(r: EntryRow) -> Self {
        EntryView {
            id: r.id,
            brand_id: r.brand_id,
            slot_date: r.slot_date,
            status: r.status,
            job_id: r.job_id,
            planned_by: r.planned_by,
            topic_id: r.topic_id,
            topic_title: r.topic_title,
            topic_score: r.topic_score,
        }
    }
}

/// Plan one brand's week inside a transaction. Returns the new entry ids, or
/// None if the week already has entries or no topic is available.
async fn plan_in(
    tx: &mut Tx<'_>,
    workspace_id: Uuid,
    brand_id: Uuid,
    week_start: NaiveDate,
    slots: i32,
    planned_by: &str,
) -> Result<Result<Vec<Uuid>, &'static str>, sqlx::Error> {
    // One planner per brand at a time.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 1))")
        .bind(brand_id)
        .execute(&mut **tx)
        .await?;
    let week_end = week_start + Days::new(6);
    let (existing,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM calendar_entries WHERE workspace_id=$1 AND brand_id=$2 AND slot_date BETWEEN $3 AND $4",
    )
    .bind(workspace_id)
    .bind(brand_id)
    .bind(week_start)
    .bind(week_end)
    .fetch_one(&mut **tx)
    .await?;
    if existing > 0 {
        return Ok(Err("week_planned"));
    }
    let picks: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM topics WHERE workspace_id=$1 AND brand_id=$2 AND status='new'
          ORDER BY score DESC, discovered_at LIMIT $3 FOR UPDATE SKIP LOCKED",
    )
    .bind(workspace_id)
    .bind(brand_id)
    .bind(i64::from(slots))
    .fetch_all(&mut **tx)
    .await?;
    if picks.is_empty() {
        return Ok(Err("no_topics"));
    }
    let mut ids = vec![];
    for ((topic,), offset) in picks.iter().zip(slot_days(slots)) {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO calendar_entries (id, workspace_id, brand_id, topic_id, slot_date, planned_by)
             VALUES ($1,$2,$3,$4,$5,$6)",
        )
        .bind(id)
        .bind(workspace_id)
        .bind(brand_id)
        .bind(topic)
        .bind(week_start + Days::new(offset as u64))
        .bind(planned_by)
        .execute(&mut **tx)
        .await?;
        sqlx::query("UPDATE topics SET status='planned' WHERE id=$1")
            .bind(topic)
            .execute(&mut **tx)
            .await?;
        ids.push(id);
    }
    Ok(Ok(ids))
}

async fn entries_by_id(pool: &PgPool, ids: &[Uuid]) -> Result<Vec<EntryView>, sqlx::Error> {
    let rows: Vec<EntryRow> = sqlx::query_as(&format!(
        "{ENTRY_SELECT} WHERE e.id = ANY($1) ORDER BY e.slot_date"
    ))
    .bind(ids)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub async fn plan_week(
    pool: &PgPool,
    ctx: &AuthCtx,
    req: PlanWeek,
) -> Result<Vec<EntryView>, ApiError> {
    ctx.require_write()?;
    if req.week_start.weekday() != Weekday::Mon {
        return Err(ApiError::bad_request("week_start must be a Monday"));
    }
    if req.week_start < Utc::now().date_naive() {
        return Err(ApiError::bad_request(
            "only upcoming weeks can be planned; this week has already started",
        ));
    }
    if !(1..=7).contains(&req.slots) {
        return Err(ApiError::bad_request("slots must be 1–7 videos per week"));
    }
    let mut tx = pool.begin().await?;
    let brand: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM brands WHERE id=$1 AND workspace_id=$2")
            .bind(req.brand_id)
            .bind(ctx.workspace_id)
            .fetch_optional(&mut *tx)
            .await?;
    brand.ok_or_else(|| ApiError::bad_request("brand_id not found in this workspace"))?;
    let actor = format!("user:{}", ctx.user_id);
    match plan_in(
        &mut tx,
        ctx.workspace_id,
        req.brand_id,
        req.week_start,
        req.slots,
        &actor,
    )
    .await?
    {
        Err("week_planned") => Err(ApiError::conflict(
            "week_planned",
            "this week already has a plan; remove entries first",
        )),
        Err(_) => Err(ApiError::conflict(
            "no_topics",
            "no new topics to plan; run discovery or restore a topic",
        )),
        Ok(ids) => {
            tx.commit().await?;
            Ok(entries_by_id(pool, &ids).await?)
        }
    }
}

pub async fn list(
    pool: &PgPool,
    ctx: &AuthCtx,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<EntryView>, ApiError> {
    if to < from || (to - from).num_days() > 92 {
        return Err(ApiError::bad_request("the range must be 0–92 days"));
    }
    let rows: Vec<EntryRow> = sqlx::query_as(&format!(
        "{ENTRY_SELECT} WHERE e.workspace_id=$1 AND e.slot_date BETWEEN $2 AND $3 ORDER BY e.slot_date"
    ))
    .bind(ctx.workspace_id)
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

async fn lock_entry(tx: &mut Tx<'_>, ctx: &AuthCtx, id: Uuid) -> Result<EntryRow, ApiError> {
    sqlx::query_as::<_, EntryRow>(&format!(
        "{ENTRY_SELECT} WHERE e.id=$1 AND e.workspace_id=$2 FOR UPDATE OF e"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(ApiError::not_found)
}

/// Remove a planned entry; its topic goes back to the pool.
pub async fn remove(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<(), ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let e = lock_entry(&mut tx, ctx, id).await?;
    if e.status != "planned" {
        return Err(ApiError::conflict(
            "illegal_transition",
            "an entry already in production can't be removed",
        ));
    }
    sqlx::query("DELETE FROM calendar_entries WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE topics SET status='new' WHERE id=$1")
        .bind(e.topic_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Turn a planned entry into a video job (same transaction).
pub async fn to_job(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
) -> Result<EntryView, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let e = lock_entry(&mut tx, ctx, id).await?;
    if e.status != "planned" {
        return Err(ApiError::conflict(
            "illegal_transition",
            "this entry already has a video job",
        ));
    }
    let (language,): (String,) = sqlx::query_as("SELECT language FROM brands WHERE id=$1")
        .bind(e.brand_id)
        .fetch_one(&mut *tx)
        .await?;
    let job = jobs::create_in(
        &mut tx,
        cfg,
        ctx,
        jobs::CreateJob {
            brand_id: e.brand_id,
            topic: e.topic_title.clone(),
            format: "short".into(),
            language,
            target_seconds: 45,
            platforms: vec![],
            budget_minor: None,
            simulate: None,
            reference_id: None,
            style_kit_id: None,
        },
    )
    .await?;
    sqlx::query("UPDATE calendar_entries SET status='in_production', job_id=$2 WHERE id=$1")
        .bind(id)
        .bind(job)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE topics SET status='used' WHERE id=$1")
        .bind(e.topic_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(entries_by_id(pool, &[id]).await?.remove(0))
}

/// The Monday a calendar week starts on, for the week after `today`.
fn next_monday(today: NaiveDate) -> NaiveDate {
    let ahead = 7 - today.weekday().num_days_from_monday() as u64;
    today + Days::new(ahead)
}

/// Weekly scheduler: from Friday (3 days before) until the week starts, plan
/// the next week for every brand that has new topics and no plan yet.
/// Idempotent; skips stopped workspaces. Returns entries created.
pub async fn auto_plan(pool: &PgPool, now: DateTime<Utc>) -> Result<usize, ApiError> {
    let today = now.date_naive();
    let monday = next_monday(today);
    if (monday - today).num_days() > 3 {
        return Ok(0);
    }
    let brands: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT DISTINCT t.workspace_id, t.brand_id FROM topics t
          WHERE t.status = 'new'
            AND NOT (SELECT emergency_stop FROM system_controls WHERE id = 1)
            AND NOT EXISTS (SELECT 1 FROM workspace_controls wc
                             WHERE wc.workspace_id = t.workspace_id AND wc.emergency_stop)
            AND NOT module_is_off(t.workspace_id, 'calendar') AND NOT module_is_off(t.workspace_id, 'videos')
            AND NOT EXISTS (SELECT 1 FROM brand_discovery d WHERE d.brand_id = t.brand_id AND NOT d.enabled)",
    )
    .fetch_all(pool)
    .await?;
    let mut planned = 0;
    for (ws, brand) in brands {
        let mut tx = pool.begin().await?;
        if let Ok(ids) = plan_in(&mut tx, ws, brand, monday, AUTO_SLOTS, "auto").await? {
            tx.commit().await?;
            planned += ids.len();
        }
    }
    Ok(planned)
}
