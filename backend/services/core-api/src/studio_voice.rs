//! Voice-overs in Creator Studios (ADR 0029), and how a creator pays for them.
//!
//! Each creator chooses for themselves: a monthly limit of their own, or pay as you go. There is no
//! default. Only the typed script goes to Google; uploaded media never does.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::config::Config;
use crate::error::ApiError;
use crate::studio::{
    bucket, enqueue, lock_storage, own, read, require_run_room, stored, Body, Settings,
    MAX_WORKSPACE,
};
use crate::{jobs, AppState};

/// The version of the terms in force. Change it whenever the words in frontend/src/studio/PlanCard.tsx change:
/// everyone is then asked again. Accepting the practice voice is not a yes to sending scripts to Google.
pub(crate) fn terms(cfg: &Config) -> &'static str {
    match maker(cfg) {
        Some(("practice", _)) => "practice-2026-12-13",
        _ => "2026-12-13",
    }
}
/// The name in the ledger and on the Integrations page.
pub const LEDGER_NAME: &str = "gemini-tts";
const MAX_CHARS: usize = 5_000;
/// Slower than people speak (about 900), so the amount set aside is normally more than the real cost.
const CHARS_PER_MINUTE: i64 = 600;
/// 24,000 samples a second of 2 bytes, for a minute.
const BYTES_PER_MINUTE: i64 = 2_880_000;
const MAX_BUDGET_MINOR: i64 = 100_000_000;

const VOICES: [(&str, &str); 6] = [
    ("Kore", "Firm"),
    ("Puck", "Upbeat"),
    ("Charon", "Informative"),
    ("Sulafat", "Warm"),
    ("Leda", "Youthful"),
    ("Achird", "Friendly"),
];
/// Id, what the page shows, and the direction given to the voice.
const STYLES: [(&str, &str, &str); 5] = [
    ("natural", "Natural", ""),
    (
        "friendly",
        "Friendly",
        "warm and friendly, as if talking to one person",
    ),
    (
        "energetic",
        "Energetic",
        "energetic and excited, at a quick pace",
    ),
    ("calm", "Calm", "calm and relaxed, at a slow pace"),
    (
        "serious",
        "Serious",
        "serious and confident, like a news report",
    ),
];

/// Who makes voices on this server, and the price of a minute in paise.
fn maker(cfg: &Config) -> Option<(&'static str, i64)> {
    match cfg.gemini_tts_paise {
        Some(price) => Some(("gemini", price)),
        // Robotic, free, and made on this server: for trying the feature without a Google account.
        None if cfg.mock_providers => Some(("practice", 0)),
        None => None,
    }
}

fn estimate(chars: usize, paise_per_minute: i64) -> i64 {
    (chars as i64 * paise_per_minute + CHARS_PER_MINUTE - 1) / CHARS_PER_MINUTE
}

/// The voice part of the overview.
pub(crate) fn options(cfg: &Config) -> Value {
    let maker = maker(cfg);
    json!({
        "provider": maker.map(|m| m.0), "paise_per_minute": maker.map_or(0, |m| m.1),
        "chars_per_minute": CHARS_PER_MINUTE, "max_chars": MAX_CHARS,
        "voices": VOICES.map(|(id, about)| json!({"id": id, "about": about})),
        "styles": STYLES.map(|(id, name, _)| json!({"id": id, "name": name})),
    })
}

// ---------- the creator's plan ----------

#[derive(sqlx::FromRow)]
struct PlanRow {
    studio_plan: Option<String>,
    studio_budget_minor: Option<i64>,
    studio_terms: Option<String>,
    studio_terms_at: Option<DateTime<Utc>>,
}

async fn plan_row<'e>(
    db: impl sqlx::PgExecutor<'e>,
    ctx: &AuthCtx,
) -> Result<PlanRow, sqlx::Error> {
    sqlx::query_as(
        "SELECT studio_plan, studio_budget_minor, studio_terms, studio_terms_at
           FROM memberships WHERE workspace_id=$1 AND user_id=$2",
    )
    .bind(ctx.workspace_id)
    .bind(ctx.user_id)
    .fetch_one(db)
    .await
}

