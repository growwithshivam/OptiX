//! Slice U2 (upgrade spec §4.5, §4.7): a creator's written guidelines. Saving
//! adds version N+1 and never edits an older one. A video snapshots the version
//! it was made with into its brand policy; a skill-agent run gets the current
//! version as text.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthCtx;
use crate::error::ApiError;

const MAX_RULES: usize = 40;
const MAX_RULE_CHARS: usize = 300;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuidelinesIn {
    #[serde(default)]
    pub dos: Vec<String>,
    #[serde(default)]
    pub donts: Vec<String>,
    /// Words and phrases a script for this creator may not contain.
    #[serde(default)]
    pub banned_phrases: Vec<String>,
    #[serde(default)]
    pub call_to_action: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct Guidelines {
    pub id: Uuid,
    pub version: i32,
    pub dos: Vec<String>,
    pub donts: Vec<String>,
    pub banned_phrases: Vec<String>,
    pub call_to_action: String,
    pub notes: String,
    pub created_at: DateTime<Utc>,
}

impl Guidelines {
    /// What an agent reads: plain lines, with the version it came from.
    pub fn as_text(&self) -> String {
        let mut lines = vec![format!("Guidelines version {}.", self.version)];
        lines.extend(self.dos.iter().map(|r| format!("Do: {r}")));
        lines.extend(self.donts.iter().map(|r| format!("Don't: {r}")));
        if !self.banned_phrases.is_empty() {
            lines.push(format!("Never use: {}", self.banned_phrases.join(", ")));
        }
        if !self.call_to_action.is_empty() {
            lines.push(format!("Usual call to action: {}", self.call_to_action));
        }
        if !self.notes.is_empty() {
            lines.push(format!("Notes: {}", self.notes));
        }
        lines.join("\n")
    }
}

const COLS: &str = "id, version, dos, donts, banned_phrases, call_to_action, notes, created_at";

/// Trim, drop blanks, and bound a list of one-line rules.
fn clean(what: &str, items: Vec<String>, lower: bool) -> Result<Vec<String>, ApiError> {
    let out: Vec<String> = items
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| {
            if lower {
                s.to_lowercase()
            } else {
                s.to_string()
            }
        })
        .collect();
    if out.len() > MAX_RULES {
        return Err(ApiError::bad_request(format!(
            "{what} can hold at most {MAX_RULES} lines"
        )));
    }
    if out
        .iter()
        .any(|s| s.chars().count() > MAX_RULE_CHARS || s.chars().any(char::is_control))
    {
        return Err(ApiError::bad_request(format!(
            "each line of {what} must be one line of at most {MAX_RULE_CHARS} characters"
        )));
    }
    Ok(out)
}

async fn require_creator(
    db: impl sqlx::PgExecutor<'_>,
    ctx: &AuthCtx,
    creator: Uuid,
) -> Result<(), ApiError> {
    let found: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM brands WHERE id=$1 AND workspace_id=$2")
            .bind(creator)
            .bind(ctx.workspace_id)
            .fetch_optional(db)
            .await?;
    found.map(|_| ()).ok_or_else(ApiError::not_found)
}

/// Save the creator's guidelines as the next version.
pub async fn save(
    pool: &PgPool,
    ctx: &AuthCtx,
    creator: Uuid,
    g: GuidelinesIn,
) -> Result<Guidelines, ApiError> {
    ctx.require_write()?;
    let dos = clean("dos", g.dos, false)?;
    let donts = clean("donts", g.donts, false)?;
    let banned = clean("banned_phrases", g.banned_phrases, true)?;
    let cta = g.call_to_action.trim();
    let notes = g.notes.trim();
    if cta.chars().count() > MAX_RULE_CHARS || notes.chars().count() > 2000 {
        return Err(ApiError::bad_request(
            "call_to_action is at most 300 characters and notes at most 2000",
        ));
    }
    let mut tx = pool.begin().await?;
    require_creator(&mut *tx, ctx, creator).await?;
    // Serialize saves for one creator so two can't both pick the same next version.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 5))")
        .bind(creator)
        .execute(&mut *tx)
        .await?;
    let saved: Guidelines = sqlx::query_as(&format!(
        "INSERT INTO creator_guidelines (id, workspace_id, brand_id, version, dos, donts, banned_phrases,
                                         call_to_action, notes, created_by)
         VALUES ($1, $2, $3,
                 (SELECT COALESCE(max(version), 0) + 1 FROM creator_guidelines WHERE brand_id = $3),
                 $4, $5, $6, $7, $8, $9)
         RETURNING {COLS}"
    ))
    .bind(Uuid::new_v4())
    .bind(ctx.workspace_id)
    .bind(creator)
    .bind(&dos)
    .bind(&donts)
    .bind(&banned)
    .bind(cta)
    .bind(notes)
    .bind(ctx.user_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(saved)
}

/// Every version for this creator, newest first.
pub async fn history(
    pool: &PgPool,
    ctx: &AuthCtx,
    creator: Uuid,
) -> Result<Vec<Guidelines>, ApiError> {
    require_creator(pool, ctx, creator).await?;
    Ok(sqlx::query_as(&format!(
        "SELECT {COLS} FROM creator_guidelines WHERE brand_id=$1 ORDER BY version DESC"
    ))
    .bind(creator)
    .fetch_all(pool)
    .await?)
}

/// The creator's current guidelines, if any have been saved.
pub async fn latest(
    db: impl sqlx::PgExecutor<'_>,
    creator: Uuid,
) -> Result<Option<Guidelines>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {COLS} FROM creator_guidelines WHERE brand_id=$1 ORDER BY version DESC LIMIT 1"
    ))
    .bind(creator)
    .fetch_optional(db)
    .await
}
