//! Slices VI5–VI6 (ADR 0015): the lease queue for Radar LLM work
//! (`analysis_runs`). Rust builds each run's evidence pack, the ai-worker
//! generates, and Rust validates the result: every evidence ID it cites must be
//! in the pack, numbers are never taken from the model, and labels are
//! clustered here. Budget follows the skill-run rule: no new run once the
//! monthly cap is used up, and actual spend is written to `usage_ledger`.

// SQLx row tuples read clearer inline than as one-off type aliases.
#![allow(clippy::type_complexity)]

use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::config::Config;
use crate::error::ApiError;

pub const MAX_ATTEMPTS: i32 = 3;
pub const LEASE_SECONDS: f64 = 300.0;
pub const LABEL_BATCH: i64 = 40;
pub const TASKS: [&str; 5] = [
    "topic_label",
    "content_analysis",
    "opportunity_brief",
    "idea_generate",
    "idea_edit",
];
/// Item analysis only for clear outliers (plan §11: R ≥ 2), a few per tick.
pub const ANALYSIS_MIN_RATIO: f64 = 2.0;
pub const ANALYSIS_PER_TICK: usize = 10;
pub const CONTENT_ANALYSIS_VERSION: i32 = 1;
pub const FORMATS: [&str; 8] = [
    "talking_head",
    "screen_recording",
    "voiceover_broll",
    "text_on_screen",
    "tutorial",
    "listicle",
    "story",
    "other",
];
/// Honest-claims rule (plan §10): wording that promises or explains virality is refused.
pub const BANNED_PHRASES: [&str; 6] = [
    "will go viral",
    "sure to go viral",
    "guaranteed to go viral",
    "guaranteed views",
    "went viral because",
    "guaranteed results",
];
/// A label joins an existing cluster at this trigram similarity (plan §7.8).
pub const CLUSTER_SIMILARITY: f64 = 0.6;

pub fn prompt_for(task: &str) -> (&'static str, i32, &'static str) {
    match task {
        "topic_label" => ("topic_label", 1, "topic_label/1"),
        "opportunity_brief" => ("opportunity_brief", 1, "opportunity_brief/1"),
        "content_analysis" => (
            "content_analysis",
            CONTENT_ANALYSIS_VERSION,
            "content_analysis/1",
        ),
        "idea_edit" => ("idea_edit", 1, "idea_edit/1"),
        _ => ("idea_generate", 2, "idea_generate/1"),
    }
}

