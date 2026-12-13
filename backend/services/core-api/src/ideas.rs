//! Slice VI6 (ADR 0015): ideas. An idea is saved from an opportunity (or
//! written by hand), gets hooks, an outline and a script draft from a
//! grounded generation run, and becomes an ordinary video job, which then goes
//! through script, QC and human approval like any other. It can also start from
//! one collected video, with a remix plan over that video's seven variables.

// SQLx row tuples read clearer inline than as one-off type aliases.
#![allow(clippy::type_complexity)]

use chrono::{DateTime, Utc};
use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::config::Config;
use crate::error::ApiError;
use crate::{analysis, radar, references, retrieval};

pub const PLATFORMS: [&str; 5] = ["youtube", "instagram", "tiktok", "linkedin", "facebook"];

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Idea {
    pub id: Uuid,
    pub brand_id: Uuid,
    pub topic_id: Option<Uuid>,
    pub title: String,
    pub platform: String,
    pub angle: String,
    pub hooks: Value,
    pub outline: Value,
    pub script: Option<String>,
    pub status: String,
    pub evidence: Value,
    pub originality: Option<Value>,
    pub job_id: Option<Uuid>,
    pub version: i32,
    pub synthetic: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub content_item_id: Option<Uuid>,
    pub source_url: Option<String>,
    pub variables: Value,
    pub research: Value,
    pub hook_template: Option<String>,
    pub style_ref_id: Option<Uuid>,
    pub pitch: Option<String>,
    pub pitch_note: String,
}

const COLS: &str = "id, brand_id, topic_id, title, platform, angle, hooks, outline, script, status, evidence, originality,
                    job_id, version, synthetic, created_at, updated_at, content_item_id, source_url, variables, research,
                    hook_template, style_ref_id, pitch, pitch_note";
/// Hooks add up as a person asks for more, so there is room to pick from.
const MAX_HOOKS: usize = 15;
const MAX_SCRIPT: usize = 8000;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateIdea {
    #[serde(default)]
    pub topic_id: Option<Uuid>,
    #[serde(default)]
    pub brand_id: Option<Uuid>,
    #[serde(default)]
    pub title: Option<String>,
    pub platform: String,
    #[serde(default)]
    pub angle: Option<String>,
    /// A collected video to remix.
    #[serde(default)]
    pub content_item_id: Option<Uuid>,
    /// Where an outside idea came from. Shown only, never fetched.
    #[serde(default)]
    pub source_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Keep,
    Change,
}

/// What the new video does with one of the source video's seven variables.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub mode: Mode,
    pub value: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Research {
    pub interesting: String,
    pub questions: String,
    pub beginner: String,
    /// The facts and opinions the script must make.
    pub points: Vec<String>,
}

/// Tells "field left out" (None) from "field set to null" (Some(None)).
fn nullable<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct PatchIdea {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub angle: Option<String>,
    #[serde(default)]
    pub hooks: Option<Vec<String>>,
    #[serde(default)]
    pub outline: Option<Vec<String>>,
    #[serde(default)]
    pub script: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub variables: Option<BTreeMap<String, Choice>>,
    #[serde(default)]
    pub research: Option<Research>,
    /// Empty clears it.
    #[serde(default)]
    pub hook_template: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    pub style_ref_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "nullable")]
    pub pitch: Option<Option<String>>,
    #[serde(default)]
    pub pitch_note: Option<String>,
}

fn bad(m: impl Into<String>) -> ApiError {
    ApiError::bad_request(m)
}

fn check_title(t: &str) -> Result<String, ApiError> {
    let t = t.trim();
    if !(3..=200).contains(&t.chars().count()) || t.chars().any(char::is_control) {
        return Err(bad("title must be 3–200 characters"));
    }
    Ok(t.to_string())
}

pub async fn get(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Idea, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {COLS} FROM ideas WHERE id=$1 AND workspace_id=$2"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(ApiError::not_found)
}