/// This person's plan, or null when they have not chosen one.
pub(crate) async fn plan<'e>(
    db: impl sqlx::PgExecutor<'e>,
    cfg: &Config,
    ctx: &AuthCtx,
) -> Result<Value, sqlx::Error> {
    let p = plan_row(db, ctx).await?;
    Ok(match p.studio_plan {
        None => Value::Null,
        Some(kind) => json!({
            "kind": kind, "budget_minor": p.studio_budget_minor, "accepted_at": p.studio_terms_at,
            "terms_current": p.studio_terms.as_deref() == Some(terms(cfg)),
        }),
    })
}

/// Spent and set aside by this person since the first of the month (UTC), in paise.
pub(crate) async fn spent<'e>(
    db: impl sqlx::PgExecutor<'e>,
    ctx: &AuthCtx,
) -> Result<i64, sqlx::Error> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT COALESCE(SUM(CASE kind WHEN 'release' THEN -amount_minor ELSE amount_minor END),0)::bigint
           FROM usage_ledger WHERE workspace_id=$1 AND studio_user=$2
            AND created_at >= date_trunc('month', now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC'",
    )
    .bind(ctx.workspace_id)
    .bind(ctx.user_id)
    .fetch_one(db)
    .await?;
    Ok(n)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavePlan {
    kind: String,
    #[serde(default)]
    budget_minor: Option<i64>,
    /// The version of the terms the person was shown and accepted.
    terms: String,
    adult: bool,
}

/// Choose or change your own plan. Nobody can do it for somebody else.
pub async fn save_plan(
    ctx: AuthCtx,
    State(st): State<AppState>,
    body: Body<SavePlan>,
) -> Result<Json<Value>, ApiError> {
    ctx.require_write()?;
    let r = read(body)?;
    match (r.kind.as_str(), r.budget_minor) {
        ("budget", Some(100..=MAX_BUDGET_MINOR)) | ("payg", None) => {}
        ("budget", _) => {
            return Err(ApiError::bad_request(
                "set a monthly limit between ₹1 and ₹10,00,000",
            ))
        }
        ("payg", _) => return Err(ApiError::bad_request("pay as you go has no limit")),
        _ => return Err(ApiError::bad_request("unknown plan")),
    }
    let terms = terms(&st.cfg);
    if r.terms != terms {
        return Err(ApiError::conflict(
            "terms_changed",
            "the terms have changed; reload the page and read them again",
        ));
    }
    if !r.adult {
        return Err(ApiError::bad_request(
            "you must be 18 or older to use Creator Studios",
        ));
    }
    let mut tx = st.pool.begin().await?;
    sqlx::query(
        "UPDATE memberships SET studio_plan=$3, studio_budget_minor=$4,
                studio_terms_at = CASE WHEN studio_terms=$5 THEN studio_terms_at ELSE now() END, studio_terms=$5
          WHERE workspace_id=$1 AND user_id=$2",
    )
    .bind(ctx.workspace_id)
    .bind(ctx.user_id)
    .bind(&r.kind)
    .bind(r.budget_minor)
    .bind(terms)
    .execute(&mut *tx)
    .await?;
    let what =
        json!({"kind": r.kind, "budget_minor": r.budget_minor, "terms": terms, "adult": true});
    jobs::audit_entity(
        &mut tx,
        &ctx,
        "studio.plan_chosen",
        "membership",
        ctx.user_id,
        what,
    )
    .await?;
    let saved = plan(&mut *tx, &st.cfg, &ctx).await?;
    tx.commit().await?;
    Ok(Json(saved))
}