/// Insert a queued run. Callers have checked permissions, stop and budget.
#[allow(clippy::too_many_arguments)]
pub async fn insert(
    tx: &mut Transaction<'_, Postgres>,
    ws: Uuid,
    brand_id: Option<Uuid>,
    task: &str,
    subject_type: &str,
    subject_id: Option<Uuid>,
    input: Value,
    evidence_ids: Vec<String>,
    created_by: Option<Uuid>,
) -> Result<Uuid, sqlx::Error> {
    let (prompt_id, version, schema) = prompt_for(task);
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO analysis_runs (id, workspace_id, brand_id, task, subject_type, subject_id, input, evidence_ids,
                                    prompt_id, prompt_version, schema_version, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
    )
    .bind(id)
    .bind(ws)
    .bind(brand_id)
    .bind(task)
    .bind(subject_type)
    .bind(subject_id)
    .bind(input)
    .bind(&evidence_ids)
    .bind(prompt_id)
    .bind(version)
    .bind(schema)
    .bind(created_by)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

/// Refuse new LLM work when the workspace is stopped or its budget is used up.
pub async fn require_can_spend(
    tx: &mut Transaction<'_, Postgres>,
    cfg: &Config,
    ws: Uuid,
) -> Result<(), ApiError> {
    crate::governance::require_not_stopped(&mut **tx, ws).await?;
    crate::jobs::require_budget_left(tx, cfg, ws, 1).await
}

/// Queue labelling for unlabelled items, one run per workspace and creator,
/// at most LABEL_BATCH items each. Returns runs queued.
pub async fn enqueue_labels(pool: &PgPool, cfg: &Config) -> Result<usize, ApiError> {
    let groups: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT DISTINCT c.workspace_id, s.brand_id FROM content_items c JOIN sources s ON s.id = c.source_id
          WHERE c.labelled_at IS NULL AND c.label_run_id IS NULL AND NOT module_is_off(c.workspace_id, 'radar')",
    )
    .fetch_all(pool)
    .await?;
    let mut queued = 0;
    for (ws, brand) in groups {
        let mut tx = pool.begin().await?;
        if let Err(e) = require_can_spend(&mut tx, cfg, ws).await {
            tracing::info!(workspace_id = %ws, code = e.code, "labelling skipped");
            continue;
        }
        let items: Vec<(Uuid, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT c.id, c.title, c.description FROM content_items c JOIN sources s ON s.id = c.source_id
              WHERE c.workspace_id=$1 AND s.brand_id IS NOT DISTINCT FROM $2
                AND c.labelled_at IS NULL AND c.label_run_id IS NULL
              ORDER BY c.first_seen_at LIMIT $3 FOR UPDATE OF c SKIP LOCKED",
        )
        .bind(ws)
        .bind(brand)
        .bind(LABEL_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if items.is_empty() {
            continue;
        }
        let niche: Option<(String, String, String)> = match brand {
            Some(b) => {
                sqlx::query_as("SELECT name, niche, audience FROM brands WHERE id=$1")
                    .bind(b)
                    .fetch_optional(&mut *tx)
                    .await?
            }
            None => None,
        };
        let ids: Vec<String> = items.iter().map(|(id, _, _)| format!("ci:{id}")).collect();
        let input = json!({
            "brand": niche.map(|(n, ni, a)| json!({"name": n, "niche": ni, "audience": a})),
            "items": items.iter().map(|(id, t, d)| json!({
                "id": format!("ci:{id}"),
                "title": t.clone().unwrap_or_default().chars().take(300).collect::<String>(),
                "description": d.clone().unwrap_or_default().chars().take(300).collect::<String>(),
            })).collect::<Vec<_>>(),
        });
        let run = insert(
            &mut tx,
            ws,
            brand,
            "topic_label",
            "content_batch",
            None,
            input,
            ids,
            None,
        )
        .await?;
        let uuids: Vec<Uuid> = items.iter().map(|x| x.0).collect();
        sqlx::query("UPDATE content_items SET label_run_id=$2 WHERE id = ANY($1)")
            .bind(&uuids)
            .bind(run)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        queued += 1;
    }
    Ok(queued)
}

/// Queue `content_analysis` for clear outliers not yet analysed at the current
/// prompt version (plan §11). Returns runs queued.
pub async fn enqueue_content_analysis(
    pool: &PgPool,
    cfg: &Config,
    now: DateTime<Utc>,
) -> Result<usize, ApiError> {
    let cands: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT c.workspace_id, c.id FROM content_items c
          WHERE c.published_at > $1 AND c.creator_id IS NOT NULL AND NOT module_is_off(c.workspace_id, 'radar')
            AND NOT EXISTS (SELECT 1 FROM content_analyses a WHERE a.content_item_id = c.id AND a.prompt_version = $2)
            -- One try per item and prompt version: a failed or refused run is not paid for again.
            AND NOT EXISTS (SELECT 1 FROM analysis_runs r WHERE r.subject_type = 'content_item' AND r.subject_id = c.id
                              AND r.prompt_version = $2)",
    )
    .bind(now - Duration::days(14))
    .bind(CONTENT_ANALYSIS_VERSION)
    .fetch_all(pool)
    .await?;
    let mut by_ws: std::collections::HashMap<Uuid, Vec<Uuid>> = std::collections::HashMap::new();
    for (w, id) in cands {
        by_ws.entry(w).or_default().push(id);
    }
    let mut queued = 0;
    for (ws, ids) in by_ws {
        let scored = crate::radar::scored_items(pool, ws, &ids, now).await?;
        let mut outliers: Vec<_> = scored
            .values()
            .filter(|s| s.score.outlier && s.score.ratio.is_some_and(|r| r >= ANALYSIS_MIN_RATIO))
            .collect();
        outliers.sort_by(|a, b| b.score.ratio.partial_cmp(&a.score.ratio).unwrap());
        if outliers.is_empty() {
            continue;
        }
        let mut tx = pool.begin().await?;
        for s in outliers.into_iter().take(ANALYSIS_PER_TICK) {
            // Asked for each one: the runs queued just above already count.
            if let Err(e) = require_can_spend(&mut tx, cfg, ws).await {
                tracing::info!(workspace_id = %ws, code = e.code, "content analysis skipped");
                break;
            }
            let row: (Option<String>, Option<Uuid>, Option<i32>) = sqlx::query_as(
                "SELECT c.description, s.brand_id, c.duration_seconds FROM content_items c
                   JOIN sources s ON s.id = c.source_id WHERE c.id = $1",
            )
            .bind(s.id)
            .fetch_one(&mut *tx)
            .await?;
            let ev = format!("ci:{}", s.id);
            let input = json!({
                "item": {"id": ev, "title": s.title, "description": row.0.unwrap_or_default().chars().take(600).collect::<String>(),
                         "platform": s.platform, "format": s.format, "duration_seconds": row.2,
                         "views": s.score.latest_views, "ratio": s.score.ratio, "matched_age_h": s.score.matched_age_h},
            });
            insert(
                &mut tx,
                ws,
                row.1,
                "content_analysis",
                "content_item",
                Some(s.id),
                input,
                vec![ev],
                None,
            )
            .await?;
            queued += 1;
        }
        tx.commit().await?;
    }
    Ok(queued)
}

