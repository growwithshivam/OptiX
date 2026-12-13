//! M04 agent registry (ADR 0002): workspace-scoped agents with immutable
//! versions, capability matching for pipeline stages, owner-only changes.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;
use crate::pipeline::{self, STAGES};

/// The closed tool catalog. An agent can only be granted tools listed here.
pub const TOOLS: [&str; 8] = [
    "llm.text",
    "web.fetch",
    "tts.speech",
    "image.render",
    "ffmpeg.render",
    "ffmpeg.probe",
    "storage.read",
    "storage.write",
];

fn empty_object() -> Value {
    json!({})
}
fn default_timeout() -> i32 {
    300
}
fn default_cost() -> i64 {
    50_000
}
fn default_concurrency() -> i32 {
    4
}
fn yes() -> bool {
    true
}

/// Everything that can change between agent versions.
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct VersionSpec {
    pub stages: Vec<String>,
    pub allowed_tools: Vec<String>,
    #[serde(default = "empty_object")]
    pub prompt_versions: Value,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: i32,
    #[serde(default = "default_cost")]
    pub cost_limit_minor: i64,
    #[serde(default = "default_concurrency")]
    pub concurrency_limit: i32,
    #[serde(default = "yes")]
    pub enabled: bool,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct CreateAgent {
    pub slug: String,
    pub name: String,
    pub spec: VersionSpec,
}

#[derive(Debug, Serialize, sqlx::FromRow, Clone)]
pub struct AgentVersionView {
    pub id: Uuid,
    pub version: i32,
    pub stages: Vec<String>,
    pub capability: String,
    pub allowed_tools: Vec<String>,
    pub prompt_versions: Value,
    pub timeout_seconds: i32,
    pub cost_limit_minor: i64,
    pub concurrency_limit: i32,
    pub enabled: bool,
    /// False until a changed version has passed its check (quality.rs).
    pub released: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct AgentView {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub current: AgentVersionView,
}

#[derive(Debug, Serialize)]
pub struct AgentDetail {
    #[serde(flatten)]
    pub agent: AgentView,
    pub versions: Vec<AgentVersionView>,
}

/// Validate a spec; returns its single capability ("ai" or "media").
fn validate(spec: &VersionSpec) -> Result<&'static str, ApiError> {
    if spec.stages.is_empty() {
        return Err(ApiError::bad_request(
            "stages must name at least one pipeline stage",
        ));
    }
    let mut caps = spec.stages.iter().map(|s| {
        pipeline::stage(s)
            .map(|st| st.capability.as_str())
            .or_else(|| crate::skills::stage_capability(s))
            .ok_or_else(|| ApiError::bad_request(format!("unknown stage '{s}'")))
    });
    let cap = caps.next().unwrap()?;
    for c in caps {
        if c? != cap {
            return Err(ApiError::bad_request(
                "an agent's stages must all need the same worker capability (ai or media)",
            ));
        }
    }
    if let Some(t) = spec
        .allowed_tools
        .iter()
        .find(|t| !TOOLS.contains(&t.as_str()))
    {
        return Err(ApiError::bad_request(format!("unknown tool '{t}'")));
    }
    let prompts_ok = spec.prompt_versions.as_object().is_some_and(|m| {
        m.values()
            .all(|v| v.as_i64().is_some_and(|n| (1..=1000).contains(&n)))
    });
    if !prompts_ok {
        return Err(ApiError::bad_request(
            "prompt_versions must map prompt ids to versions 1–1000",
        ));
    }
    if !(1..=3600).contains(&spec.timeout_seconds) {
        return Err(ApiError::bad_request("timeout_seconds must be 1–3600"));
    }
    if !(1..=64).contains(&spec.concurrency_limit) {
        return Err(ApiError::bad_request("concurrency_limit must be 1–64"));
    }
    if spec.cost_limit_minor < 0 {
        return Err(ApiError::bad_request("cost_limit_minor must be >= 0"));
    }
    Ok(cap)
}

fn valid_slug(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=48).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

pub(crate) async fn versions<'e>(
    ex: impl sqlx::PgExecutor<'e>,
    agent: Uuid,
) -> Result<Vec<AgentVersionView>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {VERSION_COLS} FROM agent_versions WHERE agent_id=$1 ORDER BY version"
    ))
    .bind(agent)
    .fetch_all(ex)
    .await
}