/// Refuse paid work without a plan, or past the person's own limit. Holds their budget lock until the
/// transaction ends, so two requests at once cannot both take the last of it.
async fn allow(
    tx: &mut Transaction<'_, Postgres>,
    cfg: &Config,
    ctx: &AuthCtx,
    amount: i64,
) -> Result<(), ApiError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('studio-budget:' || $1 || $2, 0))")
        .bind(ctx.workspace_id.to_string())
        .bind(ctx.user_id.to_string())
        .execute(&mut **tx)
        .await?;
    let p = plan_row(&mut **tx, ctx).await?;
    if p.studio_plan.is_none() || p.studio_terms.as_deref() != Some(terms(cfg)) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "studio_plan_needed",
            "choose how you pay for Creator Studios first",
        ));
    }
    if let Some(limit) = p.studio_budget_minor {
        let left = limit - spent(&mut **tx, ctx).await?;
        if amount > left {
            return Err(ApiError::new(
                StatusCode::PAYMENT_REQUIRED,
                "budget_exceeded",
                format!(
                    "this could cost ₹{:.2} and ₹{:.2} is left of your monthly limit",
                    amount as f64 / 100.0,
                    left.max(0) as f64 / 100.0
                ),
            ));
        }
    }
    jobs::require_server_room(tx, cfg, amount).await
}

// ---------- the ledger ----------

/// What a run that ended cost.
pub(crate) enum Bill {
    Nothing,
    /// Google may have charged for it and cannot be asked, so the amount set aside is counted.
    Estimate,
    Exact(i64),
}

impl Bill {
    /// A run stopped by a person. Once a worker has had it, Google may have it too.
    pub(crate) fn of_stopped(started: bool) -> Self {
        if started {
            Self::Estimate
        } else {
            Self::Nothing
        }
    }
}

/// Replace what was set aside for a run with what it cost. Does nothing for a run without a
/// reservation, or one that is already settled.
pub(crate) async fn settle(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
    bill: Bill,
) -> Result<(), sqlx::Error> {
    let (charge, exact) = match bill {
        Bill::Nothing => (false, None),
        Bill::Estimate => (true, None),
        Bill::Exact(n) => (true, Some(n)),
    };
    // The release carries the reservation's date, so both fall in the same month.
    sqlx::query(
        "WITH held AS (SELECT * FROM usage_ledger WHERE studio_run=$1 AND kind='reservation'),
              freed AS (INSERT INTO usage_ledger
                           (id, workspace_id, kind, provider, amount_minor, studio_user, studio_run, created_at)
                        SELECT gen_random_uuid(), workspace_id, 'release', provider, amount_minor, studio_user,
                               studio_run, created_at FROM held
                        ON CONFLICT DO NOTHING RETURNING studio_run)
         INSERT INTO usage_ledger (id, workspace_id, kind, provider, amount_minor, studio_user, studio_run)
         SELECT gen_random_uuid(), workspace_id, 'actual', provider, COALESCE($3, amount_minor), studio_user, studio_run
           FROM held JOIN freed USING (studio_run) WHERE $2",
    )
    .bind(run)
    .bind(charge)
    .bind(exact)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A run failed for good. The worker says `maybe_billed` when Google had the script but no voice came back.
pub(crate) async fn failed(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
    code: &str,
) -> Result<(), sqlx::Error> {
    let bill = match code {
        "maybe_billed" | "internal_error" | "timeout" | "lease_expired" => Bill::Estimate,
        _ => Bill::Nothing,
    };
    settle(tx, run, bill).await
}

/// Settle the voice runs that disappear with a project or a file. Call before deleting it.
pub(crate) async fn abandon(
    tx: &mut Transaction<'_, Postgres>,
    project_or_asset: Uuid,
) -> Result<(), sqlx::Error> {
    let open: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT id, started_at IS NOT NULL FROM skill_runs
          WHERE (project_id=$1 OR asset_id=$1) AND status IN ('queued','running')
            AND input->'params'->>'op'='speak' FOR UPDATE",
    )
    .bind(project_or_asset)
    .fetch_all(&mut **tx)
    .await?;
    for (run, started) in open {
        settle(tx, run, Bill::of_stopped(started)).await?;
    }
    Ok(())
}

// ---------- making a voice-over ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Speak {
    text: String,
    voice: String,
    style: String,
}