pub async fn claim(pool: &PgPool, tasks: &[String]) -> Result<Option<Value>, ApiError> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE analysis_runs SET status='failed', finished_at=now(), lease_token=NULL,
                error='{\"code\":\"lease_expired\",\"message\":\"the worker stopped responding\"}'
          WHERE status='running' AND lease_expires_at < now() AND attempts >= $1",
    )
    .bind(MAX_ATTEMPTS)
    .execute(&mut *tx)
    .await?;
    release_ideas(&mut *tx).await?;
    let lease = Uuid::new_v4();
    let row: Option<(Uuid, Uuid, Option<Uuid>, String, Value, Vec<String>, i32, String, i32)> = sqlx::query_as(
        "WITH next AS (
            SELECT r.id FROM analysis_runs r
             WHERE r.task = ANY($1) AND r.run_after <= now()
               AND (r.status = 'queued' OR (r.status = 'running' AND r.lease_expires_at < now()))
               AND NOT (SELECT emergency_stop FROM system_controls WHERE id = 1)
               AND NOT EXISTS (SELECT 1 FROM workspace_controls c
                                WHERE c.workspace_id = r.workspace_id AND c.emergency_stop)
             ORDER BY r.created_at FOR UPDATE OF r SKIP LOCKED LIMIT 1)
         UPDATE analysis_runs r SET status='running', attempts = r.attempts + 1, lease_token=$2,
                lease_expires_at = now() + make_interval(secs => $3::float8)
           FROM next WHERE r.id = next.id
         RETURNING r.id, r.workspace_id, r.brand_id, r.task, r.input, r.evidence_ids, r.attempts, r.prompt_id,
                   r.prompt_version",
    )
    .bind(tasks)
    .bind(lease)
    .bind(LEASE_SECONDS)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row.map(|(id, ws, brand, task, input, ev, attempt, prompt_id, pv)| {
        json!({"run_id": id, "workspace_id": ws, "brand_id": brand, "task": task, "input": input,
               "evidence_ids": ev, "attempt": attempt, "lease_token": lease,
               "prompt": {"id": prompt_id, "version": pv}})
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Completion {
    pub lease_token: Uuid,
    pub result: Value,
    pub provider: String,
    pub model: String,
    pub synthetic: bool,
    #[serde(default)]
    pub cost_minor: i64,
}

fn invalid(msg: impl Into<String>) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "invalid_result",
        msg,
    )
}

fn str_list(
    v: &Value,
    key: &str,
    min: usize,
    max: usize,
    max_len: usize,
) -> Result<Vec<String>, ApiError> {
    let arr = v[key]
        .as_array()
        .ok_or_else(|| invalid(format!("{key} must be a list")))?;
    if arr.len() < min || arr.len() > max {
        return Err(invalid(format!("{key} must have {min}–{max} entries")));
    }
    arr.iter()
        .map(|x| {
            let s = x.as_str().map(str::trim).unwrap_or("");
            if s.is_empty() || s.chars().count() > max_len {
                Err(invalid(format!(
                    "each {key} entry must be 1–{max_len} characters"
                )))
            } else {
                Ok(s.to_string())
            }
        })
        .collect()
}

