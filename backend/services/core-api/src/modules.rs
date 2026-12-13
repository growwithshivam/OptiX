//! ADR 0024: the parts of the product an owner can switch off for one workspace.
//! Off means: its API refuses, its pages are hidden and it starts no new background work. Data stays.

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::{AuthCtx, Role};
use crate::config::Config;
use crate::error::ApiError;

pub struct Module {
    pub key: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// Does not work without these, so it is off while one of them is.
    pub needs: &'static [&'static str],
    /// The first part of its paths under /api/v1.
    paths: &'static [&'static str],
}

const fn m(
    key: &'static str,
    name: &'static str,
    about: &'static str,
    needs: &'static [&'static str],
    paths: &'static [&'static str],
) -> Module {
    Module {
        key,
        name,
        about,
        needs,
        paths,
    }
}

/// Not listed, so always on: overview, account, team, approvals, creators, guidelines, agent registry,
/// budget, integrations, settings. Without them a workspace could not be run or repaired.
pub const MODULES: [Module; 14] = [
    m(
        "dashboards",
        "Role dashboards",
        "Key numbers and targets for each role",
        &[],
        &["dashboards", "kpi-targets"],
    ),
    m(
        "directory",
        "Creator directory",
        "Outside creators, imports and their contact details",
        &[],
        &["creator-directory"],
    ),
    m(
        "campaigns",
        "Campaigns",
        "Brand campaigns from brief to report",
        &["directory"],
        &["campaigns", "campaign-creators", "finance", "rate-card"],
    ),
    m(
        "payments",
        "Payments",
        "Payment links through Razorpay and Cashfree",
        &[],
        &["payments"],
    ),
    m(
        "studio",
        "Creator Studios",
        "Cut, caption and export your own footage",
        &[],
        &["studio", "editor"],
    ),
    m(
        "videos",
        "Videos",
        "New video, the content pipeline, style kits and publishing",
        &[],
        &["jobs", "posts", "channels", "style-kits"],
    ),
    m(
        "calendar",
        "Calendar & Schedule",
        "The weekly plan",
        &["videos"],
        &["calendar"],
    ),
    m(
        "agents",
        "AI Agents",
        "Captions, hooks, plans and audits on request",
        &[],
        &["skills", "skill-runs"],
    ),
    m(
        "runs",
        "Agent runs",
        "Supervised plans that make several videos",
        &["videos"],
        &["agent-runs"],
    ),
    m(
        "radar",
        "Trend Radar",
        "Trends, ideas, alerts and the sources they come from",
        &[],
        &[
            "radar",
            "outliers",
            "content",
            "clusters",
            "discovery",
            "ideas",
            "analysis-runs",
            "external-creators",
            "collections",
            "weekly-report",
            "alerts",
            "alert-rules",
            "sources",
            "ingestion",
        ],
    ),
    m(
        "research",
        "Topics",
        "Daily topic suggestions",
        &[],
        &["topics"],
    ),
    m(
        "swipe",
        "Swipe file",
        "Saved reference videos",
        &[],
        &["references"],
    ),
    m(
        "analytics",
        "Analytics",
        "How published videos did",
        &[],
        &["analytics"],
    ),
    m(
        "results",
        "Results-as-a-Service",
        "Contracts for an agreed result",
        &["videos"],
        &["results"],
    ),
];

pub fn find(key: &str) -> Option<&'static Module> {
    MODULES.iter().find(|m| m.key == key)
}

/// The modules a request needs, from its path under /api/v1. A few calls reach into a second module.
fn needed(path: &str) -> Vec<&'static str> {
    let path = path.strip_prefix("/api/v1/").unwrap_or_default();
    let first = path.split('/').next().unwrap_or_default();
    let last = path.rsplit('/').next().unwrap_or_default();
    let mut out: Vec<&str> = MODULES
        .iter()
        .filter(|m| m.paths.contains(&first))
        .map(|m| m.key)
        .collect();
    match (first, last) {
        ("ideas", "job") => out.push("videos"),
        ("radar", "plan") => out.push("calendar"),
        ("campaigns", "brief-draft") => out.push("agents"),
        ("results", "start") => out.push("runs"),
        _ => {}
    }
    out
}

/// The switched-off modules, with the ones that can not work without them.
pub async fn off(pool: &PgPool, ws: Uuid) -> Result<Vec<&'static str>, ApiError> {
    let rows: Vec<String> =
        sqlx::query_scalar("SELECT module FROM workspace_modules_off WHERE workspace_id=$1")
            .bind(ws)
            .fetch_all(pool)
            .await?;
    let is_off = |k: &str| rows.iter().any(|r| r == k);
    // One level is enough: a needed module needs nothing itself (tested below).
    Ok(MODULES
        .iter()
        .filter(|m| is_off(m.key) || m.needs.iter().any(|n| is_off(n)))
        .map(|m| m.key)
        .collect())
}

/// Called for every signed-in request, so a switched-off module is closed for scripts as well.
pub async fn require_on(pool: &PgPool, ws: Uuid, path: &str) -> Result<(), ApiError> {
    require(pool, ws, &needed(path)).await
}

pub async fn require(pool: &PgPool, ws: Uuid, needed: &[&str]) -> Result<(), ApiError> {
    if needed.is_empty() {
        return Ok(());
    }
    let off = off(pool, ws).await?;
    match needed.iter().find(|k| off.contains(k)) {
        None => Ok(()),
        Some(k) => Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "module_off",
            format!(
                "{} is switched off in this workspace",
                find(k).map_or("This", |m| m.name)
            ),
        )),
    }
}

/// The owner of the workspace that runs this installation also decides for the others.
pub fn is_site_admin(cfg: &Config, ctx: &AuthCtx) -> bool {
    ctx.role == Role::Owner && ctx.workspace_id == cfg.home_workspace()
}

