//! Slices E1–E3 (ADR 0012): skill agents. Each converted skill (Instagram pack,
//! YouTube pack) and each editor role (Khusha, Tony, Editor Guard) is a registry
//! agent whose single stage is `skill:<slug>`. A run goes through `skill_runs`,
//! a small lease queue of its own: claim with SKIP LOCKED, a lease token that
//! fences late reports, three attempts.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::config::Config;
use crate::error::ApiError;
use crate::{agents, editor, governance};

pub struct Skill {
    pub slug: &'static str,
    pub name: &'static str,
    pub pack: &'static str,
    pub capability: &'static str,
    pub about: &'static str,
}

const fn ai(
    slug: &'static str,
    name: &'static str,
    pack: &'static str,
    about: &'static str,
) -> Skill {
    Skill {
        slug,
        name,
        pack,
        capability: "ai",
        about,
    }
}

/// The closed skill catalog. Prompts live in `backend/prompts/skill-<slug>/`.
pub const SKILLS: [Skill; 32] = [
    ai(
        "ig-reel",
        "Reel script",
        "instagram",
        "Hook, beats and script for a Reel, with the hook scored.",
    ),
    ai(
        "ig-caption",
        "Caption",
        "instagram",
        "Caption with the first line that survives the cut, one ask and up to five hashtags.",
    ),
    ai(
        "ig-carousel",
        "Carousel",
        "instagram",
        "Slide-by-slide carousel with a cover that opens a loop.",
    ),
    ai(
        "ig-story",
        "Story sequence",
        "instagram",
        "A sequence of Stories with stickers and one action.",
    ),
    ai(
        "ig-comment",
        "Comments",
        "instagram",
        "Comments to leave on other accounts that earn profile visits.",
    ),
    ai(
        "ig-reply",
        "Replies",
        "instagram",
        "Replies to comments on your own posts.",
    ),
    ai(
        "ig-dm",
        "DM flow",
        "instagram",
        "A DM conversation flow from keyword to offer.",
    ),
    ai(
        "ig-profile",
        "Profile",
        "instagram",
        "Name, bio, link and highlights scored against a rubric.",
    ),
    ai(
        "ig-audit",
        "Account audit",
        "instagram",
        "What is working, what is not and what to change first.",
    ),
    ai(
        "ig-plan",
        "Content plan",
        "instagram",
        "A posting plan for the coming weeks.",
    ),
    ai(
        "ig-viral",
        "Viral breakdown",
        "instagram",
        "Why a reference post worked and how to reuse its structure.",
    ),
    ai(
        "ig-repurpose",
        "Repurpose",
        "instagram",
        "Turn one piece of content into other Instagram formats.",
    ),
    ai(
        "ig-human",
        "Humanizer",
        "instagram",
        "Rewrite a draft so it reads like a person wrote it.",
    ),
    ai(
        "yt-analyze",
        "Analytics diagnosis",
        "youtube",
        "Read channel analytics and say what to fix.",
    ),
    ai(
        "yt-audit",
        "Channel audit",
        "youtube",
        "Channel health across SEO, performance, content and monetisation.",
    ),
    ai(
        "yt-calendar",
        "Content calendar",
        "youtube",
        "A month of videos with titles, formats and dates.",
    ),
    ai(
        "yt-competitor",
        "Competitor gaps",
        "youtube",
        "Where competing channels leave room.",
    ),
    ai(
        "yt-hook",
        "Opening hooks",
        "youtube",
        "Five opening hooks for the first 30 seconds.",
    ),
    ai(
        "yt-ideate",
        "Video ideas",
        "youtube",
        "Ten ranked video ideas, each with a brief.",
    ),
    ai(
        "yt-metadata",
        "Upload metadata",
        "youtube",
        "Titles, description, tags, chapters and a thumbnail brief.",
    ),
    ai(
        "yt-monetize",
        "Monetisation plan",
        "youtube",
        "Revenue streams and a 90-day plan.",
    ),
    ai(
        "yt-repurpose",
        "Repurpose",
        "youtube",
        "Turn one video into Shorts, posts, an email and a blog.",
    ),
    ai(
        "yt-script",
        "Video script",
        "youtube",
        "A full script built to hold retention.",
    ),
    ai(
        "yt-seo",
        "Video SEO",
        "youtube",
        "Search-ready title, description, tags and chapters.",
    ),
    ai(
        "yt-shorts",
        "Shorts package",
        "youtube",
        "Concept, script and metadata for a Short.",
    ),
    ai(
        "yt-strategy",
        "Channel strategy",
        "youtube",
        "Positioning, content pillars and a 90-day plan.",
    ),
    ai(
        "yt-thumbnail",
        "Thumbnail brief",
        "youtube",
        "A thumbnail brief with three variants to test.",
    ),
    ai(
        "khusha",
        "Khusha, creative director",
        "editor",
        "Briefs, hooks, story and edit direction for creator videos.",
    ),
    ai(
        "editor-guard",
        "Editor Guard",
        "editor",
        "Checks an edit request against the rules before it runs.",
    ),
    ai(
        "campaign-brief",
        "Campaign brief",
        "campaign",
        "The master brief that every creator in a brand campaign works from.",
    ),
    Skill {
        slug: "tony",
        name: "Tony, video editor",
        pack: "editor",
        capability: "media",
        about: "Runs the Creator Editor: transcribe, render, QC, thumbnails and promote.",
    },
    Skill {
        slug: "studio",
        name: "Creator Studios",
        pack: "editor",
        capability: "media",
        about:
            "Prepares uploads, writes captions and exports the videos edited in Creator Studios.",
    },
];