fn text(v: &Value, key: &str, max_len: usize) -> Result<String, ApiError> {
    let s = v[key].as_str().map(str::trim).unwrap_or("");
    if s.is_empty() || s.chars().count() > max_len {
        return Err(invalid(format!("{key} must be 1–{max_len} characters")));
    }
    Ok(s.to_string())
}

/// Every evidence ID the result cites, anywhere in it.
pub fn cited_ids(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    if k == "evidence_ids" {
                        if let Some(a) = x.as_array() {
                            out.extend(a.iter().filter_map(|s| s.as_str().map(str::to_string)));
                        }
                    } else {
                        walk(x, out);
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    walk(v, &mut out);
    out.sort();
    out.dedup();
    out
}

/// Find or create the cluster for a label (exact key, then trigram similarity).
async fn cluster_for(
    tx: &mut Transaction<'_, Postgres>,
    ws: Uuid,
    label: &str,
) -> Result<(Uuid, &'static str), sqlx::Error> {
    let key = crate::discovery::dedup_key(label);
    let exact: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM topic_clusters WHERE workspace_id=$1 AND dedup_key=$2")
            .bind(ws)
            .bind(&key)
            .fetch_optional(&mut **tx)
            .await?;
    if let Some((id,)) = exact {
        return Ok((id, "llm"));
    }
    let near: Option<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM topic_clusters WHERE workspace_id=$1 AND similarity(dedup_key, $2) >= $3
          ORDER BY similarity(dedup_key, $2) DESC LIMIT 1",
    )
    .bind(ws)
    .bind(&key)
    .bind(CLUSTER_SIMILARITY as f32)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some((id,)) = near {
        return Ok((id, "trgm"));
    }
    let name: String = label.trim().chars().take(120).collect();
    let (id,): (Uuid,) = sqlx::query_as(
        "INSERT INTO topic_clusters (id, workspace_id, name, dedup_key) VALUES ($1,$2,$3,$4)
         ON CONFLICT (workspace_id, dedup_key) DO UPDATE SET name = topic_clusters.name RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(ws)
    .bind(&name)
    .bind(&key)
    .fetch_one(&mut **tx)
    .await?;
    Ok((id, "llm"))
}

async fn apply_labels(
    tx: &mut Transaction<'_, Postgres>,
    ws: Uuid,
    run: Uuid,
    pack: &[String],
    r: &Value,
) -> Result<Value, ApiError> {
    let rows = r["items"]
        .as_array()
        .ok_or_else(|| invalid("items must be a list"))?;
    let mut labelled = 0;
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        let id = row["id"].as_str().unwrap_or("");
        if !pack.iter().any(|p| p == id) {
            return Err(invalid(format!("unknown item id {id}")));
        }
        let labels = str_list(row, "labels", 1, 3, 80)?;
        let relevance = row["relevance"]
            .as_f64()
            .filter(|x| (0.0..=10.0).contains(x));
        let item: Uuid = id
            .trim_start_matches("ci:")
            .parse()
            .map_err(|_| invalid("bad item id"))?;
        if !seen.insert(item) {
            continue;
        }
        for (i, l) in labels.iter().enumerate() {
            if crate::discovery::dedup_key(l).chars().count() < 2 {
                continue;
            }
            let (cluster, method) = cluster_for(tx, ws, l).await?;
            sqlx::query(
                "INSERT INTO content_topics (content_item_id, cluster_id, confidence, relevance, method)
                 VALUES ($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",
            )
            .bind(item)
            .bind(cluster)
            .bind(if i == 0 { 0.9 } else { 0.6 })
            .bind(relevance)
            .bind(method)
            .execute(&mut **tx)
            .await?;
        }
        labelled += 1;
    }
    // Items the model skipped are closed too (no topic), so a bad batch can't loop and spend forever.
    let skipped = sqlx::query(
        "UPDATE content_items SET labelled_at=now() WHERE label_run_id=$1 AND workspace_id=$2",
    )
    .bind(run)
    .bind(ws)
    .execute(&mut **tx)
    .await?
    .rows_affected() as i64
        - labelled as i64;
    Ok(json!({"labelled": labelled, "skipped": skipped.max(0)}))
}

fn validate_brief(r: &Value) -> Result<(), ApiError> {
    text(r, "summary", 1200)?;
    text(r, "audience_promise", 400)?;
    text(r, "format", 80)?;
    str_list(r, "hook_patterns", 1, 6, 300)?;
    str_list(r, "limitations", 0, 8, 400)?;
    let angles = r["angles"]
        .as_array()
        .ok_or_else(|| invalid("angles must be a list"))?;
    if angles.is_empty() || angles.len() > 5 {
        return Err(invalid("angles must have 1–5 entries"));
    }
    for a in angles {
        text(a, "angle", 300)?;
        text(a, "why_original", 400)?;
    }
    let hyps = r["hypotheses"]
        .as_array()
        .ok_or_else(|| invalid("hypotheses must be a list"))?;
    if hyps.len() > 6 {
        return Err(invalid("at most 6 hypotheses"));
    }
    for h in hyps {
        text(h, "hypothesis", 400)?;
        let c = h["confidence"]
            .as_f64()
            .ok_or_else(|| invalid("hypothesis confidence must be a number"))?;
        if !(0.0..=1.0).contains(&c) {
            return Err(invalid("hypothesis confidence must be 0–1"));
        }
        if h["evidence_ids"].as_array().is_none_or(|a| a.is_empty()) {
            return Err(invalid("every hypothesis must cite evidence"));
        }
    }
    Ok(())
}

/// The first banned phrase anywhere in the result's text.
pub fn banned_phrase(v: &Value) -> Option<&'static str> {
    match v {
        Value::String(s) => {
            let l = s.to_lowercase();
            BANNED_PHRASES.iter().copied().find(|p| l.contains(p))
        }
        Value::Array(a) => a.iter().find_map(banned_phrase),
        Value::Object(m) => m.values().find_map(banned_phrase),
        _ => None,
    }
}