/// The version new work uses: the newest one that was released.
pub(crate) fn in_use(versions: &[AgentVersionView]) -> Option<&AgentVersionView> {
    versions.iter().rev().find(|v| v.released)
}

/// Puts an earlier version's settings to work as version `next`.
pub(crate) async fn copy_version(
    tx: &mut Transaction<'_, Postgres>,
    from: Uuid,
    next: i32,
    actor: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO agent_versions (id, workspace_id, agent_id, version, stages, capability, allowed_tools,
                                     prompt_versions, timeout_seconds, cost_limit_minor, concurrency_limit,
                                     enabled, created_by)
         SELECT $2, workspace_id, agent_id, $3, stages, capability, allowed_tools, prompt_versions,
                timeout_seconds, cost_limit_minor, concurrency_limit, enabled, $4
           FROM agent_versions WHERE id=$1",
    )
    .bind(from)
    .bind(Uuid::new_v4())
    .bind(next)
    .bind(actor)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_version(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
    agent_id: Uuid,
    version: i32,
    capability: &str,
    spec: &VersionSpec,
    actor: Option<Uuid>,
    released: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO agent_versions (id, workspace_id, agent_id, version, stages, capability, allowed_tools,
                                     prompt_versions, timeout_seconds, cost_limit_minor, concurrency_limit,
                                     enabled, created_by, released)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)",
    )
    .bind(Uuid::new_v4())
    .bind(workspace_id)
    .bind(agent_id)
    .bind(version)
    .bind(&spec.stages)
    .bind(capability)
    .bind(&spec.allowed_tools)
    .bind(&spec.prompt_versions)
    .bind(spec.timeout_seconds)
    .bind(spec.cost_limit_minor)
    .bind(spec.concurrency_limit)
    .bind(spec.enabled)
    .bind(actor)
    .bind(released)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    ctx: &AuthCtx,
    action: &str,
    agent_id: Uuid,
    metadata: Value,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
         VALUES ($1,$2,$3,$4,'agent',$5,$6)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(format!("user:{}", ctx.user_id))
    .bind(action)
    .bind(agent_id)
    .bind(metadata)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

const VERSION_COLS: &str =
    "id, version, stages, capability, allowed_tools, prompt_versions, timeout_seconds,
    cost_limit_minor, concurrency_limit, enabled, released, created_at";

pub async fn create(pool: &PgPool, ctx: &AuthCtx, req: CreateAgent) -> Result<AgentView, ApiError> {
    ctx.require_owner()?;
    if !valid_slug(&req.slug) {
        return Err(ApiError::bad_request(
            "slug must be 2–48 chars: lowercase letters, digits and '-', starting with a letter",
        ));
    }
    let name = req.name.trim();
    if !(1..=80).contains(&name.chars().count()) {
        return Err(ApiError::bad_request("name must be 1–80 characters"));
    }
    let cap = validate(&req.spec)?;
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await?;
    let inserted = sqlx::query(
        "INSERT INTO agents (id, workspace_id, slug, name, created_by) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (workspace_id, slug) DO NOTHING",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .bind(&req.slug)
    .bind(name)
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(ApiError::conflict(
            "conflict",
            format!("an agent with slug '{}' already exists", req.slug),
        ));
    }
    insert_version(
        &mut tx,
        ctx.workspace_id,
        id,
        1,
        cap,
        &req.spec,
        Some(ctx.user_id),
        true,
    )
    .await?;
    audit(
        &mut tx,
        ctx,
        "agent.create",
        id,
        json!({"slug": req.slug, "version": 1}),
    )
    .await?;
    tx.commit().await?;
    Ok(get(pool, ctx, id).await?.agent)
}