pub const MAX_ATTEMPTS: i32 = 3;
const MAX_REQUEST: usize = 4_000;
const MAX_SOURCE: usize = 20_000;

pub fn find(slug: &str) -> Option<&'static Skill> {
    SKILLS.iter().find(|s| s.slug == slug)
}

pub fn stage_name(slug: &str) -> String {
    format!("skill:{slug}")
}

/// Capability of a `skill:<slug>` stage, for the agent registry's validation.
pub fn stage_capability(stage: &str) -> Option<&'static str> {
    find(stage.strip_prefix("skill:")?).map(|s| s.capability)
}

fn tools(s: &Skill) -> Vec<String> {
    let t: &[&str] = if s.capability == "media" {
        &[
            "storage.read",
            "ffmpeg.probe",
            "ffmpeg.render",
            "storage.write",
        ]
    } else {
        &["llm.text"]
    };
    t.iter().map(|t| t.to_string()).collect()
}

/// Idempotently register every skill as an agent with version 1.
pub async fn seed(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
) -> Result<(), sqlx::Error> {
    for s in SKILLS.iter() {
        seed_skill(tx, workspace_id, s).await?;
    }
    Ok(())
}

/// Does nothing when the workspace already has this agent, turned on or off.
pub(crate) async fn seed_skill(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
    s: &Skill,
) -> Result<(), sqlx::Error> {
    let media = s.capability == "media";
    let spec = agents::VersionSpec {
        stages: vec![stage_name(s.slug)],
        allowed_tools: tools(s),
        prompt_versions: json!({}),
        // An edit render is slow and heavy: one at a time, up to an hour.
        timeout_seconds: if media { 3600 } else { 300 },
        cost_limit_minor: 50_000,
        concurrency_limit: match s.slug {
            "studio" => 2, // an export does not wait behind a long transcription
            _ if media => 1,
            _ => 4,
        },
        enabled: true,
    };
    agents::seed_one(tx, workspace_id, s.slug, s.name, s.capability, &spec).await
}

#[derive(Debug, Serialize)]
pub struct SkillView {
    pub slug: &'static str,
    pub name: &'static str,
    pub pack: &'static str,
    pub capability: &'static str,
    pub about: &'static str,
    pub agent_id: Option<Uuid>,
    pub agent_version: Option<i32>,
    pub enabled: bool,
}