fn honest(r: &Value) -> Result<(), ApiError> {
    match banned_phrase(r) {
        Some(p) => Err(invalid(format!(
            "claims must stay factual: \"{p}\" is not allowed"
        ))),
        None => Ok(()),
    }
}

fn validate_content_analysis(r: &Value) -> Result<(), ApiError> {
    text(r, "hook", 300)?;
    text(r, "promise", 300)?;
    str_list(r, "structure", 1, 8, 200)?;
    let f = r["format"].as_str().unwrap_or("");
    if !FORMATS.contains(&f) {
        return Err(invalid(format!("format must be one of {FORMATS:?}")));
    }
    let c = r["confidence"]
        .as_f64()
        .ok_or_else(|| invalid("confidence must be a number"))?;
    if !(0.0..=1.0).contains(&c) {
        return Err(invalid("confidence must be 0–1"));
    }
    if !r["limitations"].is_array() {
        return Err(invalid("limitations is required (it may be empty)"));
    }
    str_list(r, "limitations", 0, 8, 300)?;
    let why = r["why_it_may_work"]
        .as_array()
        .ok_or_else(|| invalid("why_it_may_work must be a list"))?;
    if why.is_empty() || why.len() > 6 {
        return Err(invalid("why_it_may_work must have 1–6 entries"));
    }
    for w in why {
        text(w, "point", 300)?;
        if w["evidence_ids"].as_array().is_none_or(|a| a.is_empty()) {
            return Err(invalid("every point must cite evidence"));
        }
    }
    honest(r)
}

fn validate_idea(r: &Value) -> Result<(), ApiError> {
    text(r, "title", 200)?;
    text(r, "angle", 400)?;
    str_list(r, "hooks", 1, 6, 300)?;
    str_list(r, "outline", 1, 12, 400)?;
    text(r, "script", 8000)?;
    if r["evidence_ids"].as_array().is_none_or(|a| a.is_empty()) {
        return Err(invalid("an idea must cite the evidence it builds on"));
    }
    Ok(())
}