/// Publish version N+1. Earlier versions, and tasks pinned to them, are untouched. When the change affects
/// what a tested agent writes, the version waits as a candidate until its check allows it (quality.rs).
pub async fn update(
    pool: &PgPool,
    ctx: &AuthCtx,
    id: Uuid,
    spec: VersionSpec,
) -> Result<AgentView, ApiError> {
    ctx.require_owner()?;
    let cap = validate(&spec)?;
    let mut tx = pool.begin().await?;
    let found: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM agents WHERE id=$1 AND workspace_id=$2 FOR UPDATE")
            .bind(id)
            .bind(ctx.workspace_id)
            .fetch_optional(&mut *tx)
            .await?;
    found.ok_or_else(ApiError::not_found)?;
    let all = versions(&mut *tx, id).await?;
    let next = all.last().map_or(0, |v| v.version) + 1;
    let candidate = crate::quality::has_cases(&spec.stages)
        && in_use(&all).is_some_and(|v| {
            v.prompt_versions != spec.prompt_versions || v.allowed_tools != spec.allowed_tools
        });
    insert_version(
        &mut tx,
        ctx.workspace_id,
        id,
        next,
        cap,
        &spec,
        Some(ctx.user_id),
        !candidate,
    )
    .await?;
    audit(
        &mut tx,
        ctx,
        "agent.version",
        id,
        json!({"version": next, "enabled": spec.enabled, "candidate": candidate}),
    )
    .await?;
    tx.commit().await?;
    Ok(get(pool, ctx, id).await?.agent)
}

pub async fn get(pool: &PgPool, ctx: &AuthCtx, id: Uuid) -> Result<AgentDetail, ApiError> {
    let row: Option<(Uuid, String, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT id, slug, name, created_at FROM agents WHERE id=$1 AND workspace_id=$2",
    )
    .bind(id)
    .bind(ctx.workspace_id)
    .fetch_optional(pool)
    .await?;
    let (id, slug, name, created_at) = row.ok_or_else(ApiError::not_found)?;
    let versions = versions(pool, id).await?;
    let current = in_use(&versions).cloned().ok_or_else(ApiError::not_found)?;
    Ok(AgentDetail {
        agent: AgentView {
            id,
            slug,
            name,
            created_at,
            current,
        },
        versions,
    })
}

pub async fn list(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<AgentView>, ApiError> {
    let agents: Vec<(Uuid, String, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT id, slug, name, created_at FROM agents WHERE workspace_id=$1 ORDER BY created_at, slug",
    )
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?;
    let latest: Vec<(Uuid, AgentVersionView)> = sqlx::query_as::<_, LatestRow>(&format!(
        "SELECT DISTINCT ON (agent_id) agent_id, {VERSION_COLS} FROM agent_versions
          WHERE workspace_id=$1 AND released ORDER BY agent_id, version DESC"
    ))
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|r| (r.agent_id, r.v))
    .collect();
    Ok(agents
        .into_iter()
        .filter_map(|(id, slug, name, created_at)| {
            let current = latest.iter().find(|(a, _)| *a == id)?.1.clone();
            Some(AgentView {
                id,
                slug,
                name,
                created_at,
                current,
            })
        })
        .collect())
}

#[derive(sqlx::FromRow)]
struct LatestRow {
    agent_id: Uuid,
    #[sqlx(flatten)]
    v: AgentVersionView,
}

/// Capability matching: the enabled latest version of the first agent (oldest
/// first) whose stages include `stage`.
pub async fn pick_for_stage(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
    stage: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    let row: Option<(Uuid,)> = sqlx::query_as(
        "SELECT v.id FROM (SELECT DISTINCT ON (agent_id) * FROM agent_versions
                            WHERE workspace_id=$1 AND released ORDER BY agent_id, version DESC) v
           JOIN agents a ON a.id = v.agent_id
          WHERE v.enabled AND $2 = ANY(v.stages)
          ORDER BY a.created_at, a.slug LIMIT 1",
    )
    .bind(workspace_id)
    .bind(stage)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.map(|(id,)| id))
}