pub async fn catalog(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<SkillView>, ApiError> {
    let rows: Vec<(String, Uuid, i32, bool)> = sqlx::query_as(
        "SELECT DISTINCT ON (a.id) a.slug, a.id, v.version, v.enabled
           FROM agents a JOIN agent_versions v ON v.agent_id = a.id
          WHERE a.workspace_id = $1 AND v.released ORDER BY a.id, v.version DESC",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    Ok(SKILLS
        .iter()
        .map(|s| {
            let a = rows.iter().find(|r| r.0 == s.slug);
            SkillView {
                slug: s.slug,
                name: s.name,
                pack: s.pack,
                capability: s.capability,
                about: s.about,
                agent_id: a.map(|r| r.1),
                agent_version: a.map(|r| r.2),
                enabled: a.is_some_and(|r| r.3),
            }
        })
        .collect())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateRun {
    pub skill: String,
    #[serde(default)]
    pub brand_id: Option<Uuid>,
    pub request: String,
    /// Text to work from (a transcript, a draft, analytics pasted in).
    #[serde(default)]
    pub source: Option<String>,
    /// Use this job's script as the source (repurposing).
    #[serde(default)]
    pub job_id: Option<Uuid>,
    /// Whose Opti Brain memory the agent reads first (Khusha, Editor Guard).
    #[serde(default)]
    pub creator: Option<String>,
    /// Editor runs only (Tony): which operation on which project.
    #[serde(default)]
    pub params: Option<Value>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Run {
    pub id: Uuid,
    pub skill: String,
    pub capability: String,
    pub status: String,
    pub input: Value,
    pub guard: Option<Value>,
    pub output: Option<Value>,
    pub error: Option<Value>,
    pub attempts: i32,
    pub cost_minor: i64,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

const COLS: &str =
    "id, skill, capability, status, input, guard, output, error, attempts, cost_minor,
                    created_at, started_at, finished_at";

async fn audit(
    db: impl sqlx::PgExecutor<'_>,
    ctx: &AuthCtx,
    action: &str,
    run_id: Option<Uuid>,
    metadata: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,'skill_run',$5,$6)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(format!("user:{}", ctx.user_id))
    .bind(action)
    .bind(run_id)
    .bind(metadata)
    .execute(db)
    .await?;
    Ok(())
}

/// The job's script as plain text, or 422 when it has none yet.
async fn job_source(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &AuthCtx,
    job_id: Uuid,
) -> Result<String, ApiError> {
    let row: Option<(Value,)> = sqlx::query_as(
        "SELECT t.output FROM tasks t JOIN content_jobs j ON j.id = t.job_id
          WHERE t.job_id = $1 AND j.workspace_id = $2 AND t.stage = 'script'
            AND t.status = 'succeeded' AND t.output IS NOT NULL
          ORDER BY t.created_at DESC LIMIT 1",
    )
    .bind(job_id)
    .bind(ctx.workspace_id)
    .fetch_optional(&mut **tx)
    .await?;
    let (out,) =
        row.ok_or_else(|| ApiError::bad_request("that video has no finished script to work from"))?;
    let mut lines = vec![];
    for key in ["hook", "example", "cta"] {
        if let Some(s) = out[key].as_str().filter(|s| !s.is_empty()) {
            lines.push(format!("{key}: {s}"));
        }
    }
    for l in out["body"].as_array().into_iter().flatten() {
        if let Some(s) = l["text"].as_str().or(l.as_str()) {
            lines.push(s.to_string());
        }
    }
    Ok(lines.join("\n"))
}

/// Queue a run of a skill agent.
pub async fn create(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    req: CreateRun,
) -> Result<Run, ApiError> {
    ctx.require_write()?;
    let skill = find(&req.skill)
        .ok_or_else(|| ApiError::bad_request(format!("unknown skill '{}'", req.skill)))?;
    let request = req.request.trim();
    if request.is_empty() || request.chars().count() > MAX_REQUEST {
        return Err(ApiError::bad_request(format!(
            "request must be 1–{MAX_REQUEST} characters"
        )));
    }
    if req
        .source
        .as_ref()
        .is_some_and(|s| s.chars().count() > MAX_SOURCE)
    {
        return Err(ApiError::bad_request(format!(
            "source must be at most {MAX_SOURCE} characters"
        )));
    }
    let params = match (skill.slug, req.params) {
        ("tony", Some(p)) => Some(editor::Params::parse(p)?),
        ("studio", _) => {
            return Err(ApiError::bad_request(
                "studio runs start from a project in Creator Studios",
            ))
        }
        ("tony", None) => return Err(ApiError::bad_request("an editor run needs params")),
        (_, Some(_)) => return Err(ApiError::bad_request("only editor runs take params")),
        (_, None) => None,
    };
    if params.is_some() || req.creator.as_ref().is_some_and(|c| !c.is_empty()) {
        cfg.require_editor_workspace(ctx.workspace_id)?;
    }
    if params.as_ref().is_some_and(|p| p.op == "promote") {
        // Promoting is the human approval of an edit, so only an owner can do it.
        ctx.require_owner()?;
    }

    let mut tx = pool.begin().await?;
    governance::require_not_stopped(&mut *tx, ctx.workspace_id).await?;
    crate::jobs::require_budget_left(&mut tx, cfg, ctx.workspace_id, 1).await?;
    let agent = agents::pick_for_stage(&mut tx, ctx.workspace_id, &stage_name(skill.slug))
        .await?
        .ok_or_else(|| {
            ApiError::conflict(
                "no_agent",
                format!("the {} agent is turned off", skill.name),
            )
        })?;

    let req_brand = req.brand_id;
    let mut input = json!({"request": request});
    if let Some(b) = req.brand_id {
        let brand: Option<(String, String, String, String)> = sqlx::query_as(
            "SELECT name, audience, voice, style FROM brands WHERE id=$1 AND workspace_id=$2",
        )
        .bind(b)
        .bind(ctx.workspace_id)
        .fetch_optional(&mut *tx)
        .await?;
        let (name, audience, voice, style) =
            brand.ok_or_else(|| ApiError::bad_request("brand_id not found in this workspace"))?;
        input["brand"] =
            json!({"name": name, "audience": audience, "voice": voice, "style": style});
        if let Some(g) = crate::guidelines::latest(&mut *tx, b).await? {
            input["brand"]["guidelines"] = json!(g.as_text());
        }
    }
    if let Some(j) = req.job_id {
        input["job_id"] = json!(j);
        input["source"] = json!(job_source(&mut tx, ctx, j).await?);
    } else if let Some(s) = req.source.filter(|s| !s.trim().is_empty()) {
        input["source"] = json!(s);
    }

    if let Some(c) = req.creator.filter(|c| !c.is_empty()) {
        if !editor::folder_name(&c) {
            return Err(ApiError::bad_request("creator must be a plain folder name"));
        }
        input["creator"] = json!(c);
    }

    let mut guard = None;
    if let Some(p) = &params {
        let verdict = editor::guard(&mut tx, ctx.workspace_id, p).await?;
        if !verdict.missing.is_empty() {
            tx.rollback().await?;
            // Recorded outside the rolled-back transaction: a refusal is evidence too.
            audit(
                pool,
                ctx,
                "editor_guard.paused",
                None,
                json!({"params": p, "missing": verdict.missing}),
            )
            .await?;
            return Err(ApiError::conflict(
                "guard_paused",
                format!("Editor Guard paused this: {}", verdict.missing.join("; ")),
            ));
        }
        guard = Some(json!({"verdict": "proceed", "checks": verdict.passed}));
        input["params"] = json!(p);
    }

    let id = Uuid::new_v4();
    let run: Run = sqlx::query_as(&format!(
        "INSERT INTO skill_runs (id, workspace_id, skill, capability, agent_version_id, input, guard, created_by, brand_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING {COLS}"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(skill.slug)
    .bind(skill.capability)
    .bind(agent)
    .bind(&input)
    .bind(&guard)
    .bind(ctx.user_id)
    .bind(req_brand)
    .fetch_one(&mut *tx)
    .await?;
    audit(
        &mut *tx,
        ctx,
        "skill_run.created",
        Some(id),
        json!({"skill": skill.slug, "params": params}),
    )
    .await?;
    tx.commit().await?;
    Ok(run)
}

pub async fn get(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<Run, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {COLS} FROM skill_runs WHERE id=$1 AND workspace_id=$2"
    ))
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(ApiError::not_found)
}

/// Newest first, at most 50; optionally one skill only. Creator Studios shows its own runs per project.
pub async fn list(
    pool: &PgPool,
    ctx: &AuthCtx,
    skill: Option<&str>,
    creator: Option<Uuid>,
) -> Result<Vec<Run>, ApiError> {
    Ok(sqlx::query_as(&format!(
        "SELECT {COLS} FROM skill_runs WHERE workspace_id=$1 AND skill <> 'studio' AND check_id IS NULL AND ($2::text IS NULL OR skill=$2)
            AND ($3::uuid IS NULL OR brand_id=$3)
          ORDER BY created_at DESC LIMIT 50"
    ))
    .bind(ctx.workspace_id)
    .bind(skill)
    .bind(creator)
    .fetch_all(pool)
    .await?)
}

// ---------- worker side ----------

type Claimed = (Uuid, Uuid, String, String, Value, i32, DateTime<Utc>, Uuid);

/// Lease the next runnable run for one of `capabilities`: workspaces with the fewest running first, then
/// the oldest, so one long queue does not hold up everybody. Returns the envelope
/// a worker needs, or None. Runs of a stopped workspace stay queued.
pub async fn claim(
    pool: &PgPool,
    capabilities: &[String],
    worker_id: &str,
) -> Result<Option<Value>, ApiError> {
    let mut tx = pool.begin().await?;
    // A run whose worker died on its last attempt is failed, not offered again.
    let lost: Vec<(Uuid,)> = sqlx::query_as(
        "UPDATE skill_runs SET status='failed', finished_at=now(), lease_token=NULL,
                error='{\"code\":\"lease_expired\",\"message\":\"the worker stopped responding\"}'
          WHERE status='running' AND lease_expires_at < now() AND attempts >= $1 RETURNING id",
    )
    .bind(MAX_ATTEMPTS)
    .fetch_all(&mut *tx)
    .await?;
    for (id,) in lost {
        crate::quality::settle(&mut tx, id).await?;
        crate::studio_voice::failed(&mut tx, id, "lease_expired").await?;
    }
    let lease = Uuid::new_v4();
    // shortcut: the agent's concurrency limit is checked without a lock, so two
    // workers claiming at the same instant can exceed it by one. Use the advisory
    // lock from queue.rs when more than one worker per capability runs.
    let row: Option<Claimed> = sqlx::query_as(
        "WITH next AS (
            SELECT r.id FROM skill_runs r JOIN agent_versions v ON v.id = r.agent_version_id
             WHERE r.capability = ANY($1) AND r.run_after <= now()
               AND (r.status = 'queued' OR (r.status = 'running' AND r.lease_expires_at < now()))
               AND NOT (SELECT emergency_stop FROM system_controls WHERE id = 1)
               AND NOT EXISTS (SELECT 1 FROM workspace_controls c
                                WHERE c.workspace_id = r.workspace_id AND c.emergency_stop)
               AND (SELECT count(*) FROM skill_runs x
                     WHERE x.agent_version_id = r.agent_version_id AND x.status = 'running'
                       AND x.lease_expires_at >= now()) < v.concurrency_limit
             ORDER BY (SELECT count(*) FROM skill_runs y
                        WHERE y.workspace_id = r.workspace_id AND y.capability = r.capability
                          AND y.status = 'running' AND y.lease_expires_at >= now()), r.created_at
             FOR UPDATE OF r SKIP LOCKED LIMIT 1)
         UPDATE skill_runs r
            SET status='running', attempts = r.attempts + 1, lease_token = $2,
                lease_expires_at = now() + make_interval(secs =>
                    CASE WHEN r.skill = 'studio' THEN $3 ELSE v.timeout_seconds + 60 END),
                started_at = COALESCE(r.started_at, now())
           FROM next, agent_versions v
          WHERE r.id = next.id AND v.id = r.agent_version_id
      RETURNING r.id, r.workspace_id, r.skill, r.capability, r.input, r.attempts, r.lease_expires_at, v.id",
    )
    .bind(capabilities)
    .bind(lease)
    .bind(STUDIO_LEASE_SECS)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((id, ws, skill, capability, input, attempt, until, version_id)) = row else {
        tx.commit().await?;
        return Ok(None);
    };
    let (slug, version, tools, prompts, timeout): (String, i32, Vec<String>, Value, i32) =
        sqlx::query_as(
            "SELECT a.slug, v.version, v.allowed_tools, v.prompt_versions, v.timeout_seconds
           FROM agent_versions v JOIN agents a ON a.id = v.agent_id WHERE v.id = $1",
        )
        .bind(version_id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    tracing::info!(run_id = %id, workspace_id = %ws, skill, worker_id, attempt, "skill run claimed");
    Ok(Some(json!({
        "run_id": id, "workspace_id": ws, "skill": skill, "capability": capability, "input": input,
        "attempt": attempt, "lease_token": lease, "lease_until": until,
        "agent": {"slug": slug, "version": version, "allowed_tools": tools,
                  "prompt_versions": prompts, "timeout_seconds": timeout},
    })))
}

/// Studio runs report progress every few seconds, so a dead worker is noticed in this many seconds.
const STUDIO_LEASE_SECS: i32 = 90;

/// Record progress and keep the lease. A cancelled run has no lease, so the worker gets 409 and stops.
pub async fn progress(
    pool: &PgPool,
    id: Uuid,
    lease_token: Uuid,
    percent: i16,
) -> Result<(), ApiError> {
    let done = sqlx::query(
        "UPDATE skill_runs SET progress=$3, lease_expires_at = now() + make_interval(secs => $4)
          WHERE id=$1 AND lease_token=$2 AND status='running'",
    )
    .bind(id)
    .bind(lease_token)
    .bind(percent.clamp(0, 100))
    .bind(STUDIO_LEASE_SECS)
    .execute(pool)
    .await?;
    if done.rows_affected() == 0 {
        return Err(lease_lost());
    }
    Ok(())
}

fn lease_lost() -> ApiError {
    ApiError::conflict("lease_lost", "this run is no longer leased to you")
}

/// Record a result. Only the current lease holder can; spend goes to the ledger.
pub async fn complete(
    pool: &PgPool,
    id: Uuid,
    lease_token: Uuid,
    output: Value,
    cost_minor: i64,
    provider: &str,
) -> Result<(), ApiError> {
    if cost_minor < 0 {
        return Err(ApiError::bad_request("cost_minor must be >= 0"));
    }
    let mut tx = pool.begin().await?;
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "UPDATE skill_runs SET status='succeeded', progress=100, output=$3, cost_minor=$4, error=NULL,
                lease_token=NULL, finished_at=now()
          WHERE id=$1 AND lease_token=$2 AND status='running' RETURNING workspace_id, skill",
    )
    .bind(id)
    .bind(lease_token)
    .bind(output)
    .bind(cost_minor)
    .fetch_optional(&mut *tx)
    .await?;
    let (ws, skill) = row.ok_or_else(lease_lost)?;
    if skill == "studio" {
        crate::studio::finished(&mut tx, id).await?;
        let cost = crate::studio_voice::Bill::Exact(cost_minor);
        crate::studio_voice::settle(&mut tx, id, cost).await?;
    }
    crate::quality::settle(&mut tx, id).await?;
    if skill != "studio" {
        crate::ingestion::record_cost(&mut tx, ws, provider, cost_minor).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Record a failure: "retry" (queued again with backoff) or "failed".
pub async fn fail(
    pool: &PgPool,
    id: Uuid,
    lease_token: Uuid,
    code: &str,
    message: &str,
    retryable: bool,
    (cost_minor, provider): (i64, &str),
) -> Result<&'static str, ApiError> {
    let error = json!({"code": code, "message": message.chars().take(1000).collect::<String>()});
    let mut tx = pool.begin().await?;
    let row: Option<(String, Uuid, String)> = sqlx::query_as(
        "UPDATE skill_runs
            SET status = CASE WHEN $4 AND attempts < $5 THEN 'queued' ELSE 'failed' END,
                finished_at = CASE WHEN $4 AND attempts < $5 THEN NULL ELSE now() END,
                run_after = now() + make_interval(secs => 5 * attempts),
                error = $3, lease_token = NULL
          WHERE id=$1 AND lease_token=$2 AND status='running' RETURNING status, workspace_id, skill",
    )
    .bind(id)
    .bind(lease_token)
    .bind(error)
    .bind(retryable)
    .bind(MAX_ATTEMPTS)
    .fetch_optional(&mut *tx)
    .await?;
    let (status, ws, skill) = row.ok_or_else(lease_lost)?;
    // A voice-over settles its own bill below.
    if skill != "studio" {
        crate::ingestion::record_cost(&mut tx, ws, provider, cost_minor).await?;
    }
    crate::quality::settle(&mut tx, id).await?;
    if status == "failed" {
        crate::studio_voice::failed(&mut tx, id, code).await?;
    }
    tx.commit().await?;
    Ok(if status == "queued" {
        "retry"
    } else {
        "failed"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_unique_valid_agent_slugs_and_stages_resolve() {
        for (i, s) in SKILLS.iter().enumerate() {
            assert!(SKILLS[..i].iter().all(|o| o.slug != s.slug), "{}", s.slug);
            assert!(
                s.slug.len() >= 2 && s.slug.chars().all(|c| c.is_ascii_lowercase() || c == '-')
            );
            assert_eq!(stage_capability(&stage_name(s.slug)), Some(s.capability));
        }
        assert_eq!(stage_capability("skill:nope"), None);
        assert_eq!(stage_capability("research"), None);
    }
}