/// Accept a worker's result. Invalid results (including any cited ID outside
/// the pack) fail the run permanently and return 422.
pub async fn complete(pool: &PgPool, id: Uuid, c: Completion) -> Result<Value, ApiError> {
    if !(0..=10_000_000).contains(&c.cost_minor) {
        return Err(ApiError::bad_request("cost_minor must be 0–10000000"));
    }
    let mut tx = pool.begin().await?;
    let row: Option<(Uuid, String, Vec<String>, Option<Uuid>, String)> = sqlx::query_as(
        "SELECT workspace_id, task, evidence_ids, subject_id, subject_type FROM analysis_runs
          WHERE id=$1 AND lease_token=$2 AND status='running' FOR UPDATE",
    )
    .bind(id)
    .bind(c.lease_token)
    .fetch_optional(&mut *tx)
    .await?;
    let (ws, task, pack, subject, _) = row.ok_or_else(|| {
        ApiError::conflict("lease_lost", "this analysis run is no longer leased to you")
    })?;
    let cited = cited_ids(&c.result);
    let check = async {
        if let Some(bad) = cited.iter().find(|x| !pack.contains(x)) {
            return Err(invalid(format!(
                "result cites {bad}, which is not in the evidence pack"
            )));
        }
        match task.as_str() {
            "topic_label" => apply_labels(&mut tx, ws, id, &pack, &c.result).await,
            "content_analysis" => {
                validate_content_analysis(&c.result)?;
                sqlx::query(
                    "INSERT INTO content_analyses (content_item_id, prompt_version, workspace_id, run_id, result, synthetic)
                     VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (content_item_id, prompt_version) DO NOTHING",
                )
                .bind(subject)
                .bind(CONTENT_ANALYSIS_VERSION)
                .bind(ws)
                .bind(id)
                .bind(&c.result)
                .bind(c.synthetic)
                .execute(&mut *tx)
                .await?;
                Ok(json!({}))
            }
            "opportunity_brief" => {
                validate_brief(&c.result)?;
                honest(&c.result)?;
                let angle = c.result["angles"][0]["angle"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                sqlx::query("UPDATE topics SET angle=$2 WHERE id=$1 AND workspace_id=$3")
                    .bind(subject)
                    .bind(angle)
                    .bind(ws)
                    .execute(&mut *tx)
                    .await?;
                Ok(json!({}))
            }
            "idea_edit" => {
                crate::ideas::apply_edit(&mut tx, ws, id, subject, &c.result).await?;
                Ok(json!({}))
            }
            _ => {
                validate_idea(&c.result)?;
                crate::ideas::apply_generation(&mut tx, ws, subject, &c.result).await?;
                Ok(json!({}))
            }
        }
    }
    .await;
    let extra = match check {
        Ok(v) => v,
        Err(e) => {
            drop(tx);
            let mut tx = pool.begin().await?;
            sqlx::query(
                "UPDATE analysis_runs SET status='failed', finished_at=now(), lease_token=NULL, error=$2,
                        provider=$3, model=$4 WHERE id=$1",
            )
            .bind(id)
            .bind(json!({"code": e.code, "message": e.message}))
            .bind(&c.provider)
            .bind(&c.model)
            .execute(&mut *tx)
            .await?;
            // The answer was refused, but it was paid for.
            crate::ingestion::record_cost(&mut tx, ws, &c.provider, c.cost_minor).await?;
            tx.commit().await?;
            release_items(pool, id).await?;
            return Err(e);
        }
    };
    sqlx::query(
        "UPDATE analysis_runs SET status='succeeded', finished_at=now(), lease_token=NULL, result=$2, cited_ids=$3,
                provider=$4, model=$5, synthetic=$6, cost_minor=$7, error=NULL WHERE id=$1",
    )
    .bind(id)
    .bind(&c.result)
    .bind(&cited)
    .bind(&c.provider)
    .bind(&c.model)
    .bind(c.synthetic)
    .bind(c.cost_minor)
    .execute(&mut *tx)
    .await?;
    crate::ingestion::record_cost(&mut tx, ws, &c.provider, c.cost_minor).await?;
    tx.commit().await?;
    Ok(json!({"status": "succeeded", "task": task, "cited": cited.len(), "detail": extra}))
}

/// A failed label run gives up on its items (marked labelled, no topic) so a
/// persistent failure can't requeue and spend forever.
async fn release_items(pool: &PgPool, run: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE content_items SET labelled_at=now() WHERE label_run_id=$1 AND labelled_at IS NULL",
    )
    .bind(run)
    .execute(pool)
    .await?;
    release_ideas(pool).await
}

/// An idea whose generation has no live run goes back to its previous state.
async fn release_ideas<'e, E: sqlx::PgExecutor<'e>>(ex: E) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE ideas i SET status = CASE WHEN script IS NULL THEN 'saved' ELSE 'scripted' END, updated_at=now()
          WHERE status='generating' AND NOT EXISTS (SELECT 1 FROM analysis_runs a WHERE a.task IN ('idea_generate','idea_edit')
                AND a.subject_id=i.id AND a.status IN ('queued','running'))",
    )
    .execute(ex)
    .await?;
    Ok(())
}