/// Another workspace does not exist for anybody but the site admin.
async fn reach(pool: &PgPool, cfg: &Config, ctx: &AuthCtx, ws: Uuid) -> Result<(), ApiError> {
    let found = ws == ctx.workspace_id
        || (is_site_admin(cfg, ctx)
            && sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM workspaces WHERE id=$1)")
                .bind(ws)
                .fetch_one(pool)
                .await?);
    found.then_some(()).ok_or_else(ApiError::not_found)
}

#[derive(sqlx::FromRow)]
struct Off {
    module: String,
    by_site: bool,
    turned_off_at: chrono::DateTime<chrono::Utc>,
}

pub async fn list(pool: &PgPool, cfg: &Config, ctx: &AuthCtx, ws: Uuid) -> Result<Value, ApiError> {
    reach(pool, cfg, ctx, ws).await?;
    let rows: Vec<Off> = sqlx::query_as(
        "SELECT module, by_site, turned_off_at FROM workspace_modules_off WHERE workspace_id=$1",
    )
    .bind(ws)
    .fetch_all(pool)
    .await?;
    let off = off(pool, ws).await?;
    let site = is_site_admin(cfg, ctx);
    let items: Vec<Value> = MODULES
        .iter()
        .map(|m| {
            let row = rows.iter().find(|r| r.module == m.key);
            json!({
                "key": m.key, "name": m.name, "about": m.about, "needs": m.needs,
                "on": row.is_none(),
                "works": !off.contains(&m.key),
                "off_since": row.map(|r| r.turned_off_at),
                "locked": !site && row.is_some_and(|r| r.by_site),
            })
        })
        .collect();
    // Names only: the site admin sees which workspaces exist, never what is in them.
    let workspaces: Vec<(Uuid, String)> = if site {
        sqlx::query_as("SELECT id, name FROM workspaces ORDER BY name, id")
            .fetch_all(pool)
            .await?
    } else {
        vec![]
    };
    Ok(json!({
        "items": items,
        "can_change": ctx.role == Role::Owner,
        "workspaces": workspaces.into_iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Switch {
    on: bool,
}

pub async fn switch(
    pool: &PgPool,
    cfg: &Config,
    ctx: &AuthCtx,
    ws: Uuid,
    key: &str,
    s: Switch,
) -> Result<(), ApiError> {
    ctx.require_owner()?;
    reach(pool, cfg, ctx, ws).await?;
    let module = find(key).ok_or_else(ApiError::not_found)?;
    // In their own workspace the site admin is an ordinary owner.
    let by_site = ws != ctx.workspace_id;
    let mut tx = pool.begin().await?;
    let changed = if s.on {
        let locked: Option<bool> = sqlx::query_scalar(
            "SELECT by_site FROM workspace_modules_off WHERE workspace_id=$1 AND module=$2 FOR UPDATE",
        )
        .bind(ws)
        .bind(module.key)
        .fetch_optional(&mut *tx)
        .await?;
        if locked == Some(true) && !is_site_admin(cfg, ctx) {
            return Err(ApiError::conflict(
                "module_locked",
                format!(
                    "{} was switched off by the administrator of Opti X; ask them to switch it on",
                    module.name
                ),
            ));
        }
        sqlx::query("DELETE FROM workspace_modules_off WHERE workspace_id=$1 AND module=$2")
            .bind(ws)
            .bind(module.key)
            .execute(&mut *tx)
            .await?
    } else {
        sqlx::query(
            "INSERT INTO workspace_modules_off (workspace_id, module, by_site, turned_off_by) VALUES ($1,$2,$3,$4)
             ON CONFLICT (workspace_id, module) DO UPDATE SET by_site=true, turned_off_by=$4, turned_off_at=now()
              WHERE $3 AND NOT workspace_modules_off.by_site",
        )
        .bind(ws)
        .bind(module.key)
        .bind(by_site)
        .bind(ctx.user_id)
        .execute(&mut *tx)
        .await?
    };
    if changed.rows_affected() > 0 {
        sqlx::query(
            "INSERT INTO audit_events (id, workspace_id, actor, action, entity, entity_id, metadata)
             VALUES ($1,$2,$3,$4,'module',NULL,$5)",
        )
        .bind(Uuid::new_v4())
        .bind(ws)
        .bind(format!("user:{}", ctx.user_id))
        .bind(if s.on { "module.on" } else { "module.off" })
        .bind(json!({"module": module.key, "by_site": by_site}))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_names_the_modules_it_needs() {
        assert_eq!(needed("/api/v1/jobs/1/approve"), ["videos"]);
        assert_eq!(needed("/api/v1/ideas/1/job"), ["radar", "videos"]);
        assert_eq!(needed("/api/v1/radar/1/plan"), ["radar", "calendar"]);
        assert_eq!(
            needed("/api/v1/campaigns/1/brief-draft"),
            ["campaigns", "agents"]
        );
        for core in [
            "/me",
            "/team",
            "/modules",
            "/approvals",
            "/creators",
            "/agents",
            "/jobsx",
            "",
        ] {
            assert!(needed(&format!("/api/v1{core}")).is_empty(), "{core}");
        }
    }

    #[test]
    fn every_path_belongs_to_one_module_and_needs_are_one_level_deep() {
        let mut paths: Vec<_> = MODULES.iter().flat_map(|m| m.paths).collect();
        let n = paths.len();
        paths.sort();
        paths.dedup();
        assert_eq!(paths.len(), n);
        for m in &MODULES {
            for n in m.needs {
                assert!(find(n).unwrap().needs.is_empty(), "{} needs {n}", m.key);
            }
        }
    }
}