/// Queue a voice-over of a typed script. It becomes a file of the project, with its own captions.
pub async fn speak(
    ctx: AuthCtx,
    State(st): State<AppState>,
    Path(project): Path<Uuid>,
    body: Body<Speak>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    ctx.require_write()?;
    bucket(&st)?;
    let r = read(body)?;
    let (provider, price) = maker(&st.cfg).ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "voice_not_configured",
            "voice-overs are off on this server",
        )
    })?;
    let text = r.text.trim();
    let chars = text.chars().count();
    if chars == 0 || chars > MAX_CHARS || text.chars().any(|c| c.is_control() && !c.is_whitespace())
    {
        return Err(ApiError::bad_request(format!(
            "the script must be 1 to {MAX_CHARS} characters of plain text"
        )));
    }
    let voice = VOICES
        .iter()
        .find(|v| v.0 == r.voice)
        .ok_or_else(|| ApiError::bad_request("unknown voice"))?;
    let style = STYLES
        .iter()
        .find(|s| s.0 == r.style)
        .ok_or_else(|| ApiError::bad_request("unknown style"))?;

    let mut tx = st.pool.begin().await?;
    own(&mut tx, &ctx, project).await?;
    let (busy,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM skill_runs WHERE project_id=$1 AND input->'params'->>'op'='speak'
                           AND status IN ('queued','running'))",
    )
    .bind(project)
    .fetch_one(&mut *tx)
    .await?;
    if busy {
        return Err(ApiError::conflict(
            "already_running",
            "a voice-over is already being made for this project",
        ));
    }
    lock_storage(&mut tx, ctx.workspace_id).await?;
    let room = chars as i64 * BYTES_PER_MINUTE / CHARS_PER_MINUTE;
    if stored(&mut *tx, ctx.workspace_id).await? + room > MAX_WORKSPACE {
        return Err(ApiError::conflict(
            "storage_full",
            "this workspace has used its 2 GB; delete a project to make room",
        ));
    }
    let amount = estimate(chars, price);
    allow(&mut tx, &st.cfg, &ctx, amount).await?;

    let id = Uuid::new_v4();
    let key = format!("studio/{}/{id}/voice.wav", ctx.workspace_id);
    sqlx::query(
        "INSERT INTO studio_assets (id, workspace_id, project_id, filename, mime, bytes, storage_key, status)
         VALUES ($1,$2,$3,$4,'audio/wav',1,$5,'processing')",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(project)
    .bind(format!("Voice-over, {}", voice.0))
    .bind(&key)
    .execute(&mut *tx)
    .await?;
    let (settings,): (Value,) = sqlx::query_as(
        "SELECT studio_settings FROM memberships WHERE workspace_id=$1 AND user_id=$2",
    )
    .bind(ctx.workspace_id)
    .bind(ctx.user_id)
    .fetch_one(&mut *tx)
    .await?;
    let s = serde_json::from_value::<Settings>(settings).unwrap_or_default();
    let hindi = text.chars().any(|c| ('\u{0900}'..='\u{097F}').contains(&c));
    let language = if hindi { "hi".into() } else { s.language };
    let params = json!({
        "op": "speak", "asset_id": id, "key": key, "provider": provider, "text": text, "voice": voice.0,
        "style": style.2, "hindi": hindi, "paise_per_minute": price,
        "transcribe": s.auto_captions.then_some(language),
    });
    require_run_room(&mut tx, ctx.workspace_id).await?;
    let run = enqueue(
        &mut tx,
        ctx.workspace_id,
        Some(ctx.user_id),
        Some(project),
        Some(id),
        params,
    )
    .await?;
    if amount > 0 {
        sqlx::query(
            "INSERT INTO usage_ledger (id, workspace_id, kind, provider, amount_minor, studio_user, studio_run)
             VALUES ($1,$2,'reservation',$3,$4,$5,$6)",
        )
        .bind(Uuid::new_v4())
        .bind(ctx.workspace_id)
        .bind(LEDGER_NAME)
        .bind(amount)
        .bind(ctx.user_id)
        .bind(run)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"run_id": run, "asset_id": id, "estimate_minor": amount})),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_round_up() {
        assert_eq!(estimate(600, 270), 270);
        assert_eq!(estimate(1, 270), 1);
        assert_eq!(estimate(5_000, 0), 0);
    }
}