pub async fn fail(
    pool: &PgPool,
    id: Uuid,
    lease: Uuid,
    code: &str,
    message: &str,
    retryable: bool,
    (cost_minor, provider): (i64, &str),
) -> Result<&'static str, ApiError> {
    let error = json!({"code": code.chars().take(64).collect::<String>(), "message": message.chars().take(1000).collect::<String>()});
    let mut tx = pool.begin().await?;
    let row: Option<(i32, Uuid)> = sqlx::query_as(
        "SELECT attempts, workspace_id FROM analysis_runs WHERE id=$1 AND lease_token=$2 AND status='running' FOR UPDATE",
    )
    .bind(id)
    .bind(lease)
    .fetch_optional(&mut *tx)
    .await?;
    let (attempts, ws) = row.ok_or_else(|| {
        ApiError::conflict("lease_lost", "this analysis run is no longer leased to you")
    })?;
    crate::ingestion::record_cost(&mut tx, ws, provider, cost_minor).await?;
    if retryable && attempts < MAX_ATTEMPTS {
        let after: DateTime<Utc> =
            Utc::now() + Duration::seconds(30 * (1 << attempts.min(6)) as i64);
        sqlx::query("UPDATE analysis_runs SET status='queued', lease_token=NULL, run_after=$2, error=$3 WHERE id=$1")
            .bind(id)
            .bind(after)
            .bind(error)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok("retry");
    }
    sqlx::query("UPDATE analysis_runs SET status='failed', lease_token=NULL, finished_at=now(), error=$2 WHERE id=$1")
        .bind(id)
        .bind(error)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    release_items(pool, id).await?;
    Ok("failed")
}

pub async fn get(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Value, ApiError> {
    let row: Option<(Uuid, String, String, Option<Uuid>, String, Option<Value>, Option<Value>, Option<bool>, i64, DateTime<Utc>, Option<DateTime<Utc>>, Option<String>, Option<String>, String, i32)> =
        sqlx::query_as(
            "SELECT id, task, subject_type, subject_id, status, result, error, synthetic, cost_minor, created_at,
                    finished_at, provider, model, prompt_id, prompt_version
               FROM analysis_runs WHERE id=$1 AND workspace_id=$2",
        )
        .bind(id)
        .bind(ctx.workspace_id)
        .fetch_optional(pool)
        .await?;
    let r = row.ok_or_else(ApiError::not_found)?;
    Ok(
        json!({"id": r.0, "task": r.1, "subject_type": r.2, "subject_id": r.3, "status": r.4, "result": r.5,
              "error": r.6, "synthetic": r.7, "cost_minor": r.8, "created_at": r.9, "finished_at": r.10,
              "provider": r.11, "model": r.12, "prompt": {"id": r.13, "version": r.14}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cited_ids_are_collected_from_anywhere_in_the_result() {
        let v = json!({"evidence_ids": ["ci:a"], "hypotheses": [{"evidence_ids": ["ci:b", "ci:a"]}],
                       "nested": {"deep": [{"evidence_ids": ["ts:c"]}]}, "other": "ci:x"});
        assert_eq!(cited_ids(&v), vec!["ci:a", "ci:b", "ts:c"]);
    }

    #[test]
    fn briefs_and_ideas_are_validated() {
        let good = json!({"summary": "s", "audience_promise": "p", "format": "tutorial", "hook_patterns": ["h"],
            "limitations": [], "angles": [{"angle": "a", "why_original": "w"}],
            "hypotheses": [{"hypothesis": "h", "confidence": 0.5, "evidence_ids": ["ci:1"]}]});
        assert!(validate_brief(&good).is_ok());
        let mut bad = good.clone();
        bad["hypotheses"][0]["evidence_ids"] = json!([]);
        assert!(
            validate_brief(&bad).is_err(),
            "a hypothesis must cite evidence"
        );
        let mut bad = good.clone();
        bad["hypotheses"][0]["confidence"] = json!(1.5);
        assert!(validate_brief(&bad).is_err());
        let idea = json!({"title": "t", "angle": "a", "hooks": ["h"], "outline": ["o"], "script": "s",
                          "evidence_ids": ["ci:1"]});
        assert!(validate_idea(&idea).is_ok());
        let mut bad = idea.clone();
        bad["evidence_ids"] = json!([]);
        assert!(validate_idea(&bad).is_err());
    }
}