/// Refuse with 409 `no_agent` unless every pipeline stage has an enabled agent.
pub async fn require_full_coverage(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
) -> Result<(), ApiError> {
    let mut missing = vec![];
    for s in STAGES.iter() {
        if pick_for_stage(tx, workspace_id, s.name).await?.is_none() {
            missing.push(s.name);
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(ApiError::conflict(
            "no_agent",
            format!("no enabled agent for stage(s): {}", missing.join(", ")),
        ))
    }
}

/// Default capability profiles, one per stage; QC is its own agent so quality
/// checks stay independent of the producing agents (spec §5).
const DEFAULTS: [(&str, &str, &str, &[&str]); 6] = [
    (
        "research-agent",
        "Research",
        "research",
        &["llm.text", "web.fetch"],
    ),
    ("script-agent", "Script writer", "script", &["llm.text"]),
    (
        "storyboard-agent",
        "Storyboard",
        "storyboard",
        &["llm.text"],
    ),
    (
        "voice-visual-agent",
        "Voice and visuals",
        "assets",
        &["tts.speech", "image.render", "storage.write"],
    ),
    (
        "render-agent",
        "Renderer",
        "render",
        &["storage.read", "ffmpeg.render", "storage.write"],
    ),
    (
        "quality-agent",
        "Quality check",
        "qc",
        &["storage.read", "ffmpeg.probe"],
    ),
];

/// Idempotently seed the default agents for a workspace: one per pipeline
/// stage, plus one per skill (ADR 0012).
pub async fn seed_defaults(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
) -> Result<(), sqlx::Error> {
    for (slug, name, stage, tools) in DEFAULTS {
        let spec = VersionSpec {
            stages: vec![stage.to_string()],
            allowed_tools: tools.iter().map(|t| t.to_string()).collect(),
            prompt_versions: empty_object(),
            timeout_seconds: default_timeout(),
            cost_limit_minor: default_cost(),
            concurrency_limit: default_concurrency(),
            enabled: true,
        };
        let cap = pipeline::stage(stage).unwrap().capability.as_str();
        seed_one(tx, workspace_id, slug, name, cap, &spec).await?;
    }
    crate::skills::seed(tx, workspace_id).await
}

/// Give every workspace the agents a newer release added. Run at start; agents
/// that exist, also the ones turned off, are left alone.
pub async fn top_up(pool: &PgPool) -> Result<(), sqlx::Error> {
    let workspaces: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM workspaces")
        .fetch_all(pool)
        .await?;
    for ws in workspaces {
        let mut tx = pool.begin().await?;
        seed_defaults(&mut tx, ws).await?;
        tx.commit().await?;
    }
    Ok(())
}

/// Create the agent with version 1 unless its slug already exists.
pub(crate) async fn seed_one(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
    slug: &str,
    name: &str,
    capability: &str,
    spec: &VersionSpec,
) -> Result<(), sqlx::Error> {
    let id = Uuid::new_v4();
    let created: Option<(Uuid,)> = sqlx::query_as(
        "INSERT INTO agents (id, workspace_id, slug, name) VALUES ($1,$2,$3,$4)
         ON CONFLICT (workspace_id, slug) DO NOTHING RETURNING id",
    )
    .bind(id)
    .bind(workspace_id)
    .bind(slug)
    .bind(name)
    .fetch_optional(&mut **tx)
    .await?;
    if created.is_some() {
        insert_version(tx, workspace_id, id, 1, capability, spec, None, true).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert!(valid_slug("script-agent"));
        assert!(!valid_slug("Script"));
        assert!(!valid_slug("a"));
        assert!(!valid_slug("1agent"));
        assert!(!valid_slug("has space"));
    }

    #[test]
    fn every_default_agent_has_the_tools_its_stage_needs_and_one_capability() {
        for (slug, _, stage, tools) in DEFAULTS {
            let spec = VersionSpec {
                stages: vec![stage.into()],
                allowed_tools: tools.iter().map(|t| t.to_string()).collect(),
                prompt_versions: empty_object(),
                timeout_seconds: 1,
                cost_limit_minor: 0,
                concurrency_limit: 1,
                enabled: true,
            };
            assert!(validate(&spec).is_ok(), "{slug}");
        }
        assert_eq!(DEFAULTS.len(), STAGES.len());
    }
}
