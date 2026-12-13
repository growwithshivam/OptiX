//! Slice R3 style kits (docs/archive/milestones/slice-R3-style-kits.md).
//! A kit is versioned per workspace: saving an existing name adds version N+1
//! and never edits older versions. A job snapshots its kit into `input.style`,
//! and core-api folds that snapshot into the artifact hash (queue.rs), so a
//! style change voids approval.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;

pub const THEMES: [&str; 5] = ["clean", "midnight", "paper", "neon", "chalkboard"];
pub const DENSITIES: [&str; 3] = ["minimal", "moderate", "max"];
pub const ELEMENTS: [&str; 4] = ["motion_graphics", "charts", "big_type", "screens"];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveKit {
    pub name: String,
    pub theme: String,
    pub pace: i32,
    pub text_density: String,
    #[serde(default)]
    pub elements: Vec<String>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct StyleKit {
    pub id: Uuid,
    pub name: String,
    pub version: i32,
    pub theme: String,
    pub pace: i32,
    pub text_density: String,
    pub elements: Vec<String>,
    pub created_at: DateTime<Utc>,
}

impl StyleKit {
    /// What a job keeps, so later kit versions never change it.
    pub fn snapshot(&self) -> Value {
        json!({"kit_id": self.id, "name": self.name, "version": self.version, "theme": self.theme,
               "pace": self.pace, "text_density": self.text_density, "elements": self.elements})
    }
}

const COLS: &str = "id, name, version, theme, pace, text_density, elements, created_at";

fn validate(k: &mut SaveKit) -> Result<(), ApiError> {
    k.name = k.name.trim().to_string();
    if !(1..=60).contains(&k.name.chars().count()) {
        return Err(ApiError::bad_request("name must be 1–60 characters"));
    }
    if !THEMES.contains(&k.theme.as_str()) {
        return Err(ApiError::bad_request(format!(
            "theme must be one of {}",
            THEMES.join(", ")
        )));
    }
    if !(0..=100).contains(&k.pace) {
        return Err(ApiError::bad_request("pace must be 0–100"));
    }
    if !DENSITIES.contains(&k.text_density.as_str()) {
        return Err(ApiError::bad_request(format!(
            "text_density must be one of {}",
            DENSITIES.join(", ")
        )));
    }
    if let Some(e) = k.elements.iter().find(|e| !ELEMENTS.contains(&e.as_str())) {
        return Err(ApiError::bad_request(format!("unknown element '{e}'")));
    }
    k.elements.sort();
    k.elements.dedup();
    Ok(())
}

/// Save a kit: version 1 for a new name, otherwise the next version.
pub async fn save(pool: &PgPool, ctx: &AuthCtx, mut k: SaveKit) -> Result<StyleKit, ApiError> {
    ctx.require_write()?;
    validate(&mut k)?;
    let mut tx = pool.begin().await?;
    // Serialize saves of one name so two can't both pick the same next version.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 4))")
        .bind(format!("{}:{}", ctx.workspace_id, k.name))
        .execute(&mut *tx)
        .await?;
    let kit: StyleKit = sqlx::query_as(&format!(
        "INSERT INTO style_kits (id, workspace_id, name, version, theme, pace, text_density, elements, created_by)
         VALUES ($1, $2, $3,
                 (SELECT COALESCE(max(version), 0) + 1 FROM style_kits WHERE workspace_id = $2 AND name = $3),
                 $4, $5, $6, $7, $8)
         RETURNING {COLS}"
    ))
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(&k.name)
    .bind(&k.theme)
    .bind(k.pace)
    .bind(&k.text_density)
    .bind(&k.elements)
    .bind(ctx.user_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(kit)
}

/// Every version in this workspace: by name, newest version first.
pub async fn list(pool: &PgPool, ctx: &AuthCtx) -> Result<Vec<StyleKit>, ApiError> {
    Ok(sqlx::query_as(&format!(
        "SELECT {COLS} FROM style_kits WHERE workspace_id = $1 ORDER BY name, version DESC"
    ))
    .bind(ctx.workspace_id)
    .fetch_all(pool)
    .await?)
}

/// One kit version of this workspace, for a job snapshot.
pub async fn find<'e>(
    db: impl sqlx::PgExecutor<'e>,
    workspace_id: Uuid,
    id: Uuid,
) -> Result<Option<StyleKit>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {COLS} FROM style_kits WHERE id = $1 AND workspace_id = $2"
    ))
    .bind(id)
    .bind(workspace_id)
    .fetch_optional(db)
    .await
}