pub async fn list(
    pool: &PgPool,
    ctx: &AuthCtx,
    brand: Option<Uuid>,
    status: Option<&str>,
) -> Result<Vec<Idea>, ApiError> {
    Ok(sqlx::query_as(&format!(
        "SELECT {COLS} FROM ideas WHERE workspace_id=$1 AND ($2::uuid IS NULL OR brand_id=$2)
            AND (($3::text IS NULL AND status <> 'archived') OR status=$3) ORDER BY updated_at DESC LIMIT 200"
    ))
    .bind(ctx.workspace_id)
    .bind(brand)
    .bind(status)
    .fetch_all(pool)
    .await?)
}

async fn require_brand(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &AuthCtx,
    brand: Uuid,
) -> Result<(), ApiError> {
    let ok: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM brands WHERE id=$1 AND workspace_id=$2")
            .bind(brand)
            .bind(ctx.workspace_id)
            .fetch_optional(&mut **tx)
            .await?;
    ok.map(|_| ())
        .ok_or_else(|| bad("brand_id not found in this workspace"))
}

/// Keep the current script before something replaces it.
async fn keep_version(tx: &mut Transaction<'_, Postgres>, idea: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO idea_versions (idea_id, version, angle, hooks, outline, script)
         SELECT id, version, angle, hooks, outline, script FROM ideas WHERE id=$1 AND script IS NOT NULL FOR UPDATE
         ON CONFLICT DO NOTHING",
    )
    .bind(idea)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn create(pool: &PgPool, ctx: &AuthCtx, req: CreateIdea) -> Result<Idea, ApiError> {
    ctx.require_write()?;
    if !PLATFORMS.contains(&req.platform.as_str()) {
        return Err(bad(format!("platform must be one of {PLATFORMS:?}")));
    }
    let angle = req.angle.as_deref().unwrap_or("").trim().to_string();
    if angle.chars().count() > 400 {
        return Err(bad("angle must be at most 400 characters"));
    }
    if let Some(u) = &req.source_url {
        references::check_url(u)?;
    }
    let mut source_url = req.source_url.clone();
    let mut variables = json!({});
    let mut tx = pool.begin().await?;
    let (brand, title, angle, evidence, synthetic) = match (req.topic_id, req.content_item_id) {
        (Some(_), Some(_)) => return Err(bad("give a topic_id or a content_item_id, not both")),
        (None, Some(c)) => {
            let row: Option<(Option<Uuid>, Option<String>, String, bool, Option<Value>)> = sqlx::query_as(
                "SELECT s.brand_id, c.title, c.canonical_url, c.synthetic, b.variables FROM content_items c
                   JOIN sources s ON s.id = c.source_id LEFT JOIN content_breakdowns b ON b.content_item_id = c.id
                  WHERE c.id=$1 AND c.workspace_id=$2",
            )
            .bind(c)
            .bind(ctx.workspace_id)
            .fetch_optional(&mut *tx)
            .await?;
            let (source_brand, title, url, syn, saved) =
                row.ok_or_else(|| bad("content_item_id not found in this workspace"))?;
            let b = req.brand_id.or(source_brand).ok_or_else(|| {
                bad("choose a creator first: the source of this video serves all of them")
            })?;
            require_brand(&mut tx, ctx, b).await?;
            // The plan starts as "keep everything" and a person changes it from there.
            if let Some(Value::Object(m)) = saved {
                variables = m
                    .into_iter()
                    .map(|(k, v)| (k, json!({"mode": "keep", "value": v})))
                    .collect::<serde_json::Map<_, _>>()
                    .into();
            }
            let own: String = title
                .clone()
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect();
            let evidence = json!([{"id": format!("ci:{c}"), "url": url, "title": title}]);
            source_url = Some(url);
            let title = check_title(req.title.as_deref().unwrap_or(&own))?;
            (b, title, angle, evidence, syn)
        }
        (Some(t), None) => {
            let row: Option<(Uuid, String, Option<String>, Value, bool)> = sqlx::query_as(
                "SELECT brand_id, title, angle, sources, synthetic FROM topics WHERE id=$1 AND workspace_id=$2",
            )
            .bind(t)
            .bind(ctx.workspace_id)
            .fetch_optional(&mut *tx)
            .await?;
            let (b, title, t_angle, sources, syn) =
                row.ok_or_else(|| bad("topic_id not found in this workspace"))?;
            let title = check_title(req.title.as_deref().unwrap_or(&title))?;
            let angle = if angle.is_empty() {
                t_angle.unwrap_or_default()
            } else {
                angle
            };
            (b, title, angle, sources, syn)
        }
        (None, None) => {
            let b = req
                .brand_id
                .ok_or_else(|| bad("give a topic_id, or a brand_id and a title"))?;
            require_brand(&mut tx, ctx, b).await?;
            let title = check_title(
                req.title
                    .as_deref()
                    .ok_or_else(|| bad("title is required"))?,
            )?;
            (b, title, angle, json!([]), false)
        }
    };
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO ideas (id, workspace_id, brand_id, topic_id, created_by, title, platform, angle, evidence, synthetic,
                            content_item_id, source_url, variables)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(brand)
    .bind(req.topic_id)
    .bind(ctx.user_id)
    .bind(&title)
    .bind(&req.platform)
    .bind(&angle)
    .bind(evidence)
    .bind(synthetic)
    .bind(req.content_item_id)
    .bind(source_url)
    .bind(variables)
    .execute(&mut *tx)
    .await?;
    if let Some(t) = req.topic_id {
        sqlx::query("UPDATE topics SET status='planned' WHERE id=$1 AND status='new'")
            .bind(t)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    get(pool, ctx, id).await
}

pub async fn patch(pool: &PgPool, ctx: &AuthCtx, id: Uuid, p: PatchIdea) -> Result<Idea, ApiError> {
    ctx.require_write()?;
    let title = p.title.as_deref().map(check_title).transpose()?;
    if p.angle.as_ref().is_some_and(|a| a.chars().count() > 400) {
        return Err(bad("angle must be at most 400 characters"));
    }
    let list_ok = |v: &Option<Vec<String>>, max: usize| {
        v.as_ref().is_none_or(|l| {
            l.len() <= max
                && l.iter()
                    .all(|s| !s.trim().is_empty() && s.chars().count() <= 400)
        })
    };
    if !list_ok(&p.hooks, MAX_HOOKS) || !list_ok(&p.outline, 12) {
        return Err(bad(
            "hooks (≤15) and outline (≤12) entries must be 1–400 characters",
        ));
    }
    if let Some(v) = &p.variables {
        for (k, c) in v {
            radar::check_variable(k, &c.value)?;
        }
    }
    if let Some(r) = &p.research {
        let long = [&r.interesting, &r.questions, &r.beginner]
            .iter()
            .any(|s| s.chars().count() > 2000 || s.contains('\0'));
        if long || !list_ok(&Some(r.points.clone()), 10) {
            return Err(bad(
                "research answers are at most 2000 characters, with up to 10 points of 1–400",
            ));
        }
    }
    let template = p
        .hook_template
        .as_deref()
        .map(references::clean_template)
        .transpose()?;
    if let Some(Some(d)) = &p.pitch {
        if !["go", "later", "no_go"].contains(&d.as_str()) {
            return Err(bad("pitch must be go, later or no_go"));
        }
    }
    if p.pitch_note
        .as_ref()
        .is_some_and(|n| n.chars().count() > 1000 || n.contains('\0'))
    {
        return Err(bad("pitch_note must be at most 1000 characters"));
    }
    if let Some(Some(r)) = p.style_ref_id {
        references::find(pool, ctx.workspace_id, r)
            .await?
            .ok_or_else(|| bad("style_ref_id not found in this workspace"))?;
    }
    if p.script
        .as_ref()
        .is_some_and(|s| s.chars().count() > MAX_SCRIPT)
    {
        return Err(bad("script must be at most 8000 characters"));
    }
    if p.status
        .as_deref()
        .is_some_and(|s| !["saved", "scripted", "archived"].contains(&s))
    {
        return Err(bad("status can be set to saved, scripted or archived"));
    }
    let content_changed = title.is_some()
        || p.angle.is_some()
        || p.hooks.is_some()
        || p.outline.is_some()
        || p.script.is_some();
    get(pool, ctx, id).await?; // 404 when missing or in another workspace
    let mut tx = pool.begin().await?;
    if content_changed {
        keep_version(&mut tx, id).await?;
    }
    let row: Option<(Uuid,)> = sqlx::query_as(
        "UPDATE ideas SET title=COALESCE($3,title), angle=COALESCE($4,angle), hooks=COALESCE($5,hooks),
                outline=COALESCE($6,outline), script=COALESCE($7,script), status=COALESCE($8,status),
                variables=COALESCE($10,variables), research=COALESCE($11,research),
                hook_template=NULLIF(COALESCE($12,hook_template),''),
                style_ref_id=CASE WHEN $13 THEN $14 ELSE style_ref_id END,
                pitch=CASE WHEN $15 THEN $16 ELSE pitch END, pitch_note=COALESCE($17,pitch_note),
                version = version + CASE WHEN $9 THEN 1 ELSE 0 END, updated_at=now()
          WHERE id=$1 AND workspace_id=$2 AND status <> 'in_production' RETURNING id",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(title)
    .bind(p.angle.map(|a| a.trim().to_string()))
    .bind(p.hooks.map(|h| json!(h)))
    .bind(p.outline.map(|o| json!(o)))
    .bind(p.script)
    .bind(p.status)
    .bind(content_changed)
    .bind(p.variables.map(|v| json!(v)))
    .bind(p.research.map(|r| json!(r)))
    .bind(template)
    .bind(p.style_ref_id.is_some())
    .bind(p.style_ref_id.flatten())
    .bind(p.pitch.is_some())
    .bind(p.pitch.flatten())
    .bind(p.pitch_note.map(|n| n.trim().to_string()))
    .fetch_optional(&mut *tx)
    .await?;
    if row.is_none() {
        return Err(ApiError::conflict(
            "in_production",
            "this idea is already a video; edit the video instead",
        ));
    }
    tx.commit().await?;
    get(pool, ctx, id).await
}

/// Collected evidence for an idea: its opportunity's pack, or what matches its title, with the
/// video it came from first.
async fn pack_for(
    pool: &PgPool,
    ws: Uuid,
    idea: &Idea,
    now: DateTime<Utc>,
) -> Result<Vec<Value>, ApiError> {
    if let Some(t) = idea.topic_id {
        return Ok(retrieval::pack_for_topic(pool, ws, t, now).await?.0);
    }
    let mut pack = retrieval::search(
        pool,
        ws,
        &retrieval::SearchRequest {
            query: Some(idea.title.clone()),
            brand_id: Some(idea.brand_id),
            ..Default::default()
        },
        now,
    )
    .await?;
    if let Some(c) = idea.content_item_id {
        if let Some(own) = retrieval::item(pool, ws, c, now).await? {
            pack.retain(|e| e["id"] != own["id"]);
            pack.insert(0, own);
        }
    }
    Ok(pack)
}

fn pack_ids(pack: &[Value]) -> Vec<String> {
    pack.iter()
        .filter_map(|x| x["id"].as_str().map(str::to_string))
        .collect()
}

fn require_idle(idea: &Idea) -> Result<(), ApiError> {
    if idea.status == "in_production" || idea.status == "generating" {
        return Err(ApiError::conflict(
            "busy",
            format!("this idea is {}", idea.status.replace('_', " ")),
        ));
    }
    Ok(())
}

/// Queue a run that changes the idea, and lock the idea until it ends. A second click loses the race.
async fn queue_writing(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &AuthCtx,
    idea: &Idea,
    task: &str,
    input: Value,
    ids: Vec<String>,
) -> Result<Value, ApiError> {
    let locked = sqlx::query(
        "UPDATE ideas SET status='generating', updated_at=now()
          WHERE id=$1 AND version=$2 AND status NOT IN ('generating','in_production')",
    )
    .bind(idea.id)
    .bind(idea.version)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if locked == 0 {
        return Err(ApiError::conflict(
            "busy",
            "this idea just changed; reload it and try again",
        ));
    }
    let run = analysis::insert(
        tx,
        ctx.workspace_id,
        Some(idea.brand_id),
        task,
        "idea",
        Some(idea.id),
        input,
        ids,
        Some(ctx.user_id),
    )
    .await?;
    Ok(json!({"run_id": run, "status": "queued"}))
}

/// Queue grounded generation (hooks, outline, script draft) for an idea.
pub async fn generate(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
    now: DateTime<Utc>,
) -> Result<Value, ApiError> {
    ctx.require_write()?;
    let idea = get(pool, ctx, id).await?;
    require_idle(&idea)?;
    let mut pack = pack_for(pool, ctx.workspace_id, &idea, now).await?;
    let points: Vec<&str> = idea.research["points"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    // The creator's own points are a source too, so an original idea can be written without collected videos.
    if !points.is_empty() {
        pack.push(
            json!({"id": "note:idea", "kind": "note", "title": "The creator's own notes",
                         "excerpt": points.join("\n")}),
        );
    }
    let ids = pack_ids(&pack);
    if pack.is_empty() {
        return Err(ApiError::conflict(
            "no_evidence",
            "no collected evidence matches this idea yet; add a source, save it from the Radar, or write your own key points",
        ));
    }
    let style = match idea.style_ref_id {
        Some(r) => references::find(pool, ctx.workspace_id, r)
            .await?
            .map(|r| r.transcript),
        None => None,
    };
    let mut tx = pool.begin().await?;
    analysis::require_can_spend(&mut tx, cfg, ctx.workspace_id).await?;
    let brand: (String, String, String, String, String) =
        sqlx::query_as("SELECT name, niche, audience, voice, language FROM brands WHERE id=$1")
            .bind(idea.brand_id)
            .fetch_one(&mut *tx)
            .await?;
    let input = json!({
        "brand": {"name": brand.0, "niche": brand.1, "audience": brand.2, "voice": brand.3, "language": brand.4},
        "idea": {"title": idea.title, "angle": idea.angle, "platform": idea.platform, "points": points,
                 "chosen_hook": idea.hooks[0], "hook_template": idea.hook_template, "variables": idea.variables},
        "style": style,
        "evidence": pack,
    });
    let out = queue_writing(&mut tx, ctx, &idea, "idea_generate", input, ids).await?;
    tx.commit().await?;
    Ok(out)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditIdea {
    /// script: rewrite the selection (or all of it); hooks: add two more.
    pub target: String,
    pub instruction: String,
    #[serde(default)]
    pub selection: String,
}

/// Queue an AI edit. The model returns only the new passage; `apply_edit` puts it back, so text
/// outside the selection can not change.
pub async fn edit(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
    e: EditIdea,
) -> Result<Value, ApiError> {
    ctx.require_write()?;
    let instruction = e.instruction.trim();
    if !(1..=500).contains(&instruction.chars().count()) || instruction.contains('\0') {
        return Err(bad("instruction must be 1–500 characters"));
    }
    let idea = get(pool, ctx, id).await?;
    require_idle(&idea)?;
    let selection = match e.target.as_str() {
        "script" => {
            let script = idea.script.as_deref().unwrap_or("");
            if script.trim().is_empty() {
                return Err(bad("there is no script to edit yet"));
            }
            let part = if e.selection.trim().is_empty() {
                script
            } else {
                &e.selection
            };
            if script.matches(part).count() != 1 {
                return Err(bad(
                    "select a passage that appears exactly once in the saved script",
                ));
            }
            part.to_string()
        }
        "hooks" => {
            if idea.hooks.as_array().map_or(0, Vec::len) + 2 > MAX_HOOKS {
                return Err(bad(
                    "there are 15 hooks at most; remove some before asking for more",
                ));
            }
            String::new()
        }
        _ => return Err(bad("target must be script or hooks")),
    };
    let mut tx = pool.begin().await?;
    analysis::require_can_spend(&mut tx, cfg, ctx.workspace_id).await?;
    let brand: (String, String, String, String) =
        sqlx::query_as("SELECT name, audience, voice, language FROM brands WHERE id=$1")
            .bind(idea.brand_id)
            .fetch_one(&mut *tx)
            .await?;
    let input = json!({
        "brand": {"name": brand.0, "audience": brand.1, "voice": brand.2, "language": brand.3},
        "idea": {"title": idea.title, "angle": idea.angle, "platform": idea.platform, "hooks": idea.hooks,
                 "hook_template": idea.hook_template},
        "target": e.target, "instruction": instruction, "selection": selection,
    });
    let out = queue_writing(&mut tx, ctx, &idea, "idea_edit", input, vec![]).await?;
    tx.commit().await?;
    Ok(out)
}

/// Put a finished edit into its idea (called inside the run's completion).
pub async fn apply_edit(
    tx: &mut Transaction<'_, Postgres>,
    ws: Uuid,
    run: Uuid,
    idea: Option<Uuid>,
    r: &Value,
) -> Result<(), ApiError> {
    let invalid = |m: &str| {
        ApiError::new(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_result",
            m,
        )
    };
    let idea = idea.ok_or_else(|| invalid("idea run without an idea"))?;
    let (input,): (Value,) = sqlx::query_as("SELECT input FROM analysis_runs WHERE id=$1")
        .bind(run)
        .fetch_one(&mut **tx)
        .await?;
    let on_script = input["target"] == "script";
    let (want, max) = if on_script { (1, MAX_SCRIPT) } else { (2, 300) };
    let texts: Vec<&str> = r["texts"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).map(str::trim).collect())
        .unwrap_or_default();
    if texts.len() != want
        || texts
            .iter()
            .any(|t| t.is_empty() || t.chars().count() > max)
    {
        return Err(invalid("the edit has the wrong number or length of texts"));
    }
    keep_version(tx, idea).await?;
    let (script, hooks): (Option<String>, Value) = sqlx::query_as(
        "SELECT script, hooks FROM ideas WHERE id=$1 AND workspace_id=$2 FOR UPDATE",
    )
    .bind(idea)
    .bind(ws)
    .fetch_one(&mut **tx)
    .await?;
    let (script, hooks) = if on_script {
        let old = script.unwrap_or_default();
        let part = input["selection"].as_str().unwrap_or("");
        if part.is_empty() || old.matches(part).count() != 1 {
            return Err(invalid("the script changed while it was being edited"));
        }
        // Spaces around the selection belong to the text outside it.
        let core = part.trim();
        let new = old.replacen(part, &part.replacen(core, texts[0], 1), 1);
        if new.chars().count() > MAX_SCRIPT {
            return Err(invalid("the edited script is over 8000 characters"));
        }
        (Some(new), hooks)
    } else {
        let mut all = hooks.as_array().cloned().unwrap_or_default();
        all.extend(texts.iter().map(|t| json!(t)));
        all.truncate(MAX_HOOKS);
        (script, json!(all))
    };
    sqlx::query(
        "UPDATE ideas SET script=$2, hooks=$3, status=CASE WHEN $2::text IS NULL THEN 'saved' ELSE 'scripted' END,
                version=version+1, updated_at=now() WHERE id=$1",
    )
    .bind(idea)
    .bind(script)
    .bind(hooks)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Queue a research report for an idea, with the questions the creator still has.
pub async fn research(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
    now: DateTime<Utc>,
) -> Result<Value, ApiError> {
    ctx.require_write()?;
    let idea = get(pool, ctx, id).await?;
    let pack = pack_for(pool, ctx.workspace_id, &idea, now).await?;
    if pack.is_empty() {
        return Err(ApiError::conflict(
            "no_evidence",
            "no collected evidence matches this idea yet; add a source or write your own key points",
        ));
    }
    let mut tx = pool.begin().await?;
    analysis::require_can_spend(&mut tx, cfg, ctx.workspace_id).await?;
    let brand: (String, String, String, String) =
        sqlx::query_as("SELECT name, niche, audience, voice FROM brands WHERE id=$1")
            .bind(idea.brand_id)
            .fetch_one(&mut *tx)
            .await?;
    let input = json!({
        "brand": {"name": brand.0, "niche": brand.1, "audience": brand.2, "voice": brand.3},
        "topic": {"title": idea.title, "angle": idea.angle, "wants_expanded": idea.research["interesting"],
                  "open_questions": idea.research["questions"], "beginner_questions": idea.research["beginner"]},
        "evidence": pack,
    });
    let ids = pack_ids(&pack);
    let run = analysis::insert(
        &mut tx,
        ctx.workspace_id,
        Some(idea.brand_id),
        "opportunity_brief",
        "idea",
        Some(id),
        input,
        ids,
        Some(ctx.user_id),
    )
    .await?;
    tx.commit().await?;
    Ok(json!({"run_id": run, "status": "queued"}))
}

/// The idea's research reports (with the sources each one cites) and its earlier scripts.
pub async fn history(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Value, ApiError> {
    get(pool, ctx, id).await?; // workspace check
    let briefs: Vec<(
        Uuid,
        String,
        Option<Value>,
        Value,
        Vec<String>,
        DateTime<Utc>,
        Option<bool>,
    )> = sqlx::query_as(
        "SELECT id, status, result, input->'evidence', cited_ids, created_at, synthetic FROM analysis_runs
          WHERE task='opportunity_brief' AND subject_type='idea' AND subject_id=$1 ORDER BY created_at DESC LIMIT 5",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let versions: Vec<(i32, String, Value, Value, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT version, angle, hooks, outline, script, created_at FROM idea_versions WHERE idea_id=$1
          ORDER BY version DESC LIMIT 50",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    Ok(json!({
        "briefs": briefs.into_iter().map(|(id, st, r, pack, cited, t, syn)| {
            let sources: Vec<Value> = pack.as_array().into_iter().flatten()
                .filter(|e| e["id"].as_str().is_some_and(|i| cited.iter().any(|c| c == i)))
                .map(|e| json!({"id": e["id"], "url": e["url"], "title": e["title"]})).collect();
            json!({"id": id, "status": st, "result": r, "sources": sources, "created_at": t, "synthetic": syn})
        }).collect::<Vec<_>>(),
        "versions": versions.into_iter().map(|(v, a, h, o, s, t)| json!({"version": v, "angle": a, "hooks": h,
            "outline": o, "script": s, "created_at": t})).collect::<Vec<_>>(),
    }))
}

/// Store a validated generation on its idea (called inside the run's completion).
pub async fn apply_generation(
    tx: &mut Transaction<'_, Postgres>,
    ws: Uuid,
    idea: Option<Uuid>,
    r: &Value,
) -> Result<(), ApiError> {
    let idea = idea.ok_or_else(|| ApiError::bad_request("idea run without an idea"))?;
    let cited: Vec<String> = r["evidence_ids"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    // Keep only the cited items of the pack as the idea's evidence.
    let pack: Option<(Value, bool)> = sqlx::query_as(
        "SELECT input->'evidence', COALESCE(synthetic, false) FROM analysis_runs
          WHERE task='idea_generate' AND subject_id=$1 AND status='running' ORDER BY created_at DESC LIMIT 1",
    )
    .bind(idea)
    .fetch_optional(&mut **tx)
    .await?;
    let evidence: Vec<Value> = pack
        .and_then(|(p, _)| p.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e["id"].as_str().is_some_and(|i| cited.iter().any(|c| c == i)))
        .filter(|e| e["kind"] != "note")
        .map(|e| json!({"id": e["id"], "url": e["url"], "title": e["title"], "views": e["views"], "ratio": e["ratio"],
                         "published_at": e["published_at"], "source_name": e["platform"]}))
        .collect();
    keep_version(tx, idea).await?;
    // An angle or hooks the creator already settled on stay; a new script does not undo them.
    sqlx::query(
        "UPDATE ideas SET angle=COALESCE(NULLIF(angle,''),$3),
                hooks=CASE WHEN hooks='[]'::jsonb THEN $4 ELSE hooks END, outline=$5, script=$6, originality=$7, evidence=$8, status='scripted',
                version=version+1, updated_at=now() WHERE id=$1 AND workspace_id=$2",
    )
    .bind(idea)
    .bind(ws)
    .bind(r["angle"].as_str().unwrap_or("").trim())
    .bind(&r["hooks"])
    .bind(&r["outline"])
    .bind(r["script"].as_str())
    .bind(r.get("originality"))
    .bind(json!(evidence))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Turn an idea into a video job in one transaction; the opportunity becomes `used`.
pub async fn to_job(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    id: Uuid,
    target_seconds: Option<i32>,
) -> Result<Value, ApiError> {
    ctx.require_write()?;
    let mut tx = pool.begin().await?;
    let row: Option<(Uuid, Option<Uuid>, String, String, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT brand_id, topic_id, title, platform, status, job_id FROM ideas WHERE id=$1 AND workspace_id=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (brand, topic, title, platform, status, job) = row.ok_or_else(ApiError::not_found)?;
    if job.is_some() || status == "in_production" {
        return Err(ApiError::conflict(
            "already_a_video",
            "this idea is already a video",
        ));
    }
    let (language,): (String,) = sqlx::query_as("SELECT language FROM brands WHERE id=$1")
        .bind(brand)
        .fetch_one(&mut *tx)
        .await?;
    let platforms = if crate::jobs::PLATFORMS.contains(&platform.as_str()) {
        vec![platform]
    } else {
        vec![]
    };
    let job_id = crate::jobs::create_in(
        &mut tx,
        cfg,
        ctx,
        crate::jobs::CreateJob {
            brand_id: brand,
            topic: title,
            format: "short".into(),
            language,
            target_seconds: target_seconds.unwrap_or(45),
            platforms,
            budget_minor: None,
            simulate: None,
            reference_id: None,
            style_kit_id: None,
        },
    )
    .await?;
    // The script stage follows what the creator wrote. It reads the job's input when research is done.
    sqlx::query(
        "UPDATE content_jobs j SET input = j.input || jsonb_build_object('draft',
                concat_ws(E'\\n\\n', 'Angle: ' || NULLIF(i.angle, ''), 'Opening hook: ' || (i.hooks->>0), i.script))
           FROM ideas i WHERE j.id=$1 AND i.id=$2 AND btrim(i.script) <> ''",
    )
    .bind(job_id)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE ideas SET status='in_production', job_id=$2, updated_at=now() WHERE id=$1")
        .bind(id)
        .bind(job_id)
        .execute(&mut *tx)
        .await?;
    if let Some(t) = topic {
        sqlx::query("UPDATE topics SET status='used' WHERE id=$1")
            .bind(t)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(json!({"job_id": job_id, "idea_id": id}))
}

/// Queue a grounded brief for an opportunity.
pub async fn brief(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    topic_id: Uuid,
    now: DateTime<Utc>,
) -> Result<Value, ApiError> {
    ctx.require_write()?;
    let (pack, ids) = retrieval::pack_for_topic(pool, ctx.workspace_id, topic_id, now).await?;
    if pack.iter().all(|p| p["kind"] == "trend_score") {
        return Err(ApiError::conflict(
            "no_evidence",
            "this opportunity has no collected evidence to brief from",
        ));
    }
    let mut tx = pool.begin().await?;
    analysis::require_can_spend(&mut tx, cfg, ctx.workspace_id).await?;
    let t: (Uuid, String, Option<String>, Option<String>, Option<f64>, Option<String>) = sqlx::query_as(
        "SELECT brand_id, title, explanation, lifecycle, opportunity_score, confidence_label FROM topics WHERE id=$1",
    )
    .bind(topic_id)
    .fetch_one(&mut *tx)
    .await?;
    let brand: (String, String, String, String) =
        sqlx::query_as("SELECT name, niche, audience, voice FROM brands WHERE id=$1")
            .bind(t.0)
            .fetch_one(&mut *tx)
            .await?;
    let input = json!({
        "brand": {"name": brand.0, "niche": brand.1, "audience": brand.2, "voice": brand.3},
        "topic": {"title": t.1, "explanation": t.2, "lifecycle": t.3, "score": t.4, "confidence": t.5},
        "evidence": pack,
    });
    let run = analysis::insert(
        &mut tx,
        ctx.workspace_id,
        Some(t.0),
        "opportunity_brief",
        "topic",
        Some(topic_id),
        input,
        ids,
        Some(ctx.user_id),
    )
    .await?;
    tx.commit().await?;
    Ok(json!({"run_id": run, "status": "queued"}))
}
